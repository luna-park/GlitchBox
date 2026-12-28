use super::*;
use glitchbox::{Effect, manual::Block};
use std::{fs, path::Path};

const MODERN: bool = cfg!(studio_v1);

// Encode the frame number in eight luminance bars. Every 40 ms has a distinct tone.
fn fixture(dir: &Path) -> PathBuf {
    let file = dir.join("markers.mp4");
    let mut ffmpeg = glitchbox::media_tool("ffmpeg").unwrap();
    ffmpeg.args([
        "-v","error","-f","lavfi","-i",
        "nullsrc=s=160x96:r=25:d=2,geq=lum='if(bitand(N,pow(2,floor(X/20))),210,30)':cb=128:cr=128",
        "-f","lavfi","-i","aevalsrc=0.4*sin(2*PI*(400+50*floor(n/1920))*t):s=48000:d=2",
        "-c:v","libx264","-c:a","alac"
    ]).arg(&file);
    Job::default().run(&mut ffmpeg).unwrap();
    file
}

fn decoded(path: &Path) -> (Vec<u8>, Vec<f32>) {
    let raw = |opts: &[&str]| {
        Job::default()
            .run(
                glitchbox::media_tool("ffmpeg")
                    .unwrap()
                    .args(["-v", "error", "-i"])
                    .arg(path)
                    .args(opts)
                    .arg("-"),
            )
            .unwrap()
    };
    let video = raw(&[
        "-map",
        "0:v",
        "-vf",
        "scale=8:1",
        "-pix_fmt",
        "gray",
        "-fps_mode",
        "passthrough",
        "-f",
        "rawvideo",
    ]);
    let audio = raw(&["-map", "0:a", "-ar", "48000", "-ac", "1", "-f", "f32le"]);
    (
        video,
        audio
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&x| f32::from_le_bytes(x))
            .collect(),
    )
}

fn matches_region(
    full: &(Vec<u8>, Vec<f32>),
    part: &(Vec<u8>, Vec<f32>),
    range: std::ops::Range<usize>,
) -> bool {
    if part.0.len() != range.len() * 8 {
        return false;
    }
    for (i, n) in range.enumerate() {
        if full.0[n * 8..n * 8 + 8]
            .iter()
            .zip(&part.0[i * 8..i * 8 + 8])
            .any(|(a, b)| a.abs_diff(*b) > 10)
        {
            return false;
        }
        // Ignore the outer 5 ms, where fades and AAC padding affect the signal.
        let window = |k: usize| k * 1920 + 240..(k + 1) * 1920 - 240;
        let a = &full.1[window(n)];
        let Some(b) = part.1.get(window(i)) else {
            return false;
        };
        let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>();
        let energy = dot(a, a) * dot(b, b);
        if energy <= 0. || dot(a, b) < 0.95 * energy.sqrt() {
            return false;
        }
    }
    true
}

