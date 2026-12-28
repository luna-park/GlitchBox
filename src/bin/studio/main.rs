#![cfg_attr(windows, windows_subsystem = "windows")]
mod audio;
mod cache;
mod edit;
mod effects;
mod export_range;
mod menu;
mod player;
mod presets;
mod progress;
mod project;
mod recent;
mod recovery;
mod seed;
mod selection;
#[cfg(test)]
mod tests;
mod welcome;
use anyhow::Result;
use eframe::egui::{self, Align2, Color32 as C, FontId, Rect, RichText, Sense, Ui, pos2, vec2};
use glitchbox::{Job, Settings};
use player::Clip;
use std::{path::PathBuf, sync::Arc, thread, time::Duration};

const APP_NAME: &str = "GlitchBox";
const BG: C = C::from_rgb(16, 18, 21);
const PANEL: C = C::from_rgb(28, 31, 36);
const CONTROL: C = C::from_rgb(45, 50, 58);
const LIME: C = C::from_rgb(197, 247, 91);
const MUTED: C = C::from_rgb(170, 178, 190);
const WHITE: C = C::from_rgb(243, 246, 249);
fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}
fn text(ui: &Ui, x: f32, y: f32, size: f32, color: C, s: impl AsRef<str>) {
    ui.painter().text(
        pos2(x, y),
        Align2::LEFT_CENTER,
        s.as_ref(),
        FontId::proportional(size),
        color,
    );
}
fn button(ui: &mut Ui, r: Rect, s: &str, active: bool, enabled: bool) -> bool {
    let (bg, fg) = if !enabled {
        (PANEL, MUTED)
    } else if active {
        (LIME, BG)
    } else {
        (CONTROL, WHITE)
    };
    ui.place(
        r,
        egui::Button::new(RichText::new(s).size(15.).color(fg))
            .fill(bg)
            .stroke(egui::Stroke::NONE)
            .corner_radius(7)
            .min_size(r.size())
            .sense(if enabled {
                Sense::click()
            } else {
                Sense::hover()
            }),
    )
    .clicked()
        && enabled
}
fn clock(t: f64) -> String {
    let ticks = (t * 100.).round() as u64;
    format!(
        "{:02}:{:02}.{:02}",
        ticks / 6000,
        ticks / 100 % 60,
        ticks % 100
    )
}

enum Done {
    Loaded(Box<Clip>),
    Project(Box<project::Opened>),
    Exported(PathBuf),
    Unchanged(Settings),
}
impl Done {
    fn loaded(c: Clip) -> Self {
        Self::Loaded(Box::new(c))
    }
}
struct Work {
    new_video: bool,
    token: Arc<Job>,
    handle: thread::JoinHandle<Result<Done>>,
}
struct Studio {
    logo: Option<egui::TextureHandle>,
    recent: recent::Recent,
    recovery: recovery::Recovery,
    pending: Option<menu::Action>,
    presets: Option<presets::Panel>,
    closing: bool,
    confirm_single: bool,
    document: Option<project::Document>,
    last_export: Option<String>,
    source: Option<PathBuf>,
    clip: Option<Clip>,
    // Outside edit mode this holds the source. In edit mode it holds the previous render.
    alternate: Option<Clip>,
    editor: Option<edit::Editor>,
    saved_edit: Option<(Settings, Option<std::ops::Range<usize>>)>,
    work: Option<Work>,
    settings: Settings,
    status: String,
}
// The editor labels changed in 1.0. Keep project, preset and CLI mode IDs stable.
const ALGORITHMS: [(char, char); 5] = [('A', 'D'), ('B', 'B'), ('C', 'C'), ('D', 'A'), ('E', 'E')];
fn algorithm_label(mode: char) -> char {
    ALGORITHMS
        .iter()
        .find(|(_, id)| *id == mode)
        .map_or(mode, |(label, _)| *label)
}

