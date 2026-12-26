use crate::{Effect, model::Signals};
use serde::Serialize;

#[derive(Debug, Serialize, PartialEq)]
pub struct Event {
    pub freeze: crate::FreezeStyle,
    pub effect: Effect,
    pub start: usize,
    pub end: usize,
    pub copies: usize,
    pub source_s: [f64; 2],
    pub first_insert_s: f64,
    pub reason: String,
}

fn mean(v: &[f32]) -> f32 {
    v.iter().sum::<f32>() / v.len().max(1) as f32
}

impl Signals {
    fn score(&self, mode: char, a: f64, b: f64) -> Option<(f32, String)> {
        let i = (a * 50.).round() as usize;
        let j = ((b * 50.).round() as usize).min(self.poses.len());
        if i >= j {
            return None;
        }
        let lo = (a / 0.032) as usize;
        let hi = ((b / 0.032).ceil() as usize).min(self.vad.len());
        let voice = mean(&self.vad[lo..hi]);
        let after = mean(&self.vad[hi..(hi + 6).min(self.vad.len())]);
        let drop = voice - after;
        let p = &self.poses[i..j];
        let next = self.poses.get(j).copied().unwrap_or(0);
        let vowel = p.iter().filter(|&&v| (3..=6).contains(&v)).count() as f32 / p.len() as f32;
        let change =
            f32::from(i > 0 && self.poses[i - 1] != p[0]) + f32::from(next != p[p.len() - 1]);
        let pose = change + vowel + f32::from(next == 0);
        let curves = &self.curves[i..j];
        let movement = curves
            .windows(2)
            .map(|w| (w[0][0] - w[1][0]).abs() + (w[0][1] - w[1][1]).abs())
            .sum::<f32>();
        let closure = curves.last().unwrap()[2];
        let art = pose + movement + closure;
        let level = mean(&self.rms[i..j]);
        let tail = mean(&self.rms[j..(j + 6).min(self.rms.len())]);
        let decay = (level - tail) / (level + 0.001);
        let why = format!("vowels={vowel:.2} transitions={change}");
        let motion = format!("movement={movement:.2} close={closure:.2}");
        let speech = format!("vad={voice:.3} drop={drop:.3}");
        match mode {
            'A' if voice > 0.45 && drop > 0.01 => Some((voice + 2. * drop, speech)),
            'B' if vowel > 0. && change > 0. => Some((pose, why)),
            'C' if vowel > 0. && change > 0. => Some((art, format!("{why} {motion}"))),
            'D' if voice > 0.35 && vowel > 0. && level > 0.003 => Some((
                art + voice + 2. * drop + 2. * decay + level.min(0.1) * 10.,
                format!("{speech} {why} {motion} rms={level:.3} decay={decay:.2}"),
            )),
            _ => None,
        }
    }
}

