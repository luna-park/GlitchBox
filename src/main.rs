mod model;
mod plan;
use anyhow::{Context, Result, ensure};
use plan::Event;
use serde_json::{Value, json};
use std::{env, fs, path::Path, process::Command};

fn run(c: &mut Command) -> Result<Vec<u8>> {
    let out = c
        .output()
        .with_context(|| format!("Cannot run {:?}", c.get_program()))?;
    ensure!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(out.stdout)
}

fn timeline(input: &str) -> Result<(Vec<f64>, f64)> {
    let data = run(Command::new("ffprobe").args([
        "-v",
        "error",
        "-show_entries",
        "stream=codec_type,start_time,duration",
        "-of",
        "json",
        input,
    ]))?;
    let meta: Value = serde_json::from_slice(&data)?;
    let streams = meta["streams"].as_array().context("Нет потоков")?;
    let v = streams
        .iter()
        .find(|x| x["codec_type"] == "video")
        .context("Нет видео")?;
    let a = streams
        .iter()
        .find(|x| x["codec_type"] == "audio")
        .context("Нет аудиодорожки")?;
    let origin = |s: &Value| s["start_time"].as_str().unwrap_or("0").parse::<f64>();
    let delta = origin(a)? - origin(v)?;
    let data = run(Command::new("ffprobe").args([
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-show_entries",
        "frame=best_effort_timestamp_time,duration_time",
        "-of",
        "json",
        input,
    ]))?;
    let frames: Value = serde_json::from_slice(&data)?;
    let list = frames["frames"].as_array().context("Нет кадров")?;
    let mut t = list
        .iter()
        .map(|f| {
            Ok(f["best_effort_timestamp_time"]
                .as_str()
                .context("Нет PTS")?
                .parse::<f64>()?)
        })
        .collect::<Result<Vec<_>>>()?;
    let first = *t.first().context("Пустое видео")?;
    for x in &mut t {
        *x -= first;
    }
    let end = v["duration"]
        .as_str()
        .and_then(|x| x.parse::<f64>().ok())
        .filter(|&d| d > t[t.len() - 1])
        .or_else(|| {
            Some(
                t.last()?
                    + list.last()?["duration_time"]
                        .as_str()?
                        .parse::<f64>()
                        .ok()?,
            )
        })
        .context("Нет длительности")?;
    t.push(end);
    ensure!(
        t.windows(2).all(|p| p[1] > p[0]),
        "Некорректные метки времени"
    );
    Ok((t, delta))
}

fn audio(delta: f64, duration: f64) -> String {
    let shift = if delta >= 0. {
        format!("adelay={}S:all=1", (delta * 48000.).round())
    } else {
        format!(
            "atrim=start_sample={},asetpts=PTS-STARTPTS",
            (-delta * 48000.).round()
        )
    };
    format!(
        "aresample=48000,asetpts=PTS-STARTPTS,{shift},apad,atrim=end_sample={}",
        (duration * 48000.).round()
    )
}

fn spans(events: &[Event], frames: usize) -> Vec<(usize, usize)> {
    let mut parts = vec![];
    let mut prev = 0;
    for e in events {
        parts.push((prev, e.end));
        parts.extend(std::iter::repeat_n((e.start, e.end), e.copies));
        prev = e.end;
    }
    if prev < frames {
        parts.push((prev, frames))
    }
    parts
}