fn default_mix() -> Settings {
    let mut settings = Settings {
        random_freeze: true,
        effect: None,
        ..Default::default()
    };
    settings.mix.freeze = glitchbox::FreezeStyle::all();
    settings
}
impl Default for Studio {
    fn default() -> Self {
        Self {
            logo: None,
            recent: Default::default(),
            recovery: Default::default(),
            pending: None,
            presets: None,
            closing: false,
            confirm_single: false,
            document: None,
            last_export: None,
            source: None,
            clip: None,
            alternate: None,
            editor: None,
            saved_edit: None,
            work: None,
            settings: default_mix(),
            status: String::new(),
        }
    }
}
impl Drop for Studio {
    fn drop(&mut self) {
        if let Some(w) = self.work.take() {
            w.token.cancel();
            let _ = w.handle.join();
        }
    }
}
impl Studio {
    fn open(&mut self, file: PathBuf) {
        if self.work.is_some() {
            return;
        }
        if presets::is_preset(&file) {
            self.import_preset(&file);
            return;
        }
        if project::is_project(&file) {
            if let Err(e) = self.open_project(&file) {
                self.status = format!("Ошибка открытия: {e:#}")
            }
            return;
        }
        // Replace the current session only after the video has loaded.
        let token = Arc::new(Job::default());
        let job = token.clone();
        self.status = "Подготовка видео...".into();
        self.work = Some(Work {
            new_video: true,
            token,
            handle: thread::spawn(move || Clip::load_source(&job, &file, None).map(Done::loaded)),
        });
    }
    fn result_clip(&self) -> Option<&Clip> {
        self.clip
            .iter()
            .chain(&self.alternate)
            .find(|c| c.settings.is_some())
    }
    fn begin_edit(&mut self) {
        let Some(c) = &self.clip else { return };
        c.pause();
        let pos = c.source_position();
        let mut editor = edit::Editor::new(c, self.settings);
        if let Some((settings, range)) = self.saved_edit.clone() {
            editor.selection.settings = settings;
            editor.selection.range = range;
        }
        self.editor = Some(editor);
        if c.settings.is_some() {
            std::mem::swap(&mut self.clip, &mut self.alternate);
        }
        if let Some(src) = &mut self.clip {
            let _ = src.seek(pos);
        }
        self.status =
            "Воспроизводится исходник. Нажмите «Применить», чтобы увидеть результат.".into();
    }
    fn discard(&mut self) {
        if let Some(editor) = self.editor.take() {
            self.settings.visuals = editor.initial_visuals;
        }
        if let Some(c) = &self.clip {
            c.pause()
        }
        if self.alternate.is_some() {
            std::mem::swap(&mut self.clip, &mut self.alternate);
        }
        self.status = "Правки отменены".into();
    }
    fn start(&mut self, render: bool) {
        let Some(c) = &self.clip else { return };
        if self.work.is_some() {
            return;
        }
        let src = c.source.clone();
        if !render {
            if let Some(mut original) = self.alternate.take() {
                c.pause();
                if let Err(e) = original.seek(0.) {
                    self.status = format!("{e:#}");
                    self.alternate = Some(original);
                    return;
                }
                self.clip = Some(original);
                self.saved_edit = None;
                self.status = "Исходник готов. Настройте эффект и нажмите «Создать эффект».".into();
            }
            return;
        }
        let reusable = self.editor.is_none()
            && c.automatic
            && c.settings
                .is_some_and(|old| old.visuals == self.settings.visuals)
            && c.file.is_file();
        if reusable && c.settings == Some(self.settings) {
            self.status = match src.check_analysis() {
                Ok(()) => {
                    "Этот вариант уже готов. Измените Seed или настройки для нового монтажа.".into()
                }
                Err(e) => format!("{e:#}"),
            };
            return;
        }
        c.pause();
        let token = Arc::new(Job::default());
        let job = token.clone();
        let previous = reusable.then(|| c.events.clone());
        let opts = self.settings;
        let edits = self.editor.as_ref().map(edit::Editor::blocks);
        self.status = if edits.is_some() {
            "Применение правок..."
        } else {
            "Анализ речи и монтаж..."
        }
        .into();
        self.work = Some(Work {
            new_video: false,
            token,
            handle: thread::spawn(move || {
                let plan = src.plan(&job, opts, edits.as_deref())?;
                if previous.as_deref() == Some(plan.events()) {
                    return Ok(Done::Unchanged(opts));
                }
                Clip::prepare(&job, plan).map(Done::loaded)
            }),
        });
    }
    fn export(&mut self, path: PathBuf) {
        let Some(clip) = &self.clip else { return };
        clip.pause();
        let Some(source) = &self.source else { return };
        let previous = match player::ExistingMp4::selected(&path, source) {
            Ok(previous) => previous,
            Err(error) => {
                self.status = format!("{}: {error:#}", path.display());
                return;
            }
        };
        let src = clip.file.clone();
        let range = clip
            .region()
            .map(|r| clip.times[r.start]..clip.times[r.end]);
        let token = Arc::new(Job::default());
        let job = token.clone();
        self.status = "Экспорт MP4...".into();
        self.work = Some(Work {
            new_video: false,
            token,
            handle: thread::spawn(move || {
                if let Some(r) = range {
                    player::export_region(&job, &src, &path, r, previous)?
                } else {
                    player::export(&job, &src, &path, previous)?
                }
                Ok(Done::Exported(path))
            }),
        });
    }
    fn finish(&mut self) {
        if !self.work.as_ref().is_some_and(|w| w.handle.is_finished()) {
            return;
        }
        let work = self.work.take().unwrap();
        let result = work
            .handle
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("Обработка прервана")));
        if work.token.cancelled() && !matches!(result, Ok(Done::Exported(_))) {
            self.status = "Отменено".into();
            return;
        }
        match result {
            Ok(Done::Unchanged(settings)) => {
                if let Some(c) = &mut self.clip {
                    c.settings = Some(settings);
                    self.status = "Настройки обновлены. Монтаж остался прежним.".into();
                }
            }
            Ok(Done::Exported(path)) => {
                self.status = format!("Сохранено: {}", path.display());
                self.remember_export(&path);
            }
            Ok(Done::Project(opened)) => {
                self.recovery.clear();
                opened.install(self);
            }
            Ok(Done::Loaded(c)) => {
                let mut c = *c;
                if work.new_video {
                    self.recovery.clear();
                }
                // During manual edits the previous result lives in alternate.
                if c.settings.is_some()
                    && let Some(previous) = self.result_clip()
                    && previous.times.len() == c.times.len()
                    && previous
                        .events
                        .iter()
                        .map(glitchbox::manual::Block::from)
                        .eq(c.events.iter().map(glitchbox::manual::Block::from))
                {
                    c.marks.bounds = previous.marks.bounds;
                }
                self.saved_edit = if c.settings.is_some() {
                    self.editor
                        .as_ref()
                        .map(|e| (e.selection.settings, e.selection.range.clone()))
                } else {
                    None
                };
                if c.settings.is_none() {
                    if work.new_video {
                        self.document = None;
                        self.last_export = None;
                    }
                    self.source = Some(c.file.clone());
                    self.editor = None;
                    self.alternate = None;
                } else if self
                    .clip
                    .as_ref()
                    .is_some_and(|prev| prev.settings.is_none())
                {
                    self.alternate = self.clip.take();
                }
                let manual = self.editor.take().is_some();
                if manual && let Some(src) = &self.alternate {
                    let pos = c.output_position(src.pos);
                    c.pos = (pos - 0.5).max(0.).min(c.duration);
                }
                self.status = match c.settings {
                    None => "Исходник готов. Настройте эффект и нажмите «Создать эффект».".into(),
                    Some(_) if manual => {
                        format!("Ручной монтаж   /   Эффектов: {}", c.events.len())
                    }
                    Some(s) if s.effect.is_none() => {
                        let pauses = c
                            .events
                            .iter()
                            .filter(|e| matches!(e.effect, glitchbox::Effect::Insert(_)))
                            .count();
                        format!(
                            "Mix   /   На речи: {}   /   В паузах: {}   /   Seed {}",
                            c.events.len() - pauses,
                            pauses,
                            s.seed
                        )
                    }
                    Some(s) if matches!(s.effect, Some(glitchbox::Effect::Insert(_))) => {
                        if c.events.is_empty() {
                            "Нет подходящих пауз или фрагментов. Проверьте расстояние и вероятность.".into()
                        } else {
                            format!(
                                "Random Insert   /   Вставок: {}   /   Seed {}",
                                c.events.len(),
                                s.seed
                            )
                        }
                    }
                    Some(_) if c.events.is_empty() => {
                        "Подходящие фрагменты не найдены. Попробуйте другой алгоритм.".into()
                    }
                    Some(s) => format!(
                        "Вариант {}   /   Эффектов: {}   /   Seed {}",
                        algorithm_label(s.mode),
                        c.events.len(),
                        s.seed
                    ),
                };
                self.clip = Some(c);
            }
            Err(e) => {
                self.status = format!("{e:#}");
            }
        }
    }
    fn controls(&mut self, ui: &mut Ui, x: f32, h: f32) {
        let s = &mut self.settings;
        effects::settings(ui, x, s);
        if s.only_inserts() {
            effects::insert_panel(ui, x, s)
        } else {
            text(ui, x, 153., 14., MUTED, "Алгоритм");
            for (i, (label, key)) in ALGORITHMS.into_iter().enumerate() {
                if button(
                    ui,
                    rect(x + i as f32 * 54., 171., 46., 34.),
                    &label.to_string(),
                    key == s.mode,
                    true,
                ) {
                    s.mode = key
                }
            }
            text(
                ui,
                x,
                224.,
                14.,
                WHITE,
                match s.mode {
                    'A' => "Паузы в речи",
                    'B' => "Смена визем",
                    'C' => "Виземы и движение губ",
                    'D' => "Речь, артикуляция и громкость",
                    _ => "Случайные позиции",
                },
            );
            text(ui, x, 264., 14., MUTED, "Интервал поиска");
            ui.place(
                rect(x, 281., 258., 28.),
                egui::Slider::new(&mut s.interval, 2..=12).suffix(" с"),
            );
            text(
                ui,
                x,
                331.,
                14.,
                MUTED,
                match s.effect {
                    Some(glitchbox::Effect::Reverse) => "Циклы назад и вперёд",
                    Some(glitchbox::Effect::Freeze) => "Длительность / число отрезков",
                    _ => "Интенсивность / повторы",
                },
            );
            for n in 0..=5 {
                let name = if n == 0 {
                    "Авто".into()
                } else {
                    n.to_string()
                };
                if button(
                    ui,
                    rect(
                        x + if n == 0 {
                            0.
                        } else {
                            65. + (n - 1) as f32 * 40.
                        },
                        349.,
                        if n == 0 { 60. } else { 35. },
                        32.,
                    ),
                    &name,
                    n == s.copies,
                    true,
                ) {
                    s.copies = n;
                }
            }
            if s.effect == Some(glitchbox::Effect::Micro) {
                text(ui, x, 409., 14., MUTED, "Длина зависит от частоты кадров");
                for n in 1..=2 {
                    if button(
                        ui,
                        rect(x + 135. * (n - 1) as f32, 427., 127., 32.),
                        if n == 1 { "1 кадр" } else { "2 кадра" },
                        s.micro_frames == n,
                        true,
                    ) {
                        s.micro_frames = n
                    }
                }
            } else {
                text(ui, x, 409., 14., MUTED, "Длина фрагмента");
                if button(ui, rect(x, 427., 60., 32.), "Авто", s.millis == 0, true) {
                    s.millis = if s.millis == 0 { 160 } else { 0 }
                }
                let mut ms = if s.millis == 0 { 160 } else { s.millis };
                if ui
                    .place(
                        rect(x + 68., 428., 196., 30.),
                        egui::Slider::new(&mut ms, 80..=250).suffix(" мс"),
                    )
                    .changed()
                {
                    s.millis = ms
                }
            }
        }
        seed::field(ui, x, 473., &mut s.seed);
        if button(ui, rect(x + 182., 473., 80., 30.), "Сбросить", false, true) {
            *s = if s.effect.is_none() {
                default_mix()
            } else {
                Settings::default()
            };
        }
        if button(
            ui,
            rect(x, h - 93., 262., 48.),
            "Создать эффект",
            true,
            self.source.is_some() && s.can_generate(),
        ) {
            self.start(true)
        }
    }
    fn active_job(&self) -> Option<&Job> {
        self.work
            .as_ref()
            .map(|w| w.token.as_ref())
            .or_else(|| self.editor.as_ref()?.selection.active_job())
    }
    fn preview(&mut self, ui: &mut Ui, w: f32, h: f32) -> Result<()> {
        let rendered =
            self.editor.is_none() && self.clip.as_ref().is_some_and(|c| c.settings.is_some());
        let view = rect(20., 118., w, h - 314. - if rendered { 38. } else { 0. });
        ui.painter().rect_filled(view, 10, C::BLACK);
        if let Some(job) = self.active_job() {
            progress::show(ui, view, job);
            return Ok(());
        }
        let Some(c) = self.clip.as_mut() else {
            self.welcome(ui, rect(20., 118., w, h - 182.));
            return Ok(());
        };
        c.tick();
        if rendered && ui.is_enabled() && !ui.ctx().egui_wants_keyboard_input() {
            let step = ui.input(|i| {
                i.key_pressed(egui::Key::ArrowRight) as isize
                    - i.key_pressed(egui::Key::ArrowLeft) as isize
            });
            if step != 0 {
                c.pause();
                let i = c
                    .frame_index()
                    .saturating_add_signed(step)
                    .min(c.times.len() - 2);
                c.seek(c.times[i])?;
            }
        }
        let tex = c.frame(ui.ctx())?;
        let size = tex.size_vec2();
        let dest = Rect::from_center_size(
            view.center(),
            size * (view.width() / size.x).min(view.height() / size.y),
        );
        ui.painter().image(
            tex.id(),
            dest,
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            WHITE,
        );
        let track = rect(20., h - 182., w, 66.);
        ui.painter().rect_filled(track, 8, PANEL);
        let peak = c.levels.iter().copied().fold(0.001f32, f32::max);
        for x in (0..w as usize).step_by(4) {
            let index = (x as f32 / w * c.levels.len() as f32) as usize;
            let height = 25. * (c.levels[index] / peak).sqrt() + 1.;
            ui.painter().rect_filled(
                rect(
                    track.left() + x as f32,
                    track.center().y - height,
                    2.,
                    height * 2.,
                ),
                1,
                MUTED,
            );
        }
        if self.editor.is_none() {
            if rendered {
                c.range_controls(ui, track);
            }
            let sx = |t: f64| track.left() + w * (t / c.duration) as f32;
            for e in c.events.iter() {
                let length = e.display_seconds();
                ui.painter().rect_filled(
                    rect(
                        sx(e.first_insert_s),
                        track.top(),
                        (length / c.duration * w as f64).max(3.) as f32,
                        track.height(),
                    ),
                    2,
                    effects::color(e.effect).gamma_multiply(0.8),
                );
            }
            if let Some(r) = c.region() {
                let left = sx(c.times[r.start]);
                let right = sx(c.times[r.end]);
                for (x, width) in [
                    (track.left(), left - track.left()),
                    (right, track.right() - right),
                ] {
                    ui.painter().rect_filled(
                        rect(x, track.top(), width, track.height()),
                        0,
                        C::from_black_alpha(170),
                    );
                }
                for x in [left, right] {
                    ui.painter()
                        .rect_filled(rect(x, track.top(), 2., track.height()), 0, LIME);
                }
            }
            ui.painter()
                .rect_filled(rect(sx(c.pos), track.top(), 2., track.height()), 0, WHITE);
            c.seek_bar(ui, track)?;
        } else if let Some(editor) = &mut self.editor
            && self.work.is_none()
        {
            editor.track(ui, track, c)?;
            let pos = track.left() + w * (c.pos / c.duration) as f32;
            ui.painter()
                .rect_filled(rect(pos, track.top(), 2., track.height()), 0, WHITE);
        }
        let y = h - 100.;
        if button(
            ui,
            rect(20., y, 100., 38.),
            if c.playing() {
                "Пауза"
            } else {
                "Смотреть"
            },
            true,
            true,
        ) || (ui.is_enabled()
            && !ui.ctx().egui_wants_keyboard_input()
            && ui.input(|i| i.key_pressed(egui::Key::Space)))
        {
            c.toggle()?
        }
        if button(ui, rect(128., y, 98., 38.), "В начало", false, true) {
            c.seek(0.)?
        }
        text(
            ui,
            243.,
            y + 18.,
            15.,
            WHITE,
            format!("{}  /  {}", clock(c.pos), clock(c.duration)),
        );
        if let Some(editor) = &mut self.editor {
            if self.work.is_none() {
                editor.selection.transport(ui, w, y);
            }
            return Ok(());
        }
        let original = c.settings.is_none();
        if button(
            ui,
            rect(w - 102., y, 122., 38.),
            if original {
                "Исходник"
            } else {
                "К исходнику"
            },
            false,
            !original && self.work.is_none(),
        ) {
            self.start(false)
        }
        Ok(())
    }
}

