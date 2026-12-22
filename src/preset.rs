//! A portable settings snapshot. Projects, clips and edit history stay in Studio.
use crate::{Effect, Settings};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
};

const LIMIT: u64 = 64 * 1024;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preset {
    version: u32,
    pub name: String,
    pub settings: Settings,
}

impl Preset {
    pub fn new(name: &str, mut settings: Settings) -> Result<Self> {
        // Insert donors belong to individual blocks, never to a preset.
        if matches!(settings.effect, Some(Effect::Insert(_))) {
            settings.effect = Some(Effect::Insert(Default::default()));
        }
        let preset = Self {
            version: 1,
            name: name.trim().to_owned(),
            settings,
        };
        preset.validate()?;
        Ok(preset)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(self.version == 1, "Неподдерживаемая версия пресета");
        ensure!(
            self.name.trim() == self.name
                && (1..=48).contains(&self.name.chars().count())
                && !self.name.chars().any(char::is_control),
            "Введите название от 1 до 48 символов"
        );
        self.settings.validate()?;
        ensure!(
            u32::try_from(self.settings.seed).is_ok(),
            "Seed пресета должен быть от 0 до 4294967295"
        );
        ensure!(
            self.settings.can_generate(),
            "Выберите хотя бы один эффект Mix"
        );
        if let Some(Effect::Insert(insert)) = self.settings.effect {
            ensure!(
                insert == Default::default(),
                "Настройки содержат данные блока вставки"
            );
        }
        Ok(())
    }

    pub fn with_seed(&self, seed: Option<u64>) -> Settings {
        Settings {
            seed: seed.unwrap_or(self.settings.seed),
            ..self.settings
        }
    }

    pub fn read(path: &Path) -> Result<Self> {
        let mut bytes = Vec::new();
        File::open(path)?.take(LIMIT + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= LIMIT, "Файл пресета слишком большой");
        let p: Self =
            serde_json::from_slice(&bytes).context("Не удалось прочитать пресет GlitchBox")?;
        p.validate()?;
        Ok(p)
    }

    pub fn export(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let path = std::path::absolute(path)?;
        let mut file = tempfile::NamedTempFile::new_in(path.parent().context("Папка экспорта")?)?;
        file.write_all(&serde_json::to_vec_pretty(self)?)?;
        file.as_file().sync_all()?;
        file.persist_noclobber(path)
            .context("Выберите новое имя файла пресета")?;
        Ok(())
    }
}

#[test]
fn transfer_settings_without_project_or_seed_drift() {
    let mut s = Settings {
        effect: None,
        random_freeze: true,
        seed: 75,
        ..Default::default()
    };
    s.mix.speech = [false, true, true, false];
    s.mix.freeze = crate::FreezeStyle::all();
    s.visuals.rgb = true;
    s.insert.sound = false;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Эхо.gbpreset");
    let preset = Preset::new(" Эхо ", s).unwrap();
    preset.export(&file).unwrap();
    assert!(preset.export(&file).is_err());
    let p = Preset::read(&file).unwrap();
    assert_eq!(p.name, "Эхо");
    assert_eq!(p.with_seed(None), s);
    assert_eq!(p.with_seed(Some(9)), Settings { seed: 9, ..s });
    let mut json = serde_json::to_value(p).unwrap();
    assert!(json.get("source").is_none() && json.get("blocks").is_none());
    json["version"] = 2.into();
    std::fs::write(&file, json.to_string()).unwrap();
    assert!(Preset::read(&file).is_err());
    s.seed = u64::MAX;
    assert!(Preset::new("bad seed", s).is_err());
    s.seed = 42;
    s.interval = 0;
    assert!(Preset::new("bad", s).is_err());
}

#[test]
fn preset_rejects_empty_mix_and_malformed_files() {
    let mut s = Settings {
        effect: None,
        ..Default::default()
    };
    s.mix.speech.fill(false);
    s.mix.random_insert = false;
    assert!(Preset::new("empty", s).is_err());
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("bad.gbpreset");
    for bytes in [b"{}".to_vec(), vec![0; LIMIT as usize + 1]] {
        std::fs::write(&file, bytes).unwrap();
        assert!(Preset::read(&file).is_err());
    }
}
