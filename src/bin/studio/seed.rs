use super::{CONTROL, LIME, MUTED, Ui, button, egui, rect, text};
use std::cell::Cell;

// Keep the text-to-seed mapping stable across platforms and Rust versions.
// The bool distinguishes a numeric input from text converted by FNV-1a.
fn parse(input: &str) -> Option<(u32, bool)> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }
    if s.bytes().all(|b| b.is_ascii_digit())
        && let Ok(value) = s.parse::<u32>()
    {
        return Some((value, false));
    }
    let seed = s.bytes().fold(0x811c9dc5u32, |hash, b| {
        (hash ^ u32::from(b)).wrapping_mul(0x01000193)
    });
    Some((seed, true))
}

fn roll(current: u64) -> u64 {
    let value = u64::from(fastrand::u32(..u32::MAX));
    if value >= current { value + 1 } else { value }
}

pub(super) fn field(ui: &mut Ui, x: f32, y: f32, seed: &mut u64) -> bool {
    let before = *seed;
    text(ui, x, y + 15., 14., MUTED, "Seed");
    let converted = Cell::new(false);
    let response = ui.place(
        rect(x + 38., y, 99., 30.),
        egui::DragValue::new(seed)
            .range(0..=u32::MAX as u64)
            .clamp_existing_to_range(false)
            .update_while_editing(false)
            .custom_parser(|s| {
                let (value, from_text) = parse(s)?;
                converted.set(from_text);
                Some(f64::from(value))
            }),
    );
    let id = response.id.with("text-seed");
    let now = ui.input(|i| i.time);
    if converted.get() {
        ui.data_mut(|d| d.insert_temp(id, now + 2.0));
    } else if response.gained_focus() || before != *seed {
        ui.data_mut(|d| d.remove::<f64>(id));
    }
    if let Some(until) = ui.data(|d| d.get_temp::<f64>(id))
        && until > now
    {
        egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), id, response.rect).show(|ui| {
            ui.label(format!("Seed из текста: {seed}"));
        });
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(until - now));
    } else {
        response.on_hover_text("Введите число от 0 до 4294967295 или текст и нажмите Enter. Одинаковый текст даёт одинаковый Seed.");
    }
    let area = rect(x + 142., y, 34., 30.);
    let dice = ui
        .place(
            area,
            egui::Button::new("")
                .fill(CONTROL)
                .corner_radius(6)
                .min_size(area.size()),
        )
        .on_hover_text("Случайный Seed. Монтаж не изменится до генерации.");
    let center = dice.rect.center();
    let ink = if dice.hovered() { LIME } else { super::WHITE };
    ui.painter().rect_stroke(
        egui::Rect::from_center_size(center, egui::vec2(18., 18.)),
        4,
        egui::Stroke::new(1.3, ink),
        egui::StrokeKind::Inside,
    );
    for (dx, dy) in [(-4., -4.), (-4., 4.), (0., 0.), (4., -4.), (4., 4.)] {
        ui.painter()
            .circle_filled(center + egui::vec2(dx, dy), 1.45, ink);
    }
    if dice.clicked() {
        *seed = roll(*seed);
        ui.data_mut(|d| d.remove::<f64>(id));
    }
    before != *seed
}

pub(super) fn increment(ui: &mut Ui, x: f32, y: f32, seed: &mut u64) -> bool {
    if button(ui, rect(x + 182., y, 80., 30.), "+1", false, true) {
        *seed = u64::from((*seed as u32).wrapping_add(1));
        return true;
    }
    false
}

#[test]
fn seed_roll_and_decimal_bounds() {
    for old in [0, 42, u32::MAX as u64, u64::MAX] {
        for _ in 0..128 {
            let n = roll(old);
            assert_ne!(n, old);
            assert!(u32::try_from(n).is_ok());
        }
    }
    assert_eq!(parse(""), None);
    assert_eq!(parse(" \t\n"), None);
    assert_eq!(parse(" 00042 "), Some((42, false)));
    assert_eq!(parse("4294967295"), Some((u32::MAX, false)));
    assert_eq!(parse("abc"), Some((440920331, true)));
    assert_eq!(parse("слово"), Some((1503683108, true)));
    assert_ne!(parse("abc"), parse("ABC"));
    for s in [
        "+3",
        "-1",
        "1 2",
        "0xff",
        "3,2",
        "1.5",
        "∞",
        "NaN",
        "1e4",
        "4294967296",
        "18446744073709551616",
        "🎲",
    ] {
        assert!(matches!(parse(s), Some((_, true))));
    }
}
