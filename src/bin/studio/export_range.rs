use super::{C, Clip, LIME, MUTED, Rect, Studio, Ui, button, clock, egui, rect, text};
use anyhow::Result;
use std::ops::Range;

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Bounds {
    pub first: Option<usize>,
    pub last: Option<usize>,
}

impl Bounds {
    pub fn valid(self, total: usize) -> bool {
        self.first.is_none_or(|i| i < total)
            && self.last.is_none_or(|i| i < total)
            && self.first.zip(self.last).is_none_or(|(a, b)| a <= b)
    }
}

#[derive(Default)]
pub(super) struct Marks {
    pub bounds: Bounds,
    anchor: Option<usize>,
    pub error: Option<&'static str>,
}

impl Marks {
    fn set(&mut self, frame: usize, first: bool) {
        self.error = None;
        if first {
            if self.bounds.last.is_some_and(|last| last < frame) {
                self.error = Some("Начало позже конца. Измените границы.");
            } else {
                self.bounds.first = Some(frame);
            }
        } else if self.bounds.first.is_some_and(|start| start > frame) {
            self.error = Some("Конец раньше начала. Измените границы.");
        } else {
            self.bounds.last = Some(frame);
        }
    }
    fn span(&self, total: usize) -> Option<Range<usize>> {
        (self.bounds != Bounds::default())
            .then(|| self.bounds.first.unwrap_or(0)..self.bounds.last.map_or(total, |i| i + 1))
    }
}

impl Clip {
    pub(super) fn playback_region(&self) -> Option<Range<usize>> {
        self.marks.span(self.times.len() - 1)
    }

    // Explicit edge marks still select playback, but a full export can copy the MP4.
    pub(super) fn region(&self) -> Option<Range<usize>> {
        self.playback_region()
            .filter(|r| r.len() != self.times.len() - 1)
    }

    pub(super) fn range_controls(&mut self, ui: &mut Ui, track: Rect) {
        let y = track.top() - 37.;
        for (x, first, label) in [(20., true, "От кадра"), (120., false, "До кадра")]
        {
            let active = if first {
                self.marks.bounds.first.is_some()
            } else {
                self.marks.bounds.last.is_some()
            };
            if button(ui, rect(x, y, 94., 30.), label, active, true) {
                self.pause();
                self.marks.set(self.frame_index(), first);
                self.reset_playback();
            }
        }
        let marked = self.marks.bounds != Bounds::default();
        if button(ui, rect(220., y, 100., 30.), "Весь ролик", false, marked) {
            self.marks = Marks::default();
            self.reset_playback();
        }
        let warning = C::from_rgb(255, 172, 111);
        if let Some(message) = self.marks.error {
            text(ui, 330., y + 15., 12., warning, message);
        } else if let Some(r) = self.playback_region() {
            let duration = self.times[r.end] - self.times[r.start];
            let line = format!(
                "{} - {}   ·   {:.3} с",
                clock(self.times[r.start]),
                clock(self.times[r.end]),
                duration
            );
            let color = if r.len() == 1 { warning } else { LIME };
            text(ui, 330., y + 7., 13., color, line);
            text(
                ui,
                330.,
                y + 23.,
                12.,
                color,
                format!("Кадры {} - {}   ·   Всего {}", r.start + 1, r.end, r.len()),
            );
        } else {
            text(
                ui,
                330.,
                y + 15.,
                12.,
                MUTED,
                "Весь ролик   ·   Shift + мышь для участка",
            );
        }
    }

    pub(super) fn seek_bar(&mut self, ui: &mut Ui, track: Rect) -> Result<()> {
        let bar = ui.interact(track, ui.id().with("seek"), egui::Sense::click_and_drag());
        let duration = self.duration;
        let time = |x: f32| ((x - track.left()) / track.width()).clamp(0., 1.) as f64 * duration;
        if self.settings.is_some()
            && bar.drag_started()
            && ui.input(|i| i.modifiers.shift)
            && let Some(origin) = ui.input(|i| i.pointer.press_origin())
        {
            self.pause();
            let start = time(origin.x);
            self.marks.anchor = Some(
                self.times
                    .partition_point(|&t| t <= start)
                    .saturating_sub(1)
                    .min(self.times.len() - 2),
            );
        }
        if (bar.clicked() || bar.dragged() || bar.drag_stopped())
            && let Some(p) = bar.interact_pointer_pos()
        {
            self.seek(time(p.x))?;
            if let Some(start) = self.marks.anchor {
                let end = self.frame_index();
                self.marks.bounds.first = Some(start.min(end));
                self.marks.bounds.last = Some(start.max(end));
                self.marks.error = None;
                self.reset_playback();
            }
        }
        if !ui.input(|i| i.pointer.primary_down()) {
            self.marks.anchor = None;
        }
        Ok(())
    }
}

