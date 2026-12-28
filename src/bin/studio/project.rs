use super::export_range::Bounds;
use super::{Clip, Studio, Work, edit::Editor};
use anyhow::{Context, Result, ensure};
use glitchbox::{Job, Settings, manual::Block};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
};

pub(super) fn fingerprint(job: &Job, path: &Path) -> Result<String> {
    let mut file =
        fs::File::open(path).with_context(|| format!("Не удалось открыть {}", path.display()))?;
    let mut hash = Sha256::new();
    job.stage(
        "Проверка видео",
        glitchbox::Unit::Bytes,
        file.metadata()?.len(),
    );
    let mut done = 0;
    let mut buf = vec![0; 256 * 1024];
    loop {
        ensure!(!job.cancelled(), "Отменено");
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        done += n as u64;
        job.update(done);
    }
    Ok(format!("{:x}", hash.finalize()))
}

#[derive(Serialize, Deserialize)]
pub(super) struct Project {
    version: u32,
    source: PathBuf,
    sha256: String,
    frames: usize,
    settings: Settings,
    cursor: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    result_cursor: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    marks: Option<Bounds>,
    blocks: Option<Vec<Block>>,
    selection: Option<Range<usize>>,
    region_settings: Settings,
}

pub(super) struct Document {
    pub path: PathBuf,
    contents: Vec<u8>,
    settings: Settings,
    blocks: Vec<Block>,
    marks: Option<Bounds>,
    relocated: bool,
}
pub(super) struct Restore {
    doc: Document,
    project: Project,
}

pub(super) fn is_project(path: &Path) -> bool {
    path.extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("mhr"))
}
impl Project {
    fn validate(&self) -> Result<()> {
        ensure!(
            matches!(self.version, 1..=8),
            "Неподдерживаемая версия проекта: {}",
            self.version
        );
        ensure!(
            self.result_cursor.is_none_or(|t| t.is_finite() && t >= 0.),
            "Некорректная позиция просмотра"
        );
        ensure!(
            self.marks.is_none() || self.blocks.is_some(),
            "Метки без результата"
        );
        self.settings.validate()?;
        self.region_settings.validate()?;
        ensure!(
            self.frames > 0 && self.cursor.is_finite() && self.cursor >= 0.,
            "Некорректная шкала проекта"
        );
        ensure!(
            !self.source.as_os_str().is_empty() && !is_project(&self.source),
            "Нет ссылки на видео"
        );
        ensure!(
            self.sha256.len() == 64 && self.sha256.bytes().all(|b| b.is_ascii_hexdigit()),
            "Некорректная контрольная сумма"
        );
        if let Some(range) = &self.selection {
            ensure!(
                self.blocks.is_some() && range.start < range.end && range.end <= self.frames,
                "Некорректное выделение"
            );
        }
        let mut last = 0;
        for b in self.blocks.iter().flatten() {
            ensure!(
                last <= b.start
                    && b.start < b.end
                    && b.end <= self.frames
                    && (b.effect != glitchbox::Effect::Micro || b.end - b.start <= 2)
                    && (1..=5).contains(&b.copies),
                "Некорректные блоки проекта"
            );
            if let glitchbox::Effect::Insert(ins) = b.effect {
                ensure!(
                    b.copies == 1 && ins.valid(b.start, b.end, self.frames),
                    "Некорректный источник вставки"
                );
            }
            last = b.end;
        }
        Ok(())
    }
}

impl Restore {
    pub fn read(path: &Path) -> Result<Self> {
        let path = std::path::absolute(path)?;
        let mut contents = vec![];
        fs::File::open(&path)?
            .take(16 * 1024 * 1024 + 1)
            .read_to_end(&mut contents)?;
        ensure!(
            contents.len() <= 16 * 1024 * 1024,
            "Файл проекта слишком велик"
        );
        let mut project: Project =
            serde_json::from_slice(&contents).context("Не удалось прочитать проект .mhr")?;
        if project.version < 5 {
            for settings in [&mut project.settings, &mut project.region_settings] {
                settings.mix.freeze = Default::default();
            }
        }
        if project.version < 4 {
            for settings in [&mut project.settings, &mut project.region_settings] {
                if settings.effect.is_none() {
                    settings.mix.random_insert = false;
                }
            }
        }
        project.validate()?;
        if !project.source.is_absolute() {
            project.source = path
                .parent()
                .context("Папка проекта")?
                .join(&project.source);
        }
        Ok(Self {
            doc: Document {
                path,
                contents,
                marks: project.marks,
                settings: project.settings,
                blocks: project.blocks.clone().unwrap_or_default(),
                relocated: false,
            },
            project,
        })
    }

