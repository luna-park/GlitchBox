use super::{Clip, LIME, MUTED, Ui, WHITE, button, clock, rect, text};
use eframe::egui::{self, Color32 as C, Rect};
use max_headroom_effect::{Job, Settings, manual::Analysis};
use std::{ops::Range, sync::Arc, thread, time::Duration};

struct Pending {
    job: Arc<Job>,
    handle: thread::JoinHandle<anyhow::Result<Analysis>>,
}

#[derive(Default)]
pub(super) struct Selection {
    pub range: Option<Range<usize>>,
    pub armed: bool,
    anchor: Option<usize>,
    pub settings: Settings,
    cache: Option<Analysis>,
    pending: Option<Pending>,
    pub message: String,
}

impl Drop for Selection {
    fn drop(&mut self) {
        if let Some(p) = self.pending.take() {
            p.job.cancel();
            let _ = p.handle.join();
        }
    }
}

pub(super) enum Request {
    Ready,
    Wait,
    Continue,
}
impl Selection {
    pub fn analyze(&mut self, c: &Clip) {
        if self.cache.is_some() || self.busy() {
            return;
        }
        let job = Arc::new(Job::default());
        let token = job.clone();
        let input = c.file.clone();
        self.pending = Some(Pending {
            job,
            handle: thread::spawn(move || Analysis::load(&token, &input)),
        });
    }
    pub fn analysis(&self) -> Option<&Analysis> {
        self.cache.as_ref()
    }
    pub fn active_job(&self) -> Option<&Job> {
        self.pending.as_ref().map(|p| p.job.as_ref())
    }
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub fn clear(&mut self) {
        self.range = None;
        self.anchor = None;
        self.armed = false;
        self.message.clear();
    }
    pub fn transport(&mut self, ui: &mut Ui, w: f32, y: f32) {
        let active = self.armed || self.range.is_some();
        if button(
            ui,
            rect(w - 124., y, 144., 38.),
            if active {
                "Снять выделение"
            } else {
                "Выделить участок"
            },
            active,
            !self.busy(),
        ) {
            if active {
                self.clear()
            } else {
                self.armed = true
            }
        }
    }
    pub fn gesture(&mut self, ui: &Ui, area: &egui::Response, r: Rect, c: &Clip) -> bool {
        if self.busy() {
            return true;
        }
        let at = |x: f32| {
            super::edit::frame(
                &c.times,
                ((x - r.left()) / r.width()).clamp(0., 1.) as f64 * c.duration,
            )
        };
        if area.drag_started()
            && (self.armed || ui.input(|i| i.modifiers.shift))
            && let Some(p) = ui.input(|i| i.pointer.press_origin())
        {
            self.anchor = Some(at(p.x));
            self.message.clear();
            c.pause();
        }
        let selecting = self.anchor.is_some();
        if let Some(first) = self.anchor {
            if let Some(p) = area.interact_pointer_pos() {
                let last = at(p.x);
                self.range = (first != last).then_some(first.min(last)..first.max(last));
            }
            if area.drag_stopped() {
                self.anchor = None;
                self.armed = false
            }
        } else if area.clicked() || area.drag_started() {
            self.clear()
        }
        selecting
    }
    pub fn paint(&self, ui: &Ui, r: Rect, c: &Clip) {
        if let Some(range) = &self.range {
            let x = |i: usize| r.left() + r.width() * (c.times[i] / c.duration) as f32;
            let l = x(range.start);
            let h = x(range.end);
            ui.painter().rect_filled(
                rect(l, r.top(), h - l, r.height()),
                0,
                C::from_rgba_unmultiplied(69, 174, 255, 48),
            );
            for pos in [l, h] {
                ui.painter().rect_filled(
                    rect(pos - 1., r.top(), 2., r.height()),
                    0,
                    C::from_rgb(99, 196, 255),
                );
            }
        }
    }
    pub fn poll(&mut self, ui: &mut Ui, x: f32) -> Request {
        if let Some(p) = &self.pending {
            if !p.handle.is_finished() {
                text(ui, x, 120., 18., WHITE, "Анализ исходника...");
                if button(
                    ui,
                    rect(x, 160., 262., 38.),
                    "Остановить анализ",
                    false,
                    true,
                ) {
                    p.job.cancel()
                }
                ui.ctx().request_repaint_after(Duration::from_millis(40));
                return Request::Wait;
            }
            let p = self.pending.take().unwrap();
            let result = p
                .handle
                .join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Анализ прерван")));
            if p.job.cancelled() {
                self.message = "Анализ отменён".into();
                return Request::Continue;
            }
            match result {
                Ok(analysis) => {
                    self.cache = Some(analysis);
                    return Request::Ready;
                }
                Err(e) => self.message = format!("{e:#}"),
            }
        }
        if self.range.is_some()
            && self.anchor.is_none()
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.clear()
        }

        Request::Continue
    }
    pub fn panel(&mut self, ui: &mut Ui, x: f32, c: &Clip) -> bool {
        let Some(range) = &self.range else {
            return false;
        };
        text(
            ui,
            x,
            265.,
            15.,
            LIME,
            format!(
                "{}  -  {}",
                clock(c.times[range.start]),
                clock(c.times[range.end])
            ),
        );
        if self.settings.only_inserts() {
            text(ui, x, 300., 14., WHITE, "Поиск пауз внутри выделения");
        } else {
            for (i, key) in ('A'..='E').enumerate() {
                if button(
                    ui,
                    rect(x + i as f32 * 54., 284., 46., 32.),
                    &key.to_string(),
                    key == self.settings.mode,
                    true,
                ) {
                    self.settings.mode = key;
                    self.message.clear()
                }
            }
        }
        text(ui, x, 343., 14., MUTED, "Seed");
        ui.place(
            rect(x + 54., 328., 120., 30.),
            egui::DragValue::new(&mut self.settings.seed).range(0..=u32::MAX as u64),
        );
        if button(ui, rect(x + 183., 328., 79., 30.), "+1", false, true) {
            self.settings.seed = (self.settings.seed + 1) % (u32::MAX as u64 + 1);
            self.message.clear()
        }
        if button(
            ui,
            rect(x, 372., 262., 38.),
            "Пересоздать в выделении",
            true,
            self.anchor.is_none() && self.settings.can_generate(),
        ) {
            c.pause();
            if self.cache.is_some() {
                return true;
            }
            self.analyze(c);
            ui.ctx().request_repaint();
        }
        let hint = if !self.settings.can_generate() {
            "Выберите эффекты в «Составе»"
        } else if self.message.is_empty() {
            "Блоки на границах сохраняются"
        } else {
            self.message.as_str()
        };
        let label = rect(x, 418., 262., 28.);
        ui.painter().with_clip_rect(label).text(
            label.left_center(),
            egui::Align2::LEFT_CENTER,
            hint,
            egui::FontId::proportional(14.),
            WHITE,
        );
        ui.interact(
            label,
            ui.id().with("selection result"),
            egui::Sense::hover(),
        )
        .on_hover_text(hint);
        if button(ui, rect(x, 452., 262., 32.), "Снять выделение", false, true) {
            self.clear()
        }
        false
    }
}
