use super::{BG, CONTROL, LIME, MUTED, PANEL, Studio, Ui, WHITE, egui};
use anyhow::{Context, Result, ensure};
use glitchbox::{Effect, Settings, preset::Preset};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

pub(super) fn is_preset(path: &Path) -> bool {
    path.extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("gbpreset"))
}

const MAX_BYTES: u64 = 4 * 1024 * 1024;

struct Library {
    path: PathBuf,
    items: Vec<Preset>,
}

impl Library {
    fn read(path: &Path) -> Result<Vec<Preset>> {
        let file = match fs::File::open(path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(e.into()),
        };
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX_BYTES,
            "Библиотека слишком большая"
        );
        let items: Vec<Preset> =
            serde_json::from_slice(&bytes).context("Ошибка чтения presets.json")?;
        let mut names = std::collections::BTreeSet::new();
        for p in &items {
            p.validate()?;
            ensure!(
                names.insert(p.name.to_lowercase()),
                "Повтор имени в presets.json"
            );
        }
        Ok(items)
    }

    fn open(path: PathBuf) -> Result<Self> {
        Ok(Self {
            items: Self::read(&path)?,
            path,
        })
    }

    fn commit(&mut self, mut items: Vec<Preset>) -> Result<()> {
        let dir = self.path.parent().context("Нет каталога пресетов")?;
        fs::create_dir_all(dir)?;
        let lock = fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.path.with_extension("lock"))?;
        lock.try_lock().context("Библиотека занята другим окном")?;
        ensure!(
            Self::read(&self.path)? == self.items,
            "Библиотека изменена. Закройте и снова откройте пресеты."
        );
        items.sort_by_key(|p| p.name.to_lowercase());
        let bytes = serde_json::to_vec_pretty(&items)?;
        ensure!(bytes.len() as u64 <= MAX_BYTES, "Библиотека заполнена");
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(&bytes)?;
        tmp.as_file().sync_all()?;
        tmp.persist(&self.path)?;
        self.items = items;
        Ok(())
    }

    fn save(&mut self, index: Option<usize>, preset: Preset) -> Result<usize> {
        preset.validate()?;
        let key = preset.name.to_lowercase();
        ensure!(
            !self
                .items
                .iter()
                .enumerate()
                .any(|(i, p)| Some(i) != index && p.name.to_lowercase() == key),
            "Это имя занято. Выберите другое."
        );
        let mut items = self.items.clone();
        if let Some(i) = index {
            items[i] = preset;
        } else {
            items.push(preset);
        }
        self.commit(items)?;
        Ok(self
            .items
            .iter()
            .position(|p| p.name.to_lowercase() == key)
            .unwrap())
    }

    fn remove(&mut self, i: usize) -> Result<()> {
        let mut items = self.items.clone();
        items.remove(i);
        self.commit(items)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Browse,
    Create,
    Rename,
    Update,
    Delete,
    Import(Settings),
}

pub(super) struct Panel {
    library: Library,
    index: usize,
    keep_seed: bool,
    mode: Mode,
    name: String,
    notice: String,
}

fn primary(ui: &mut Ui, label: &str) -> bool {
    ui.add(
        egui::Button::new(egui::RichText::new(label).strong().color(BG))
            .min_size(egui::vec2(122., 34.))
            .fill(LIME)
            .corner_radius(6),
    )
    .clicked()
}