    fn load(self, job: &Job, cache_dir: Option<&Path>) -> Result<Box<Opened>> {
        let p = &self.project;
        let mut source = Clip::load_source(job, &p.source, Some(&p.sha256))?;
        ensure!(
            p.frames == source.times.len() - 1 && p.cursor <= source.duration + 0.001,
            "Временная шкала видео отличается от проекта"
        );
        source.pos = p.cursor.min(source.duration);
        let (clip, alternate) = if let Some(blocks) = &p.blocks {
            // Planning validates block boundaries against the loaded timeline.
            let plan = source.source.plan(job, p.settings, Some(blocks))?;
            let cache = cache_dir.and_then(|dir| {
                super::cache::Cache::new(dir, &source.sha256, blocks, p.settings.visuals).ok()
            });
            let mut result = Clip::prepare_cached(job, plan, cache.as_ref())?;
            if let Some(bounds) = p.marks {
                ensure!(
                    bounds.valid(result.times.len() - 1),
                    "Некорректные метки результата"
                );
                result.marks.bounds = bounds;
            }
            result.pos = p
                .result_cursor
                .unwrap_or_else(|| result.output_position(source.pos))
                .min(result.duration);
            (result, Some(source))
        } else {
            (source, None)
        };
        Ok(Box::new(Opened {
            restore: self,
            clip,
            alternate,
        }))
    }
}

pub(super) struct Opened {
    restore: Restore,
    clip: Clip,
    alternate: Option<Clip>,
}

impl Opened {
    pub fn install(self, app: &mut Studio) {
        let Self {
            restore,
            clip,
            alternate,
        } = self;
        let p = restore.project;
        app.source = Some(p.source);
        app.settings = p.settings;
        app.editor = None;
        app.saved_edit = p.blocks.map(|_| (p.region_settings, p.selection));
        app.alternate = alternate;
        app.status = if clip.settings.is_some() {
            format!(
                "Проект открыт. Эффектов: {}. Нажмите «Смотреть» для просмотра.",
                clip.events.len()
            )
        } else {
            "Проект открыт.".into()
        };
        app.clip = Some(clip);
        if app.recovery.adopt(&restore.doc.path) {
            app.last_export = None;
            app.document = None;
            app.status = "Монтаж восстановлен. Сохраните его как новый проект.".into();
            return;
        }
        app.last_export = app.recent.export_name(&restore.doc.path);
        app.document = Some(restore.doc);
        app.remember_project();
    }
}

