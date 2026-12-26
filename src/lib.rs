mod donors;
mod effect;
mod freeze;
pub use freeze::FreezeStyle;
mod memory;
mod mosh;
mod visuals;
pub use visuals::Visuals;
pub mod insert;
pub use effect::Effect;
mod job;
pub mod manual;
mod model;
mod source;
pub use source::{RenderPlan, Source};
mod plan;
pub mod preset;
pub mod review;
use anyhow::{Context, Result, ensure};
pub use job::{Job, Progress, Unit};
pub use plan::{Event, Mix, Settings};
use serde_json::{Value, json};
use std::{env, fs, path::Path, process::Command};

pub fn beside_exe(name: &str) -> Result<std::path::PathBuf> {
    Ok(env::current_exe()?
        .parent()
        .context("Нет папки приложения")?
        .join(name))
}

pub fn media_tool(name: &str) -> Result<Command> {
    if cfg!(feature = "portable") {
        let path = beside_exe(&format!("{name}.exe"))?;
        ensure!(
            path.is_file(),
            "Нет файла {}. Распакуйте архив целиком.",
            path.display()
        );
        Ok(Command::new(path))
    } else {
        Ok(Command::new(name))
    }
}

pub fn timeline(job: &Job, input: &str) -> Result<(Vec<f64>, f64)> {
    let (ticks, info) = inspect(job, input)?;
    Ok((ticks, info.delta))
}

struct StreamInfo {
    delta: f64,
    sound: String,
    donor_color: String,
}

fn inspect(job: &Job, input: &str) -> Result<(Vec<f64>, StreamInfo)> {
    job.step("Чтение параметров видео");
    let data = job.run(media_tool("ffprobe")?.args([
        "-v",
        "error",
        "-show_entries",
        "stream=codec_type,start_time,duration,nb_frames,color_range,color_space,color_transfer,color_primaries",
        "-of",
        "json",
        input,
    ]))?;
    let meta: Value = serde_json::from_slice(&data)?;
    let streams = meta["streams"].as_array().context("Нет потоков")?;
    let v = streams
        .iter()
        .find(|x| x["codec_type"] == "video")
        .context("Нет видео")?;
    let a = streams
        .iter()
        .find(|x| x["codec_type"] == "audio")
        .context("Нет аудиодорожки")?;
    let origin = |s: &Value| s["start_time"].as_str().unwrap_or("0").parse::<f64>();
    let delta = origin(a)? - origin(v)?;
    let frames = v["nb_frames"]
        .as_str()
        .and_then(|n| n.parse().ok())
        .unwrap_or_default();
    let data = job.probe(
        media_tool("ffprobe")?.args([
            "-v",
            "error",
            "-threads",
            "0",
            "-select_streams",
            "v:0",
            "-show_entries",
            "frame=best_effort_timestamp_time,duration_time",
            "-of",
            "json",
            input,
        ]),
        frames,
    )?;
    let frames: Value = serde_json::from_slice(&data)?;
    let list = frames["frames"].as_array().context("Нет кадров")?;
    let mut t = list
        .iter()
        .map(|f| {
            Ok(f["best_effort_timestamp_time"]
                .as_str()
                .context("Нет PTS")?
                .parse::<f64>()?)
        })
        .collect::<Result<Vec<_>>>()?;
    let first = *t.first().context("Пустое видео")?;
    for x in &mut t {
        *x -= first;
    }
    let end = v["duration"]
        .as_str()
        .and_then(|x| x.parse::<f64>().ok())
        .filter(|&d| d > t[t.len() - 1])
        .or_else(|| {
            Some(
                t.last()?
                    + list.last()?["duration_time"]
                        .as_str()?
                        .parse::<f64>()
                        .ok()?,
            )
        })
        .context("Нет длительности")?;
    t.push(end);
    ensure!(
        t.windows(2).all(|p| p[1] > p[0]),
        "Некорректные метки времени"
    );
    Ok((
        t,
        StreamInfo {
            delta,
            sound: audio(delta, end),
            donor_color: donors::color_filter(v),
        },
    ))
}

