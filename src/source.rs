//! Source data shared by the editor's preview, automatic render and manual edits.
use crate::{Event, Job, Settings, manual, model::Signals};
use anyhow::{Context, Result, ensure};
use std::{
    path::Path,
    sync::{Arc, OnceLock},
    time::SystemTime,
};

fn stamp(path: &Path) -> Result<(u64, SystemTime)> {
    let m = path
        .metadata()
        .with_context(|| format!("Файл недоступен: {}", path.display()))?;
    Ok((m.len(), m.modified()?))
}

#[derive(PartialEq)]
struct ModelFiles {
    dir: std::path::PathBuf,
    vad: (u64, SystemTime),
    lip: Option<(u64, SystemTime)>,
}

impl ModelFiles {
    fn current(only_inserts: bool) -> Result<Self> {
        let dir = crate::model_dir()?;
        let vad = stamp(&dir.join(crate::model::VAD_MODEL))?;
        let lip = if only_inserts {
            None
        } else {
            Some(stamp(&dir.join(crate::model::LIP_MODEL))?)
        };
        Ok(Self { dir, vad, lip })
    }
}

pub struct Source {
    input: String,
    original: (u64, SystemTime),
    times: Arc<[f64]>,
    delta: f64,
    signals: OnceLock<(Arc<Signals>, ModelFiles)>,
    inserts_only: OnceLock<(Arc<Signals>, ModelFiles)>,
    pixels: OnceLock<Arc<Vec<u8>>>,
}

impl Source {
    pub fn open(job: &Job, path: &Path) -> Result<Self> {
        let input = path.to_str().context("Путь к файлу")?;
        let original = stamp(path)?;
        let (times, delta) = crate::timeline(job, input)?;
        Ok(Self {
            input: input.into(),
            original,
            times: times.into(),
            delta,
            signals: OnceLock::new(),
            inserts_only: OnceLock::new(),
            pixels: OnceLock::new(),
        })
    }
    pub fn check(&self) -> Result<()> {
        ensure!(
            stamp(Path::new(&self.input))? == self.original,
            "Видео изменилось. Откройте его заново."
        );
        Ok(())
    }
    pub fn timeline(&self) -> (Arc<[f64]>, f64) {
        (self.times.clone(), self.delta)
    }
    fn sound(&self) -> String {
        crate::audio(self.delta, *self.times.last().unwrap())
    }

    pub fn check_analysis(&self) -> Result<()> {
        self.check()?;
        if let Some((_, files)) = self.signals.get().or_else(|| self.inserts_only.get()) {
            ensure!(
                *files == ModelFiles::current(files.lip.is_none())?,
                "Модели анализа изменились. Откройте видео заново."
            );
        }
        Ok(())
    }

    fn signals(&self, job: &Job, only_inserts: bool) -> Result<Arc<Signals>> {
        self.check_analysis()?;
        if let Some((full, _)) = self.signals.get() {
            return Ok(full.clone());
        }
        let slot = if only_inserts {
            &self.inserts_only
        } else {
            &self.signals
        };
        cached(slot, job, || {
            let files = ModelFiles::current(only_inserts)?;
            let basic = self.inserts_only.get().map(|(s, _)| s.as_ref());
            let signals = crate::analyze(
                job,
                &self.input,
                &self.sound(),
                *self.times.last().unwrap(),
                only_inserts,
                basic,
            )?;
            self.check()?;
            ensure!(
                files == ModelFiles::current(only_inserts)?,
                "Модели изменились во время анализа"
            );
            Ok((Arc::new(signals), files))
        })
        .map(|(signals, _)| signals.clone())
    }
    fn pixels(&self, job: &Job) -> Result<Arc<Vec<u8>>> {
        cached(&self.pixels, job, || {
            let pixels = crate::insert::thumbnails(job, &self.input, self.times.len() - 1)?;
            self.check()?;
            Ok(pixels.into())
        })
        .cloned()
    }

    pub fn analysis(&self, job: &Job) -> Result<manual::Analysis> {
        job.check()?;
        Ok(manual::Analysis {
            times: self.times.clone(),
            signals: self.signals(job, false)?,
            pixels: self.pixels(job)?,
        })
    }

    pub fn plan(
        self: &Arc<Self>,
        job: &Job,
        settings: Settings,
        edits: Option<&[manual::Block]>,
    ) -> Result<RenderPlan> {
        job.check()?;
        let events = if let Some(blocks) = edits {
            manual::assemble(&self.times, blocks)?
        } else {
            settings.validate()?;
            ensure!(settings.can_generate(), "Выберите хотя бы один эффект Mix");
            let signals = self.signals(job, settings.only_inserts())?;
            let pixels = if settings.uses_inserts() {
                Some(self.pixels(job)?)
            } else {
                None
            };
            job.step("Подбор эффектов");
            crate::plan::compose(
                &signals,
                &self.times,
                pixels.as_ref().map_or(&[], |p| p.as_slice()),
                settings,
                0..self.times.len() - 1,
            )?
        };
        job.check()?;
        self.check()?;
        Ok(RenderPlan {
            source: self.clone(),
            events,
            settings,
            automatic: edits.is_none(),
        })
    }
}

// Bind events to their exact source and settings until the render is committed.
pub struct RenderPlan {
    source: Arc<Source>,
    events: Vec<Event>,
    settings: Settings,
    automatic: bool,
}
impl RenderPlan {
    pub fn source(&self) -> &Arc<Source> {
        &self.source
    }
    pub fn settings(&self) -> Settings {
        self.settings
    }
    pub fn automatic(&self) -> bool {
        self.automatic
    }
    pub fn events(&self) -> &[Event] {
        &self.events
    }
    pub fn render(self, job: &Job, path: &Path) -> Result<Vec<Event>> {
        let src = &self.source;
        src.check()?;
        crate::render(
            job,
            &src.input,
            path,
            &src.times,
            &src.sound(),
            &self.events,
            self.settings.visuals,
        )?;
        src.check()?;
        Ok(self.events)
    }
}

// Publish only fully computed stages. A failed stage can be retried on the next job.
fn cached<'a, T>(
    slot: &'a OnceLock<T>,
    job: &Job,
    load: impl FnOnce() -> Result<T>,
) -> Result<&'a T> {
    job.check()?;
    if let Some(value) = slot.get() {
        return Ok(value);
    }
    let value = load()?;
    job.check()?;
    Ok(slot.get_or_init(|| value))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_successful_stages_are_cached() {
        let slot = OnceLock::new();
        let job = Job::default();
        assert!(cached(&slot, &job, || anyhow::bail!("failed")).is_err());
        assert!(
            cached(&slot, &job, || {
                job.cancel();
                Ok(1)
            })
            .is_err()
        );
        assert!(slot.get().is_none());
        let next = Job::default();
        assert_eq!(*cached(&slot, &next, || Ok(2)).unwrap(), 2);
        assert_eq!(
            *cached(&slot, &next, || panic!("duplicate work")).unwrap(),
            2
        );
        assert!(cached(&slot, &job, || panic!()).is_err());
    }
}
