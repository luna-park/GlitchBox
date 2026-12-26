//! Insert a remote excerpt at a pause. Block coordinates always belong to the destination.
use crate::{Effect, Job, Settings, manual::Block, model::Signals, plan::random};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::ops::Range;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Normal,
    Stutter,
    Micro,
    Freeze,
    Reverse,
    Silent,
    MicroFreeze,
}
impl Kind {
    pub const ALL: [Self; 7] = [
        Self::Normal,
        Self::Stutter,
        Self::Micro,
        Self::Freeze,
        Self::Reverse,
        Self::Silent,
        Self::MicroFreeze,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Stutter => "Stutter",
            Self::Micro => "Micro",
            Self::Freeze => "Freeze",
            Self::Reverse => "Reverse",
            Self::Silent => "Silent",
            Self::MicroFreeze => "MicroFreeze",
        }
    }
    pub fn unit(self, n: usize) -> usize {
        match self {
            Self::Stutter => n.div_ceil(3),
            Self::Micro => 1,
            _ => n,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Options {
    pub duration_ms: u32,
    pub probability: u32,
    pub gap_ms: u32,
    pub sound: bool,
    pub extend: bool,
    pub allowed: [bool; 7],
}
impl Default for Options {
    fn default() -> Self {
        Self {
            duration_ms: 240,
            probability: 65,
            gap_ms: 2000,
            sound: true,
            extend: false,
            allowed: [true; 7],
        }
    }
}
impl Options {
    pub fn validate(self) -> Result<()> {
        ensure!(
            (80..=600).contains(&self.duration_ms)
                && self.probability <= 100
                && self.gap_ms <= 60000
                && self.allowed.contains(&true),
            "Random Insert: длина 80-600 мс, вероятность 0-100%, расстояние 0-60 с, минимум один режим"
        );
        Ok(())
    }
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Insert {
    pub donor: usize,
    pub kind: Kind,
    pub sound: bool,
    pub extend: bool,
    pub gap_ms: u32,
    #[serde(default)]
    pub variant: u32,
    pub fits: bool,
}
impl Insert {
    pub fn valid(self, start: usize, end: usize, frames: usize) -> bool {
        (self.extend || self.fits)
            && start < end
            && end <= frames
            && self.gap_ms <= 60000
            && self.donor <= frames - (end - start)
            && (self.donor >= end || self.donor + (end - start) <= start)
            && (self.kind != Kind::Silent || !self.sound)
    }
    pub(crate) fn compatible(self, t: &[f64], start: usize, end: usize) -> bool {
        if !self.valid(start, end, t.len() - 1) {
            return false;
        }
        let n = end - start;
        let gap = if self.donor >= end {
            t[self.donor] - t[end]
        } else {
            t[start] - t[self.donor + n]
        };
        if gap + 0.000002 < (self.gap_ms as f64 / 1000.) {
            return false;
        }
        // Do not stretch unrelated VFR material into the pause.
        let unit = self.kind.unit(n);
        (0..n).all(|j| {
            let k = self.donor
                + if self.kind == Kind::Reverse {
                    n - 1 - j
                } else {
                    j % unit
                };
            (t[k + 1] - t[k] - (t[start + j + 1] - t[start + j])).abs() < 0.000003
        })
    }
}

const PIXELS: usize = 32 * 18;
pub(crate) fn thumbnails(job: &Job, input: &str, frames: usize) -> Result<Vec<u8>> {
    let data = job.ffmpeg(
        crate::media_tool("ffmpeg")?.args([
            "-v",
            "error",
            "-i",
            input,
            "-map",
            "0:v:0",
            "-an",
            "-vf",
            "scale=32:18:flags=area",
            "-fps_mode",
            "passthrough",
            "-pix_fmt",
            "gray",
            "-f",
            "rawvideo",
            "-",
        ]),
        "Поиск подходящих кадров",
        crate::Unit::Frames,
        frames as u64,
    )?;
    ensure!(
        data.len() == frames * PIXELS,
        "Число миниатюр не совпадает с исходником"
    );
    Ok(data)
}

pub(crate) struct Search<'a> {
    t: &'a [f64],
    pixels: &'a [u8],
    quiet: Vec<Range<usize>>,
    speech: Vec<bool>,
}
impl<'a> Search<'a> {
    pub fn new(t: &'a [f64], s: &Signals, pixels: &'a [u8]) -> Self {
        let mut quiet = vec![];
        let mut speech = vec![];
        let mut from = None;
        let mut confirmed = 0;
        for (i, pair) in t.windows(2).enumerate() {
            let mid = (pair[0] + pair[1]) * 0.5;
            let vad = s.vad.get((mid / 0.032) as usize).copied().unwrap_or(0.);
            let lo = ((pair[0] * 50.).floor() as usize).min(s.rms.len());
            let hi = ((pair[1] * 50.).ceil() as usize).min(s.rms.len());
            let peak = s.rms[lo..hi].iter().copied().fold(0., f32::max);
            speech.push(vad >= 0.5 && peak >= 0.003);
            // Include adjacent quiet frames before VAD release, but require a confirmed core.
            if peak < 0.006 || (vad < 0.32 && peak < 0.012) {
                from.get_or_insert(i);
                if vad < 0.32 {
                    confirmed += 1
                }
            } else if let Some(a) = from.take() {
                if confirmed >= 2 {
                    quiet.push(a..i)
                }
                confirmed = 0;
            }
        }
        if let Some(a) = from
            && confirmed >= 2
        {
            quiet.push(a..t.len() - 1)
        }
        Self {
            t,
            pixels,
            quiet,
            speech,
        }
    }
    pub(crate) fn speech_mask(&self, inserts: &[Block]) -> Vec<bool> {
        let mut eligible = self.speech.clone();
        for quiet in &self.quiet {
            eligible[quiet.clone()].fill(false)
        }
        for block in inserts {
            eligible[block.start..block.end].fill(false)
        }
        eligible
    }
    fn difference(&self, a: usize, b: usize) -> u32 {
        let frame = |i: usize| &self.pixels[i * PIXELS..(i + 1) * PIXELS];
        frame(a)
            .iter()
            .zip(frame(b))
            .map(|(&x, &y)| x.abs_diff(y) as u32)
            .sum()
    }
    fn donor(
        &self,
        target: Range<usize>,
        mut ins: Insert,
        seed: &mut u64,
        previous: Option<usize>,
        movement: &mut [(usize, u32)],
    ) -> Option<Insert> {
        let n = target.len();
        let unit = ins.kind.unit(n);
        let mut candidates = vec![];
        for d in 0..=self.speech.len() - n {
            ins.donor = d;
            if previous.is_some_and(|p| p.abs_diff(d) < n)
                || !ins.compatible(self.t, target.start, target.end)
            {
                continue;
            }
            if ins.kind == Kind::Silent {
                let index = self.quiet.partition_point(|r| r.end <= d);
                if !self.quiet.get(index).is_some_and(|r| {
                    r.start <= d
                        && d + n <= r.end
                        && (r.end <= target.start || r.start >= target.end)
                }) {
                    continue;
                }
            } else if (ins.kind != Kind::Freeze || ins.sound)
                && self.speech[d..d + unit].iter().filter(|&&b| b).count() * 2 < unit
            {
                continue;
            }
            let visible = match ins.kind {
                Kind::Reverse | Kind::Freeze => d + n - 1,
                _ => d,
            };
            let contrast = self.difference(target.start, visible);
            // Motion depends on the donor and its length, not on the target pause.
            // Retain only the latest length per frame, even for variable frame rates.
            let motion = if unit == 1 {
                0
            } else if let Some(entry) = movement.get_mut(d) {
                if entry.0 != unit {
                    *entry = (unit, self.difference(d, d + unit - 1));
                }
                entry.1
            } else {
                self.difference(d, d + unit - 1)
            };
            let score = contrast + motion / 2;
            candidates.push((score, d));
        }
        // Space the top choices apart so a reroll actually changes the gesture.
        // Heapify once; only pop enough entries for the eight spaced choices.
        let mut candidates = std::collections::BinaryHeap::from(candidates);
        let mut pool = vec![];
        while let Some((_, d)) = candidates.pop() {
            if pool.iter().all(|&p| d.abs_diff(p) >= n) {
                pool.push(d)
            }
            if pool.len() == 8 {
                break;
            }
        }
        if pool.is_empty() {
            return None;
        }
        let idx = random(seed) as usize % pool.len();
        ins.donor = pool[idx];
        Some(ins)
    }
    pub fn reroll(&self, block: Block, seed: u64) -> Option<Block> {
        let Effect::Insert(mut ins) = block.effect else {
            return None;
        };
        ins.variant = ins.variant.wrapping_add(1);
        let mut rng = seed ^ (block.start as u64).rotate_left(17) ^ u64::from(ins.variant);
        let pick = self.donor(
            block.start..block.end,
            ins,
            &mut rng,
            Some(ins.donor),
            &mut [],
        )?;
        Some(Block {
            effect: Effect::Insert(pick),
            ..block
        })
    }
    pub fn generate(&self, range: Range<usize>, settings: Settings) -> Vec<Block> {
        let o = settings.insert;
        let t = self.t;
        let mut result = vec![];
        let mut prev = range.start;
        let mut movement = Vec::new();
        for r in &self.quiet {
            let a = r.start.max(prev);
            let b = r.end.min(range.end);
            if a >= b || t[b] - t[a] < 0.16 {
                continue;
            }
            let prior = t.partition_point(|&x| x < t[r.start] - 0.8);
            if !self.speech[prior..r.start].contains(&true) {
                continue;
            }
            let mut seed = settings.seed ^ (r.start as u64).wrapping_mul(0x9e3779b97f4a7c15);
            if random(&mut seed) % 100 >= o.probability as u64 {
                continue;
            }
            let wanted = o.duration_ms as f64 / 1000.;
            let center = (t[a] + t[b]) * 0.5;
            let left = (a + 1).min(b);
            let right = b.saturating_sub(1);
            if left >= right {
                continue;
            }
            let closest = |time: f64| {
                let k = t.partition_point(|&x| x < time).min(t.len() - 1);
                if k > 0 && (t[k - 1] - time).abs() < (t[k] - time).abs() {
                    k - 1
                } else {
                    k
                }
            };
            let start = closest(center - wanted / 2.).clamp(left, right - 1);
            let earliest = t.partition_point(|&x| x < t[start] + 0.079999);
            let latest = (t.partition_point(|&x| x <= t[start] + 0.600001) - 1).min(if o.extend {
                range.end
            } else {
                right
            });
            if earliest > latest {
                continue;
            }
            let end = closest(t[start] + wanted).clamp(earliest, latest);
            let mut kinds: Vec<_> = Kind::ALL
                .into_iter()
                .zip(o.allowed)
                .filter_map(|(k, use_it)| use_it.then_some(k))
                .collect();
            while !kinds.is_empty() {
                let index = random(&mut seed) as usize % kinds.len();
                let kind = kinds.swap_remove(index);
                let ins = Insert {
                    kind,
                    gap_ms: o.gap_ms,
                    extend: o.extend,
                    fits: end <= right,
                    sound: o.sound && kind != Kind::Silent,
                    ..Default::default()
                };
                if movement.is_empty() && self.quiet.len() > 1 {
                    movement.resize(self.speech.len(), (0, 0));
                }
                if let Some(pick) = self.donor(start..end, ins, &mut seed, None, &mut movement) {
                    result.push(Block {
                        freeze: Default::default(),
                        effect: Effect::Insert(pick),
                        start,
                        end,
                        copies: 1,
                    });
                    prev = end;
                    break;
                }
            }
        }
        result
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn signals() -> Signals {
        let mut s = Signals {
            vad: vec![0.95; 313],
            rms: vec![0.1; 500],
            poses: vec![],
            curves: vec![],
        };
        for a in [1, 5, 8] {
            s.vad[a * 1000 / 32..(a + 1) * 1000 / 32].fill(0.);
            s.rms[a * 50..(a + 1) * 50].fill(0.);
        }
        s
    }
    #[test]
    fn protected_speech_and_other_pause() {
        let t: Vec<_> = (0..=250).map(|i| i as f64 / 25.).collect();
        let s = signals();
        let pixels = vec![0; PIXELS * 250];
        let search = Search::new(&t, &s, &pixels);
        let mut opts = Settings::default();
        opts.insert.probability = 100;
        opts.insert.allowed.fill(false);
        opts.insert.allowed[5] = true;
        let p = search.generate(0..250, opts);
        assert_eq!(p.len(), 3);
        assert_eq!(search.generate(0..250, opts), p);
        for b in &p {
            let Effect::Insert(i) = b.effect else {
                panic!()
            };
            assert_eq!(i.kind, Kind::Silent);
            assert!(!i.sound && i.fits && !i.extend);
            assert!(
                search
                    .quiet
                    .iter()
                    .any(|r| r.contains(&b.start) && r.contains(&(b.end - 1)))
            );
            assert!(
                search
                    .quiet
                    .iter()
                    .any(|r| r.contains(&i.donor) && !r.contains(&b.start))
            );
            assert!(i.compatible(&t, b.start, b.end));
        }
        let change = search.reroll(p[0], 42).unwrap();
        assert_ne!(change.effect, p[0].effect);
        assert_eq!((change.start, change.end), (p[0].start, p[0].end));
        opts.insert.probability = 0;
        assert!(search.generate(0..250, opts).is_empty());
        opts.insert.probability = 100;
        opts.insert.gap_ms = 30000;
        assert!(search.generate(0..250, opts).is_empty());
        let mut silent = signals();
        silent.rms.fill(0.);
        silent.vad.fill(0.);
        assert!(
            Search::new(&t, &silent, &pixels)
                .generate(0..250, Settings::default())
                .is_empty()
        );
    }
    #[test]
    fn all_modes_fit_and_extend() {
        let t: Vec<_> = (0..=300).map(|i| i as f64 / 30.).collect();
        let s = signals();
        let pixels = vec![0; PIXELS * 300];
        let search = Search::new(&t, &s, &pixels);
        for (index, kind) in Kind::ALL.into_iter().enumerate() {
            for extend in [false, true] {
                for ms in [80, 250, 600] {
                    let mut opts = Settings::default();
                    opts.insert.allowed.fill(false);
                    opts.insert.allowed[index] = true;
                    opts.insert.probability = 100;
                    opts.insert.duration_ms = ms;
                    opts.insert.extend = extend;
                    let p = search.generate(0..300, opts);
                    assert_eq!(p.len(), 3, "{kind:?}, {extend}, {ms}");
                    let events = crate::manual::assemble(&t, &p).unwrap();
                    let mut shift = 0.;
                    for e in &events {
                        let Effect::Insert(i) = e.effect else {
                            panic!()
                        };
                        assert_eq!(i.kind, kind);
                        assert!((e.first_insert_s - t[e.start] - shift).abs() < 0.00001);
                        assert!((e.display_seconds() - ms as f64 / 1000.).abs() < 0.034);
                        if extend {
                            shift += t[e.end] - t[e.start]
                        } else {
                            assert_eq!(e.added_seconds(), 0.);
                        }
                    }
                    let frames: usize = crate::spans(&events, 300)
                        .iter()
                        .map(|s| s.end - s.start)
                        .sum();
                    assert_eq!(frames, 300 + (shift * 30.).round() as usize);
                }
            }
        }
    }
}
