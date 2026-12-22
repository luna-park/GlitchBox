use super::{
    Align2, BG, CONTROL, FontId, LIME, MUTED, PANEL, Rect, Studio, Ui, WHITE, button, egui, menu,
    pos2, rect, text,
};

impl Studio {
    pub(super) fn welcome(&mut self, ui: &mut Ui, area: Rect) {
        let x = area.center().x;
        let y = area.top();
        let top_h = (area.height() * 0.59).clamp(245., 350.);
        let mid = y + top_h * 0.5;
        let hovering = ui.input(|i| !i.raw.hovered_files.is_empty());
        let painter = ui.painter().clone();
        painter.rect_filled(area, 12, PANEL);
        let zone = rect(area.left() + 14., y + 14., area.width() - 28., top_h - 16.);
        painter.rect_filled(zone, 9, BG);
        painter.rect_stroke(
            zone,
            9,
            egui::Stroke::new(1., if hovering { LIME } else { CONTROL }),
            egui::StrokeKind::Inside,
        );
        let heights = [
            3., 6., 11., 6., 17., 10., 5., 8., 19., 25., 13., 5., 10., 17., 8., 11., 4., 6., 3.,
        ];
        for (i, h) in heights.into_iter().enumerate() {
            painter.rect_filled(
                rect(x - 65. + i as f32 * 7., mid - 63. - h, 4., 2. * h),
                2,
                if (7..12).contains(&i) { LIME } else { MUTED },
            );
        }
        let center = |dy, size, color, title: &str| {
            painter.text(
                pos2(x, mid + dy),
                Align2::CENTER_CENTER,
                title,
                FontId::proportional(size),
                color,
            );
        };
        center(
            -9.,
            23.,
            WHITE,
            if hovering {
                "Отпустите файл здесь"
            } else {
                "Перетащите видео или проект"
            },
        );
        center(
            22.,
            14.,
            MUTED,
            "Видео со звуком, проект .mhr или пресет .gbpreset",
        );
        if button(
            ui,
            rect(x - 184., mid + 50., 178., 40.),
            "Выбрать видео",
            true,
            true,
        ) {
            self.pick_input(ui.ctx(), false);
        }
        if button(
            ui,
            rect(x + 6., mid + 50., 178., 40.),
            "Открыть проект",
            false,
            true,
        ) {
            self.pick_input(ui.ctx(), true);
        }
        let left = area.left() + 25.;
        let top = y + top_h + 22.;
        if self.recent.entries.is_empty() {
            text(ui, left, top, 16., WHITE, "Первый монтаж");
            for (i, (label, desc)) in [
                ("Mix", "Оставьте Mix или выберите эффект справа."),
                (
                    "Создать эффект",
                    "Редактор найдёт подходящие фрагменты речи и паузы.",
                ),
                ("Смотреть", "Проверьте результат и сохраните видео в MP4."),
            ]
            .into_iter()
            .enumerate()
            {
                let line = top + 35. + i as f32 * 34.;
                text(ui, left, line, 14., LIME, label);
                text(ui, left + 143., line, 13., MUTED, desc);
            }
        } else {
            text(ui, left, top, 16., WHITE, "Недавние проекты");
            let mut selected = None;
            for (i, path) in self.recent.entries.iter().take(3).enumerate() {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let folder = path
                    .parent()
                    .and_then(|p| p.file_name())
                    .unwrap_or_default()
                    .to_string_lossy();
                let r = rect(left, top + 18. + i as f32 * 38., area.width() - 50., 32.);
                let title = egui::RichText::new(format!("{name}   ·   {folder}"))
                    .color(WHITE)
                    .size(14.);
                if ui
                    .place(
                        r,
                        egui::Button::new(title)
                            .fill(CONTROL)
                            .min_size(r.size())
                            .truncate(),
                    )
                    .on_hover_text(path.display().to_string())
                    .clicked()
                {
                    selected = Some(path.clone());
                }
            }
            if let Some(path) = selected {
                self.request(ui.ctx(), menu::Action::Open(path));
            }
        }
    }
}
