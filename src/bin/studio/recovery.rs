use super::{Studio, egui};
use anyhow::{Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const PERIOD: Duration = Duration::from_secs(15);

pub(super) struct Backup {
    pub path: PathBuf,
    // Keep ownership across atomic replacements and concurrent editor windows.
    _lock: fs::File,
}
impl Backup {
    fn claim(path: PathBuf) -> Result<Self> {
        let lock = fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path.with_extension("lock"))?;
        lock.try_lock()?;
        Ok(Self { path, _lock: lock })
    }
}
#[derive(Default)]
pub(super) struct Recovery {
    pub pending: Vec<Backup>,
    current: Option<Backup>,
    next: Option<Instant>,
    previous: Vec<u8>,
}
impl Recovery {
    pub fn clear(&mut self) {
        if let Some(b) = self.current.take() {
            let lock = b.path.with_extension("lock");
            let _ = fs::remove_file(&b.path);
            drop(b);
            let _ = fs::remove_file(lock);
        }
        self.previous.clear();
        self.next = None;
    }
    pub fn adopt(&mut self, path: &Path) -> bool {
        if let Some(i) = self.pending.iter().position(|b| b.path == path) {
            self.current = Some(self.pending.remove(i));
            return true;
        }
        false
    }
}
impl Studio {
    fn backup_dir(&self) -> Option<PathBuf> {
        Some(self.recent.file.as_ref()?.parent()?.join("recovery"))
    }
    pub(super) fn setup_recovery(&mut self) {
        let Some(dir) = self.backup_dir() else { return };
        if let Ok(entries) = fs::read_dir(dir) {
            for e in entries.flatten() {
                let path = e.path();
                if path.extension().is_some_and(|s| s == "mhr")
                    && e.file_name().to_string_lossy().starts_with("auto-")
                    && let Ok(b) = Backup::claim(path)
                    && b.path.is_file()
                {
                    self.recovery.pending.push(b);
                }
            }
        }
        if !self.recovery.pending.is_empty() {
            self.status =
                "Найдено автосохранение. Откройте меню «Проект» для восстановления.".into();
        }
    }
    pub(super) fn autosave(&mut self, ctx: &egui::Context) {
        if self.closing || self.clip.is_none() || self.work.is_some() || self.pending.is_some() {
            return;
        }
        if !self.dirty() {
            self.recovery.clear();
            return;
        }
        let now = Instant::now();
        let next = *self.recovery.next.get_or_insert(now + PERIOD);
        if now >= next {
            if let Err(e) = self.write_backup() {
                self.status = format!("Ошибка автосохранения: {e:#}");
            }
            self.recovery.next = Some(now + PERIOD);
        }
        ctx.request_repaint_after(self.recovery.next.unwrap().saturating_duration_since(now));
    }
    pub(super) fn write_backup(&mut self) -> Result<()> {
        let dir = self
            .backup_dir()
            .ok_or_else(|| anyhow::anyhow!("Нет каталога настроек"))?;
        fs::create_dir_all(&dir)?;
        if self.recovery.current.is_none() {
            let title: String = self
                .document
                .as_ref()
                .map(|d| &d.path)
                .or(self.source.as_ref())
                .and_then(|p| p.file_stem())
                .unwrap_or_default()
                .to_string_lossy()
                .chars()
                .take(26)
                .collect();
            let name = tempfile::Builder::new()
                .prefix(&format!("auto-{title}-"))
                .suffix(".mhr")
                .tempfile_in(&dir)?;
            self.recovery.current = Some(Backup::claim(name.path().to_owned())?);
        }
        let path = &self.recovery.current.as_ref().unwrap().path;
        let snapshot = self.snapshot_for_backup(path)?;
        let bytes = serde_json::to_vec(&snapshot)?;
        ensure!(bytes.len() <= 16 * 1024 * 1024, "Проект слишком велик");
        if bytes != self.recovery.previous || !path.exists() {
            use std::io::Write;
            let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
            tmp.write_all(&bytes)?;
            tmp.as_file().sync_all()?;
            tmp.persist(path)?;
            self.recovery.previous = bytes;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_sessions() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("auto-test.mhr");
        let lock = Backup::claim(path.clone()).unwrap();
        assert!(Backup::claim(path.clone()).is_err());
        drop(lock);
        assert!(Backup::claim(path).is_ok());
    }
    #[test]
    #[ignore = "Requires STUDIO_INPUT, local models and FFmpeg"]
    fn recover_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let open = || {
            let mut app = Studio::default();
            app.recent = crate::recent::Recent::read(tmp.path().join("recent.json"));
            app.setup_recovery();
            app
        };
        let mut app = open();
        app.open(std::env::var_os("STUDIO_INPUT").unwrap().into());
        crate::tests::wait(&mut app);
        let original = tmp.path().join("saved.mhr");
        app.save_project(&original, false).unwrap();
        let before = fs::read(&original).unwrap();
        app.start(true);
        crate::tests::wait(&mut app);
        app.begin_edit();
        let blocks = app.editor.as_ref().unwrap().blocks();
        assert!(!blocks.is_empty());
        app.recovery.next = Some(Instant::now());
        app.autosave(&egui::Context::default());
        let path = app.recovery.current.as_ref().unwrap().path.clone();
        assert!(path.is_file(), "{}", app.status);
        assert!(open().recovery.pending.is_empty());
        drop(app);
        let mut restored = open();
        assert_eq!(restored.recovery.pending.len(), 1);
        let ctx = egui::Context::default();
        crate::tests::click(&ctx, &mut restored, 540., 36.);
        crate::tests::press_label(
            &ctx,
            &mut restored,
            &format!(
                "Восстановить {}",
                path.file_stem().unwrap().to_string_lossy()
            ),
        );
        crate::tests::wait(&mut restored);
        assert!(
            restored.document.is_none() && restored.dirty(),
            "{}",
            restored.status
        );
        assert_eq!(restored.editor.as_ref().unwrap().blocks(), blocks);
        restored
            .save_project(&tmp.path().join("recovered.mhr"), false)
            .unwrap();
        assert!(!path.exists());
        assert_eq!(fs::read(&original).unwrap(), before);
    }
}
