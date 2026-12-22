use super::{Event, Job, audio, render, timeline};
use anyhow::{Result, ensure};
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Block {
    #[serde(default, skip_serializing_if = "crate::FreezeStyle::is_classic")]
    pub freeze: crate::FreezeStyle,
    #[serde(default)]
    pub effect: crate::Effect,
    pub start: usize,
    pub end: usize,
    pub copies: usize,
}

impl From<&Event> for Block {
    fn from(e: &Event) -> Self {
        Self {
            freeze: e.freeze,
            effect: e.effect,
            start: e.start,
            end: e.end,
            copies: e.copies,
        }
    }
}

pub(crate) fn assemble(t: &[f64], blocks: &[Block]) -> Result<Vec<Event>> {
    let mut prev = 0;
    let mut shift = 0.;
    let mut events = Vec::with_capacity(blocks.len());
    for &Block {
        start,
        end,
        copies,
        effect,
        freeze,
    } in blocks
    {
        ensure!(
            prev <= start
                && start < end
                && end < t.len()
                && (effect != crate::Effect::Micro || end - start <= 2)
                && (1..=5).contains(&copies),
            "Проверьте границы и количество повторов"
        );
        let mut at = end;
        let mut reason = "manual".to_string();
        if let crate::Effect::Insert(ins) = effect {
            ensure!(
                copies == 1 && ins.compatible(t, start, end),
                "Несовместимые границы вставки или расстояние до фрагмента"
            );
            at = start;
            reason = format!("{} donor={:.6}s", ins.kind.name(), t[ins.donor]);
        }
        let source_s = [t[start], t[end]];
        events.push(Event {
            freeze,
            effect,
            start,
            end,
            copies,
            source_s,
            first_insert_s: t[at] + shift,
            reason,
        });
        shift += events.last().unwrap().added_seconds();
        prev = end;
    }
    Ok(events)
}

pub fn validate(times: &[f64], blocks: &[Block]) -> Result<()> {
    assemble(times, blocks).map(|_| ())
}
pub fn apply(job: &Job, input: &str, path: &Path, blocks: &[Block]) -> Result<Vec<Event>> {
    apply_visuals(job, input, path, blocks, Default::default())
}
pub fn apply_visuals(
    job: &Job,
    input: &str,
    path: &Path,
    blocks: &[Block],
    visuals: crate::Visuals,
) -> Result<Vec<Event>> {
    let (t, offset) = timeline(job, input)?;
    let events = assemble(&t, blocks)?;
    render(
        job,
        input,
        path,
        &t,
        &audio(offset, *t.last().unwrap()),
        &events,
        visuals,
    )?;
    Ok(events)
}

#[test]
fn variable_pts_and_invalid_edits() {
    let t = [0., 0.04, 0.07, 0.11, 0.16, 0.2];
    let a = Block {
        freeze: Default::default(),
        effect: Default::default(),
        start: 1,
        end: 3,
        copies: 3,
    };
    let b = Block {
        freeze: Default::default(),
        effect: Default::default(),
        start: 3,
        end: 5,
        copies: 1,
    };
    let plan = assemble(&t, &[a, b]).unwrap();
    assert!((plan[1].first_insert_s - 0.41).abs() < 1e-8);
    assert_eq!(plan[1].source_s, [0.11, 0.2]);
    assert!(assemble(&t, &[a, a]).is_err());
    for bad in [
        Block { start: 3, ..a },
        Block { end: 6, ..a },
        Block { copies: 0, ..a },
        Block { copies: 6, ..a },
    ] {
        assert!(assemble(&t, &[bad]).is_err())
    }
    assert!(assemble(&t, &[]).unwrap().is_empty());
}

