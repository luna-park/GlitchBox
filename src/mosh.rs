//! Replay MPEG-2 predicted pictures against a different reference frame.
//! The elementary stream never leaves the temporary render directory.
use crate::{Event, Job, Unit, Visuals, media_tool, timeline};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File},
    io::{BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
};

struct Packet {
    pos: u64,
    bytes: usize,
    key: bool,
}

fn packets(job: &Job, source: &Path) -> Result<Vec<Packet>> {
    let output = job.run(
        media_tool("ffprobe")?
            .args([
                "-v",
                "error",
                "-show_entries",
                "packet=pos,size,flags",
                "-of",
                "json",
            ])
            .arg(source),
    )?;
    let list: serde_json::Value = serde_json::from_slice(&output)?;
    list["packets"]
        .as_array()
        .context("Нет пакетов MPEG-2")?
        .iter()
        .map(|row| {
            Ok(Packet {
                pos: row["pos"].as_str().context("Нет позиции")?.parse()?,
                bytes: row["size"].as_str().context("Нет размера")?.parse()?,
                key: row["flags"].as_str().context("Нет флагов")?.contains('K'),
            })
        })
        .collect()
}

// Prefer nearby P pictures with motion. The biggest packet at a cut often
// contains mostly intra-coded blocks, while a tiny packet usually holds still.
fn donor(packets: &[Packet], at: usize) -> Option<usize> {
    let mut choices = (at.saturating_sub(4)..(at + 6).min(packets.len()))
        .filter(|&i| i != at && !packets[i].key)
        .collect::<Vec<_>>();
    choices.sort_by_key(|&i| packets[i].bytes);
    choices.get(choices.len() * 2 / 3).copied()
}

fn replay(
    job: &Job,
    source: &Path,
    packets: &[Packet],
    fx: Visuals,
    events: &[Event],
    out: &Path,
) -> Result<Vec<usize>> {
    let mut src = File::open(source)?;
    let mut dst = BufWriter::new(File::create(out)?);
    let whole = fx.datamosh && fx.whole;
    let mut ranges = fx.mosh_ranges(events).peekable();
    let mut mapping = Vec::with_capacity(packets.len());
    let mut decoded = 0;
    let mut next = 0;
    let mut repeat = None;
    let mut last_key = 0;
    let mut buf = Vec::new();
    job.stage(
        "Datamosh: перенос движения",
        Unit::Frames,
        packets.len() as u64,
    );
    for (i, p) in packets.iter().enumerate() {
        job.check()?;
        while ranges.peek().is_some_and(|r| r.end <= i) {
            ranges.next();
        }
        let current = ranges.peek().filter(|r| r.contains(&i));
        // Let unscheduled scene cuts carry the previous picture across the cut.
        let refresh = whole && p.key && i - last_key >= if fx.strong { 20 } else { 10 };
        if (!whole && current.is_none()) || i == 0 || refresh {
            repeat = None;
            next = i + 1;
            if p.key {
                last_key = i;
            }
        } else if i >= next || current.is_some_and(|r| r.start == i) || p.key {
            repeat = donor(packets, i);
            next = i + if fx.strong { 10 } else { 5 };
        }
        let packet = repeat.map_or(p, |idx| &packets[idx]);
        src.seek(SeekFrom::Start(packet.pos))?;
        buf.resize(packet.bytes, 0);
        src.read_exact(&mut buf)?;
        // Short bursts otherwise end before motion can accumulate. Expose only
        // the last decoded picture for each original presentation timestamp.
        let passes =
            if fx.strong && !whole && repeat.is_some() && current.is_some_and(|r| r.len() <= 10) {
                2
            } else {
                1
            };
        for _ in 0..passes {
            dst.write_all(&buf)?;
        }
        decoded += passes;
        mapping.push(decoded - 1);
        job.update((i + 1) as u64);
    }
    dst.flush()?;
    Ok(mapping)
}

pub(super) fn render(
    job: &Job,
    base: &Path,
    path: &Path,
    fx: Visuals,
    events: &[Event],
) -> Result<()> {
    let dir = base.parent().context("Нет каталога Datamosh")?;
    let (times, _) = timeline(job, base.to_str().context("Путь к видео")?)?;
    let count = times.len() - 1;
    let src = dir.join("predict.m2v");
    // Uniform clock only inside the scratch stream. Without B pictures,
    // packet order equals display order and every non-key packet is a P picture.
    job.ffmpeg(
        media_tool("ffmpeg")?
            .args(["-v", "error", "-i"])
            .arg(base)
            .args([
                "-an",
                "-vf",
                "settb=1/25,setpts=N",
                "-r",
                "25",
                "-c:v",
                "mpeg2video",
                "-pix_fmt",
                "yuv420p",
                "-bf",
                "0",
                "-g",
                "10",
                "-q:v",
                "3",
                "-f",
                "mpeg2video",
            ])
            .arg(&src),
        "Datamosh: расчёт движения",
        Unit::Frames,
        count as u64,
    )?;
    let packets = packets(job, &src)?;
    ensure!(
        packets.len() == count && packets[0].key,
        "Не совпало число кадров Datamosh"
    );
    let mapping = replay(job, &src, &packets, fx, events, &dir.join("motion.m2v"))?;
    fs::remove_file(src)?;
    let mut sync = BufWriter::new(File::create(dir.join("times.txt"))?);
    for (n, t) in mapping.into_iter().zip(&times[..count]) {
        writeln!(sync, "{n} {:.0} 1/1000000", t * 1e6)?;
    }
    sync.flush()?;
    drop(sync);
    let mut graph = String::from(
        "[1:v]settb=1/25,setpts=N,fsync=file=times.txt[motion];[0:v]settb=1/1000000[v]",
    );
    let video = fx.append(&mut graph, events);
    fs::write(dir.join("motion.filters"), graph)?;
    job.ffmpeg(
        media_tool("ffmpeg")?
            .current_dir(dir)
            .args([
                "-v",
                "error",
                "-n",
                "-i",
                "base.mp4",
                "-i",
                "motion.m2v",
                "-/filter_complex",
                "motion.filters",
                "-map",
                video,
                "-map",
                "0:a:0",
                "-fps_mode",
                "passthrough",
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-crf",
                "17",
                "-c:a",
                "copy",
            ])
            .arg(std::path::absolute(path)?),
        "Datamosh: сборка видео",
        Unit::Frames,
        count as u64,
    )?;
    Ok(())
}
