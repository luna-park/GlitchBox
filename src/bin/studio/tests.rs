use super::*;

pub(super) fn click(ctx: &egui::Context, app: &mut Studio, x: f32, y: f32) {
    let pos = pos2(x, y);
    for state in [None, Some(true), Some(false)] {
        let mut events = vec![egui::Event::PointerMoved(pos)];
        if let Some(pressed) = state {
            events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            })
        }
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect(0., 0., 1160., 740.)),
                events,
                ..Default::default()
            },
            |ui| app.draw(ui),
        );
        output.textures_delta.clear();
    }
}
#[test]
fn edit_controls() {
    let mut app = Studio::default();
    let ctx = egui::Context::default();
    click(&ctx, &mut app, 885., 189.);
    assert_eq!(app.settings.mode, 'A');
    click(&ctx, &mut app, 1097., 363.);
    assert_eq!(app.settings.copies, 5);
    click(&ctx, &mut app, 885., 440.);
    assert_eq!(app.settings.millis, 160);
    click(&ctx, &mut app, 1075., 488.);
    assert_eq!(app.settings, default_mix());
}
pub(super) fn wait(app: &mut Studio) {
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    while app.work.is_some() {
        assert!(std::time::Instant::now() < deadline);
        thread::sleep(Duration::from_millis(30));
        app.finish();
    }
}
#[test]
#[ignore = "Requires STUDIO_INPUT, local models and FFmpeg"]
fn render_and_save() {
    let mut app = Studio::default();
    app.settings = Settings::default();
    let ctx = egui::Context::default();
    let path = std::env::var_os("STUDIO_INPUT").unwrap();
    app.open(path.clone().into());
    wait(&mut app);
    assert!(app.clip.is_some(), "{}", app.status);
    click(&ctx, &mut app, 420., 588.);
    let c = app.clip.as_mut().unwrap();
    assert!((c.pos / c.duration - 0.5).abs() < 0.02);
    c.frame(&ctx).unwrap();
    click(&ctx, &mut app, 885., 440.);
    click(&ctx, &mut app, 1097., 363.);
    click(&ctx, &mut app, 980., 666.);
    assert!(app.work.is_some());
    wait(&mut app);
    let c = app
        .clip
        .as_mut()
        .unwrap_or_else(|| panic!("{}", app.status));
    assert_eq!(c.settings, Some(app.settings));
    assert!(!c.events.is_empty());
    for i in 0..c.events.len() {
        let event = &c.events[i];
        assert_eq!(event.copies, 5);
        c.pos = event.first_insert_s;
        c.frame(&ctx).unwrap();
    }
    let folder = tempfile::tempdir().unwrap();
    let export = folder.path().join("export.mp4");
    c.save(&export).unwrap();
    assert_eq!(
        std::fs::read(&export).unwrap(),
        std::fs::read(&c.file).unwrap()
    );
    assert!(c.save(&export).is_err());
    println!("{} events, {:.3} s", c.events.len(), c.duration);
    let expected: Vec<_> = c
        .events
        .iter()
        .map(glitchbox::manual::Block::from)
        .collect();
    let event = &c.events[0];
    let src_time = event.source_s[0] + 0.01;
    c.pos = event.first_insert_s + 0.01;
    let history = folder.path().join("recent.json");
    app.recent = recent::Recent::read(history.clone());
    let source_name = PathBuf::from(&path).with_extension("mp4");
    assert_eq!(
        app.suggested_export_name(),
        source_name.file_name().unwrap().to_string_lossy()
    );
    let copy = folder.path().join("Версия 2.финал.mp4");
    app.export(copy.clone());
    wait(&mut app);
    assert_eq!(
        std::fs::read(&copy).unwrap(),
        std::fs::read(&export).unwrap()
    );
    assert!(app.status.contains("Сохранено"));
    let path_auto = folder.path().join("auto.mhr");
    app.save_project(&path_auto, false).unwrap();
    assert_eq!(app.suggested_export_name(), "Версия 2.финал.mp4");
    let second = folder.path().join("Другой.монтаж 3.mhr");
    app.save_project(&second, false).unwrap();
    assert_eq!(app.suggested_export_name(), "Другой.монтаж 3.mp4");
    app.export(folder.path().join("Летний ролик.mp4"));
    wait(&mut app);
    assert_eq!(app.suggested_export_name(), "Летний ролик.mp4");
    app.export(export.clone());
    wait(&mut app);
    assert!(app.status.contains("новое имя"), "{}", app.status);
    assert_eq!(app.suggested_export_name(), "Летний ролик.mp4");
    let mut from_auto = Studio::default();
    from_auto.recent = recent::Recent::read(history);
    assert_eq!(
        from_auto.recent.export_name(&second).as_deref(),
        Some("Летний ролик")
    );
    from_auto.open(path_auto);
    wait(&mut from_auto);
    assert_eq!(from_auto.editor.as_ref().unwrap().blocks(), expected);
    assert_eq!(from_auto.settings, app.settings);
    assert_eq!(from_auto.suggested_export_name(), "Версия 2.финал.mp4");
    assert!((from_auto.clip.as_ref().unwrap().pos - src_time).abs() < 0.0001);
    drop(from_auto);
    click(&ctx, &mut app, 770., 40.);
    assert_eq!(app.editor.as_ref().unwrap().blocks(), expected);
    assert!((app.clip.as_ref().unwrap().pos - src_time).abs() < 0.0001);
    click(&ctx, &mut app, 950., 175.);
    click(&ctx, &mut app, 1000., 470.);
    assert_eq!(app.editor.as_ref().unwrap().blocks(), expected[1..]);
    click(&ctx, &mut app, 980., 676.);
    wait(&mut app);
    assert!(app.editor.is_none(), "{}", app.status);
    let edited = app.clip.as_ref().unwrap();
    assert_eq!(
        edited
            .events
            .iter()
            .map(glitchbox::manual::Block::from)
            .collect::<Vec<_>>(),
        expected[1..]
    );
    let start = edited.times[12];
    let end = edited.times[48];
    app.clip.as_mut().unwrap().seek(start).unwrap();
    click(&ctx, &mut app, 60., 535.);
    let c = app.clip.as_mut().unwrap();
    c.seek(c.times[47]).unwrap();
    click(&ctx, &mut app, 152., 535.);
    assert_eq!(app.clip.as_ref().unwrap().region, Some(12..48));
    let part = folder.path().join("part.mp4");
    app.export(part.clone());
    wait(&mut app);
    assert!(part.exists(), "{}", app.status);
    let (times, offset) = glitchbox::timeline(&Job::default(), part.to_str().unwrap()).unwrap();
    assert_eq!(times.len(), 37);
    assert!((times[36] - (end - start)).abs() < 0.002 && offset.abs() < 0.002);
    click(&ctx, &mut app, 258., 535.);
    assert!(app.clip.as_ref().unwrap().region.is_none());
    app.open(path.into());
    click(&ctx, &mut app, 980., 666.);
    wait(&mut app);
    assert_eq!(app.status, "Отменено");
}
fn drag(ctx: &egui::Context, app: &mut Studio, from: f32, to: f32) {
    drag_with_shift(ctx, app, from, to, false)
}
fn drag_with_shift(ctx: &egui::Context, app: &mut Studio, from: f32, to: f32, shift: bool) {
    let modifiers = egui::Modifiers {
        shift,
        ..Default::default()
    };
    for (x, state) in [
        (from, None),
        (from, Some(true)),
        (to, None),
        (to, Some(false)),
    ] {
        let pos = pos2(x, 585.);
        let mut events = vec![
            egui::Event::ModifiersChanged(modifiers),
            egui::Event::PointerMoved(pos),
        ];
        if let Some(pressed) = state {
            events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers,
            })
        }
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect(0., 0., 1160., 740.)),
                events,
                ..Default::default()
            },
            |ui| app.draw(ui),
        );
        output.textures_delta.clear();
    }
}
#[test]
#[ignore = "Requires STUDIO_INPUT pointing at a short video with audio"]
fn manual_edit_export() {
    let mut app = Studio::default();
    app.settings = Settings::default();
    let ctx = egui::Context::default();
    app.open(std::env::var_os("STUDIO_INPUT").unwrap().into());
    wait(&mut app);
    assert!(app.clip.is_some(), "{}", app.status);
    let frames = app.clip.as_ref().unwrap().times.len() - 1;
    let blocks = |a: &Studio| a.editor.as_ref().unwrap().blocks();
    click(&ctx, &mut app, 770., 40.);
    click(&ctx, &mut app, 220., 590.);
    click(&ctx, &mut app, 950., 175.);
    let first = blocks(&app)[0];
    let coords = |a: &Studio| {
        let b = blocks(a)[0];
        let c = a.clip.as_ref().unwrap();
        let x = |i: usize| 20. + 802. * (c.times[i] / c.duration) as f32;
        (x(b.start), x(b.end))
    };
    let (l, r) = coords(&app);
    drag(&ctx, &mut app, (l + r) / 2., (l + r) / 2. + 40.);
    let moved = blocks(&app)[0];
    assert!(moved.start > first.start);
    assert_eq!(moved.end - moved.start, first.end - first.start);
    click(&ctx, &mut app, 910., 225.);
    assert_eq!(blocks(&app)[0], first);
    click(&ctx, &mut app, 1050., 225.);
    assert_eq!(blocks(&app)[0], moved);
    let (l, r) = coords(&app);
    drag(&ctx, &mut app, l - 4., l - 26.);
    drag(&ctx, &mut app, r + 4., r + 20.);
    assert!(blocks(&app)[0].start < moved.start);
    assert!(blocks(&app)[0].end > moved.end);
    click(&ctx, &mut app, 1100., 418.);
    assert_eq!(blocks(&app)[0].copies, 5);
    click(&ctx, &mut app, 1010., 470.);
    assert!(blocks(&app).is_empty());
    click(&ctx, &mut app, 910., 225.);
    click(&ctx, &mut app, 590., 585.);
    click(&ctx, &mut app, 950., 175.);
    let plan = blocks(&app);
    assert_eq!(plan.len(), 2);
    let total = frames
        + plan
            .iter()
            .map(|b| (b.end - b.start) * b.copies)
            .sum::<usize>();
    click(&ctx, &mut app, 980., 676.);
    assert!(app.work.is_some());
    wait(&mut app);
    assert!(app.editor.is_none(), "{}", app.status);
    let c = app.clip.as_ref().unwrap();
    assert_eq!(c.times.len() - 1, total);
    assert_eq!(
        c.events
            .iter()
            .map(glitchbox::manual::Block::from)
            .collect::<Vec<_>>(),
        plan
    );
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("manual.mp4");
    c.save(&dest).unwrap();
    assert_eq!(
        std::fs::read(dest).unwrap(),
        std::fs::read(&c.file).unwrap()
    );
    println!("{} -> {} frames, {:?}", frames, total, plan);
    click(&ctx, &mut app, 770., 40.);
    assert_eq!(blocks(&app), plan);
    click(&ctx, &mut app, 950., 627.);
    assert!(app.editor.is_none());
    assert_eq!(app.clip.as_ref().unwrap().times.len() - 1, total);
}
#[test]
#[ignore = "Requires STUDIO_INPUT pointing at a short video with speech, models and FFmpeg"]
fn regenerate_region() {
    let mut app = Studio::default();
    app.settings = Settings::default();
    let ctx = egui::Context::default();
    app.open(std::env::var_os("STUDIO_INPUT").unwrap().into());
    wait(&mut app);
    assert!(app.clip.is_some(), "{}", app.status);
    let blocks = |a: &Studio| a.editor.as_ref().unwrap().blocks();
    click(&ctx, &mut app, 770., 40.);
    for x in [65., 430., 770.] {
        click(&ctx, &mut app, x, 580.);
        click(&ctx, &mut app, 930., 177.);
    }
    let orig = blocks(&app);
    assert_eq!(orig.len(), 3);
    click(&ctx, &mut app, 735., 660.);
    drag(&ctx, &mut app, 681., 161.);
    let region = app
        .editor
        .as_ref()
        .unwrap()
        .selection
        .range
        .clone()
        .unwrap();
    assert!(region.start > orig[0].end && region.end < orig[2].start);
    click(&ctx, &mut app, 980., 390.);
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while app.editor.as_ref().unwrap().selection.busy() {
        assert!(std::time::Instant::now() < deadline);
        thread::sleep(Duration::from_millis(30));
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect(0., 0., 1160., 740.)),
                ..Default::default()
            },
            |ui| app.draw(ui),
        );
        out.textures_delta.clear();
    }
    let updated = blocks(&app);
    assert_ne!(
        orig,
        updated,
        "{}",
        app.editor.as_ref().unwrap().selection.message
    );
    assert_eq!(updated[0], orig[0]);
    assert_eq!(updated.last(), orig.last());
    assert!(
        updated[1..updated.len() - 1]
            .iter()
            .all(|b| b.start >= region.start && b.end <= region.end)
    );
    click(&ctx, &mut app, 910., 225.);
    assert_eq!(blocks(&app), orig);
    click(&ctx, &mut app, 1050., 225.);
    assert_eq!(blocks(&app), updated);
    click(&ctx, &mut app, 980., 390.);
    assert_eq!(blocks(&app), updated);
    click(&ctx, &mut app, 735., 660.);
    drag_with_shift(&ctx, &mut app, 161., 681., true);
    assert_eq!(
        app.editor.as_ref().unwrap().selection.range,
        Some(region.clone())
    );
    click(&ctx, &mut app, 1090., 342.);
    assert_eq!(app.editor.as_ref().unwrap().selection.settings.seed, 43);
    click(&ctx, &mut app, 980., 390.);
    let last = blocks(&app);
    assert_ne!(updated, last);
    assert_eq!(last[0], orig[0]);
    assert_eq!(last.last(), orig.last());
    let total = app.clip.as_ref().unwrap().times.len()
        + last
            .iter()
            .map(|b| (b.end - b.start) * b.copies)
            .sum::<usize>();
    click(&ctx, &mut app, 980., 676.);
    wait(&mut app);
    assert!(app.editor.is_none(), "{}", app.status);
    let c = app.clip.as_ref().unwrap();
    assert_eq!(c.times.len(), total);
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("region.mp4");
    c.save(&dest).unwrap();
    assert_eq!(
        std::fs::read(dest).unwrap(),
        std::fs::read(&c.file).unwrap()
    );
    println!(
        "region {:?}, {} blocks, {} frames",
        region,
        last.len(),
        total - 1
    );
}
#[test]
#[ignore = "Requires STUDIO_INPUT pointing at a short video with audio and FFmpeg"]
fn project_roundtrip() {
    let ctx = egui::Context::default();
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("Сцена 1");
    std::fs::create_dir(&folder).unwrap();
    let file = folder.join("материал для монтажа.mp4");
    std::fs::copy(std::env::var_os("STUDIO_INPUT").unwrap(), &file).unwrap();
    let path = folder.join("версия 1.mhr");
    let mut app = Studio::default();
    app.open(file);
    wait(&mut app);
    assert!(app.clip.is_some(), "{}", app.status);
    app.settings.effect = Some(glitchbox::Effect::Stutter);
    app.settings.seed = 71;
    click(&ctx, &mut app, 770., 40.);
    click(&ctx, &mut app, 240., 588.);
    click(&ctx, &mut app, 940., 178.);
    click(&ctx, &mut app, 1097., 418.);
    drag_with_shift(&ctx, &mut app, 300., 650., true);
    click(&ctx, &mut app, 1090., 342.);
    let draft = app.editor.as_ref().unwrap();
    let expected = draft.blocks();
    let range = draft.selection.range.clone().unwrap();
    let cursor = app.clip.as_ref().unwrap().pos;
    assert_eq!(expected[0].copies, 5);
    app.save_project(&path, false).unwrap();
    assert!(app.save_project(&path, false).is_err());
    app.settings.interval = 3;
    let modifiers = egui::Modifiers {
        command: true,
        ctrl: true,
        ..Default::default()
    };
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(rect(0., 0., 1160., 740.)),
            events: vec![
                egui::Event::ModifiersChanged(modifiers),
                egui::Event::Key {
                    key: egui::Key::S,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                },
            ],
            ..Default::default()
        },
        |ui| app.draw(ui),
    );
    out.textures_delta.clear();
    assert!(app.status.contains("сохранён"), "{}", app.status);
    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.len() < 2048);
    let data: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(data["source"], "материал для монтажа.mp4");
    drop(app);
    let moved = dir.path().join("Сцена 2");
    std::fs::rename(&folder, &moved).unwrap();
    let path = moved.join("версия 1.mhr");
    let mut restored = Studio::default();
    restored.open(path.clone());
    wait(&mut restored);
    let editor = restored
        .editor
        .as_ref()
        .unwrap_or_else(|| panic!("{}", restored.status));
    assert_eq!(editor.blocks(), expected);
    assert_eq!(editor.selection.range, Some(range));
    assert_eq!(editor.selection.settings.seed, 72);
    assert_eq!(restored.settings.seed, 71);
    assert_eq!(restored.settings.interval, 3);
    assert!((restored.clip.as_ref().unwrap().pos - cursor).abs() < 0.00001);
    std::fs::write(&path, b"external edit").unwrap();
    assert!(restored.save_project(&path, true).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"external edit");
    click(&ctx, &mut restored, 980., 676.);
    wait(&mut restored);
    let result = restored.clip.as_mut().unwrap();
    assert_eq!(result.events.len(), 1, "{}", restored.status);
    let e = &result.events[0];
    result.pos = e.first_insert_s + 0.01;
    let wanted = e.source_s[0] + 0.01;
    let final_path = moved.join("готовый.mhr");
    restored.save_project(&final_path, false).unwrap();
    let mut reopened = Studio::default();
    reopened.open(final_path.clone());
    wait(&mut reopened);
    assert_eq!(reopened.editor.as_ref().unwrap().blocks(), expected);
    assert!((reopened.clip.as_ref().unwrap().pos - wanted).abs() < 0.00001);
    let bad = moved.join("bad.mhr");
    let mut changed = data;
    changed["sha256"] = serde_json::json!("0".repeat(64));
    std::fs::write(&bad, serde_json::to_vec(&changed).unwrap()).unwrap();
    reopened.open(bad);
    wait(&mut reopened);
    assert!(reopened.status.contains("отличается"));
    assert_eq!(reopened.document.as_ref().unwrap().path, final_path);
    assert_eq!(reopened.editor.as_ref().unwrap().blocks(), expected);
    println!(
        "Draft: {} bytes, {} blocks, restored result cursor {:.4}",
        bytes.len(),
        expected.len(),
        wanted
    );
}