// The analysis spans the recording so VAD context is independent of the selection.
pub struct Analysis {
    times: Vec<f64>,
    signals: super::model::Signals,
    pixels: Vec<u8>,
}
impl Analysis {
    pub fn load(job: &Job, source: &Path) -> Result<Self> {
        let input = source
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("Путь к файлу"))?;
        let (times, delta) = timeline(job, input)?;
        let sound = audio(delta, *times.last().unwrap());
        let signals = super::analyze(job, input, &sound, *times.last().unwrap())?;
        let pixels = crate::insert::thumbnails(job, input, times.len() - 1)?;
        Ok(Self {
            times,
            signals,
            pixels,
        })
    }

    fn search(&self) -> crate::insert::Search<'_> {
        crate::insert::Search::new(&self.times, &self.signals, &self.pixels)
    }
    pub fn reroll(&self, block: Block, seed: u64) -> Option<Block> {
        self.search().reroll(block, seed)
    }
    pub fn pick(&self, range: std::ops::Range<usize>, settings: super::Settings) -> Option<Block> {
        if range.start >= range.end || range.end >= self.times.len() {
            return None;
        }
        let mut opts = settings;
        opts.insert.probability = 100;
        self.search().generate(range, opts).into_iter().next()
    }
    pub fn replace(
        &self,
        blocks: &[Block],
        range: std::ops::Range<usize>,
        settings: super::Settings,
    ) -> Result<Option<Vec<Block>>> {
        settings.validate()?;
        ensure!(
            range.start < range.end && range.end < self.times.len(),
            "Некорректное выделение"
        );
        assemble(&self.times, blocks)?;
        // Blocks straddling a boundary stay intact. Only the space between them is editable.
        let left = blocks.partition_point(|b| b.start < range.start);
        let right = blocks.partition_point(|b| b.end <= range.end);
        if left > right {
            return Ok(None);
        }
        let first = blocks[..left]
            .last()
            .map_or(range.start, |b| b.end.max(range.start));
        let last = blocks
            .get(right)
            .map_or(range.end, |b| b.start.min(range.end));
        if first >= last {
            return Ok(None);
        }
        let events = super::plan::compose(
            &self.signals,
            &self.times,
            &self.pixels,
            settings,
            first..last,
        )?;
        if events.is_empty() {
            return Ok(None);
        }
        let mut next = blocks.to_vec();
        next.splice(left..right, events.iter().map(Block::from));
        assemble(&self.times, &next)?;
        Ok(Some(next))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Settings, model::Signals};
    fn analysis() -> Analysis {
        let times = (0..=300).map(|i| i as f64 / 25.).collect();
        let mut vad = vec![0.; 375];
        vad[250..280].fill(1.);
        let signals = Signals {
            vad,
            poses: vec![0; 600],
            curves: vec![[0.; 3]; 600],
            rms: vec![0.; 600],
        };
        Analysis {
            times,
            signals,
            pixels: vec![],
        }
    }
    #[test]
    fn protected_edges_and_absolute_audio() {
        let a = analysis();
        let s = Settings {
            mode: 'A',
            ..Default::default()
        };
        let left = Block {
            freeze: Default::default(),
            effect: Default::default(),
            start: 156,
            end: 180,
            copies: 5,
        };
        let mid = Block {
            freeze: Default::default(),
            effect: Default::default(),
            start: 185,
            end: 189,
            copies: 1,
        };
        let right = Block {
            freeze: Default::default(),
            effect: Default::default(),
            start: 240,
            end: 255,
            copies: 4,
        };
        let orig = [left, mid, right];
        let result = a.replace(&orig, 160..250, s).unwrap().unwrap();
        assert_eq!(result[0], left);
        assert_eq!(result[2], right);
        assert!((220..=230).contains(&result[1].end));
        assert_eq!(result, a.replace(&result, 160..250, s).unwrap().unwrap());
        assert!(a.replace(&orig, 165..170, s).unwrap().is_none());
        assert!(a.replace(&orig, 0..140, s).unwrap().is_none());
        assert!(a.replace(&orig, 180..301, s).is_err());
    }
    #[test]
    fn touching_edges_and_seed() {
        let a = analysis();
        let left = Block {
            freeze: Default::default(),
            effect: Default::default(),
            start: 2,
            end: 20,
            copies: 1,
        };
        let right = Block {
            freeze: Default::default(),
            effect: Default::default(),
            start: 220,
            end: 222,
            copies: 2,
        };
        let s = Settings {
            mode: 'E',
            ..Default::default()
        };
        let run = |opts| a.replace(&[left, right], 20..220, opts).unwrap().unwrap();
        let p = run(s);
        assert_eq!(p.len(), 4);
        assert_eq!(p[0], left);
        assert_eq!(p[3], right);
        assert!(p[1].start >= 20 && p[2].end <= 220);
        assert_eq!(p, run(s));
        assert_ne!(p, run(Settings { seed: 43, ..s }));
    }
}