impl Studio {
    fn project_marks(&self, blocks: Option<&[Block]>) -> Option<Bounds> {
        let result = self.result_clip()?;
        let bounds = result.marks.bounds;
        if bounds == Bounds::default() {
            return None;
        }
        if let Some(blocks) = blocks
            && result
                .events
                .iter()
                .map(Block::from)
                .ne(blocks.iter().copied())
        {
            return None;
        }
        Some(bounds)
    }
    pub(super) fn dirty(&self) -> bool {
        let Some(clip) = &self.clip else { return false };
        let Some(doc) = &self.document else {
            return true;
        };
        if doc.relocated || doc.settings != self.settings || doc.marks != self.project_marks(None) {
            return true;
        }
        if let Some(editor) = &self.editor {
            !editor.matches_blocks(&doc.blocks)
        } else {
            clip.events
                .iter()
                .map(Block::from)
                .ne(doc.blocks.iter().copied())
        }
    }
    fn snapshot(&self, destination: &Path) -> Result<Project> {
        let clip = self.clip.as_ref().context("Сначала откройте видео")?;
        ensure!(
            clip.settings
                .is_none_or(|rendered| rendered == self.settings),
            "Настройки изменились. Сначала нажмите «Создать эффект» или верните настройки результата."
        );
        self.snapshot_for_backup(destination)
    }
    pub(super) fn snapshot_for_backup(&self, destination: &Path) -> Result<Project> {
        let clip = self.clip.as_ref().context("Нет видео")?;
        // Never pair an existing render with unapplied changes to the effect controls.
        let settings = clip.settings.unwrap_or(self.settings);
        let src = if clip.settings.is_some() {
            self.alternate.as_ref().context("Нет исходника")?
        } else {
            clip
        };
        let full = std::path::absolute(&src.file)?;
        let folder = destination.parent().context("Папка проекта")?;
        let source = full.strip_prefix(folder).unwrap_or(&full).to_owned();
        let blocks = self.editor.as_ref().map(Editor::blocks).or_else(|| {
            clip.settings
                .map(|_| clip.events.iter().map(Block::from).collect())
        });
        let (mut region_settings, selection) = self
            .editor
            .as_ref()
            .map(|e| (e.selection.settings, e.selection.range.clone()))
            .or_else(|| self.saved_edit.clone())
            .unwrap_or((settings, None));
        region_settings.visuals = settings.visuals;
        let p = Project {
            version: if settings.random_freeze || region_settings.random_freeze {
                8
            } else if [settings, region_settings]
                .iter()
                .any(|s| s.freeze.datamosh || s.mix.freeze.datamosh)
                || blocks.iter().flatten().any(|b| b.freeze.datamosh)
            {
                7
            } else if settings.visuals.is_default() {
                5
            } else {
                6
            },
            source,
            sha256: src.sha256.clone(),
            frames: src.times.len() - 1,
            settings,
            cursor: clip.source_position().clamp(0., src.duration),
            marks: self.project_marks(blocks.as_deref()),
            blocks,
            result_cursor: clip.settings.map(|_| clip.pos),
            selection,
            region_settings,
        };
        p.validate()?;
        Ok(p)
    }
    pub(super) fn save_project(&mut self, path: &Path, replace: bool) -> Result<()> {
        ensure!(is_project(path), "Используйте расширение .mhr");
        let path = std::path::absolute(path)?;
        let project = self.snapshot(&path)?;
        let contents = serde_json::to_vec_pretty(&project)?;
        ensure!(contents.len() <= 16 * 1024 * 1024, "Проект слишком велик");
        let mut staged = tempfile::NamedTempFile::new_in(path.parent().context("Папка проекта")?)?;
        staged.write_all(&contents)?;
        staged.as_file().sync_all()?;
        if replace && path.exists() {
            if let Some(doc) = self.document.as_ref().filter(|d| d.path == path) {
                ensure!(
                    fs::read(&path)? == doc.contents,
                    "Проект изменён на диске. Сохраните под новым именем."
                );
            } else {
                Restore::read(&path)
                    .context("Выберите новое имя, этот файл не является проектом")?;
            }
            staged.persist(&path)?;
        } else {
            staged.persist_noclobber(&path)?;
        }
        self.status = format!("Проект сохранён: {}", path.display());
        let old = self.document.take().map(|d| d.path);
        self.document = Some(Document {
            path,
            contents,
            marks: project.marks,
            settings: project.settings,
            blocks: project.blocks.unwrap_or_default(),
            relocated: false,
        });
        self.recovery.clear();
        self.on_project_saved(old.as_deref());
        self.remember_project();
        Ok(())
    }
    pub(super) fn save_dialog(&mut self, as_new: bool) -> bool {
        if let Some(c) = &self.clip {
            c.pause()
        }
        let mut path = self
            .document
            .as_ref()
            .filter(|_| !as_new)
            .map(|d| d.path.clone());
        if path.is_none() {
            let name = self
                .document
                .as_ref()
                .map(|d| &d.path)
                .or(self.source.as_ref())
                .and_then(|p| p.file_stem())
                .unwrap_or_default()
                .to_string_lossy();
            path = rfd::FileDialog::new()
                .add_filter(super::APP_NAME, &["mhr"])
                .set_file_name(format!("{name}.mhr"))
                .save_file();
        }
        if let Some(mut file) = path {
            if file.extension().is_none() {
                file.set_extension("mhr");
            }
            if let Err(e) = self.save_project(&file, true) {
                self.status = format!("Ошибка сохранения: {e:#}");
                return false;
            }
            return true;
        }
        false
    }
    pub(super) fn open_project(&mut self, path: &Path) -> Result<()> {
        let mut restore = Restore::read(path)?;
        if !restore.project.source.is_file() {
            let Some(new) = rfd::FileDialog::new()
                .set_title("Исходник не найден. Укажите исходное видео")
                .add_filter("Видео", &["mp4", "mkv", "mov", "avi", "webm", "m4v"])
                .pick_file()
            else {
                self.status = "Открытие отменено".into();
                return Ok(());
            };
            restore.project.source = new;
            restore.doc.relocated = true;
        }
        if let Some(c) = &self.clip {
            c.pause()
        }
        let token = Arc::new(Job::default());
        let job = token.clone();
        let cache_dir = if std::env::var_os("GLITCHBOX_NO_CACHE").is_some() {
            None
        } else {
            self.recent
                .file
                .as_ref()
                .and_then(|f| f.parent())
                .map(|p| p.join("cache"))
        };
        self.status = "Проверка исходника и подготовка просмотра...".into();
        self.work = Some(Work {
            new_video: false,
            token,
            handle: thread::spawn(move || {
                restore
                    .load(&job, cache_dir.as_deref())
                    .map(super::Done::Project)
            }),
        });
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Project {
        Project {
            version: 1,
            source: "ролик с пробелами.mp4".into(),
            sha256: "a".repeat(64),
            frames: 50,
            settings: Settings::default(),
            cursor: 0.1,
            marks: None,
            result_cursor: None,
            blocks: Some(vec![Block {
                freeze: Default::default(),
                effect: Default::default(),
                start: 1,
                end: 3,
                copies: 2,
            }]),
            selection: Some(1..20),
            region_settings: Settings::default(),
        }
    }
    #[test]
    fn old_mix_keeps_its_four_effects() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.mhr");
        let mut old = serde_json::to_value(sample()).unwrap();
        old["version"] = serde_json::json!(3);
        for field in ["settings", "region_settings"] {
            old[field]["effect"] = serde_json::Value::Null;
            old[field].as_object_mut().unwrap().remove("mix");
        }
        fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
        let data = Restore::read(&path).unwrap().project;
        for s in [data.settings, data.region_settings] {
            assert!(!s.random_freeze);
            assert_eq!(s.mix.count(), 4);
            assert_eq!(s.mix.freeze.count(), 0);
            assert!(!s.uses_inserts());
        }
    }
    #[test]
    fn invalid_project_data() {
        let mut p = sample();
        p.validate().unwrap();
        p.version = 9;
        assert!(p.validate().is_err());
        p = sample();
        p.blocks.as_mut().unwrap().push(Block {
            freeze: Default::default(),
            effect: Default::default(),
            start: 2,
            end: 6,
            copies: 1,
        });
        assert!(p.validate().is_err());
        p = sample();
        p.selection = Some(0..51);
        assert!(p.validate().is_err());
        p = sample();
        p.settings.interval = 0;
        assert!(p.validate().is_err());
    }
    #[test]
    fn missing_or_changed_source() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("пример.mhr");
        let p = sample();
        fs::write(&path, serde_json::to_vec(&p).unwrap()).unwrap();
        let r = Restore::read(&path).unwrap();
        assert_eq!(r.project.source, d.path().join(&p.source));
        assert!(!r.project.source.is_file());
        fs::write(&r.project.source, b"another video").unwrap();
        assert!(
            r.load(&Job::default(), None)
                .err()
                .unwrap()
                .to_string()
                .contains("отличается")
        );
    }
}
#[test]
fn export_name_follows_the_project_path() {
    use super::recent;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("recent.json");
    let a = dir.path().join("A/Монтаж 1.2.mhr");
    let b = dir.path().join("B/Монтаж 1.2.mhr");
    let mut app = Studio::default();
    app.source = Some(dir.path().join("Видео.mov"));
    app.recent = recent::Recent::read(file.clone());
    assert_eq!(app.suggested_export_name(), "Видео.mp4");
    app.remember_export(&dir.path().join("Видео.mp4"));
    app.document = Some(Document {
        path: a.clone(),
        contents: vec![],
        settings: app.settings,
        marks: None,
        blocks: vec![],
        relocated: false,
    });
    app.on_project_saved(None);
    assert_eq!(app.suggested_export_name(), "Монтаж 1.2.mp4");
    app.remember_export(&dir.path().join("Клип.финал.mp4"));
    app.on_project_saved(Some(&a));
    assert_eq!(app.suggested_export_name(), "Клип.финал.mp4");
    let recent = super::recent::Recent::read(file);
    assert_eq!(recent.export_name(&a).as_deref(), Some("Клип.финал"));
    assert_eq!(recent.export_name(&b), None);
}
