use super::{CONTROL, LIME, Ui, WHITE, egui, rect};
use egui::{Color32 as C, RichText};
use glitchbox::{Effect, Settings};

pub fn color(effect: Effect) -> C {
    match effect {
        Effect::Stutter => LIME,
        Effect::Insert(_) => C::from_rgb(255, 123, 136),
        Effect::Micro => C::from_rgb(255, 191, 91),
        Effect::Freeze => C::from_rgb(94, 210, 255),
        Effect::Reverse => C::from_rgb(227, 151, 255),
    }
}
fn label(effect: Option<Effect>, frames: usize) -> &'static str {
    match effect {
        None => "Mix / все эффекты",
        Some(Effect::Micro) if frames == 1 => "Micro Stutter / 1 кадр",
        Some(Effect::Micro) => "Micro Stutter / 2 кадра",
        Some(other) => other.label(),
    }
}
pub fn choose(
    ui: &mut Ui,
    x: f32,
    current: Option<Effect>,
    frames: usize,
    mix: bool,
) -> Option<(Option<Effect>, usize)> {
    let width = if current.is_none() || current == Some(Effect::Freeze) {
        156.
    } else {
        262.
    };
    let caption = if current.is_none() {
        "Mix"
    } else {
        label(current, frames)
    };
    let button = egui::Button::new(
        RichText::new(format!("{caption}  ⏷"))
            .size(16.)
            .color(current.map_or(WHITE, color)),
    )
    .fill(CONTROL)
    .corner_radius(7)
    .min_size(egui::vec2(width, 36.));
    let response = ui.place(rect(x, 94., width, 36.), button);
    let mut choice = None;
    egui::Popup::menu(&response).show(|ui| {
        ui.set_min_width(242.);
        for (kind, len, desc) in [
            (None, frames, "Эффекты на речи и вставки в паузах"),
            (Some(Effect::Stutter), frames, "Повтор картинки и звука"),
            (Some(Effect::Micro), 1, "Дребезжание одного кадра со звуком"),
            (
                Some(Effect::Micro),
                2,
                "Быстрый повтор двух кадров со звуком",
            ),
            (
                Some(Effect::Freeze),
                frames,
                "Стоп-кадр с настраиваемыми движением и звуком",
            ),
            (
                Some(Effect::Reverse),
                frames,
                "Видео и звук назад, затем вперёд",
            ),
            (
                Some(Effect::Insert(Default::default())),
                frames,
                "Другой фрагмент видео внутри паузы",
            ),
        ] {
            if !mix && (kind.is_none() || matches!(kind, Some(Effect::Insert(_)))) {
                continue;
            }
            let name = label(kind, len);
            let text = RichText::new(name)
                .color(kind.map_or(WHITE, color))
                .size(15.);
            if ui
                .selectable_label(name == label(current, frames), text)
                .on_hover_text(desc)
                .clicked()
            {
                choice = Some((kind, len));
                ui.close();
            }
        }
    });
    choice
}