#[cfg(test)]
mod mix_tests {
    use super::*;
    use crate::model::Signals;
    use crate::{Effect, Settings};
    fn fixture() -> Analysis {
        let times = (0..=500).map(|i| i as f64 / 25.).collect();
        let mut signals = Signals {
            vad: vec![0.95; 625],
            rms: vec![0.1; 1000],
            poses: vec![3; 1000],
            curves: vec![[0.1; 3]; 1000],
        };
        for start in [2, 6, 10, 14, 18] {
            signals.vad[start * 1000 / 32..(start + 1) * 1000 / 32].fill(0.);
            signals.rms[start * 50..(start + 1) * 50].fill(0.);
        }
        Analysis {
            times,
            signals,
            pixels: vec![0; 500 * 32 * 18],
        }
    }
    #[test]
    fn every_nonempty_mix_respects_membership_and_offsets() {
        let a = fixture();
        for mask in 0u32..32 {
            let mut s = Settings {
                effect: None,
                mode: 'E',
                ..Default::default()
            };
            s.insert.probability = 100;
            s.insert.extend = true;
            s.mix.random_insert = mask & 16 != 0;
            s.mix.speech = std::array::from_fn(|i| mask & (1 << i) != 0);
            if mask == 0 {
                assert!(!s.can_generate());
                assert!(s.validate().is_ok());
                assert!(crate::plan::compose(&a.signals, &a.times, &a.pixels, s, 0..500).is_err());
                continue;
            }
            let plan = || crate::plan::compose(&a.signals, &a.times, &a.pixels, s, 0..500).unwrap();
            let events = plan();
            assert_eq!(events, plan());
            let mut last = 0;
            let mut shift = 0.;
            let mut seen = 0;
            for e in events {
                assert!(last <= e.start);
                last = e.end;
                let at = if matches!(e.effect, Effect::Insert(_)) {
                    seen |= 16;
                    assert!((e.start % 100) >= 50 && (e.start % 100) < 75);
                    e.start
                } else {
                    seen |= 1 << Effect::ALL.iter().position(|&x| x == e.effect).unwrap();
                    assert!((e.start..e.end).all(|i| !(50..75).contains(&(i % 100))));
                    e.end
                };
                assert!((e.first_insert_s - a.times[at] - shift).abs() < 0.00001);
                shift += e.added_seconds();
            }
            assert_eq!(seen, mask);
        }
    }
    #[test]
    fn selection_preserves_neighbors_and_no_pause_does_not_invent_an_insert() {
        let mut a = fixture();
        let mut s = Settings {
            effect: None,
            ..Default::default()
        };
        s.insert.probability = 100;
        let edge = Block {
            freeze: Default::default(),
            start: 1,
            end: 3,
            copies: 1,
            effect: Effect::Reverse,
        };
        let end = Block {
            start: 495,
            end: 499,
            ..edge
        };
        let p = a.replace(&[edge, end], 30..480, s).unwrap().unwrap();
        assert_eq!(p[0], edge);
        assert_eq!(p.last(), Some(&end));
        assert!(
            p[1..p.len() - 1]
                .iter()
                .all(|b| b.start >= 30 && b.end <= 480)
        );
        assert!(p.iter().any(|b| matches!(b.effect, Effect::Insert(_))));
        assert!(
            p[1..p.len() - 1]
                .iter()
                .any(|b| !matches!(b.effect, Effect::Insert(_)))
        );
        a.signals.vad.fill(0.9);
        a.signals.rms.fill(0.1);
        let p = a.replace(&[], 0..500, s).unwrap().unwrap();
        assert!(p.iter().all(|b| !matches!(b.effect, Effect::Insert(_))));
        a.signals.vad.fill(0.);
        a.signals.rms.fill(0.);
        assert!(a.replace(&[], 0..500, s).unwrap().is_none());
    }
}