#[test]
#[ignore = "Requires FFmpeg and FFprobe"]
fn export_markers() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = egui::Context::default();
    let mut app = Studio::default();
    app.open(fixture(dir.path()));
    wait(&mut app);
    let repeat = Block {
        start: 10,
        end: 15,
        copies: 2,
        effect: Effect::Stutter,
        freeze: Default::default(),
    };
    app.editor = Some(edit::Editor::restore(vec![repeat], app.settings, None));
    app.start(true);
    wait(&mut app);
    assert_eq!(playback_blocks(&app), [repeat]);
    let full = decoded(&app.clip.as_ref().unwrap().file);
    assert_eq!(full.0.len(), 60 * 8);
    let file = dir.path().join("Повторный экспорт.mp4");
    std::fs::write(&file, b"old video").unwrap();
    app.export(file.clone());
    wait(&mut app);
    assert!(app.status.contains("Сохранено"), "{}", app.status);
    assert_eq!(
        std::fs::read(&file).unwrap(),
        std::fs::read(&app.clip.as_ref().unwrap().file).unwrap()
    );
    assert_eq!(app.suggested_export_name(), "Повторный экспорт.mp4");
    let source = app.source.clone().unwrap();
    let original = fs::read(&source).unwrap();
    app.export(source.clone());
    wait(&mut app);
    assert!(app.status.contains("исходное видео"), "{}", app.status);
    assert_eq!(fs::read(source).unwrap(), original);
    assert_eq!(app.suggested_export_name(), "Повторный экспорт.mp4");
    let x = |n: usize| 20. + 802. * (n as f32 + 0.5) / 60.;
    for (i, range) in [0..1, 59..60, 16..19, 13..23, 22..27, 13..23]
        .into_iter()
        .enumerate()
    {
        click(&ctx, &mut app, 258., 535.);
        if i == 5 && MODERN {
            drag_with_shift(&ctx, &mut app, x(range.end - 1), x(range.start), true);
        } else {
            click(&ctx, &mut app, x(range.start), 590.);
            click(&ctx, &mut app, 60., 535.);
            click(&ctx, &mut app, x(range.end - 1), 590.);
            click(&ctx, &mut app, 155., 535.);
        }
        #[cfg(studio_v1)]
        if i == 3 {
            click(&ctx, &mut app, 164., 660.);
            click(&ctx, &mut app, 155., 535.);
            let clip = app.clip.as_ref().unwrap();
            assert_eq!(clip.region(), Some(range.clone()));
            assert!(clip.marks.error.is_some());
            click(&ctx, &mut app, x(range.end - 1), 590.);
            click(&ctx, &mut app, 155., 535.);
            assert!(app.clip.as_ref().unwrap().marks.error.is_none());
        }
        app.export(file.clone());
        wait(&mut app);
        assert!(app.status.contains("Сохранено"), "{}", app.status);
        let part = decoded(&file);
        assert!(
            matches_region(&full, &part, range.clone()),
            "range {range:?}"
        );
        if i == 3 {
            assert!(!matches_region(&full, &part, 14..24));
            let mut shifted = part.clone();
            shifted.0.copy_from_slice(&full.0[14 * 8..24 * 8]);
            assert!(!matches_region(&full, &shifted, range.clone()));
            let mut shifted = part.clone();
            shifted.1.rotate_left(1920);
            assert!(!matches_region(&full, &shifted, range.clone()));
        }
    }
}

#[test]
#[ignore = "Requires FFmpeg and FFprobe"]
fn remote_insert_markers() {
    let dir = tempfile::tempdir().unwrap();
    let input = fixture(dir.path());
    let source = decoded(&input);
    let insert = |start, donor| Block {
        start,
        end: start + 3,
        copies: 1,
        effect: Effect::Insert(glitchbox::insert::Insert {
            donor,
            fits: true,
            sound: true,
            ..Default::default()
        }),
        freeze: Default::default(),
    };
    // First and last source frames, repeated and overlapping donors.
    let blocks = [insert(1, 47), insert(6, 46), insert(12, 47), insert(42, 0)];
    let dest = dir.path().join("insert.mp4");
    glitchbox::manual::apply(&Job::default(), input.to_str().unwrap(), &dest, &blocks).unwrap();
    let rendered = decoded(&dest);
    assert_eq!(rendered.0.len(), 400);
    for i in 0..50 {
        let expected = blocks
            .iter()
            .find(|b| (b.start..b.end).contains(&i))
            .map_or(i, |b| {
                let Effect::Insert(ins) = b.effect else {
                    unreachable!()
                };
                ins.donor + i - b.start
            });
        let part = (
            rendered.0[i * 8..(i + 1) * 8].to_vec(),
            rendered.1[i * 1920..(i + 1) * 1920].to_vec(),
        );
        assert!(
            matches_region(&source, &part, expected..expected + 1),
            "frame {i} expected {expected}"
        );
    }
}

