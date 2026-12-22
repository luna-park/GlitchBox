// Project menu and confirmation flow adapted from Cartoon Lip Sync 66ae85e.
use super::{CONTROL, MUTED, Studio, Ui, WHITE, button, egui, rect};
use egui::{Align2, Context, FontId, Key, Modifiers, ViewportCommand, pos2, vec2};
use std::path::PathBuf;

pub(super) enum Action {
    New,
    Open(PathBuf),
    Close,
}

impl Studio {
    fn proceed(&mut self, ctx: &Context, action: Action) {
        match action {
            Action::New => {
                self.recovery.clear();
                let recent = std::mem::take(&mut self.recent);
                *self = Self::default();
                self.recent = recent;
                self.setup_recovery();
                self.status = "Новый проект. Откройте видео.".into();
            }
            Action::Open(path) => self.open(path),
            Action::Close => {
                self.recovery.clear();
                self.closing = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }
    pub(super) fn request(&mut self, ctx: &Context, action: Action) {
        if let Some(c) = &self.clip {
            c.pause()
        }
        if self.dirty() {
            self.pending = Some(action);
            ctx.request_repaint();
        } else {
            self.proceed(ctx, action)
        }
    }
    fn confirm(&mut self, ctx: &Context) {
        let mut choice = None;
        let modal = egui::Modal::new(egui::Id::new("confirm-project")).show(ctx, |ui| {
            ui.heading("Сохранить изменения в проекте?");
            ui.label("Если продолжить без сохранения, изменения будут потеряны.");
            ui.add_space(8.);
            ui.horizontal(|ui| {
                if ui.button("Сохранить").clicked() {
                    choice = Some(true)
                }
                if ui.button("Не сохранять").clicked() {
                    choice = Some(false)
                }
                if ui.button("Отмена").clicked() {
                    self.pending = None
                }
            });
        });
        if modal.should_close() {
            self.pending = None
        }
        if let Some(save) = choice
            && let Some(action) = self.pending.take()
            && (!save || self.save_dialog(false))
        {
            self.proceed(ctx, action);
        }
    }
    pub(super) fn project_bar(&mut self, ui: &mut Ui, w: f32) {
        let ctx = ui.ctx().clone();
        let busy = self.confirm_single
            || self.presets.is_some()
            || self.work.is_some()
            || self.editor.as_ref().is_some_and(|e| e.selection.busy());
        let dirty = self.dirty();
        if ctx.input(|i| i.viewport().close_requested()) && !self.closing && (busy || dirty) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if !busy && self.pending.is_none() {
                self.request(&ctx, Action::Close)
            }
        }
        let name = self
            .document
            .as_ref()
            .and_then(|d| d.path.file_name())
            .map(|n| n.to_string_lossy())
            .unwrap_or("Без названия".into());
        let label = rect(312., 8., (w - 990.).max(0.), 60.);
        if label.width() > 45. {
            let painter = ui.painter().with_clip_rect(label);
            painter.text(
                pos2(312., 26.),
                Align2::LEFT_CENTER,
                format!("{}{name}", if dirty { "* " } else { "" }),
                FontId::proportional(16.),
                WHITE,
            );
            if let Some(src) = self.source.as_ref().and_then(|s| s.file_name()) {
                painter.text(
                    pos2(312., 51.),
                    Align2::LEFT_CENTER,
                    src.to_string_lossy(),
                    FontId::proportional(13.),
                    MUTED,
                );
            }
        }
        let ready = !busy && self.pending.is_none();
        let can_save = ready && self.clip.is_some();
        let menu = ui.place(
            rect(w - 665., 18., 105., 40.),
            egui::Button::new(
                egui::RichText::new(if dirty && label.width() <= 45. {
                    "* Проект ⏷"
                } else {
                    "Проект ⏷"
                })
                .size(15.)
                .color(if ready { WHITE } else { MUTED }),
            )
            .fill(CONTROL)
            .corner_radius(7)
            .min_size(vec2(105., 40.)),
        );
        let mut save = button(
            ui,
            rect(w - 552., 18., 110., 40.),
            "Сохранить",
            false,
            can_save,
        );
        let video = button(
            ui,
            rect(w - 320., 18., 145., 40.),
            "Открыть видео",
            false,
            ready,
        );
        if self.pending.is_some() {
            self.confirm(&ctx);
            ui.disable();
            return;
        }
        if !ready {
            return;
        }
        if let Some(file) = ui.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_owned())) {
            if super::presets::is_preset(&file) {
                self.import_preset(&file);
            } else {
                self.request(&ctx, Action::Open(file));
            }
            return;
        }
        let mut copy =
            ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::S));
        let key = |k| ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, k));
        let mut new = key(Key::N);
        let mut open = key(Key::O);
        save |= key(Key::S);
        let mut recent = None;
        egui::Popup::menu(&menu).show(|ui| {
            ui.set_min_width(215.);
            for backup in &self.recovery.pending {
                let path = &backup.path;
                if ui
                    .button(format!(
                        "Восстановить {}",
                        path.file_stem().unwrap_or_default().to_string_lossy()
                    ))
                    .clicked()
                {
                    recent = Some(path.clone());
                    ui.close();
                }
            }
            for (caption, shortcut, enabled, flag) in [
                ("Новый", "Ctrl+N", true, &mut new),
                ("Открыть…", "Ctrl+O", true, &mut open),
                ("Сохранить", "Ctrl+S", can_save, &mut save),
                ("Сохранить как…", "Ctrl+Shift+S", can_save, &mut copy),
            ] {
                if ui
                    .add_enabled(enabled, egui::Button::new(caption).shortcut_text(shortcut))
                    .clicked()
                {
                    *flag = true;
                    ui.close();
                }
                if shortcut == "Ctrl+O" {
                    if recent.is_none() {
                        recent = self.recent_menu(ui);
                    }
                    ui.separator();
                }
            }
        });
        if let Some(path) = recent {
            egui::Popup::close_all(&ctx);
            self.request(&ctx, Action::Open(path))
        } else if new {
            self.request(&ctx, Action::New)
        } else if open || video {
            self.pick_input(&ctx, open);
        } else if can_save && (copy || save) {
            self.save_dialog(copy);
        }
    }

    pub(super) fn pick_input(&mut self, ctx: &Context, open: bool) {
        let dialog = rfd::FileDialog::new();
        let dialog = if open {
            dialog
                .set_title("Открыть проект")
                .add_filter(super::APP_NAME, &["mhr"])
        } else {
            dialog
                .set_title("Открыть видео")
                .add_filter("Видео", &["mp4", "mkv", "mov", "avi", "webm", "m4v"])
        };
        if let Some(path) = dialog.pick_file() {
            self.request(ctx, Action::Open(path))
        }
    }
}