pub(crate) fn random(seed: &mut u64) -> u64 {
    *seed = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *seed >> 16
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Mix {
    #[serde(default, skip_serializing_if = "crate::FreezeStyle::is_classic")]
    pub freeze: crate::FreezeStyle,
    /// In Effect::ALL order. Insertions use a separate pause detector.
    pub speech: [bool; 4],
    pub random_insert: bool,
}
impl Default for Mix {
    fn default() -> Self {
        Self {
            freeze: crate::FreezeStyle::signal(),
            speech: [true; 4],
            random_insert: true,
        }
    }
}
impl Mix {
    pub fn count(self) -> usize {
        self.speech.iter().filter(|&&b| b).count() + usize::from(self.random_insert)
    }
    pub fn local(self) -> impl Iterator<Item = Effect> {
        Effect::ALL
            .into_iter()
            .zip(self.speech)
            .filter_map(|(e, on)| on.then_some(e))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, serde::Deserialize)]
pub struct Settings {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub random_freeze: bool,
    #[serde(default, skip_serializing_if = "crate::Visuals::is_default")]
    pub visuals: crate::Visuals,
    #[serde(default, skip_serializing_if = "crate::FreezeStyle::is_classic")]
    pub freeze: crate::FreezeStyle,
    #[serde(default)]
    pub mix: Mix,
    #[serde(default)]
    pub insert: crate::insert::Options,
    /// None selects a seeded mixture. Legacy documents always use Stutter.
    #[serde(default = "default_effect")]
    pub effect: Option<Effect>,
    #[serde(default = "default_frames")]
    pub micro_frames: usize,
    pub mode: char,
    pub interval: u32,
    pub copies: usize,
    pub millis: u32,
    pub seed: u64,
}
fn default_effect() -> Option<Effect> {
    Some(Effect::Stutter)
}
fn default_frames() -> usize {
    2
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            freeze: Default::default(),
            random_freeze: false,
            visuals: Default::default(),
            mix: Mix::default(),
            effect: default_effect(),
            insert: Default::default(),
            micro_frames: default_frames(),
            mode: 'D',
            interval: 4,
            copies: 0,
            millis: 0,
            seed: 42,
        }
    }
}
impl Settings {
    pub fn can_generate(&self) -> bool {
        self.effect.is_some() || self.mix.count() > 0
    }
    pub fn freeze_for(self, e: Effect) -> crate::FreezeStyle {
        if e != Effect::Freeze {
            Default::default()
        } else if self.effect.is_none() {
            self.mix.freeze
        } else {
            self.freeze
        }
    }
    pub fn freeze_at(self, e: Effect, start: usize, end: usize) -> crate::FreezeStyle {
        let style = self.freeze_for(e);
        if self.random_freeze && e == Effect::Freeze {
            crate::freeze::StylePicker::new(self.seed ^ start as u64).pick(style, end - start)
        } else {
            style
        }
    }
    pub fn uses_inserts(&self) -> bool {
        matches!(self.effect, Some(Effect::Insert(_)))
            || self.effect.is_none() && self.mix.random_insert
    }
    pub fn only_inserts(&self) -> bool {
        self.uses_inserts() && (self.effect.is_some() || !self.mix.speech.contains(&true))
    }
    pub fn validate(&self) -> anyhow::Result<()> {
        self.insert.validate()?;

        anyhow::ensure!(
            ('A'..='E').contains(&self.mode)
                && (2..=12).contains(&self.interval)
                && (1..=2).contains(&self.micro_frames)
                && self.copies <= 5
                && (self.millis == 0 || (80..=250).contains(&self.millis)),
            "Настройки: A-E, интервал 2-12 с, копии 1-5, длина 80-250 мс (0 для авто), Micro 1-2 кадра"
        );
        Ok(())
    }
}

// Use the same timeline for automatic edits, CLI exports and region regeneration.
pub(super) fn compose(
    s: &Signals,
    t: &[f64],
    pixels: &[u8],
    settings: Settings,
    range: std::ops::Range<usize>,
) -> anyhow::Result<Vec<Event>> {
    anyhow::ensure!(settings.can_generate(), "Выберите хотя бы один эффект Mix");
    if settings.effect.is_some() && !settings.uses_inserts() {
        return Ok(plan_between(s, t, settings, range.start, range.end, None));
    }
    let search = crate::insert::Search::new(t, s, pixels);
    let inserts = if settings.uses_inserts() {
        search.generate(range.clone(), settings)
    } else {
        Vec::new()
    };
    let mut events = crate::manual::assemble(t, &inserts)?;
    if settings.only_inserts() {
        return Ok(events);
    }
    let eligible = search.speech_mask(&inserts);
    let local = plan_between(s, t, settings, range.start, range.end, Some(&eligible));
    events.extend(local);
    events.sort_by_key(|e| e.start);
    // Each path initially measured its offsets in isolation.
    let mut shift = 0.;
    for e in &mut events {
        let at = if matches!(e.effect, Effect::Insert(_)) {
            e.start
        } else {
            e.end
        };
        e.first_insert_s = t[at] + shift;
        shift += e.added_seconds();
    }
    Ok(events)
}
#[cfg(test)]
pub fn plan(s: &Signals, t: &[f64], settings: Settings) -> Vec<Event> {
    compose(s, t, &[], settings, 0..t.len() - 1).unwrap()
}

