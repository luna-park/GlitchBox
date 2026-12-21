use crate::model::Signals;
use serde::Serialize;

#[derive(Debug, Serialize, PartialEq)]
pub struct Event {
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

fn random(seed: &mut u64) -> u64 {
    *seed = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *seed >> 16
}

// One candidate per time slot, with a guard band on each side.
pub fn plan(s: &Signals, t: &[f64], mode: char, mut seed: u64) -> Vec<Event> {
    let duration = *t.last().unwrap();
    let slots = ((duration / 4.).round() as usize).max(1);
    let mut offset = 0.;
    let mut events = vec![];
    for slot in 0..slots {
        let target = 0.12 + 0.02 * ((random(&mut seed) * 6) >> 48) as f64;
        let copies = 2 + (random(&mut seed) >> 47) as usize;
        let guard = if slots == 1 { 0. } else { 0.5 };
        let left = duration * slot as f64 / slots as f64 + guard;
        let right = duration * (slot + 1) as f64 / slots as f64
            - if slot + 1 == slots { 0. } else { guard };
        let mut rng = random(&mut seed);
        let best = t
            .iter()
            .enumerate()
            .filter_map(|(end, &b)| {
                if b < left + 0.08 || b > right {
                    return None;
                }
                let k = t.partition_point(|&x| x < b - target);
                let start = if k > 0 && (t[k - 1] - b + target).abs() < (t[k] - b + target).abs() {
                    k - 1
                } else {
                    k
                };
                let a = t[start];
                if a < left || !(0.08..=0.25).contains(&(b - a)) {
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
                        start,
                        end,
                        copies,
                        source_s: [a, b],
                        first_insert_s: b + offset,
                        reason,
                    },
                ))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, e)) = best {
            offset += (e.source_s[1] - e.source_s[0]) * copies as f64;
            events.push(e);
        }
    }
    events
}