// Obtain button positions from the actual egui popup, not a second menu model.
fn find_label(ctx: &egui::Context, app: &mut Studio, needle: &str) -> egui::Pos2 {
    let mut labels = Vec::new();
    for _ in 0..6 {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect(0., 0., 1160., 740.)),
                ..Default::default()
            },
            |ui| app.draw(ui),
        );
        out.textures_delta.clear();
        labels.clear();
        for shape in out.shapes {
            if let egui::Shape::Text(t) = shape.shape {
                labels.push((t.galley.text().to_owned(), t.pos + t.galley.size() * 0.5));
            }
        }
    }
    labels
        .iter()
        .rev()
        .find(|(s, _)| s == needle || s.starts_with(&format!("{needle}   ·")))
        .unwrap_or_else(|| panic!("missing {needle}: {labels:?}"))
        .1
}
pub(super) fn press_label(ctx: &egui::Context, app: &mut Studio, needle: &str) {
    let p = find_label(ctx, app, needle);
    click(ctx, app, p.x, p.y);
}
#[test]
fn popup_order_and_clear() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("scene.mhr");
    std::fs::write(&file, b"unchanged").unwrap();
    let mut app = Studio::default();
    let ctx = egui::Context::default();
    app.recent.remember(&file).unwrap();
    click(&ctx, &mut app, 540., 36.);
    let mut last = 0.;
    for needle in [
        "Новый",
        "Открыть…",
        "Недавние проекты",
        "Сохранить",
        "Сохранить как…",
    ] {
        let p = find_label(&ctx, &mut app, needle);
        assert!(p.y > last);
        last = p.y;
    }
    press_label(&ctx, &mut app, "Недавние проекты");
    find_label(&ctx, &mut app, "1  scene.mhr");
    press_label(&ctx, &mut app, "Очистить список");
    assert!(app.recent.entries.is_empty());
    assert_eq!(std::fs::read(file).unwrap(), b"unchanged");
}
#[test]
#[ignore = "Requires STUDIO_INPUT pointing at a short video with audio and FFmpeg"]
fn recent_menu_protects_edits() {
    let dir = tempfile::tempdir().unwrap();
    let history = dir.path().join("recent.json");
    let a = dir.path().join("Сцена 1.mhr");
    let b = dir.path().join("Сцена 2.mhr");
    let mut app = Studio::default();
    let ctx = egui::Context::default();
    app.recent = recent::Recent::read(history.clone());
    app.open(std::env::var_os("STUDIO_INPUT").unwrap().into());
    wait(&mut app);
    assert!(app.dirty());
    assert!(app.recent.entries.is_empty());
    app.save_project(&a, false).unwrap();
    app.settings.seed = 765;
    app.save_project(&b, false).unwrap();
    app.clip.as_mut().unwrap().pos = 1.;
    assert!(!app.dirty());
    app.begin_edit();
    assert!(!app.dirty());
    click(&ctx, &mut app, 950., 175.);
    assert!(app.dirty());
    let mut close = egui::RawInput {
        screen_rect: Some(rect(0., 0., 1160., 740.)),
        ..Default::default()
    };
    close
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
    let mut out = ctx.run_ui(close, |ui| app.draw(ui));
    out.textures_delta.clear();
    assert!(matches!(app.pending, Some(menu::Action::Close)));
    assert!(
        out.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .any(|cmd| matches!(cmd, egui::ViewportCommand::CancelClose))
    );
    press_label(&ctx, &mut app, "Отмена");
    assert!(app.pending.is_none() && app.dirty());
    let recent_a = |app: &mut Studio| {
        click(&ctx, app, 540., 36.);
        press_label(&ctx, app, "Недавние проекты");
        press_label(&ctx, app, "2  Сцена 1.mhr");
    };
    recent_a(&mut app);
    assert!(matches!(app.pending,Some(menu::Action::Open(ref p)) if p==&a));
    assert!(app.work.is_none());
    press_label(&ctx, &mut app, "Отмена");
    assert!(app.pending.is_none() && app.dirty());
    recent_a(&mut app);
    press_label(&ctx, &mut app, "Сохранить");
    wait(&mut app);
    assert_eq!(app.settings.seed, 42);
    assert!(!app.dirty());
    assert_eq!(
        recent::Recent::read(history).entries,
        [a.clone(), b.clone()]
    );
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&b).unwrap()).unwrap();
    assert_eq!(saved["blocks"].as_array().unwrap().len(), 1);
    app.open(dir.path().join("missing.mhr"));
    assert!(app.work.is_none() && app.status.contains("Ошибка открытия"));
    assert_eq!(app.recent.entries, [a.clone(), b.clone()]);
    app.settings.seed = 114;
    std::fs::write(&a, b"external").unwrap();
    click(&ctx, &mut app, 540., 36.);
    press_label(&ctx, &mut app, "Новый");
    press_label(&ctx, &mut app, "Сохранить");
    assert!(app.dirty() && app.clip.is_some());
    assert!(app.status.contains("изменён на диске"), "{}", app.status);
    assert_eq!(std::fs::read(&a).unwrap(), b"external");
    click(&ctx, &mut app, 540., 36.);
    press_label(&ctx, &mut app, "Новый");
    press_label(&ctx, &mut app, "Не сохранять");
    assert!(app.clip.is_none() && app.document.is_none());
    assert_eq!(app.settings, default_mix());
    assert_eq!(app.recent.entries.len(), 2);
}
#[test]
fn mix_is_first_in_effect_menu() {
    let ctx = egui::Context::default();
    let mut app = Studio::default();
    click(&ctx, &mut app, 990., 111.);
    let mut last = 0.;
    for name in [
        "Mix / все эффекты",
        "Stutter",
        "Micro Stutter / 1 кадр",
        "Micro Stutter / 2 кадра",
        "Freeze",
        "Reverse",
        "Random Insert",
    ] {
        let y = find_label(&ctx, &mut app, name).y;
        assert!(y > last, "{name}");
        last = y;
    }
}