impl eframe::App for Studio {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.draw(ui)
    }
}
impl Studio {
    fn draw(&mut self, ui: &mut Ui) {
        self.finish();
        let size = ui.available_size();
        let (w, h) = (size.x, size.y);
        let idle = self.work.is_none() && self.editor.is_none();
        ui.painter().rect_filled(ui.max_rect(), 0, BG);
        let logo = self.logo.get_or_insert_with(|| {
            let pixels = app_icon(48);
            ui.ctx().load_texture(
                "tv",
                egui::ColorImage::from_rgba_unmultiplied([48, 48], &pixels.rgba),
                egui::TextureOptions::LINEAR,
            )
        });
        ui.painter().image(
            logo.id(),
            rect(14., 14., 48., 48.),
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            WHITE,
        );
        text(ui, 70., 27., 21., WHITE, APP_NAME);
        text(ui, 70., 53., 14., LIME, "luna-park discoteque");
        if self.presets.is_some() || self.confirm_single {
            ui.disable();
        }
        self.project_bar(ui, w);
        if self.pending.is_some() {
            ui.disable();
        }
        let processing = self.active_job().is_some();
        if !processing {
            if button(
                ui,
                rect(264., 82., 126., 30.),
                "Пресеты",
                false,
                idle && self.pending.is_none(),
            ) {
                self.open_presets();
            }
            effects::visuals(ui, &mut self.settings.visuals);
            let v = self.settings.visuals;
            if v.count() > 0 {
                let scope = if v.whole {
                    "Весь ролик"
                } else {
                    "Только блоки"
                };
                let strength = if v.strong { " / усилено" } else { "" };
                if w >= 1080. {
                    text(ui, 402., 97., 14., LIME, format!("{scope}{strength}"));
                }
            }
            let action = match self.clip.as_ref().map(|c| c.settings) {
                Some(Some(old))
                    if old != self.settings && Settings { visuals: v, ..old } == self.settings =>
                {
                    Some("Обновить картинку")
                }
                Some(None) if v.count() > 0 && v.whole && self.editor.is_none() => {
                    Some("Без повторов")
                }
                _ => None,
            };
            if let Some(label) = action
                && button(ui, rect(w - 500., 82., 162., 30.), label, true, true)
            {
                self.begin_edit();
                self.start(true);
            }
        }
        let ready = self.clip.as_ref().and_then(|c| c.settings);
        let stale = ready.is_some_and(|s| s != self.settings);
        let available = self
            .clip
            .as_ref()
            .is_some_and(|c| c.settings.is_none() || self.alternate.is_some());
        if button(
            ui,
            rect(w - 433., 18., 104., 40.),
            if stale {
                "Вернуть"
            } else {
                "Монтаж"
            },
            self.editor.is_some(),
            available && idle && self.work.is_none(),
        ) {
            if let Some(settings) = ready.filter(|_| stale) {
                self.settings = settings;
                self.status = "Возвращены настройки показанного результата".into();
            } else {
                self.begin_edit();
            }
        }
        if button(
            ui,
            rect(w - 166., 18., 146., 40.),
            if self.clip.as_ref().is_some_and(|c| c.region().is_some()) {
                "Экспорт участка"
            } else {
                "Экспорт MP4"
            },
            true,
            ready.is_some()
                && !stale
                && idle
                && self.work.is_none()
                && self.clip.as_ref().is_some_and(|c| c.marks.error.is_none()),
        ) {
            self.request_export();
        }
        ui.painter()
            .rect_filled(rect(w - 320., 82., 300., h - 108.), 12, PANEL);
        if let Some(work) = &self.work {
            text(ui, w - 301., 120., 18., WHITE, "Обработка");
            text(
                ui,
                w - 301.,
                157.,
                14.,
                MUTED,
                "Индикатор показывает прогресс",
            );
            text(ui, w - 301., 177., 14., MUTED, "текущего этапа.");
            if button(
                ui,
                rect(w - 301., h - 93., 262., 48.),
                "Отменить",
                false,
                true,
            ) {
                work.token.cancel();
                self.status = "Остановка...".into();
            }
        } else if let (Some(editor), Some(c)) = (&mut self.editor, &mut self.clip) {
            match editor.panel(ui, w - 301., h, c) {
                edit::Action::Apply => self.start(true),
                edit::Action::Discard => self.discard(),
                edit::Action::Wait => {}
            }
        } else {
            self.controls(ui, w - 301., h);
        }
        // Panel actions can start or finish a job after the toolbar was drawn.
        if processing != self.active_job().is_some() {
            ui.ctx().request_discard("progress visibility changed");
        }
        if let Err(e) = self.preview(ui, w - 358., h) {
            self.status = format!("{e:#}")
        }
        self.autosave(ui.ctx());
        let status = if self.editor.as_ref().is_some_and(|e| e.selection.busy()) {
            ""
        } else if idle && !self.settings.can_generate() {
            "Выберите хотя бы один эффект в меню «Состав»."
        } else if stale && idle {
            if ready.is_some_and(|old| {
                Settings {
                    visuals: self.settings.visuals,
                    ..old
                } == self.settings
            }) {
                "Нажмите «Обновить картинку», чтобы сохранить текущий монтаж, или «Вернуть» для отмены."
            } else {
                "Показан прежний результат. Нажмите «Создать эффект» или «Вернуть»."
            }
        } else {
            &self.status
        };
        let line = status.lines().next().unwrap_or("");
        ui.painter()
            .with_clip_rect(rect(20., h - 48., w - 360., 40.))
            .text(
                pos2(20., h - 29.),
                Align2::LEFT_CENTER,
                line,
                FontId::proportional(14.),
                MUTED,
            );
        ui.interact(
            rect(20., h - 48., w - 360., 40.),
            ui.id().with("status"),
            Sense::hover(),
        )
        .on_hover_text(status);
        self.show_presets(ui.ctx());
        self.confirm_one_frame(ui.ctx());
        if self.work.is_none() && self.clip.as_ref().is_some_and(Clip::playing) {
            ui.ctx().request_repaint_after(Duration::from_millis(12));
        }
    }
}
fn app_icon(size: u32) -> egui::IconData {
    let pixels = image::load_from_memory(include_bytes!("../../../assets/brand/tv.png"))
        .expect("embedded TV icon")
        .resize_exact(size, size, image::imageops::FilterType::Lanczos3)
        .into_rgba8();
    egui::IconData {
        width: size,
        height: size,
        rgba: pixels.into_raw(),
    }
}

fn main() -> eframe::Result {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(app_icon(32))
            .with_title(format!("{APP_NAME} v{}", env!("CARGO_PKG_VERSION")))
            .with_inner_size([1160., 740.])
            .with_min_inner_size([930., 630.])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        APP_NAME,
        opts,
        Box::new(|cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            let mut app = Studio::default();
            app.recent = recent::Recent::load();
            app.setup_recovery();
            if let Some(p) = std::env::args_os().nth(1) {
                app.open(p.into())
            }
            Ok(Box::new(app))
        }),
    )
}