fn render(input: &str, path: &Path, t: &[f64], sound: &str, events: &[Event]) -> Result<()> {
    let parts = spans(events, t.len() - 1);
    let n = parts.len();
    let labels = |k: &str| (0..n).map(|i| format!("[{k}{i}]")).collect::<String>();
    let mut graph = format!(
        "[0:v:0]split={n}{};[0:a:0]{sound},asplit={n}{};",
        labels("v"),
        labels("a")
    );
    let mut pairs = String::new();
    for (i, &(l, r)) in parts.iter().enumerate() {
        let start = (t[l] * 48000.).round();
        let end = (t[r] * 48000.).round();
        graph += &format!(
            "[v{i}]trim=start_frame={l}:end_frame={r},setpts=PTS-STARTPTS[V{i}];[a{i}]atrim=start_sample={start}:end_sample={end},asetpts=PTS-STARTPTS"
        );
        if i > 0 {
            graph += ",afade=t=in:d=0.002";
        }
        if i + 1 < n {
            graph += &format!(
                ",afade=t=out:st={:.6}:d=0.002",
                ((end - start) / 48000. - 0.002).max(0.)
            );
        }
        graph += &format!("[A{i}];");
        pairs += &format!("[V{i}][A{i}]");
    }
    graph += &format!("{pairs}concat=n={n}:v=1:a=1[v][a]");
    run(Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-n",
            "-i",
            input,
            "-filter_complex",
            &graph,
            "-map",
            "[v]",
            "-map",
            "[a]",
            "-fps_mode",
            "vfr",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "17",
            "-c:a",
            "aac",
            "-b:a",
            "192k",
        ])
        .arg(path))?;
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().collect();
    ensure!(
        (4..=5).contains(&args.len()) && args[1] == "compare",
        "Usage: max-headroom-effect compare INPUT NEW_DIRECTORY [SEED]"
    );
    let input = &args[2];
    let dir = Path::new(&args[3]);
    let seed = args.get(4).map_or(Ok(42), |s| s.parse::<u64>())?;
    ensure!(!dir.exists(), "Выберите новый каталог для результатов");
    let (t, delta) = timeline(input)?;
    let duration = *t.last().unwrap();
    let sound = audio(delta, duration);
    let raw = run(Command::new("ffmpeg").args([
        "-v", "error", "-i", input, "-map", "0:a:0", "-af", &sound, "-ac", "1", "-ar", "16000",
        "-f", "f32le", "-",
    ]))?;
    let mut samples: Vec<_> = raw
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&x| f32::from_le_bytes(x))
        .collect();
    samples.resize(samples.len().max(8000), 0.);
    let models = env::var_os("HEADROOM_MODELS")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "../CartoonLipSync/models".into());
    let signals = model::analyze(&samples, &models)
        .with_context(|| format!("Модели {}", models.display()))?;
    fs::create_dir_all(dir)?;

    let mut variants = std::collections::BTreeMap::new();
    for mode in 'A'..='E' {
        let events = plan::plan(&signals, &t, mode, seed);
        println!("{mode}: {} events", events.len());
        variants.insert(mode, events);
    }
    let plans = json!({"seed":seed,"duration":duration,"audio_offset":delta,"variants":variants,
 "vad_32ms":signals.vad,"soft_pause_32ms":model::pauses(&signals.vad,false),"rms_20ms":signals.rms});
    fs::write(dir.join("plan.json"), serde_json::to_vec_pretty(&plans)?)?;
    for (mode, events) in variants {
        render(input, &dir.join(format!("{mode}.mp4")), &t, &sound, &events)?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn insertion_and_resume() {
        let e = Event {
            start: 50,
            end: 54,
            copies: 2,
            source_s: [2., 2.16],
            first_insert_s: 2.16,
            reason: String::new(),
        };
        let p = spans(&[e], 250);
        assert_eq!(p, [(0, 54), (50, 54), (50, 54), (54, 250)]);
        assert_eq!(p.iter().map(|(a, b)| b - a).sum::<usize>(), 258);
    }
    #[test]
    fn seeded_control_on_irregular_pts() {
        let s = model::Signals {
            vad: vec![],
            poses: vec![],
            curves: vec![],
            rms: vec![],
        };
        let t: Vec<_> = (0..500)
            .map(|i| i as f64 * 0.04 + (i % 2) as f64 * 0.01)
            .collect();
        let p = plan::plan(&s, &t, 'E', 42);
        assert_eq!(p, plan::plan(&s, &t, 'E', 42));
        assert_ne!(p, plan::plan(&s, &t, 'E', 43));
        assert_eq!(p.len(), 5);
        let mut prev = 0;
        let mut offset = 0.;
        for e in p {
            assert!(prev <= e.start && e.start < e.end && e.end < t.len());
            assert_eq!(e.source_s, [t[e.start], t[e.end]]);
            assert_eq!(e.first_insert_s, t[e.end] + offset);
            offset += (t[e.end] - t[e.start]) * e.copies as f64;
            prev = e.end;
        }
        assert!(plan::plan(&s, &[0., 0.04], 'E', 42).is_empty());
    }
}