impl Studio {
    pub(super) fn request_export(&mut self) {
        let Some(c) = &self.clip else { return };
        c.pause();
        if c.region().is_some_and(|r| r.len() == 1) {
            self.confirm_single = true;
        } else {
            self.export_dialog();
        }
    }
    fn export_dialog(&mut self) {
        if let Some(file) = rfd::FileDialog::new()
            .set_file_name(self.suggested_export_name())
            .add_filter("MP4", &["mp4"])
            .save_file()
        {
            self.export(file);
        }
    }
    pub(super) fn confirm_one_frame(&mut self, ctx: &egui::Context) {
        if !self.confirm_single {
            return;
        }
        let close = ctx.input(|i| i.viewport().close_requested());
        let mut save = false;
        let frame = egui::Frame::new()
            .inner_margin(18)
            .fill(super::PANEL)
            .corner_radius(12)
            .stroke(egui::Stroke::new(1., super::CONTROL));
        let modal = egui::Modal::new(egui::Id::new("one-frame")).frame(frame);
        let dialog = modal.show(ctx, |ui| {
            ui.set_width(410.);
            ui.spacing_mut().item_spacing = egui::vec2(8., 8.);
            ui.spacing_mut().button_padding = egui::vec2(10., 7.);
            ui.heading(egui::RichText::new("Выбран только один кадр").color(super::WHITE));
            if let Some(c) = &self.clip
                && let Some(r) = c.region()
            {
                let duration = c.times[r.end] - c.times[r.start];
                ui.label(format!(
                    "Кадр {}. Длительность MP4 составит {duration:.3} с.",
                    r.start + 1
                ));
            }
            ui.label(concat!(
                "Чтобы выбрать другой участок, зажмите Shift ",
                "и протяните мышь по звуковой волне."
            ));
            ui.add_space(6.);
            ui.horizontal(|ui| {
                let label = egui::RichText::new("К выбору участка").color(super::BG);
                let back = egui::Button::new(label).fill(LIME);
                if ui.add(back).clicked() {
                    self.confirm_single = false;
                }
                save = ui.button("Сохранить один кадр в MP4").clicked();
            });
        });
        if close || dialog.should_close() || save {
            self.confirm_single = false;
        }
        if save {
            self.export_dialog();
        }
    }
}

#[test]
fn export_endpoints_are_inclusive_and_never_silently_reset() {
    let mut m = Marks::default();
    m.set(0, true);
    assert_eq!(m.bounds.first, Some(0));
    assert_eq!(m.span(100), Some(0..100));
    m.set(0, false);
    assert_eq!(m.span(100), Some(0..1));
    m.set(70, false);
    m.set(20, true);
    assert_eq!(m.span(100), Some(20..71));
    for (point, start) in [(0, false), (90, true)] {
        m.set(point, start);
        assert!(m.error.is_some());
        assert_eq!(m.span(100), Some(20..71));
    }
    m.set(21, false);
    assert!(m.error.is_none());
    assert_eq!(m.span(100), Some(20..22));
}

#[test]
fn single_bounds_and_invalid_project_marks() {
    let mut m = Marks::default();
    m.set(4, false);
    assert_eq!(m.span(10), Some(0..5));
    m.bounds.last = None;
    m.set(4, true);
    assert_eq!(m.span(10), Some(4..10));
    assert!(m.bounds.valid(10));
    m.bounds.last = Some(3);
    assert!(!m.bounds.valid(10));
    m.bounds.last = Some(usize::MAX);
    assert!(!m.bounds.valid(10));
}