// Keep absolute source timestamps for model lookups, even for a short selection.
fn plan_between(
    s: &Signals,
    t: &[f64],
    settings: Settings,
    first: usize,
    last: usize,
    eligible: Option<&[bool]>,
) -> Vec<Event> {
    let Settings { mode, mut seed, .. } = settings;
    let origin = t[first];
    let duration = t[last] - origin;
    let slots = ((duration / settings.interval as f64).round() as usize).max(1);
    let mut offset = 0.;
    let mut events = vec![];
    // Independent RNG keeps candidate positions stable when switching effects.
    let mut styles = crate::freeze::StylePicker::new(seed ^ first as u64);
    let mut mix_seed = seed ^ 0x7f4a7c15;
    let mut order: Vec<_> = settings.mix.local().collect();
    for slot in 0..slots {
        if settings.effect.is_none() && events.len().is_multiple_of(order.len()) {
            for i in (1..order.len()).rev() {
                order.swap(i, (random(&mut mix_seed) % (i + 1) as u64) as usize);
            }
        }
        let effect = settings
            .effect
            .unwrap_or_else(|| order[events.len() % order.len()]);
        let target = 0.12 + 0.02 * ((random(&mut seed) * 6) >> 48) as f64;
        let copies = 2 + (random(&mut seed) >> 47) as usize;
        let copies = if settings.copies == 0 {
            copies
        } else {
            settings.copies
        };
        let target = if settings.millis == 0 {
            target
        } else {
            settings.millis as f64 / 1000.
        };
        let guard = if slots == 1 { 0. } else { 0.5 };
        let left = origin + duration * slot as f64 / slots as f64 + guard;
        let right = if slot + 1 == slots {
            t[last]
        } else {
            origin + duration * (slot + 1) as f64 / slots as f64 - guard
        };
        let mut rng = random(&mut seed);
        // Visit the same candidates in chronological order, preserving the RNG sequence.
        let from = t.partition_point(|&x| x < left + 0.08).max(first + 1);
        let until = t.partition_point(|&x| x <= right).min(last + 1);
        let best = (from..until)
            .filter_map(|end| {
                let b = t[end];
                let k = t.partition_point(|&x| x < b - target);
                let start = if k > 0 && (t[k - 1] - b + target).abs() < (t[k] - b + target).abs() {
                    k - 1
                } else {
                    k
                };
                // Round manual targets to the nearest allowed frame boundary.
                let start = if settings.millis == 0 {
                    start
                } else {
                    let earliest = t.partition_point(|&x| x < b - 0.250001);
                    let latest = t.partition_point(|&x| x <= b - 0.079999).saturating_sub(1);
                    if earliest > latest {
                        return None;
                    }
                    start.clamp(earliest, latest)
                };
                let a = t[start];
                if a < left || !(0.079999..=0.250001).contains(&(b - a)) {
                    return None;
                }
                if eligible.is_some_and(|mask| mask[start..end].contains(&false)) {
                    return None;
                }
                let jitter = random(&mut rng) as f32 / (1u64 << 48) as f32;
                let (score, reason) = if mode == 'E' {
                    (jitter, "random control".into())
                } else {
                    s.score(mode, a, b)?
                };
                Some((
                    score + 0.05 * jitter,
                    Event {
                        freeze: settings.freeze_for(effect),
                        effect,
                        start,
                        end,
                        copies,
                        source_s: [t[start], b],
                        first_insert_s: b + offset,
                        reason,
                    },
                ))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, mut e)) = best {
            if settings.random_freeze && effect == Effect::Freeze {
                e.freeze = styles.pick(e.freeze, e.end - e.start);
            }
            // Score the syllable in context before reducing it to a micro-repeat.
            if effect == Effect::Micro {
                let n = settings.micro_frames.min(e.end - e.start);
                let last_start = e.end - n;
                let level = |i: usize| {
                    let lo = ((t[i] * 50.).floor() as usize).min(s.rms.len());
                    let hi = ((t[i + n] * 50.).ceil() as usize).min(s.rms.len());
                    mean(&s.rms[lo..hi])
                };
                e.start = if mode == 'D' {
                    let i = (e.start..=last_start)
                        .max_by(|&a, &b| level(a).total_cmp(&level(b)))
                        .unwrap();
                    e.reason.push_str(&format!(" micro_rms={:.4}", level(i)));
                    i
                } else {
                    last_start
                };
                e.end = e.start + n;
                e.source_s = [t[e.start], t[e.end]];
                e.first_insert_s = t[e.end] + offset;
            }
            offset += e.added_seconds();
            events.push(e);
        }
    }
    events
}
#[test]
fn manual_settings_respect_frame_boundaries() {
    let s = Signals {
        vad: vec![],
        poses: vec![],
        curves: vec![],
        rms: vec![],
    };
    let t: Vec<_> = (0..300).map(|i| i as f64 / 30.).collect();
    let mut opts = Settings {
        mode: 'E',
        copies: 5,
        millis: 160,
        interval: 2,
        seed: 71,
        ..Default::default()
    };
    for (ms, frames) in [(80, 3), (160, 5), (250, 7)] {
        opts.millis = ms;
        let events = plan(&s, &t, opts);
        assert_eq!(events.len(), 5);
        assert!(
            events
                .iter()
                .all(|e| e.end - e.start == frames && e.copies == 5)
        );
    }
    opts.interval = 0;
    assert!(opts.validate().is_err());
}
#[test]
fn micro_uses_voiced_frames_before_a_pause() {
    let s = Signals {
        vad: vec![0.9; 7],
        poses: vec![3; 10],
        curves: vec![[0.1; 3]; 10],
        rms: vec![0.2, 0.2, 0.08, 0.08, 0., 0., 0., 0., 0., 0.],
    };
    let t = [0., 0.04, 0.08, 0.12, 0.16, 0.2];
    let settings = Settings {
        effect: Some(Effect::Micro),
        micro_frames: 1,
        millis: 200,
        ..Default::default()
    };
    let p = plan(&s, &t, settings);
    assert_eq!((p[0].start, p[0].end), (0, 1));
}
#[test]
fn seeded_mix_preserves_full_groups_and_offsets() {
    let s = Signals {
        vad: vec![1.; 1000],
        poses: vec![],
        curves: vec![],
        rms: vec![0.1; 1600],
    };
    let t: Vec<_> = (0..=800).map(|i| i as f64 / 25.).collect();
    let settings = Settings {
        effect: None,
        mode: 'E',
        ..Default::default()
    };
    let events = plan(&s, &t, settings);
    assert_eq!(events, plan(&s, &t, settings));
    assert_eq!(events.len(), 8);
    let mut shift = 0.;
    for group in events.chunks(4) {
        for effect in Effect::ALL {
            assert!(group.iter().any(|e| e.effect == effect))
        }
        for e in group {
            assert_eq!(e.first_insert_s, t[e.end] + shift);
            let passes = if e.effect == Effect::Reverse { 2 } else { 1 };
            shift += (t[e.end] - t[e.start]) * (passes * e.copies) as f64;
        }
    }
}