pub fn audio(delta: f64, duration: f64) -> String {
    let shift = if delta >= 0. {
        format!("adelay={}S:all=1", (delta * 48000.).round())
    } else {
        format!(
            "atrim=start_sample={},asetpts=PTS-STARTPTS",
            (-delta * 48000.).round()
        )
    };
    format!(
        "aresample=48000,asetpts=PTS-STARTPTS,{shift},apad,atrim=end_sample={}",
        (duration * 48000.).round()
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Playback {
    Forward,
    Backward,
    Hold,
    Muted,
    MutedBack,
    HoldWithSound,
    Animated(FreezeStyle, usize),
}
struct Span {
    start: usize,
    end: usize,
    playback: Playback,
    insert: bool,
}
fn spans(events: &[Event], frames: usize) -> Vec<Span> {
    let local = |start, end, playback| Span {
        start,
        end,
        playback,
        insert: false,
    };
    let mut parts = vec![];
    let mut prev = 0;
    for e in events {
        if let Effect::Insert(ins) = e.effect {
            use insert::Kind;
            if prev < e.start {
                parts.push(local(prev, e.start, Playback::Forward))
            }
            let playback = match (ins.kind, ins.sound) {
                (Kind::Freeze | Kind::MicroFreeze, true) => Playback::HoldWithSound,
                (Kind::Freeze | Kind::MicroFreeze, false) => Playback::Hold,
                (Kind::Reverse, true) => Playback::Backward,
                (Kind::Reverse, false) => Playback::MutedBack,
                (_, false) => Playback::Muted,
                _ => Playback::Forward,
            };
            let n = e.end - e.start;
            let unit = if ins.kind == Kind::MicroFreeze {
                3
            } else {
                ins.kind.unit(n)
            };
            for i in (0..n).step_by(unit) {
                let d = ins.donor + if ins.kind == Kind::MicroFreeze { i } else { 0 };
                parts.push(Span {
                    start: d,
                    end: d + unit.min(n - i),
                    playback,
                    insert: true,
                });
            }
            prev = if ins.extend { e.start } else { e.end };
            continue;
        }
        parts.push(local(prev, e.end, Playback::Forward));
        // Datamosh is applied after assembly, so its switch must not change
        // the underlying freeze frames or the audio fades between copies.
        let style = FreezeStyle {
            datamosh: false,
            ..e.freeze
        };
        if e.effect == Effect::Freeze && !style.is_classic() {
            parts.push(local(e.start, e.end, Playback::Animated(style, e.copies)));
            prev = e.end;
            continue;
        }
        for _ in 0..e.copies {
            if e.effect == Effect::Reverse {
                parts.push(local(e.start, e.end, Playback::Backward))
            }
            let playback = if e.effect == Effect::Freeze {
                Playback::Hold
            } else {
                Playback::Forward
            };
            parts.push(local(e.start, e.end, playback));
        }
        prev = e.end;
    }
    if prev < frames {
        parts.push(local(prev, frames, Playback::Forward))
    }
    parts
}

// A direct split sends every decoded frame to every trim. Window the fan-out
// for larger timelines, retaining exact sample and frame indices inside each group.
fn split_tracks(
    graph: &mut String,
    parts: &[Span],
    t: &[f64],
    info: &StreamInfo,
    offsets: &[Option<usize>],
) -> Vec<(usize, u64)> {
    use std::fmt::Write;
    const GROUP: usize = 32;
    let sound = &info.sound;
    let mut starts = vec![(0, 0); parts.len()];
    for (insert, v, a) in [(false, 0, 0), (true, 1, 2)] {
        let tracks: Vec<_> = parts
            .iter()
            .enumerate()
            .filter(|(_, p)| p.insert == insert)
            .map(|(i, _)| i)
            .collect();
        if tracks.is_empty() {
            continue;
        }
        let labels = |prefix: &str, indices: &[usize]| {
            indices
                .iter()
                .map(|i| format!("[{prefix}{i}]"))
                .collect::<String>()
        };
        let n = tracks.len();
        if insert || n <= GROUP {
            let color = if insert {
                info.donor_color.as_str()
            } else {
                ""
            };
            write!(
                graph,
                "[{v}:v:0]{color}split={n}{};[{a}:a:0]{sound},asplit={n}{};",
                labels("v", &tracks),
                labels("a", &tracks)
            )
            .unwrap();
            for i in tracks {
                starts[i].0 = offsets[i].unwrap_or(parts[i].start);
            }
            continue;
        }
        let groups: Vec<_> = tracks.chunks(GROUP).map(|chunk| chunk[0]).collect();
        let count = groups.len();
        write!(
            graph,
            "[0:v:0]split={count}{};[0:a:0]{sound},asplit={count}{};",
            labels("vg", &groups),
            labels("ag", &groups)
        )
        .unwrap();
        for group in tracks.chunks(GROUP) {
            let id = group[0];
            let size = group.len();
            let l = group.iter().map(|&i| parts[i].start).min().unwrap();
            let r = group.iter().map(|&i| parts[i].end).max().unwrap();
            let lo = (t[l] * 48000.).round() as u64;
            let hi = (t[r] * 48000.).round() as u64;
            write!(
                graph,
                "[vg{id}]trim=start_frame={l}:end_frame={r},split={size}{};",
                labels("v", group)
            )
            .unwrap();
            write!(
                graph,
                "[ag{id}]atrim=start_sample={lo}:end_sample={hi},asplit={size}{};",
                labels("a", group)
            )
            .unwrap();
            for &i in group {
                starts[i] = (parts[i].start - l, lo);
            }
        }
    }
    starts
}

fn render(
    job: &Job,
    input: &str,
    path: &Path,
    t: &[f64],
    info: &StreamInfo,
    events: &[Event],
    visuals: Visuals,
) -> Result<()> {
    let sound = info.sound.as_str();
    job.step("Подготовка монтажа");
    let parts = spans(events, t.len() - 1);
    let mut pcm = tempfile::spooled_tempfile(8 * 1024 * 1024);
    if events
        .iter()
        .any(|e| e.effect == Effect::Freeze && e.freeze.audio)
    {
        job.ffmpeg_output(
            media_tool("ffmpeg")?.args([
                "-v", "error", "-i", input, "-map", "0:a:0", "-af", sound, "-ac", "1", "-ar",
                "48000", "-f", "f32le", "-",
            ]),
            "Подготовка звука Freeze",
            Unit::Micros,
            (t[t.len() - 1] * 1e6) as u64,
            Some(&mut pcm),
        )?;
    }
    let mut pcm = std::io::BufReader::new(pcm);
    let n = parts.len();
    let mut command = media_tool("ffmpeg")?;
    command.args(["-v", "error", "-n", "-i", input]);
    let inserts = parts.iter().filter(|p| p.insert).count();
    let donor_dir = (inserts > 0).then(tempfile::tempdir).transpose()?;
    let offsets = if let Some(dir) = &donor_dir {
        let offsets = donors::prepare(job, input, &parts, dir.path())?;
        // Reading donor audio through the main demuxer would pull video forward too.
        command
            .arg("-i")
            .arg(dir.path().join("frames.nut"))
            .args(["-i", input]);
        offsets
    } else {
        vec![None; n]
    };
    let mut graph = String::new();
    let starts = split_tracks(&mut graph, &parts, t, info, &offsets);
    let mut pairs = String::new();
    for (
        i,
        &Span {
            start: l,
            end: r,
            playback,
            ..
        },
    ) in parts.iter().enumerate()
    {
        let (first, audio_origin) = starts[i];
        let last = first + (r - l);
        let start = (t[l] * 48000.).round();
        let end = (t[r] * 48000.).round();
        let copies = if let Playback::Animated(_, copies) = playback {
            copies
        } else {
            1
        };
        let samples = (end - start) as usize * copies;
        let custom;
        let (video, audio) = match playback {
            Playback::Animated(style, _) => {
                custom = if style.audio {
                    freeze::audio(&mut pcm, start as usize, end as usize, samples)?
                } else {
                    format!(",volume=0,apad,atrim=end_sample={samples}")
                };
                (style.video(r - l, (r - l) * copies), custom.as_str())
            }
            Playback::Forward => (String::new(), ""),
            Playback::Backward => (",reverse".into(), ",areverse"),
            Playback::Muted => (String::new(), ",volume=0"),
            Playback::MutedBack => (",reverse".into(), ",volume=0"),
            Playback::Hold | Playback::HoldWithSound => (
                format!(
                    ",trim=start_frame={},loop=loop={}:size=1:start=0",
                    r - l - 1,
                    r - l - 1
                ),
                if playback == Playback::Hold {
                    ",volume=0"
                } else {
                    ""
                },
            ),
        };
        let start = start as u64 - audio_origin;
        let end = end as u64 - audio_origin;
        graph += &format!(
            "[v{i}]trim=start_frame={first}:end_frame={last}{video},setpts=PTS-STARTPTS[V{i}];[a{i}]atrim=start_sample={start}:end_sample={end}{audio},asetpts=PTS-STARTPTS"
        );
        if i > 0 {
            graph += ",afade=t=in:d=0.002";
        }
        if i + 1 < n {
            graph += &format!(
                ",afade=t=out:st={:.6}:d=0.002",
                (samples as f64 / 48000. - 0.002).max(0.)
            );
        }
        graph += &format!("[A{i}];");
        pairs += &format!("[V{i}][A{i}]");
    }
    graph += &format!("{pairs}concat=n={n}:v=1:a=1[v][a]");
    let mosh = visuals.needs_mosh(events);
    let scratch = mosh.then(tempfile::tempdir).transpose()?;
    let intermediate = scratch.as_ref().map(|dir| dir.path().join("base.mp4"));
    let video = if mosh {
        "[v]"
    } else {
        visuals.append(&mut graph, events)
    };
    let script = path.with_extension("filters");
    fs::write(&script, graph)?;
    let output_duration = t[t.len() - 1] + events.iter().map(Event::added_seconds).sum::<f64>();
    let result = job.ffmpeg(
        command
            .args([
                "-/filter_complex",
                script.to_str().context("Путь к фильтрам")?,
                "-map",
                video,
                "-map",
                "[a]",
                "-fps_mode",
                "vfr",
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-crf",
                if mosh { "0" } else { "17" },
                "-c:a",
                "aac",
                "-b:a",
                "192k",
            ])
            .arg(intermediate.as_deref().unwrap_or(path)),
        "Сборка видео",
        Unit::Micros,
        (output_duration * 1e6) as u64,
    );
    fs::remove_file(script)?;
    result?;
    drop(donor_dir);
    if let Some(base) = intermediate {
        mosh::render(job, &base, path, visuals, events)?;
    }
    Ok(())
}

fn model_dir() -> Result<std::path::PathBuf> {
    let models = if cfg!(feature = "portable") {
        beside_exe("models")?
    } else {
        env::var_os("GLITCHBOX_MODELS")
            .or_else(|| env::var_os("HEADROOM_MODELS"))
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                let beside = env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().map(|d| d.join("models")));
                beside
                    .filter(|d| d.is_dir())
                    .unwrap_or_else(|| "../CartoonLipSync/models".into())
            })
    };
    Ok(models)
}

