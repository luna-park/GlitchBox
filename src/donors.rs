//! Keep the main decoder sequential even when an early insert needs the last frame.
use crate::{Job, Unit, media_tool};
use anyhow::{Context, Result};
use std::{fs, ops::Range, path::Path};

// NUT does not carry all color tags. Restore the original stream properties
// before concat, otherwise FFmpeg may silently convert e.g. BT.709 inserts.
pub(super) fn color_filter(video: &serde_json::Value) -> String {
    let mut props = Vec::new();
    for (field, option) in [
        ("color_range", "range"),
        ("color_space", "colorspace"),
        ("color_primaries", "color_primaries"),
        ("color_transfer", "color_trc"),
    ] {
        if let Some(value) = video[field].as_str()
            && !value.is_empty()
            && value != "unknown"
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            props.push(format!("{option}={value}"));
        }
    }
    if props.is_empty() {
        String::new()
    } else {
        format!("setparams={},", props.join(":"))
    }
}

struct Donors {
    ranges: Vec<(Range<usize>, usize)>,
    frames: usize,
}

impl Donors {
    fn new(mut ranges: Vec<Range<usize>>) -> Self {
        ranges.sort_unstable_by_key(|r| r.start);
        let mut merged: Vec<(Range<usize>, usize)> = Vec::new();
        let mut frames = 0;
        for r in ranges {
            if let Some((last, _)) = merged.last_mut()
                && r.start <= last.end
            {
                frames += r.end.saturating_sub(last.end);
                last.end = last.end.max(r.end);
            } else {
                let offset = frames;
                frames += r.len();
                merged.push((r, offset));
            }
        }
        Self {
            ranges: merged,
            frames,
        }
    }
    fn offset(&self, frame: usize) -> usize {
        let i = self.ranges.partition_point(|(r, _)| r.end <= frame);
        let (r, offset) = &self.ranges[i];
        debug_assert!(r.contains(&frame));
        offset + (frame - r.start)
    }
    fn extract(&self, job: &Job, input: &str, path: &Path) -> Result<()> {
        let expr = self
            .ranges
            .iter()
            .map(|(r, _)| format!("between(n,{},{})", r.start, r.end - 1))
            .collect::<Vec<_>>()
            .join("+");
        let script = path.with_extension("filters");
        fs::write(&script, format!("select='{expr}'"))?;
        // Keep the original timestamps within each interval, including VFR.
        job.ffmpeg(
            media_tool("ffmpeg")?
                .args([
                    "-v",
                    "error",
                    "-n",
                    "-i",
                    input,
                    "-map",
                    "0:v:0",
                    "-/filter:v",
                    script.to_str().context("Путь к фильтрам")?,
                    "-frames:v",
                    &self.frames.to_string(),
                    "-fps_mode",
                    "passthrough",
                    "-enc_time_base",
                    "demux",
                    "-c:v",
                    "ffv1",
                    "-threads",
                    "2",
                ])
                .arg(path),
            "Подготовка кадров для вставок",
            Unit::Frames,
            self.frames as u64,
        )?;
        Ok(())
    }
}

pub(super) fn prepare(
    job: &Job,
    input: &str,
    parts: &[super::Span],
    dir: &Path,
) -> Result<Vec<Option<usize>>> {
    let donors = Donors::new(
        parts
            .iter()
            .filter(|p| p.insert)
            .map(|p| p.start..p.end)
            .collect(),
    );
    donors.extract(job, input, &dir.join("frames.nut"))?;
    Ok(parts
        .iter()
        .map(|p| p.insert.then(|| donors.offset(p.start)))
        .collect())
}

#[test]
fn compact_overlapping_ranges() {
    let d = Donors::new(vec![100..104, 2..4, 101..102, 98..101, 4..5, 2..4]);
    assert_eq!(d.frames, 9);
    assert_eq!(d.ranges, [(2..5, 0), (98..104, 3)]);
    assert_eq!((d.offset(4), d.offset(100), d.offset(103)), (2, 5, 8));
}

#[test]
fn donor_preserves_color_tags() {
    let v = serde_json::json!({"color_range":"tv","color_space":"bt709","color_primaries":"bt709","color_transfer":"bt709"});
    assert_eq!(
        color_filter(&v),
        "setparams=range=tv:colorspace=bt709:color_primaries=bt709:color_trc=bt709,"
    );
    assert_eq!(
        color_filter(&serde_json::json!({"color_space":"unknown"})),
        ""
    );
}