#[test]
#[ignore = "Requires release CLI, FFmpeg and models"]
fn legacy_algorithm_ids() {
    let dir = tempfile::tempdir().unwrap();
    let input = fixture(dir.path());
    let cli = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("glitchbox-cli.exe");
    for (code, modern, caption) in [
        ("A", "D", "Паузы в речи"),
        ("D", "A", "Речь, артикуляция и громкость"),
    ] {
        let ctx = egui::Context::default();
        let label = if MODERN { modern } else { code };
        let original = dir.path().join(code);
        let run = |args: &[&str]| {
            assert!(
                std::process::Command::new(&cli)
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            )
        };
        run(&[
            "generate",
            input.to_str().unwrap(),
            original.to_str().unwrap(),
            "42",
            code,
            "4",
            "2",
            "160",
        ]);
        let json = |p: PathBuf| {
            serde_json::from_slice::<serde_json::Value>(&fs::read(p).unwrap()).unwrap()
        };
        let plan = json(original.join("plan.json"));
        assert_eq!(plan["settings"]["mode"], code);
        let mut app = Studio::default();
        app.recent = recent::Recent::read(original.join("recent.json"));
        app.open(input.clone());
        wait(&mut app);
        press_label(&ctx, &mut app, label);
        find_label(&ctx, &mut app, caption);
        assert_eq!(app.settings.mode.to_string(), code);
        let settings = &plan["settings"];
        let project = original.join("legacy.mhr");
        let p = serde_json::json!({"version":5,"source":input,"sha256":app.clip.as_ref().unwrap().sha256,
            "frames":50,"cursor":0.0,"settings":settings,"region_settings":settings,"selection":null,"blocks":[]});
        fs::write(&project, p.to_string()).unwrap();
        app.open(project);
        wait(&mut app);
        assert!(app.document.is_some(), "{}", app.status);
        find_label(&ctx, &mut app, caption);
        app.begin_edit();
        drag_with_shift(&ctx, &mut app, 200., 600., true);
        press_label(&ctx, &mut app, if label == "D" { "A" } else { "D" });
        assert_ne!(
            app.editor
                .as_ref()
                .unwrap()
                .selection
                .settings
                .mode
                .to_string(),
            code
        );
        press_label(&ctx, &mut app, label);
        let saved = original.join("saved.mhr");
        app.save_project(&saved, false).unwrap();
        let stored = json(saved.clone());
        assert_eq!(stored["region_settings"]["mode"], code);
        assert_eq!(stored["settings"]["mode"], code);
        app.open(saved);
        wait(&mut app);
        assert_eq!(
            app.document.as_ref().unwrap().path,
            original.join("saved.mhr")
        );
        find_label(&ctx, &mut app, caption);
        #[cfg(studio_v1)]
        {
            let preset = original.join("legacy.gbpreset");
            let value = serde_json::json!({"name":"Legacy","version":1,"settings":settings});
            fs::write(&preset, value.to_string()).unwrap();
            app.settings = default_mix();
            app.open(preset);
            press_label(&ctx, &mut app, "Добавить");
            find_label(&ctx, &mut app, &format!("Алгоритм {label}"));
            press_label(&ctx, &mut app, "Загрузить настройки");
            find_label(&ctx, &mut app, caption);
            assert_eq!(
                app.settings,
                serde_json::from_value(settings.clone()).unwrap()
            );
            let exported = original.join("export.gbpreset");
            let entry: glitchbox::preset::Preset =
                serde_json::from_value(json(original.join("presets.json"))[0].clone()).unwrap();
            assert_eq!(entry.settings, app.settings);
            entry.export(&exported).unwrap();
            assert_eq!(json(exported.clone())["settings"]["mode"], code);
            let output = original.join("replay");
            run(&[
                "preset",
                input.to_str().unwrap(),
                output.to_str().unwrap(),
                exported.to_str().unwrap(),
            ]);
            assert_eq!(json(output.join("plan.json")), plan);
            let file = format!("{code}.mp4");
            assert!(
                fs::read(output.join(&file)).unwrap() == fs::read(original.join(file)).unwrap(),
                "CLI video changed for {code}"
            );
        }
    }
}