fn analyze(
    job: &Job,
    input: &str,
    sound: &str,
    duration: f64,
    only_inserts: bool,
    basic: Option<&model::Signals>,
) -> Result<model::Signals> {
    let raw = job.ffmpeg(
        media_tool("ffmpeg")?.args([
            "-v", "error", "-i", input, "-map", "0:a:0", "-af", sound, "-ac", "1", "-ar", "16000",
            "-f", "f32le", "-",
        ]),
        "Извлечение звука",
        Unit::Micros,
        (duration * 1e6) as u64,
    )?;
    let mut samples: Vec<_> = raw
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&x| f32::from_le_bytes(x))
        .collect();
    drop(raw);
    samples.resize(samples.len().max(8000), 0.);
    let models = model_dir()?;
    let signals = model::analyze(job, &samples, &models, only_inserts, basic)
        .with_context(|| format!("Модели {}", models.display()))?;

    Ok(signals)
}

pub fn generate(
    job: &Job,
    input: &str,
    dir: &Path,
    settings: Settings,
    compare: bool,
) -> Result<Vec<Event>> {
    settings.validate()?;
    ensure!(settings.can_generate(), "Выберите хотя бы один эффект Mix");
    let seed = settings.seed;
    ensure!(!dir.exists(), "Выберите новый каталог для результатов");
    let (t, info) = inspect(job, input)?;
    let duration = *t.last().unwrap();
    let delta = info.delta;
    let signals = analyze(
        job,
        input,
        &info.sound,
        duration,
        settings.only_inserts(),
        None,
    )?;
    if let Some(parent) = dir.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::create_dir(dir)?;

    let pixels = if settings.uses_inserts() {
        insert::thumbnails(job, input, t.len() - 1)?
    } else {
        vec![]
    };
    job.step("Подбор эффектов");
    let mut variants = std::collections::BTreeMap::new();
    for mode in 'A'..='E' {
        if !compare && mode != settings.mode {
            continue;
        }
        let events = plan::compose(
            &signals,
            &t,
            &pixels,
            Settings { mode, ..settings },
            0..t.len() - 1,
        )?;
        println!("{mode}: {} events", events.len());
        variants.insert(mode, events);
    }
    let mut plans = json!({"seed":seed,"duration":duration,"audio_offset":delta,"variants":variants,
 "vad_32ms":signals.vad,"soft_pause_32ms":model::pauses(&signals.vad,false),"rms_20ms":signals.rms});
    if !compare {
        plans["settings"] = json!(settings);
    }
    fs::write(dir.join("plan.json"), serde_json::to_vec_pretty(&plans)?)?;
    for (mode, events) in &variants {
        render(
            job,
            input,
            &dir.join(format!("{mode}.mp4")),
            &t,
            &info,
            events,
            settings.visuals,
        )?;
    }
    if compare {
        review::create(dir)?;
    }
    Ok(variants.remove(&settings.mode).unwrap())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn insertion_and_resume() {
        let e = Event {
            freeze: Default::default(),
            effect: Effect::Stutter,
            start: 50,
            end: 54,
            copies: 2,
            source_s: [2., 2.16],
            first_insert_s: 2.16,
            reason: String::new(),
        };
        let p = spans(&[e], 250);
        assert_eq!(
            p.iter().map(|p| (p.start, p.end)).collect::<Vec<_>>(),
            [(0, 54), (50, 54), (50, 54), (54, 250)]
        );
        assert_eq!(p.iter().map(|p| p.end - p.start).sum::<usize>(), 258);
    }
    #[test]
    fn seeded_control_on_irregular_pts() {
        let s = model::Signals {
            vad: vec![],
            poses: vec![],
            curves: vec![],
            rms: vec![],
        };
        let t: Vec<_> = (0..500)
            .map(|i| i as f64 * 0.04 + (i % 2) as f64 * 0.01)
            .collect();
        let p = plan::plan(
            &s,
            &t,
            Settings {
                mode: 'E',
                ..Default::default()
            },
        );
        assert_eq!(
            p,
            plan::plan(
                &s,
                &t,
                Settings {
                    mode: 'E',
                    ..Default::default()
                }
            )
        );
        assert_ne!(
            p,
            plan::plan(
                &s,
                &t,
                Settings {
                    mode: 'E',
                    seed: 43,
                    ..Default::default()
                }
            )
        );
        assert_eq!(p.len(), 5);
        let mut prev = 0;
        let mut offset = 0.;
        for e in p {
            assert!(prev <= e.start && e.start < e.end && e.end < t.len());
            assert_eq!(e.source_s, [t[e.start], t[e.end]]);
            assert_eq!(e.first_insert_s, t[e.end] + offset);
            offset += (t[e.end] - t[e.start]) * e.copies as f64;
            prev = e.end;
        }
        assert!(
            plan::plan(
                &s,
                &[0., 0.04],
                Settings {
                    mode: 'E',
                    ..Default::default()
                }
            )
            .is_empty()
        );
    }
}
