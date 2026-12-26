// Adapted from CartoonLipSync 66ae85e, see LICENSE-CartoonLipSync
use anyhow::{Context, Result, ensure};
use ort::{session::Session, value::Tensor};
use rustfft::{FftPlanner, num_complex::Complex32};
use std::f32::consts::TAU;

fn mel_filters() -> Vec<Vec<(usize, f32)>> {
    // Slaney's linear scale below 1 kHz and logarithmic scale above.
    let step = 6.4_f32.ln() / 27.;
    let max = 15. + 7.8_f32.ln() / step;
    let hz: Vec<_> = (0..82)
        .map(|i| {
            let mel = 0.96 + (max - 0.96) * i as f32 / 81.;
            if mel < 15. {
                mel * 1000. / 15.
            } else {
                1000. * ((mel - 15.) * step).exp()
            }
        })
        .collect();
    hz.windows(3)
        .map(|p| {
            (0..257)
                .filter_map(|k| {
                    let f = k as f32 * 16000. / 512.;
                    let w = ((f - p[0]) / (p[1] - p[0])).min((p[2] - f) / (p[2] - p[1]));
                    (w > 0.).then_some((k, w * 2. / (p[2] - p[0])))
                })
                .collect()
        })
        .collect()
}

fn features(samples: &[f32]) -> Vec<f32> {
    let power = |s: &[f32]| s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32;
    let active: Vec<_> = samples
        .chunks(160)
        .map(power)
        .filter(|x| *x > 10f32.powf(-4.6))
        .collect();
    let gain = if active.is_empty() {
        1.
    } else {
        (10f32.powf(-0.9) / (active.iter().sum::<f32>() / active.len() as f32).sqrt()).min(10.)
    };
    let fft = FftPlanner::new().plan_fft_forward(512);
    let filters = mel_filters();
    let mut out = Vec::new();
    let mut buf = [Complex32::default(); 512];
    let window: Vec<_> = (0..400)
        .map(|i| gain * 0.5 * (1. - (TAU * i as f32 / 400.).cos()))
        .collect();
    for end in (160..=samples.len().div_ceil(320) * 320).step_by(160) {
        buf.fill(Complex32::default());
        for (i, w) in window.iter().enumerate() {
            if end + i >= 400 && end + i - 400 < samples.len() {
                buf[i].re = samples[end + i - 400] * w;
            }
        }
        fft.process(&mut buf);
        for band in &filters {
            let energy = band
                .iter()
                .map(|&(k, w)| w * buf[k].norm_sqr())
                .sum::<f32>();
            out.push((energy.max(1e-10).ln() + 6.) / 4.);
        }
    }
    out
}

const FRAME: usize = 512;
const CONTEXT: usize = 64;

fn windows(samples: &[f32]) -> Vec<f32> {
    let mut buffer = vec![0.; samples.len().div_ceil(FRAME) * (FRAME + CONTEXT)];
    for (i, current) in samples.chunks(FRAME).enumerate() {
        let offset = i * (FRAME + CONTEXT);
        if i > 0 {
            buffer[offset..offset + CONTEXT]
                .copy_from_slice(&samples[i * FRAME - CONTEXT..i * FRAME]);
        }
        buffer[offset + CONTEXT..offset + CONTEXT + current.len()].copy_from_slice(current);
    }
    buffer
}

pub(super) fn predict(job: &crate::Job, path: &Path, samples: &[f32]) -> Result<Vec<f32>> {
    predict_bytes(job, &std::fs::read(path)?, samples)
}

pub(super) fn predict_bytes(job: &crate::Job, bytes: &[u8], samples: &[f32]) -> Result<Vec<f32>> {
    ensure!(!samples.is_empty(), "empty VAD input");
    let mut session = Session::builder()?
        .with_intra_threads(1)
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .commit_from_memory(bytes)?;
    // Limit intermediate activations while preserving the acoustic context
    // and both recurrent states across 16.384 second block boundaries.
    let mut scores = Vec::with_capacity(samples.len().div_ceil(FRAME));
    let mut h = vec![0f32; 128];
    let mut c = vec![0f32; 128];
    let mut previous = [0f32; CONTEXT];
    job.stage(
        "Поиск речи и пауз",
        crate::Unit::Steps,
        samples.len().div_ceil(512 * FRAME) as u64,
    );
    for (index, block) in samples.chunks(512 * FRAME).enumerate() {
        job.check()?;
        let count = block.len().div_ceil(FRAME);
        let mut data = windows(block);
        data[..CONTEXT].copy_from_slice(&previous);
        if block.len() >= CONTEXT {
            previous.copy_from_slice(&block[block.len() - CONTEXT..]);
        }
        let input = Tensor::from_array(([count, FRAME + CONTEXT], data))?;
        let hidden = Tensor::from_array(([1usize, 1, 128], h))?;
        let cell = Tensor::from_array(([1usize, 1, 128], c))?;
        let outputs = session.run(ort::inputs!["input" => input, "h" => hidden, "c" => cell])?;
        let (_, values) = outputs
            .get("speech_probs")
            .context("missing speech_probs")?
            .try_extract_tensor::<f32>()?;
        ensure!(
            values.len() == count && values.iter().all(|p| (0.0..=1.0).contains(p)),
            "invalid Silero output"
        );
        scores.extend_from_slice(values);
        job.update((index + 1) as u64);
        h = outputs
            .get("hn")
            .context("missing hn")?
            .try_extract_tensor::<f32>()?
            .1
            .to_vec();
        c = outputs
            .get("cn")
            .context("missing cn")?
            .try_extract_tensor::<f32>()?
            .1
            .to_vec();
    }
    Ok(scores)
}

