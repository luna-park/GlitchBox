use super::{CONTROL, LIME, Ui, WHITE, egui, rect};
use egui::{Color32 as C, RichText};
use max_headroom_effect::{Effect, Settings};

pub fn color(effect: Effect) -> C {
    match effect {
        Effect::Stutter => LIME,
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
    let caption = label(current, frames);
    let button = egui::Button::new(
        RichText::new(format!("{caption}  ⏷"))
            .size(16.)
            .color(current.map_or(WHITE, color)),
    )
    .fill(CONTROL)
    .corner_radius(7)
    .min_size(egui::vec2(262., 36.));
    let response = ui.place(rect(x, 94., 262., 36.), button);
    let mut choice = None;
    egui::Popup::menu(&response).show(|ui| {
        ui.set_min_width(242.);
        for (kind, len, desc) in [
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
                "Удержание последнего кадра с тишиной",
            ),
            (
                Some(Effect::Reverse),
                frames,
                "Видео и звук назад, затем вперёд",
            ),
            (None, frames, "Все четыре эффекта в порядке, заданном Seed"),
        ] {
            if !mix && kind.is_none() {
                continue;
            }
            let name = label(kind, len);
            let text = RichText::new(name)
                .color(kind.map_or(WHITE, color))
                .size(15.);
            if ui
                .selectable_label(name == caption, text)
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
}
