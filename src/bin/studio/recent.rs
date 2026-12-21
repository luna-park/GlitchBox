// Adapted from Cartoon Lip Sync 66ae85e (LICENSE-CartoonLipSync).
use super::{Studio, Ui, egui, project::is_project};
use anyhow::Result;
use std::{
    fs,
    path::{Path, PathBuf},
};

const LIMIT: usize = 10;

#[derive(Default)]
pub(super) struct Recent {
    file: Option<PathBuf>,
    pub(super) entries: Vec<PathBuf>,
}

pub(super) fn same(a: &Path, b: &Path) -> bool {
    a == b
        || (cfg!(windows)
            && a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase())
}

fn write_json(path: &Path, value: &impl serde::Serialize) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(tmp.as_file_mut(), value)?;
        tmp.persist(path).map_err(|e| e.error)?;
    }
    Ok(())
}

impl Recent {
    pub fn load() -> Self {
        let dir = std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("XDG_STATE_HOME"))
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|d| PathBuf::from(d).join(".local/state")));
        dir.filter(|d| d.is_absolute())
            .map_or_else(Self::default, |dir| {
                Self::read(dir.join("MaxHeadRoomEffect/recent.json"))
            })
    }
    pub(super) fn read(file: PathBuf) -> Self {
        // Never probe removable or network drives while opening the menu.
        let paths = fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice::<Vec<PathBuf>>(&b).ok())
            .unwrap_or_default();
        let mut entries: Vec<PathBuf> = Vec::new();
        for path in paths {
            if path.is_absolute() && is_project(&path) && !entries.iter().any(|p| same(p, &path)) {
                entries.push(path);
                if entries.len() == LIMIT {
                    break;
                }
            }
        }
        Self {
            file: Some(file),
            entries,
        }
    }
    fn persist(&self) -> Result<()> {
        if let Some(path) = &self.file {
            write_json(path, &self.entries)?;
        }
        Ok(())
    }

    pub(super) fn remember(&mut self, path: &Path) -> Result<()> {
        let path = std::path::absolute(path)?;
        if !is_project(&path) {
            return Ok(());
        }
        self.entries.retain(|p| !same(p, &path));
        self.entries.insert(0, path);
        self.entries.truncate(LIMIT);
        self.persist()
    }
    fn clear(&mut self) -> Result<()> {
        self.entries.clear();
        self.persist()
    }
}

impl Studio {
    pub(super) fn remember_project(&mut self) {
        if let Some(path) = self.document.as_ref().map(|d| &d.path)
            && let Err(e) = self.recent.remember(path)
        {
            self.status
                .push_str(&format!(". Не удалось сохранить список проектов: {e}"));
        }
    }

    pub(super) fn recent_menu(&mut self, ui: &mut Ui) -> Option<PathBuf> {
        let mut selected = None;
        ui.menu_button("Недавние проекты", |ui| {
            if self.recent.entries.is_empty() {
                ui.weak("Нет недавних проектов");
                return;
            }
            ui.set_max_width(320.);
            for (i, path) in self.recent.entries.iter().enumerate() {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let folder = path
                    .parent()
                    .and_then(Path::file_name)
                    .unwrap_or_default()
                    .to_string_lossy();
                let caption = if folder.is_empty() {
                    format!("{}  {name}", i + 1)
                } else {
                    format!("{}  {name}   ·   {folder}", i + 1)
                };
                if ui
                    .add(egui::Button::new(caption).truncate())
                    .on_hover_text(path.display().to_string())
                    .clicked()
                {
                    selected = Some(path.clone());
                    ui.close();
                }
            }
            ui.separator();
            if ui
                .button("Очистить список")
                .on_hover_text("Файлы проектов останутся на диске")
                .clicked()
            {
                if let Err(e) = self.recent.clear() {
                    self.status = format!("Не удалось сохранить список проектов: {e}");
                }
                ui.close();
            }
        });
        selected
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ten_unique_files_survive_restart_and_clear() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("prefs/recent.json");
        let mut r = Recent::read(file.clone());
        for i in 0..12 {
            r.remember(&dir.path().join(format!("Сцена {i}.mhr")))?;
        }
        let item = dir.path().join("Сцена 6.mhr");
        fs::write(&item, b"untouched")?;
        r.remember(&item)?;
        r.remember(&dir.path().join("sound.ogg"))?;
        let mut loaded = Recent::read(file.clone());
        assert_eq!(loaded.entries.len(), 10);
        assert_eq!(loaded.entries[0], item);
        assert!(loaded.entries[1].ends_with("Сцена 11.mhr"));
        assert!(loaded.entries[9].ends_with("Сцена 2.mhr"));
        loaded.clear()?;
        assert!(Recent::read(file.clone()).entries.is_empty());
        assert_eq!(fs::read(item)?, b"untouched");
        fs::write(&file, b"{")?;
        assert!(Recent::read(file).entries.is_empty());
        Ok(())
    }
}