#[test]
fn context_and_partial_tail() {
    let input: Vec<_> = (1..=514).map(|i| i as f32).collect();
    let w = windows(&input);
    assert_eq!(&w[..64], &[0.; 64]);
    assert_eq!(&w[64..576], &input[..512]);
    assert_eq!(&w[576..642], &input[448..]);
    assert!(w[642..].iter().all(|&x| x == 0.));
}

use std::path::Path;
pub(crate) const VAD_MODEL: &str = "silero-vad-6.3-sequence.onnx";
pub(crate) const LIP_MODEL: &str = "offline.onnx";
pub struct Signals {
    pub vad: Vec<f32>,
    pub poses: Vec<usize>,
    pub curves: Vec<[f32; 3]>,
    pub rms: Vec<f32>,
}
pub fn analyze(
    job: &crate::Job,
    samples: &[f32],
    dir: &Path,
    only_inserts: bool,
    basic: Option<&Signals>,
) -> Result<Signals> {
    let (vad, rms) = if let Some(b) = basic {
        (b.vad.clone(), b.rms.clone())
    } else {
        let vad = predict(job, &dir.join(VAD_MODEL), samples)?;
        let rms = samples
            .chunks(320)
            .map(|s| (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt())
            .collect();
        (vad, rms)
    };
    if only_inserts {
        return Ok(Signals {
            vad,
            rms,
            poses: Vec::new(),
            curves: Vec::new(),
        });
    }
    job.step("Анализ артикуляции");
    job.check()?;
    let mel = features(samples);
    job.check()?;
    let input = Tensor::from_array(([1, mel.len() / 80, 80], mel))?;
    let mut session = Session::builder()?
        .with_intra_threads(2)
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .commit_from_file(dir.join(LIP_MODEL))?;
    let outputs = session.run(ort::inputs![input])?;
    let (_, data) = outputs
        .get("rhubarb9_logits")
        .context("missing logits")?
        .try_extract_tensor::<f32>()?;
    let (_, mouth) = outputs
        .get("mouth_curves")
        .context("missing curves")?
        .try_extract_tensor::<f32>()?;
    let n = samples.len().div_ceil(320);
    ensure!(
        data.len() == 9 * n
            && mouth.len() == 3 * n
            && data.iter().chain(mouth).all(|v| v.is_finite()),
        "invalid LipSync output"
    );
    let poses = data
        .as_chunks::<9>()
        .0
        .iter()
        .map(|row| (0..9).max_by(|&a, &b| row[a].total_cmp(&row[b])).unwrap())
        .collect();
    Ok(Signals {
        vad,
        poses,
        curves: mouth.as_chunks::<3>().0.to_vec(),
        rms,
    })
}
// A 32 ms window may contain a quiet consonant. Only gate the interior of
// a sustained low-probability run. Never mute an entire uncertain recording.
pub(super) fn pauses(scores: &[f32], strict: bool) -> Vec<bool> {
    if scores.is_empty() {
        return Vec::new();
    }
    let mut silent = vec![false; scores.len()];
    if scores.windows(2).any(|s| s.iter().all(|&x| x >= 0.5)) {
        if strict {
            for (p, s) in scores.iter().zip(&mut silent) {
                *s = *p < 0.5;
            }
        } else {
            let mut first = 0;
            for i in 0..=scores.len() {
                if i < scores.len() && scores[i] < 0.10 {
                    continue;
                }
                // Require a continuous 192 ms core below 0.05 within the
                // 256 ms candidate. Shallow dips can be quiet speech.
                if i - first >= 8
                    && scores[first..i]
                        .windows(6)
                        .any(|s| s.iter().all(|&p| p < 0.05))
                {
                    let from = if first == 0 { 0 } else { first + 2 };
                    let to = if i == scores.len() { i } else { i - 2 };
                    silent[from..to].fill(true);
                }
                first = i + 1;
            }
        }
    }
    silent
}