fn summary(ui: &mut Ui, s: Settings) {
    let label = s.effect.map_or_else(
        || {
            let mut names: Vec<_> = s.mix.local().map(Effect::label).collect();
            if s.mix.random_insert {
                names.push("Random Insert");
            }
            format!("Mix · {}", names.join(", "))
        },
        |effect| effect.label().to_owned(),
    );
    ui.label(egui::RichText::new(label).size(16.).color(LIME));
    if s.only_inserts() {
        ui.label(format!("Seed {}", s.seed));
    } else {
        let auto = |n: usize| {
            if n == 0 {
                "Авто".into()
            } else {
                n.to_string()
            }
        };
        ui.label(format!(
            "Алгоритм {}   ·   Интервал {} с   ·   Повторы {}   ·   Seed {}",
            super::algorithm_label(s.mode),
            s.interval,
            auto(s.copies),
            s.seed
        ));
        let length = if s.millis == 0 {
            "Авто".into()
        } else {
            format!("{} мс", s.millis)
        };
        let micro = if s.effect == Some(Effect::Micro)
            || (s.effect.is_none() && s.mix.local().any(|e| e == Effect::Micro))
        {
            format!("   ·   Кадров Micro Stutter: {}", s.micro_frames)
        } else {
            String::new()
        };
        ui.label(format!("Длина {length}{micro}"));
    }
    if s.effect == Some(Effect::Freeze)
        || (s.effect.is_none() && s.mix.local().any(|e| e == Effect::Freeze))
    {
        let f = s.freeze_for(Effect::Freeze);
        let mut styles = vec![];
        for (on, label) in [
            (f.jitter, "Jitter"),
            (f.ping_pong, "Loop"),
            (f.zoom, "Zoom"),
            (f.glitch, "Glitch"),
            (f.datamosh, "Datamosh"),
            (f.audio, "Audio"),
        ] {
            if on {
                styles.push(label);
            }
        }
        if styles.is_empty() {
            styles.push("Classic");
        }
        ui.label(format!(
            "Freeze · {}{}",
            styles.join(", "),
            if s.random_freeze {
                " · случайные сочетания"
            } else {
                ""
            }
        ));
    }
    if s.uses_inserts() {
        ui.label(format!(
            "Вставки · {} мс · {}% · {}",
            s.insert.duration_ms,
            s.insert.probability,
            if s.insert.sound {
                "со звуком"
            } else {
                "без звука"
            }
        ));
    }
    let v = s.visuals;
    if v.count() > 0 {
        let names = [
            (v.rgb, "RGB Split"),
            (v.vhs, "VHS"),
            (v.datamosh, "Datamosh"),
            (v.digital, "Цифровые помехи"),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect::<Vec<_>>();
        ui.label(format!(
            "{} · {}{}",
            names.join(", "),
            if v.whole {
                "Весь ролик"
            } else {
                "Только блоки"
            },
            if v.strong { " · усилено" } else { "" }
        ));
    }
}

impl Panel {
    fn open(path: PathBuf, settings: Settings) -> Result<Self> {
        let library = Library::open(path)?;
        let index = library
            .items
            .iter()
            .position(|p| p.settings == settings)
            .unwrap_or(0);
        Ok(Self {
            library,
            index,
            keep_seed: false,
            mode: Mode::Browse,
            name: String::new(),
            notice: String::new(),
        })
    }

    fn begin(&mut self, mode: Mode, name: String) {
        self.mode = mode;
        self.name = name;
        self.notice.clear();
    }

    fn import(&mut self, path: &Path) -> Result<()> {
        let p = Preset::read(path)?;
        self.begin(Mode::Import(p.settings), p.name);
        Ok(())
    }

    fn confirm(&mut self, current: Settings) -> Result<()> {
        let i = self.index;
        match self.mode {
            Mode::Delete => {
                self.library.remove(i)?;
                self.index = i.min(self.library.items.len().saturating_sub(1));
                self.notice = "Пресет удалён".into();
            }
            Mode::Browse => return Ok(()),
            mode => {
                let (index, settings) = match mode {
                    Mode::Rename => (Some(i), self.library.items[i].settings),
                    Mode::Update => (Some(i), current),
                    Mode::Import(s) => (None, s),
                    _ => (None, current),
                };
                self.index = self
                    .library
                    .save(index, Preset::new(&self.name, settings)?)?;
                self.notice = "Пресет сохранён".into();
            }
        }
        self.mode = Mode::Browse;
        Ok(())
    }

    fn form(&mut self, ui: &mut Ui, current: Settings) {
        let (heading, action) = match self.mode {
            Mode::Create => ("Сохранить текущие настройки", "Сохранить пресет"),
            Mode::Import(_) => ("Добавить из файла", "Добавить"),
            Mode::Rename => ("Изменить название", "Переименовать"),
            Mode::Update => ("Заменить параметры текущими настройками?", "Заменить"),
            Mode::Delete => ("Удалить пресет из библиотеки?", "Удалить пресет"),
            Mode::Browse => return,
        };
        ui.heading(egui::RichText::new(heading).color(WHITE));
        ui.add_space(6.);
        if matches!(self.mode, Mode::Update | Mode::Delete) {
            ui.strong(&self.name);
        } else {
            ui.add(
                egui::TextEdit::singleline(&mut self.name)
                    .hint_text("Название пресета")
                    .char_limit(48)
                    .desired_width(f32::INFINITY),
            );
        }
        ui.add_space(8.);
        let settings = match self.mode {
            Mode::Import(s) => s,
            Mode::Rename | Mode::Delete => self.library.items[self.index].settings,
            _ => current,
        };
        summary(ui, settings);
        ui.add_space(12.);
        ui.horizontal(|ui| {
            if primary(ui, action)
                && let Err(e) = self.confirm(current)
            {
                self.notice = format!("{e:#}");
            }
            if ui.button("Отмена").clicked() {
                self.begin(Mode::Browse, String::new());
            }
        });
    }

    fn browse(&mut self, ui: &mut Ui, current: Settings) -> Result<Option<Preset>> {
        ui.horizontal(|ui| -> Result<()> {
            ui.heading(egui::RichText::new("Пресеты").color(WHITE));
            ui.add_space(16.);
            if ui.button("Сохранить текущие").clicked() {
                self.begin(Mode::Create, String::new());
            }
            if ui.button("Импорт…").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("GlitchBox", &["gbpreset"])
                    .pick_file()
            {
                self.import(&path)?;
            }
            Ok(())
        })
        .inner?;
        ui.separator();
        if self.library.items.is_empty() {
            ui.add_space(14.);
            ui.label("Настройте эффект или Mix и нажмите «Сохранить текущие».");
            ui.colored_label(
                MUTED,
                "В пресет входят настройки, фильтры и Seed. Видео и блоки остаются в проекте.",
            );
            return Ok(None);
        }
        egui::ScrollArea::vertical()
            .max_height(145.)
            .show(ui, |ui| {
                for (i, p) in self.library.items.iter().enumerate() {
                    if ui.selectable_label(i == self.index, &p.name).clicked() {
                        self.index = i;
                        self.notice.clear();
                    }
                }
            });
        ui.separator();
        let p = self.library.items[self.index].clone();
        ui.strong(&p.name);
        summary(ui, p.settings);
        ui.add_space(8.);
        ui.horizontal(|ui| -> Result<()> {
            if ui
                .button("Обновить")
                .on_hover_text("Заменить параметры пресета текущими")
                .clicked()
            {
                self.begin(Mode::Update, p.name.clone());
            }
            if ui.button("Переименовать").clicked() {
                self.begin(Mode::Rename, p.name.clone());
            }
            if ui.button("Экспорт…").clicked()
                && let Some(mut file) = rfd::FileDialog::new()
                    .add_filter("GlitchBox", &["gbpreset"])
                    .set_file_name("GlitchBox.gbpreset")
                    .save_file()
            {
                if file.extension().is_none() {
                    file.set_extension("gbpreset");
                }
                p.export(&file)?;
                self.notice = "Файл пресета сохранён".into();
            }
            if ui.button("Удалить").clicked() {
                self.begin(Mode::Delete, p.name.clone());
            }
            Ok(())
        })
        .inner?;
        ui.separator();
        ui.checkbox(
            &mut self.keep_seed,
            format!("Оставить текущий Seed ({})", current.seed),
        );
        ui.colored_label(
            MUTED,
            "Монтаж останется прежним до нажатия «Создать эффект».",
        );
        if primary(ui, "Загрузить настройки") {
            return Ok(Some(p));
        }
        Ok(None)
    }
}

impl Studio {
    pub(super) fn import_preset(&mut self, path: &Path) {
        if self.editor.is_some() {
            self.status = "Завершите монтаж перед импортом пресета".into();
            return;
        }
        self.open_presets();
        if let Some(panel) = self.presets.as_mut()
            && let Err(e) = panel.import(path)
        {
            panel.notice = format!("{e:#}");
        }
    }

    pub(super) fn open_presets(&mut self) {
        if let Some(c) = &self.clip {
            c.pause();
        }
        let result = self
            .recent
            .file
            .as_ref()
            .context("Папка настроек недоступна")
            .and_then(|path| Panel::open(path.with_file_name("presets.json"), self.settings));
        match result {
            Ok(panel) => self.presets = Some(panel),
            Err(e) => self.status = format!("Ошибка пресетов: {e:#}"),
        }
    }

    pub(super) fn show_presets(&mut self, ctx: &egui::Context) {
        let Some(mut panel) = self.presets.take() else {
            return;
        };
        let mut close = ctx.input(|i| i.viewport().close_requested());
        if close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        let frame = egui::Frame::new()
            .inner_margin(18)
            .fill(PANEL)
            .corner_radius(12)
            .stroke(egui::Stroke::new(1., CONTROL));
        let modal = egui::Modal::new(egui::Id::new("presets"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.visuals_mut().override_text_color = Some(WHITE);
                ui.spacing_mut().button_padding = egui::vec2(9., 5.);
                ui.set_width(550.);
                ui.spacing_mut().item_spacing = egui::vec2(8., 7.);
                ui.spacing_mut().interact_size.y = 28.;
                if panel.mode == Mode::Browse {
                    match panel.browse(ui, self.settings) {
                        Ok(Some(p)) => {
                            self.settings =
                                p.with_seed(panel.keep_seed.then_some(self.settings.seed));
                            self.status = format!("Загружен пресет «{}»", p.name);
                            close = true;
                        }
                        Ok(None) => {}
                        Err(e) => panel.notice = format!("{e:#}"),
                    }
                    if ui.button("Закрыть").clicked() {
                        close = true;
                    }
                } else {
                    panel.form(ui, self.settings);
                }
                if !panel.notice.is_empty() {
                    ui.label(&panel.notice);
                }
            });
        if !close && !modal.should_close() {
            self.presets = Some(panel);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        recent::Recent,
        tests::{click, press_label},
    };

    #[test]
    fn library_protects_existing_entries() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("presets.json");
        let s = crate::default_mix();
        let mut a = Panel::open(path.clone(), s).unwrap();
        let mut stale = Panel::open(path.clone(), s).unwrap();
        a.begin(Mode::Create, "  Микс  ".into());
        a.confirm(s).unwrap();
        assert_eq!(a.library.items[0].name, "Микс");
        for bad in ["МИКС", "  ", "bad\nname"] {
            a.begin(Mode::Create, bad.into());
            assert!(a.confirm(s).is_err());
        }
        stale.begin(Mode::Create, "Другая запись".into());
        assert!(stale.confirm(s).is_err());
        a.begin(Mode::Rename, "Шум".into());
        a.confirm(Settings::default()).unwrap();
        let changed = Settings { seed: 99, ..s };
        a.begin(Mode::Update, "Шум".into());
        a.confirm(changed).unwrap();
        let mut b = Panel::open(path.clone(), s).unwrap();
        assert_eq!(b.library.items, vec![Preset::new("Шум", changed).unwrap()]);
        b.begin(Mode::Delete, "Шум".into());
        b.confirm(s).unwrap();
        assert!(Library::read(&path).unwrap().is_empty());
        fs::write(&path, b"broken").unwrap();
        assert!(Library::open(path.clone()).is_err());
        assert!(
            b.library
                .save(None, Preset::new("Другой", s).unwrap())
                .is_err()
        );
        assert_eq!(fs::read(path).unwrap(), b"broken");
    }

    #[test]
    fn import_keeps_settings_and_does_not_replace_names() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("mix.gbpreset");
        let s = crate::default_mix();
        Preset::new("Микс", s).unwrap().export(&file).unwrap();
        let p = Preset::read(&file).unwrap();
        let mut panel = Panel::open(dir.path().join("presets.json"), Settings::default()).unwrap();
        panel.begin(Mode::Import(p.settings), p.name.clone());
        panel.confirm(Settings::default()).unwrap();
        assert_eq!(panel.library.items[0], p);
        panel.begin(Mode::Import(p.settings), p.name);
        assert!(panel.confirm(Settings::default()).is_err());
        assert_eq!(panel.library.items.len(), 1);
    }

    #[test]
    fn opening_preset_file_needs_confirmation() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Example.GBPRESET");
        let s = Settings {
            seed: 55,
            ..Default::default()
        };
        Preset::new("Голос", s).unwrap().export(&file).unwrap();
        let mut app = Studio::default();
        app.recent = Recent::read(dir.path().join("recent.json"));
        let ctx = egui::Context::default();
        app.open(file);
        assert!(app.work.is_none() && !dir.path().join("presets.json").exists());
        press_label(&ctx, &mut app, "Добавить");
        assert_eq!(app.settings, crate::default_mix());
        press_label(&ctx, &mut app, "Загрузить настройки");
        assert_eq!(app.settings, s);
    }

    #[test]
    fn preset_controls_survive_restart() {
        let dir = tempfile::tempdir().unwrap();
        let start = || {
            let mut app = Studio::default();
            app.recent = Recent::read(dir.path().join("recent.json"));
            app
        };
        let mut app = start();
        let ctx = egui::Context::default();
        app.settings.seed = 154;
        app.settings.visuals.vhs = true;
        app.settings.mix.freeze.audio = false;
        app.settings.mix.speech[0] = false;
        let saved = app.settings;
        click(&ctx, &mut app, 317., 97.);
        press_label(&ctx, &mut app, "Сохранить текущие");
        app.presets.as_mut().unwrap().name = "Кассета".into();
        press_label(&ctx, &mut app, "Сохранить пресет");
        assert_eq!(app.presets.as_ref().unwrap().library.items.len(), 1);
        press_label(&ctx, &mut app, "Закрыть");
        drop(app);
        let mut app = start();
        app.settings = Settings::default();
        click(&ctx, &mut app, 317., 97.);
        press_label(&ctx, &mut app, "Оставить текущий Seed (42)");
        press_label(&ctx, &mut app, "Загрузить настройки");
        assert_eq!(app.settings, Settings { seed: 42, ..saved });
        assert!(app.presets.is_none() && app.work.is_none());
        click(&ctx, &mut app, 317., 97.);
        press_label(&ctx, &mut app, "Загрузить настройки");
        assert_eq!(app.settings, saved);
        click(&ctx, &mut app, 317., 97.);
        press_label(&ctx, &mut app, "Удалить");
        press_label(&ctx, &mut app, "Отмена");
        assert_eq!(app.presets.as_ref().unwrap().library.items.len(), 1);
        press_label(&ctx, &mut app, "Удалить");
        press_label(&ctx, &mut app, "Удалить пресет");
        assert!(app.presets.as_ref().unwrap().library.items.is_empty());
    }
}