pub fn settings(ui: &mut Ui, x: f32, s: &mut Settings) {
    if let Some((effect, frames)) = choose(ui, x, s.effect, s.micro_frames, true) {
        s.effect = effect;
        s.micro_frames = frames;
    }
    if s.effect == Some(Effect::Freeze) {
        freeze_button(ui, x, &mut s.freeze, None, Some(&mut s.random_freeze));
    }
    if s.effect.is_none() {
        let title = format!("Состав {}/5", s.mix.count());
        let response = ui.place(
            rect(x + 162., 94., 100., 36.),
            egui::Button::new(RichText::new(title).size(14.).color(LIME))
                .fill(CONTROL)
                .corner_radius(7)
                .min_size(egui::vec2(100., 36.)),
        );
        egui::Popup::menu(&response)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_min_width(260.);
                mix_controls(ui, s);
            });
    }
}
fn check(ui: &mut Ui, flag: &mut bool, caption: &str, only: bool) {
    ui.add_enabled(!only || !*flag, egui::Checkbox::new(flag, caption));
}
fn mix_controls(ui: &mut Ui, s: &mut Settings) {
    ui.horizontal(|ui| {
        ui.strong("На речи");
        if ui.button("Включить все 5").clicked() {
            s.mix.speech.fill(true);
            s.mix.random_insert = true;
        }
    });
    for (i, effect) in Effect::ALL.into_iter().enumerate() {
        ui.horizontal(|ui| {
            ui.checkbox(&mut s.mix.speech[i], effect.label());
            if effect == Effect::Micro && s.mix.speech[i] {
                ui.selectable_value(&mut s.micro_frames, 1, "1 кадр");
                ui.selectable_value(&mut s.micro_frames, 2, "2 кадра");
            }
        });
        if effect == Effect::Freeze && s.mix.speech[i] {
            egui::CollapsingHeader::new(format!("Стиль Freeze ({}/6)", s.mix.freeze.count()))
                .id_salt("mix-freeze")
                .show(ui, |ui| {
                    freeze_controls(ui, &mut s.mix.freeze, None, Some(&mut s.random_freeze))
                });
        }
    }
    ui.separator();
    ui.strong("В паузах");
    ui.checkbox(&mut s.mix.random_insert, "Random Insert");
    if !s.can_generate() {
        ui.colored_label(LIME, "Выберите хотя бы один эффект");
    }
    if s.mix.random_insert {
        let o = &mut s.insert;
        ui.horizontal(|ui| {
            ui.label("Вероятность");
            ui.add(egui::Slider::new(&mut o.probability, 0..=100).suffix("%"));
        });
        ui.horizontal(|ui| {
            ui.label("Длина");
            ui.add(
                egui::DragValue::new(&mut o.duration_ms)
                    .range(80..=600)
                    .suffix(" мс"),
            );
            ui.label("Отступ");
            ui.add(
                egui::DragValue::new(&mut o.gap_ms)
                    .range(0..=60000)
                    .speed(50.)
                    .suffix(" мс"),
            );
        });
        ui.horizontal(|ui| {
            ui.checkbox(&mut o.sound, "Со звуком");
            ui.checkbox(&mut o.extend, "Удлинить паузу");
        });
        ui.collapsing("Режимы Random Insert", |ui| {
            egui::Grid::new("insert-modes")
                .num_columns(2)
                .show(ui, |ui| {
                    for (i, kind) in Kind::ALL.into_iter().enumerate() {
                        let single = o.allowed.iter().filter(|&&b| b).count() == 1;
                        check(ui, &mut o.allowed[i], kind.name(), single);
                        if i % 2 == 1 {
                            ui.end_row()
                        }
                    }
                });
        });
    }
    if ui.button("Готово").clicked() {
        ui.close()
    }
}
use super::{MUTED, button, text};
use glitchbox::insert::{Kind, Options};
pub fn modes(ui: &mut Ui, x: f32, y: f32, o: &mut Options) {
    for (i, kind) in Kind::ALL.into_iter().enumerate() {
        let caption = match kind {
            Kind::MicroFreeze => "µ Freeze",
            _ => kind.name(),
        };
        let line = i / 3;
        let col = i % 3;
        if button(
            ui,
            rect(x + col as f32 * 89., y + line as f32 * 33., 84., 29.),
            caption,
            o.allowed[i],
            true,
        ) {
            let only = o.allowed.iter().filter(|&&b| b).count() == 1;
            if o.allowed.iter().all(|&b| b) {
                o.allowed.fill(false);
                o.allowed[i] = true;
            } else if !only || !o.allowed[i] {
                o.allowed[i] = !o.allowed[i];
            }
        }
    }
    if button(
        ui,
        rect(x + 89., y + 66., 173., 29.),
        "Mix / все",
        o.allowed.iter().all(|&b| b),
        true,
    ) {
        o.allowed.fill(true)
    }
}
pub fn insert_panel(ui: &mut Ui, x: f32, s: &mut Settings) {
    let o = &mut s.insert;
    text(ui, x, 148., 14., MUTED, "Режимы вставки в паузу");
    modes(ui, x, 162., o);
    for (i, (caption, n, range, suffix)) in [
        ("Длина", &mut o.duration_ms, 80..=600, " мс"),
        ("Вероятность", &mut o.probability, 0..=100, "%"),
        ("Расстояние", &mut o.gap_ms, 0..=60000, " мс"),
    ]
    .into_iter()
    .enumerate()
    {
        let y = 271. + i as f32 * 38.;
        text(ui, x, y + 14., 14., WHITE, caption);
        ui.place(
            rect(x + 96., y, 166., 29.),
            egui::Slider::new(n, range).suffix(suffix),
        );
    }
    if button(
        ui,
        rect(x, 388., 126., 32.),
        if o.sound {
            "Со звуком"
        } else {
            "Без звука"
        },
        o.sound,
        true,
    ) {
        o.sound = !o.sound;
    }
    if button(
        ui,
        rect(x + 132., 388., 130., 32.),
        if o.extend {
            "Удлинить"
        } else {
            "Внутри паузы"
        },
        o.extend,
        true,
    ) {
        o.extend = !o.extend;
    }
    text(
        ui,
        x,
        443.,
        13.,
        MUTED,
        if o.extend {
            "Пауза станет длиннее"
        } else {
            "Длина видео не изменится"
        },
    );
}
use glitchbox::FreezeStyle;
pub fn freeze_button(
    ui: &mut Ui,
    x: f32,
    style: &mut FreezeStyle,
    frames: Option<usize>,
    random: Option<&mut bool>,
) {
    let caption = format!("Стиль {}/6", style.count());
    let r = ui.place(
        rect(x + 162., 94., 100., 36.),
        egui::Button::new(
            RichText::new(caption)
                .size(14.)
                .color(color(Effect::Freeze)),
        )
        .fill(CONTROL)
        .corner_radius(7)
        .min_size(egui::vec2(100., 36.)),
    );
    egui::Popup::menu(&r)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_min_width(230.);
            freeze_controls(ui, style, frames, random);
            if ui.button("Готово").clicked() {
                ui.close()
            }
        });
}
fn freeze_controls(
    ui: &mut Ui,
    style: &mut FreezeStyle,
    frames: Option<usize>,
    random: Option<&mut bool>,
) {
    ui.horizontal(|ui| {
        if ui
            .button("Classic")
            .on_hover_text("Неподвижный кадр и тишина")
            .clicked()
        {
            *style = FreezeStyle::default();
        }
        if ui
            .button("Сбой сигнала")
            .on_hover_text("Jitter + Glitch + Audio")
            .clicked()
        {
            *style = FreezeStyle::signal();
        }
    });
    ui.separator();
    if let Some(flag) = random {
        ui.checkbox(flag,"Случайные сочетания").on_hover_text("Seed задаёт один или два визуальных стиля. Настройка Audio действует на все остановки.");
        ui.separator();
    }
    ui.checkbox(&mut style.jitter, "Jitter / дрожание");
    ui.checkbox(&mut style.ping_pong, "Loop / туда и обратно")
        .on_hover_text("Последние три кадра двигаются туда и обратно. Звук включается отдельно.");
    if style.ping_pong && frames.is_some_and(|n| n < 3) {
        ui.colored_label(LIME, "Для Loop нужно минимум 3 кадра");
    }
    ui.checkbox(&mut style.zoom, "Zoom / приближение");
    ui.checkbox(&mut style.glitch, "Glitch / сдвиг полос и RGB");
    ui.checkbox(&mut style.datamosh, "Datamosh / перенос движения")
        .on_hover_text(
            "Тот же Datamosh, что в визуальных эффектах. Действует только на этот Freeze.",
        );
    ui.separator();
    ui.checkbox(&mut style.audio, "Audio / петля голоса")
        .on_hover_text("Повтор звучного отрезка до 32 мс. Случайные сочетания не меняют звук.");
}