#[test]
fn freeze_styles_have_a_separate_seeded_sequence() {
    let signals = Signals {
        vad: vec![1.; 2000],
        poses: vec![],
        curves: vec![],
        rms: vec![0.1; 3200],
    };
    let t: Vec<_> = (0..=1600).map(|i| i as f64 / 25.).collect();
    for effect in [Some(Effect::Freeze), None] {
        let mut settings = Settings {
            mode: 'E',
            effect,
            interval: 2,
            seed: 42,
            freeze: crate::FreezeStyle::all(),
            ..Default::default()
        };
        settings.mix.freeze = settings.freeze;
        settings.mix.random_insert = false;
        let fixed = plan(&signals, &t, settings);
        settings.random_freeze = true;
        let mut varied = plan(&signals, &t, settings);
        assert_eq!(varied, plan(&signals, &t, settings));
        let styles = |events: &[Event]| {
            events
                .iter()
                .filter(|e| e.effect == Effect::Freeze)
                .map(|e| e.freeze)
                .collect::<Vec<_>>()
        };
        let choices = styles(&varied);
        assert!(choices.len() >= 8 && choices.windows(2).all(|pair| pair[0] != pair[1]));
        assert!(
            choices
                .iter()
                .all(|s| s.audio && (1..=2).contains(&s.visual_count()))
        );
        assert_ne!(
            choices,
            styles(&plan(
                &signals,
                &t,
                Settings {
                    seed: 43,
                    ..settings
                }
            ))
        );
        for e in &mut varied {
            if e.effect == Effect::Freeze {
                e.freeze = settings.freeze;
            }
        }
        assert_eq!(varied, fixed);
    }
}