#[test]
fn effect_menu_and_legacy_settings() {
    use glitchbox::Effect;
    let settings: Settings =
        serde_json::from_str(r#"{"mode":"D","interval":4,"copies":0,"millis":0,"seed":42}"#)
            .unwrap();
    assert_eq!(settings, Settings::default());
    let block: glitchbox::manual::Block =
        serde_json::from_str(r#"{"start":10,"end":13,"copies":2}"#).unwrap();
    assert_eq!(block.effect, Effect::Stutter);
    let ctx = egui::Context::default();
    let mut app = Studio::default();
    for (label, effect) in [
        ("Freeze", Some(Effect::Freeze)),
        ("Micro Stutter / 1 кадр", Some(Effect::Micro)),
        ("Mix / все эффекты", None),
    ] {
        click(&ctx, &mut app, 990., 111.);
        press_label(&ctx, &mut app, label);
        assert_eq!(app.settings.effect, effect);
    }
    assert_eq!(app.settings.micro_frames, 1);
}

#[test]
#[ignore = "Requires STUDIO_INPUT pointing at a short video with audio and FFmpeg"]
fn mixed_edit_project() {
    use glitchbox::{Effect, manual::Block};
    let ctx = egui::Context::default();
    let mut app = Studio::default();
    app.settings = Settings::default();
    app.open(std::env::var_os("STUDIO_INPUT").unwrap().into());
    wait(&mut app);
    let original = app.clip.as_ref().unwrap().times.len();
    click(&ctx, &mut app, 770., 40.);
    for (x, label) in [
        (105., "Stutter"),
        (255., "Micro Stutter / 1 кадр"),
        (405., "Freeze"),
        (625., "Reverse"),
    ] {
        click(&ctx, &mut app, x, 583.);
        click(&ctx, &mut app, 950., 175.);
        click(&ctx, &mut app, 990., 111.);
        press_label(&ctx, &mut app, label);
    }
    let blocks = app.editor.as_ref().unwrap().blocks();
    assert_eq!(
        blocks.iter().map(|b| b.effect).collect::<Vec<_>>(),
        Effect::ALL
    );
    assert_eq!(blocks[1].end - blocks[1].start, 1);
    click(&ctx, &mut app, 900., 220.);
    assert_eq!(
        app.editor.as_ref().unwrap().blocks()[3].effect,
        Effect::Stutter
    );
    click(&ctx, &mut app, 1060., 220.);
    assert_eq!(app.editor.as_ref().unwrap().blocks(), blocks);
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("mix.mhr");
    app.save_project(&file, false).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&std::fs::read(&file).unwrap()).unwrap()["version"],
        5
    );
    let mut restored = Studio::default();
    restored.open(file);
    wait(&mut restored);
    assert_eq!(restored.editor.as_ref().unwrap().blocks(), blocks);
    click(&ctx, &mut restored, 980., 676.);
    wait(&mut restored);
    let c = restored.clip.as_mut().unwrap();
    assert_eq!(
        c.events.iter().map(Block::from).collect::<Vec<_>>(),
        blocks,
        "{}",
        restored.status
    );
    let added = blocks
        .iter()
        .map(|b| (b.end - b.start) * b.copies * b.effect.passes())
        .sum::<usize>();
    assert_eq!(c.times.len(), original + added);
    let rev = &c.events[3];
    c.pos = rev.first_insert_s + 0.01;
    assert!((c.source_position() - (rev.source_s[1] - 0.01)).abs() < 0.00001);
    let freeze = &c.events[2];
    c.pos = freeze.first_insert_s + 0.01;
    assert!((c.source_position() - freeze.source_s[1]).abs() < 0.00001);
    c.save(&folder.path().join("mix.mp4")).unwrap();
}
#[test]
#[ignore = "Requires STUDIO_INPUT pointing at a recording with pauses"]
fn random_insert_roundtrip() {
    use glitchbox::Effect;
    let ctx = egui::Context::default();
    let mut app = Studio::default();
    app.open(std::env::var_os("STUDIO_INPUT").unwrap().into());
    wait(&mut app);
    let original = app.clip.as_ref().unwrap().times.len();
    click(&ctx, &mut app, 975., 110.);
    press_label(&ctx, &mut app, "Random Insert");
    assert!(matches!(app.settings.effect, Some(Effect::Insert(_))));
    click(&ctx, &mut app, 890., 176.);
    assert_eq!(
        app.settings.insert.allowed,
        [true, false, false, false, false, false, false]
    );
    app.settings.insert.probability = 100;
    click(&ctx, &mut app, 980., 666.);
    wait(&mut app);
    let result = app.clip.as_ref().unwrap();
    assert!(result.events.len() >= 2, "{}", app.status);
    assert_eq!(result.times.len(), original);
    click(&ctx, &mut app, 770., 40.);
    let blocks = |a: &Studio| a.editor.as_ref().unwrap().blocks();
    let before = blocks(&app);
    let src = app.clip.as_ref().unwrap();
    let b = before[0];
    let x = 20. + 802. * ((src.times[b.start] + src.times[b.end]) * 0.5 / src.duration) as f32;
    click(&ctx, &mut app, x, 583.);
    press_label(&ctx, &mut app, "Другой фрагмент");
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while app.editor.as_ref().unwrap().selection.busy() {
        assert!(std::time::Instant::now() < deadline);
        thread::sleep(Duration::from_millis(30));
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect(0., 0., 1160., 740.)),
                ..Default::default()
            },
            |ui| app.draw(ui),
        );
        out.textures_delta.clear();
    }
    let after = blocks(&app);
    assert_eq!(before[1..], after[1..]);
    let (Effect::Insert(a), Effect::Insert(b)) = (before[0].effect, after[0].effect) else {
        panic!()
    };
    assert_ne!(a.donor, b.donor);
    click(&ctx, &mut app, 910., 225.);
    assert_eq!(blocks(&app), before);
    click(&ctx, &mut app, 1050., 225.);
    assert_eq!(blocks(&app), after);
    click(&ctx, &mut app, 1050., 410.);
    let saved = blocks(&app);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("insert.mhr");
    app.save_project(&path, false).unwrap();
    let mut restored = Studio::default();
    restored.open(path);
    wait(&mut restored);
    assert_eq!(blocks(&restored), saved);
    click(&ctx, &mut restored, 980., 676.);
    wait(&mut restored);
    let c = restored.clip.as_ref().unwrap();
    assert_eq!(
        c.times.len(),
        original + before[0].end - before[0].start,
        "{}",
        restored.status
    );
    c.save(&dir.path().join("result.mp4")).unwrap();
}
#[test]
fn mix_checkboxes() {
    let mut app = Studio::default();
    let ctx = egui::Context::default();
    click(&ctx, &mut app, 990., 111.);
    press_label(&ctx, &mut app, "Mix / все эффекты");
    assert!(app.settings.effect.is_none());
    assert_eq!(app.settings.mix.count(), 5);
    click(&ctx, &mut app, 1070., 111.);
    for name in ["Stutter", "Micro Stutter", "Freeze", "Reverse"] {
        press_label(&ctx, &mut app, name);
    }
    assert!(app.settings.only_inserts());
    press_label(&ctx, &mut app, "Random Insert");
    assert_eq!(app.settings.mix.count(), 0);
    assert!(!app.settings.can_generate());
    press_label(&ctx, &mut app, "Готово");
    app.source = Some("test.mp4".into());
    click(&ctx, &mut app, 980., 666.);
    assert!(app.work.is_none());
    click(&ctx, &mut app, 1070., 111.);
    press_label(&ctx, &mut app, "Freeze");
    assert!(app.settings.can_generate());
    assert!(!app.settings.uses_inserts());
    assert_eq!(
        app.settings.mix.local().collect::<Vec<_>>(),
        [glitchbox::Effect::Freeze]
    );
    press_label(&ctx, &mut app, "Включить все 5");
    press_label(&ctx, &mut app, "Готово");
    assert_eq!(app.settings.mix.count(), 5);
}
#[test]
#[ignore = "Requires STUDIO_INPUT pointing at a short video with speech, pauses and FFmpeg"]
fn unified_mix_roundtrip() {
    use glitchbox::{Effect, manual::Block};
    let mut app = Studio::default();
    let ctx = egui::Context::default();
    app.open(std::env::var_os("STUDIO_INPUT").unwrap().into());
    wait(&mut app);
    click(&ctx, &mut app, 990., 111.);
    press_label(&ctx, &mut app, "Mix / все эффекты");
    app.settings.insert.probability = 100;
    app.settings.insert.extend = true;
    app.settings.mix.speech = [false; 4];
    app.settings.mix.random_insert = false;
    click(&ctx, &mut app, 980., 666.);
    assert!(app.work.is_none() && app.clip.as_ref().unwrap().settings.is_none());
    app.settings.mix.random_insert = true;
    app.settings.mix.speech = [true, false, false, true];
    let original = app.clip.as_ref().unwrap().times.len();
    click(&ctx, &mut app, 980., 666.);
    wait(&mut app);
    let c = app.clip.as_ref().unwrap();
    let expected = c.events.iter().map(Block::from).collect::<Vec<_>>();
    assert!(
        expected
            .iter()
            .any(|b| matches!(b.effect, Effect::Insert(_)))
    );
    assert!(expected.iter().any(|b| b.effect == Effect::Stutter));
    assert!(expected.iter().any(|b| b.effect == Effect::Reverse));
    assert!(expected.iter().all(|b| matches!(
        b.effect,
        Effect::Stutter | Effect::Reverse | Effect::Insert(_)
    )));
    let frames = original
        + expected
            .iter()
            .map(|b| (b.end - b.start) * b.copies * b.effect.passes())
            .sum::<usize>();
    assert_eq!(c.times.len(), frames);
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("mix.mhr");
    app.save_project(&path, false).unwrap();
    let mut loaded = Studio::default();
    loaded.open(path);
    wait(&mut loaded);
    assert_eq!(loaded.settings, app.settings);
    assert_eq!(loaded.editor.as_ref().unwrap().blocks(), expected);
    click(&ctx, &mut loaded, 980., 676.);
    wait(&mut loaded);
    let out = loaded.clip.as_ref().unwrap();
    assert_eq!(out.times.len(), frames);
    out.save(&folder.path().join("unified.mp4")).unwrap();
}
#[test]
fn freeze_controls_can_be_combined_and_reset() {
    let mut app = Studio::default();
    let ctx = egui::Context::default();
    click(&ctx, &mut app, 990., 111.);
    press_label(&ctx, &mut app, "Freeze");
    assert_eq!(app.settings.freeze.count(), 0);
    click(&ctx, &mut app, 1060., 110.);
    for name in [
        "Jitter / дрожание",
        "Loop / туда и обратно",
        "Zoom / приближение",
        "Glitch / сдвиг полос и RGB",
        "Audio / петля голоса",
    ] {
        press_label(&ctx, &mut app, name);
    }
    assert_eq!(app.settings.freeze.count(), 5);
    press_label(&ctx, &mut app, "Classic");
    assert_eq!(app.settings.freeze.count(), 0);
    press_label(&ctx, &mut app, "Сбой сигнала");
    assert_eq!(app.settings.freeze, glitchbox::FreezeStyle::signal());
    press_label(&ctx, &mut app, "Готово");
    assert_eq!(app.settings.mix.freeze.count(), 5);
}
#[test]
#[ignore = "Requires STUDIO_INPUT pointing at a short video with audio and FFmpeg"]
fn freeze_block_roundtrip() {
    let ctx = egui::Context::default();
    let mut app = Studio::default();
    app.open(std::env::var_os("STUDIO_INPUT").unwrap().into());
    wait(&mut app);
    let original = app.clip.as_ref().unwrap().times.len();
    click(&ctx, &mut app, 770., 40.);
    click(&ctx, &mut app, 350., 585.);
    click(&ctx, &mut app, 940., 178.);
    click(&ctx, &mut app, 990., 111.);
    press_label(&ctx, &mut app, "Freeze");
    click(&ctx, &mut app, 1070., 110.);
    press_label(&ctx, &mut app, "Сбой сигнала");
    press_label(&ctx, &mut app, "Loop / туда и обратно");
    press_label(&ctx, &mut app, "Zoom / приближение");
    press_label(&ctx, &mut app, "Готово");
    let block = |app: &Studio| app.editor.as_ref().unwrap().blocks()[0];
    let expected = block(&app);
    assert_eq!(expected.freeze.count(), 5);
    click(&ctx, &mut app, 920., 220.);
    assert_eq!(block(&app).freeze.count(), 4);
    click(&ctx, &mut app, 1070., 220.);
    assert_eq!(block(&app), expected);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("style.mhr");
    app.save_project(&path, false).unwrap();
    let mut restored = Studio::default();
    restored.open(path);
    wait(&mut restored);
    assert_eq!(block(&restored), expected);
    click(&ctx, &mut restored, 980., 676.);
    wait(&mut restored);
    let c = restored.clip.as_ref().unwrap();
    assert_eq!(
        c.times.len(),
        original + (expected.end - expected.start) * expected.copies,
        "{}",
        restored.status
    );
    assert_eq!(c.events[0].freeze, expected.freeze);
    c.save(&dir.path().join("result.mp4")).unwrap();
}
#[test]
fn mix_freeze_styles_stay_open() {
    let mut app = Studio::default();
    let ctx = egui::Context::default();
    app.settings.effect = None;
    click(&ctx, &mut app, 1070., 111.);
    press_label(&ctx, &mut app, "Стиль Freeze (5/5)");
    press_label(&ctx, &mut app, "Classic");
    assert_eq!(app.settings.mix.freeze.count(), 0);
    press_label(&ctx, &mut app, "Zoom / приближение");
    assert!(app.settings.mix.freeze.zoom);
    press_label(&ctx, &mut app, "Сбой сигнала");
    assert_eq!(app.settings.mix.freeze, glitchbox::FreezeStyle::signal());
    assert_eq!(app.settings.freeze.count(), 0);
}
#[test]
fn reset_in_mix_restores_every_freeze_style() {
    let mut app = Studio::default();
    let ctx = egui::Context::default();
    app.settings.effect = None;
    app.settings.mode = 'B';
    app.settings.copies = 5;
    app.settings.millis = 240;
    app.settings.seed = 71;
    app.settings.interval = 9;
    app.settings.insert.probability = 0;
    app.settings.mix.speech = [false; 4];
    app.settings.mix.random_insert = false;
    app.settings.mix.freeze = Default::default();
    click(&ctx, &mut app, 1075., 488.);
    let s = app.settings;
    assert_eq!(s.effect, None);
    assert_eq!(s.mix.count(), 5);
    assert_eq!(s.freeze_for(glitchbox::Effect::Freeze).count(), 5);
    assert_eq!(
        (s.mode, s.interval, s.copies, s.millis, s.seed),
        ('D', 4, 0, 0, 42)
    );
    assert_eq!(s.insert, Settings::default().insert);
    assert!(s.can_generate());
    click(&ctx, &mut app, 1070., 111.);
    find_label(&ctx, &mut app, "Стиль Freeze (5/5)");
}
#[test]
#[ignore = "Requires STUDIO_PROJECT and STUDIO_EXPORT_DIR with a new directory"]
fn apply_saved_mix() {
    use glitchbox::{Effect, manual::Block};
    let src = PathBuf::from(std::env::var_os("STUDIO_PROJECT").unwrap());
    let dir = PathBuf::from(std::env::var_os("STUDIO_EXPORT_DIR").unwrap());
    let raw = std::fs::read(&src).unwrap();
    let p: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    let blocks: Vec<Block> = serde_json::from_value(p["blocks"].clone()).unwrap();
    let mut app = Studio::default();
    let ctx = egui::Context::default();
    app.open(src.clone());
    wait(&mut app);
    assert!(app.editor.is_some(), "{}", app.status);
    assert_eq!(app.settings.effect, None);
    assert_eq!(app.editor.as_ref().unwrap().blocks(), blocks);
    click(&ctx, &mut app, 980., 676.);
    wait(&mut app);
    assert!(app.editor.is_none(), "{}", app.status);
    let c = app.clip.as_ref().unwrap();
    assert_eq!(c.events.iter().map(Block::from).collect::<Vec<_>>(), blocks);
    let inserts = c
        .events
        .iter()
        .filter(|e| matches!(e.effect, Effect::Insert(_)))
        .count();
    println!(
        "{} frames, {} local, {} inserts",
        c.times.len() - 1,
        blocks.len() - inserts,
        inserts
    );
    std::fs::create_dir(&dir).unwrap();
    c.save(&dir.join("saved.mp4")).unwrap();
    let report = serde_json::json!({"variants":{"D":c.events}});
    std::fs::write(
        dir.join("plan.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    assert_eq!(std::fs::read(src).unwrap(), raw);
}
#[test]
#[ignore = "Requires STUDIO_INPUT pointing at a recording with pauses"]
fn changing_to_mix_must_not_save_old_insert_plan_as_mix() {
    use glitchbox::{Effect, manual::Block};
    let mut app = Studio::default();
    let ctx = egui::Context::default();
    app.open(std::env::var_os("STUDIO_INPUT").unwrap().into());
    wait(&mut app);
    app.settings.effect = Some(Effect::Insert(Default::default()));
    app.settings.insert.probability = 100;
    app.start(true);
    wait(&mut app);
    let old = &app.clip.as_ref().unwrap().events;
    assert!(!old.is_empty() && old.iter().all(|e| matches!(e.effect, Effect::Insert(_))));
    let blocks = old.iter().map(Block::from).collect::<Vec<_>>();
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("source.mhr");
    app.save_project(&file, false).unwrap();
    let before = std::fs::read(&file).unwrap();
    click(&ctx, &mut app, 990., 111.);
    press_label(&ctx, &mut app, "Mix / все эффекты");
    assert!(app.settings.effect.is_none());
    assert!(
        app.save_project(&file, true).is_err(),
        "Saved old insert-only blocks with the new Mix settings"
    );
    assert_eq!(std::fs::read(&file).unwrap(), before);
    assert_eq!(
        app.clip
            .as_ref()
            .unwrap()
            .events
            .iter()
            .map(Block::from)
            .collect::<Vec<_>>(),
        blocks
    );
}
#[test]
#[ignore = "Requires STUDIO_LONG pointing at a long video with audio"]
fn long_preview_reports_frame_progress_and_cancels() {
    let source = PathBuf::from(std::env::var_os("STUDIO_LONG").unwrap());
    let mut app = Studio::default();
    let ctx = egui::Context::default();
    app.open(source.clone());
    let mut observed = Vec::new();
    let mut previous = "";
    let deadline = std::time::Instant::now() + Duration::from_secs(240);
    while let Some(w) = &app.work {
        assert!(std::time::Instant::now() < deadline);
        let p = w.token.snapshot();
        if p.label != previous {
            println!("{} {:.1}s", p.label, p.started.elapsed().as_secs_f32());
            previous = p.label;
        }
        if p.label == "Подготовка кадров"
            && p.done > 0
            && p.done < p.total
            && observed.last() != Some(&p.done)
        {
            observed.push(p.done);
        }
        thread::sleep(Duration::from_millis(40));
        app.finish();
    }
    assert!(app.clip.is_some(), "{}", app.status);
    let c = app.clip.as_mut().unwrap();
    println!(
        "{} frames, {} seconds, {} progress updates",
        c.times.len() - 1,
        c.duration,
        observed.len()
    );
    assert!(observed.len() >= 2 && observed.windows(2).all(|pair| pair[0] < pair[1]));
    println!("Disk preview cache: {} bytes", c.cache_bytes());
    assert!(c.cache_bytes() > 0);
    c.seek(c.duration - 0.1).unwrap();
    c.frame(&ctx).unwrap();
    app.open(source);
    click(&ctx, &mut app, 975., 667.);
    wait(&mut app);
    assert_eq!(app.status, "Отменено");
    assert!(app.clip.is_some());
}
#[test]
fn startup_matches_reset_in_mix() {
    let mut app = Studio::default();
    let ctx = egui::Context::default();
    let initial = app.settings;
    assert_eq!(initial.effect, None);
    assert_eq!(initial.mix.count(), 5);
    assert_eq!(initial.mix.freeze.count(), 5);
    assert_eq!(initial.mode, 'D');
    assert_eq!(initial.seed, 42);
    app.settings.mix.freeze = Default::default();
    app.settings.interval = 9;
    click(&ctx, &mut app, 1075., 488.);
    assert_eq!(app.settings, initial);
}
#[test]
fn export_refuses_cancelled_and_existing_files() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("a.mp4");
    let dest = dir.path().join("b.mp4");
    std::fs::write(&src, vec![42u8; 2_000_000]).unwrap();
    let cancelled = Job::default();
    cancelled.cancel();
    assert!(player::export(&cancelled, &src, &dest).is_err());
    assert!(!dest.exists());
    let job = Job::default();
    player::export(&job, &src, &dest).unwrap();
    assert_eq!(job.snapshot().fraction(), Some(1.));
    assert_eq!(std::fs::read(&dest).unwrap(), std::fs::read(&src).unwrap());
    assert!(player::export(&Job::default(), &src, &dest).is_err());
}

#[cfg(feature = "portable")]
#[test]
#[ignore = "Run by the package verifier beside the relocated executable"]
fn relocated_preferences() {
    let path = PathBuf::from(std::env::var_os("GB_TEST_PROJECT").unwrap());
    let mut app = Studio::default();
    app.recent = recent::Recent::load();
    assert_eq!(app.recent.entries.first(), Some(&path));
    app.open(path);
    wait(&mut app);
    assert!(app.editor.is_some(), "{}", app.status);
    assert_eq!(app.suggested_export_name(), "Перенос.mp4");
}