pub fn visuals(ui: &mut Ui, v: &mut glitchbox::Visuals) {
    let label = format!("Визуальные эффекты  {} / 4  ⏷", v.count());
    let response = ui.place(
        rect(20., 82., 235., 30.),
        egui::Button::new(RichText::new(label).size(15.).color(if v.count() > 0 {
            LIME
        } else {
            WHITE
        }))
        .fill(CONTROL)
        .min_size(egui::vec2(235., 30.)),
    );
    egui::Popup::menu(&response)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_min_width(268.);
            for (flag, name, hint) in [
                (&mut v.rgb, "RGB Split", "Сдвиг красного и синего каналов"),
                (
                    &mut v.vhs,
                    "VHS",
                    "Цветовые помехи, зерно и строки развёртки",
                ),
                (
                    &mut v.datamosh,
                    "Datamosh",
                    "Повтор движения P-кадров растягивает фрагменты предыдущего изображения",
                ),
                (
                    &mut v.digital,
                    "Цифровые помехи",
                    "Движущиеся полосы со сдвигом изображения",
                ),
            ] {
                ui.checkbox(flag, name).on_hover_text(hint);
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.selectable_value(&mut v.whole, false, "Только блоки");
                ui.selectable_value(&mut v.whole, true, "Весь ролик");
            });
            ui.checkbox(&mut v.strong, "Усилить")
                .on_hover_text("Усиливает также Datamosh в стилях Freeze");
            if ui.button("Сбросить визуальные эффекты").clicked() {
                *v = Default::default();
            }
        });
}
