// Adapted from Cartoon Lip Sync 66ae85e (LICENSE-CartoonLipSync).
use super::{Studio, Ui, egui, project::is_project};
use anyhow::Result;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

const LIMIT: usize = 10;

#[derive(Default)]
pub(super) struct Recent {
    pub(super) file: Option<PathBuf>,
    pub(super) entries: Vec<PathBuf>,
}

pub(super) fn same(a: &Path, b: &Path) -> bool {
    a == b
        || (cfg!(windows)
            && a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase())
}

fn project_key(path: &Path) -> Result<PathBuf> {
    let path = std::path::absolute(path)?;
    Ok(if cfg!(windows) {
        PathBuf::from(path.to_string_lossy().to_lowercase())
    } else {
        path
    })
}

fn read_names(path: &Path) -> Result<BTreeMap<PathBuf, String>> {
    match fs::read(path) {
        Ok(data) => Ok(serde_json::from_slice(&data)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(e.into()),
    }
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

fn migrate(dir: &Path, source: &Path, target: &Path) -> Result<()> {
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    std::io::copy(&mut fs::File::open(source)?, tmp.as_file_mut())?;
    tmp.persist_noclobber(target)?;
    Ok(())
}
impl Recent {
    pub fn load() -> Self {
        if cfg!(feature = "portable") {
            return glitchbox::beside_exe("data/recent.json")
                .map_or_else(|_| Self::default(), Self::read);
        }
        let dir = std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("XDG_STATE_HOME"))
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|d| PathBuf::from(d).join(".local/state")));
        dir.filter(|d| d.is_absolute())
            .map_or_else(Self::default, |dir| Self::from_root(&dir))
    }

    fn from_root(root: &Path) -> Self {
        let dir = root.join("GlitchBox");
        let old = root.join("MaxHeadRoomEffect");
        for name in ["recent.json", "export-names.json"] {
            let target = dir.join(name);
            if target.exists() || !old.join(name).is_file() {
                continue;
            }
            if let Err(e) = migrate(&dir, &old.join(name), &target) {
                eprintln!("Could not migrate {name}: {e}");
            }
        }
        Self::read(dir.join("recent.json"))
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

    fn export_file(&self) -> Option<PathBuf> {
        self.file
            .as_ref()
            .map(|p| p.with_file_name("export-names.json"))
    }

    pub(super) fn export_name(&self, project: &Path) -> Option<String> {
        let file = self.export_file()?;
        let key = project_key(project).ok()?;
        let mut names = read_names(&file).ok()?;
        names
            .remove(&key)
            .filter(|name| Path::new(name).file_name() == Some(name.as_ref()))
    }

    pub(super) fn store_export_name(&self, project: &Path, name: Option<&str>) -> Result<()> {
        let Some(file) = self.export_file() else {
            return Ok(());
        };
        let key = project_key(project)?;
        let mut names = read_names(&file)?;
        if let Some(name) = name {
            names.insert(key, name.to_owned());
        } else if names.remove(&key).is_none() {
            return Ok(());
        }
        write_json(&file, &names)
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
    pub(super) fn suggested_export_name(&self) -> String {
        let stem = self
            .last_export
            .as_deref()
            .or_else(|| self.document.as_ref()?.path.file_stem()?.to_str())
            .or_else(|| self.source.as_ref()?.file_stem()?.to_str())
            .unwrap_or("Untitled");
        format!("{stem}.mp4")
    }
    pub(super) fn remember_export(&mut self, path: &Path) {
        self.last_export = path.file_stem().map(|s| s.to_string_lossy().into_owned());
        self.persist_export_name();
    }
    pub(super) fn on_project_saved(&mut self, old: Option<&Path>) {
        let Some(doc) = &self.document else { return };
        if old.is_some_and(|path| same(path, &doc.path)) {
            return;
        }
        let video = self.source.as_ref().and_then(|p| p.file_stem()?.to_str());
        if old.is_some() || self.last_export.as_deref() == video {
            self.last_export = None
        }
        self.persist_export_name();
    }
    fn persist_export_name(&mut self) {
        if let Some(doc) = &self.document
            && let Err(e) = self
                .recent
                .store_export_name(&doc.path, self.last_export.as_deref())
        {
            self.status
                .push_str(&format!(". Не удалось запомнить имя экспорта: {e}"));
        }
    }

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
    fn migration_keeps_originals_and_respects_new_preferences() -> Result<()> {
        let d = tempfile::tempdir()?;
        let path = d.path().join("Видео.mhr");
        let old = Recent::read(d.path().join("MaxHeadRoomEffect/recent.json"));
        let mut legacy = old;
        legacy.remember(&path)?;
        legacy.store_export_name(&path, Some("Клип"))?;
        let mut current = Recent::from_root(d.path());
        assert_eq!(current.entries, legacy.entries);
        assert_eq!(current.export_name(&path).as_deref(), Some("Клип"));
        current.clear()?;
        current.store_export_name(&path, Some("Новый"))?;
        let next = Recent::from_root(d.path());
        assert!(next.entries.is_empty());
        assert_eq!(next.export_name(&path).as_deref(), Some("Новый"));
        assert_eq!(legacy.export_name(&path).as_deref(), Some("Клип"));
        assert_eq!(Recent::read(legacy.file.unwrap()).entries, vec![path]);
        Ok(())
    }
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
