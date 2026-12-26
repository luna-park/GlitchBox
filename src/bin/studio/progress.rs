use super::{BG, CONTROL, LIME, MUTED, Ui, WHITE, egui};
use egui::{Align2, FontId, Rect, Shape, Stroke, Vec2};
use glitchbox::{Job, Progress, Unit};
use std::time::Duration;

fn time(s: u64) -> String {
    format!("{:02}:{:02}", s / 60, s % 60)
}
fn detail(p: Progress) -> String {
    let count = |x: u64| match p.unit {
        Unit::Micros => time(x / 1_000_000),
        Unit::Bytes => format!("{:.1} МБ", x as f64 / 1048576.),
        _ => x.to_string(),
    };
    let prefix = match p.unit {
        Unit::Frames => "Кадры  ",
        Unit::Steps => "Блоки  ",
        _ => "",
    };
    if p.total > 0 {
        format!(
            "{prefix}{} / {}",
            count(p.done.min(p.total)),
            count(p.total)
        )
    } else if p.done > 0 {
        format!("{prefix}{}", count(p.done))
    } else {
        "Выполняется…".into()
    }
}

pub fn show(ui: &Ui, view: Rect, job: &Job) {
    let p = job.snapshot();
    let elapsed = p.started.elapsed().as_secs();
    let since = p.updated.elapsed().as_secs();
    let fraction = p.fraction();
    let paint = ui.painter();
    paint.rect_filled(view, 10, BG);
    let center = view.center() - Vec2::new(0., 36.);
    let radius = 43.;
    let stroke = Stroke::new(5., LIME);
    paint.circle_stroke(center, radius, Stroke::new(5., CONTROL));
    let turn = std::f32::consts::TAU;
    let rotation = ui.input(|i| i.time as f32) * 3.8;
    let start = if fraction.is_some() {
        -turn / 4.
    } else {
        rotation
    };
    let length = turn * fraction.unwrap_or(0.27);
    let arc = (0..=96)
        .map(|i| center + Vec2::angled(start + length * (i as f32 / 96.)) * radius)
        .collect();
    if length > 0. {
        paint.add(Shape::line(arc, stroke));
    }
    // A moving dot stays visible while waiting for the next measured update.
    paint.circle_filled(center + Vec2::angled(rotation) * radius, 3., WHITE);
    let line = |dy, size, color, value: &str| {
        paint.text(
            center + Vec2::new(0., dy),
            Align2::CENTER_CENTER,
            value,
            FontId::proportional(size),
            color,
        );
    };
    if let Some(ratio) = fraction {
        line(
            0.,
            21.,
            WHITE,
            &format!("{}%", (ratio * 100.).floor() as u32),
        );
    } else {
        line(0., 16., WHITE, &time(elapsed));
    }
    line(
        74.,
        20.,
        WHITE,
        if job.cancelled() {
            "Остановка…"
        } else {
            p.label
        },
    );
    line(103., 15., LIME, &detail(p));
    let mut details = Vec::new();
    if fraction.is_some() {
        details.push(format!("Прошло {}", time(elapsed)));
    }
    if let Some(message) = inactivity(since, p.advanced.elapsed().as_secs(), fraction.is_some()) {
        details.push(message);
    }
    if !details.is_empty() {
        line(130., 14., MUTED, &details.join("   /   "));
    }
    ui.ctx().request_repaint_after(Duration::from_millis(32));
}

fn inactivity(since_report: u64, since_change: u64, measured: bool) -> Option<String> {
    if since_report >= 10 {
        Some(format!("Нет отчёта о прогрессе {since_report} с"))
    } else if since_change >= 10 && measured {
        Some("FFmpeg отвечает, счётчик пока не изменился".into())
    } else {
        None
    }
}

#[test]
fn report_and_progress_are_distinct() {
    assert_eq!(inactivity(0, 9, true), None);
    assert!(inactivity(0, 10, true).unwrap().contains("FFmpeg отвечает"));
    assert!(inactivity(10, 20, true).unwrap().contains("Нет отчёта"));
    assert_eq!(inactivity(0, 15, false), None);
}
