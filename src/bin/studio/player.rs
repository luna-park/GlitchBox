use anyhow::{Context, Result, ensure};
use eframe::egui::{self, ColorImage, TextureHandle};
use glitchbox::{Event, Job, Settings, Source, Unit};
use rodio::{OutputStream, OutputStreamBuilder, Sink};
use std::io::{Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::sync::Arc;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::TempDir;

// The encoder writes concatenated JPEGs without embedded thumbnails.
// Track actual writes so short writes and markers split across chunks are safe.
struct PreviewWriter<W> {
    out: W,
    ends: Vec<usize>,
    offset: usize,
    prev: u8,
}

impl<W: Write> Write for PreviewWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.out.write(buf)?;
        for (i, &byte) in buf[..n].iter().enumerate() {
            if self.prev == 255 && byte == 217 {
                self.ends.push(self.offset + i + 1);
            }
            self.prev = byte;
        }
        self.offset += n;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.out.flush()
    }
}

pub struct Clip {
    pub file: PathBuf,
    pub sha256: String,
    pub times: Arc<[f64]>,
    pub source: Arc<Source>,
    // A project or a manual render may have identical settings but different blocks.
    pub automatic: bool,
    pub settings: Option<Settings>,
    pub events: Arc<[Event]>,
    pub levels: Vec<f32>,
    pub duration: f64,
    pub pos: f64,
    _folder: Option<TempDir>,
    audio: super::audio::Audio,
    frames: std::fs::File,
    pub(super) marks: super::export_range::Marks,
    ends: Vec<usize>,
    texture: Option<(usize, TextureHandle)>,
    playback_origin: f64,
    restart_region: bool,
    sink: Option<(Sink, OutputStream)>,
}

impl Clip {
    pub fn output_position(&self, source: f64) -> f64 {
        source
            + self
                .events
                .iter()
                .filter(|e| {
                    let at = if matches!(e.effect, glitchbox::Effect::Insert(_)) {
                        e.source_s[0]
                    } else {
                        e.source_s[1]
                    };
                    at <= source
                })
                .map(Event::added_seconds)
                .sum::<f64>()
    }
    pub fn source_position(&self) -> f64 {
        let mut pos = self.pos;
        let mut offset = 0.;
        for e in self.events.iter() {
            if self.pos < e.first_insert_s {
                break;
            }
            if self.pos < e.first_insert_s + e.added_seconds() {
                pos = e.source_at(self.pos - e.first_insert_s);
                offset = 0.;
                break;
            }
            offset += e.added_seconds();
        }

        pos - offset
    }
    pub fn load_source(job: &Job, source: &Path, expected: Option<&str>) -> Result<Self> {
        let hash = super::project::fingerprint(job, source)?;
        ensure!(
            expected.is_none_or(|v| v == hash),
            "Содержимое видео отличается от исходника проекта"
        );
        let data = Arc::new(Source::open(job, source)?);
        let (times, delta) = data.timeline();
        let mut clip = Self::preview(job, data, source.to_owned(), times, delta)?;
        clip.source.check()?;
        clip.sha256 = hash;
        Ok(clip)
    }
    pub fn prepare(job: &Job, plan: glitchbox::RenderPlan) -> Result<Self> {
        Self::prepare_cached(job, plan, None)
    }
    pub fn prepare_cached(
        job: &Job,
        plan: glitchbox::RenderPlan,
        cache: Option<&super::cache::Cache>,
    ) -> Result<Self> {
        let source = plan.source().clone();
        let settings = plan.settings();
        let automatic = plan.automatic();
        let tmp = tempfile::tempdir()?;
        let file = tmp.path().join("render.mp4");
        let hit = cache.is_some_and(|c| c.restore(job, &file).unwrap_or(false));
        job.check()?;
        let events = if hit {
            plan.into_events()
        } else {
            plan.render(job, &file)?
        };
        source.check()?;
        let (times, delta) = glitchbox::timeline(job, file.to_str().context("Путь к файлу")?)?;
        let mut clip = Self::preview(job, source, file, times.into(), delta)?;
        clip.settings = Some(settings);
        clip.automatic = automatic;
        clip.events = events.into();
        clip._folder = Some(tmp);
        if !hit && let Some(cache) = cache {
            // A read-only profile or a full cache drive must not block opening.
            let _ = cache.store(job, &clip.file);
            job.check()?;
        }
        Ok(clip)
    }
    fn preview(
        job: &Job,
        source: Arc<Source>,
        file: PathBuf,
        times: Arc<[f64]>,
        delta: f64,
    ) -> Result<Self> {
        let sound = glitchbox::audio(delta, *times.last().unwrap());
        let (audio, levels) =
            super::audio::Audio::load(job, &file, &sound, *times.last().unwrap())?;
        let filter = "scale=768:432:force_original_aspect_ratio=decrease:force_divisible_by=2";
        let mut writer = PreviewWriter {
            out: tempfile::tempfile()?,
            ends: vec![0],
            offset: 0,
            prev: 0,
        };
        job.ffmpeg_output(
            glitchbox::media_tool("ffmpeg")?
                .args(["-v", "error", "-i"])
                .arg(&file)
                .args([
                    "-map",
                    "0:v:0",
                    "-an",
                    "-vf",
                    filter,
                    "-fps_mode",
                    "passthrough",
                    "-c:v",
                    "mjpeg",
                    "-q:v",
                    "4",
                    "-f",
                    "mjpeg",
                    "pipe:1",
                ]),
            "Подготовка кадров",
            Unit::Frames,
            (times.len() - 1) as u64,
            Some(&mut writer),
        )?;
        job.check()?;
        let PreviewWriter {
            out: frames, ends, ..
        } = writer;
        ensure!(ends.len() > 1, "Нет кадров предпросмотра");
        ensure!(
            ends.len() == times.len(),
            "Число кадров предпросмотра не совпадает с метками времени"
        );
        let duration = *times.last().unwrap();
        Ok(Self {
            sha256: String::new(),
            times,
            file,
            source,
            automatic: false,
            settings: None,
            events: Arc::from([]),
            levels,
            duration,
            pos: 0.,
            _folder: None,
            audio,
            marks: Default::default(),
            frames,
            ends,
            texture: None,
            playback_origin: 0.,
            restart_region: true,
            sink: None,
        })
    }
    pub fn frame_index(&self) -> usize {
        self.times
            .partition_point(|&v| v <= self.pos)
            .saturating_sub(1)
            .min(self.ends.len() - 2)
    }
    #[cfg(test)]
    pub fn cache_bytes(&self) -> u64 {
        self.frames.metadata().unwrap().len()
    }
    pub fn frame(&mut self, ctx: &egui::Context) -> Result<&TextureHandle> {
        let i = self.frame_index();
        if self.texture.as_ref().is_none_or(|(last, _)| *last != i) {
            self.frames.seek(SeekFrom::Start(self.ends[i] as u64))?;
            let mut jpeg = vec![0; self.ends[i + 1] - self.ends[i]];
            self.frames.read_exact(&mut jpeg)?;
            let im = image::load_from_memory(&jpeg)?.into_rgb8();
            let pixels =
                ColorImage::from_rgb([im.width() as usize, im.height() as usize], im.as_raw());
            if let Some((last, tex)) = &mut self.texture {
                tex.set(pixels, Default::default());
                *last = i;
            } else {
                self.texture = Some((i, ctx.load_texture("preview", pixels, Default::default())))
            }
        }
        Ok(&self.texture.as_ref().unwrap().1)
    }
    pub fn playing(&self) -> bool {
        self.sink
            .as_ref()
            .is_some_and(|(s, _)| !s.is_paused() && !s.empty())
    }
    pub fn pause(&self) {
        if let Some((s, _)) = &self.sink {
            s.pause()
        }
    }
    pub(super) fn reset_playback(&mut self) {
        self.sink = None;
        self.playback_origin = 0.;
        self.restart_region = true;
    }
    pub fn seek(&mut self, t: f64) -> Result<()> {
        self.pos = t.clamp(0., self.duration);
        if let Some(r) = self.playback_region() {
            let resume =
                self.playing() && r.contains(&self.frame_index()) && self.pos < self.times[r.end];
            self.sink = None;
            self.restart_region = false;
            if resume {
                self.toggle()?;
            }
        } else if let Some((sink, _)) = &self.sink
            && !sink.empty()
        {
            sink.try_seek(Duration::from_secs_f64(self.pos))
                .map_err(|e| anyhow::anyhow!("{e}"))?;
        }
        Ok(())
    }
    pub fn toggle(&mut self) -> Result<()> {
        if self.playing() {
            self.pause();
            return Ok(());
        }
        let region = self.playback_region();
        if let Some(r) = &region {
            if self.restart_region
                || self.pos < self.times[r.start]
                || self.pos >= self.times[r.end]
                || self.sink.as_ref().is_some_and(|(s, _)| s.empty())
            {
                self.pos = self.times[r.start];
                self.sink = None;
            }
            self.restart_region = false;
        } else if self.pos >= self.duration {
            self.pos = 0.;
            self.sink = None;
        }
        if self.sink.as_ref().is_none_or(|(s, _)| s.empty()) {
            let stream = OutputStreamBuilder::open_default_stream()
                .context("Нет устройства вывода звука")?;
            let sink = Sink::connect_new(stream.mixer());
            sink.pause();
            #[cfg(test)]
            sink.set_volume(0.);
            if let Some(r) = region {
                self.audio
                    .append_region(&sink, self.pos, self.times[r.end])?;
                self.playback_origin = self.pos;
                self.sink = Some((sink, stream));
            } else {
                self.audio.append(&sink)?;
                self.playback_origin = 0.;
                self.sink = Some((sink, stream));
                self.seek(self.pos)?;
            }
        }
        self.sink.as_ref().unwrap().0.play();
        Ok(())
    }
    pub fn tick(&mut self) {
        if let Some((sink, _)) = &self.sink {
            if sink.empty() {
                self.sink = None;
                if let Some(r) = self.playback_region() {
                    self.pos = self.times[r.end - 1];
                    self.restart_region = true;
                } else {
                    self.pos = self.duration;
                }
            } else if !sink.is_paused() {
                let limit = self
                    .playback_region()
                    .map_or(self.duration, |r| self.times[r.end].next_down());
                self.pos = (self.playback_origin + sink.get_pos().as_secs_f64()).min(limit);
            }
        }
    }
    #[cfg(test)]
    pub fn save(&self, to: &Path) -> Result<()> {
        ensure!(self.settings.is_some(), "Сначала создайте эффект");
        export(&Job::default(), &self.file, to, None)
    }
}
// Only the path returned by the native Save dialog may replace an existing MP4.
#[derive(PartialEq)]
pub(super) struct ExistingMp4 {
    file: same_file::Handle,
    len: u64,
    modified: std::time::SystemTime,
}

impl ExistingMp4 {
    fn read(path: &Path) -> Result<Option<Self>> {
        let meta = match std::fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        ensure!(
            meta.is_file()
                && path
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("mp4")),
            "Для замены выберите обычный файл MP4"
        );
        let file = same_file::Handle::from_path(path)?;
        let meta = file.as_file().metadata()?;
        Ok(Some(Self {
            file,
            len: meta.len(),
            modified: meta.modified()?,
        }))
    }

    pub(super) fn selected(path: &Path, source: &Path) -> Result<Option<Self>> {
        let previous = Self::read(path)?;
        if let Some(old) = &previous {
            ensure!(
                old.file != same_file::Handle::from_path(source)?,
                "Нельзя заменить исходное видео. Выберите другое имя или папку."
            );
        }
        Ok(previous)
    }
}

pub(super) fn export_region(
    job: &Job,
    from: &Path,
    to: &Path,
    range: Range<f64>,
    previous: Option<ExistingMp4>,
) -> Result<()> {
    ensure!(
        range.start >= 0. && range.end.is_finite() && range.end > range.start,
        "Пустой участок"
    );
    let dir = tempfile::tempdir_in(to.parent().context("Папка экспорта")?)?;
    let path = dir.path().join("region.mp4");
    let duration = range.end - range.start;
    job.ffmpeg(
        glitchbox::media_tool("ffmpeg")?
            .args(["-v", "error", "-ss", &format!("{:.6}", range.start), "-i"])
            .arg(from)
            .args([
                "-t",
                &format!("{duration:.6}"),
                "-map",
                "0:v:0",
                "-map",
                "0:a:0",
                "-fps_mode",
                "passthrough",
                "-c:v",
                "libx264",
                "-crf",
                "17",
                "-c:a",
                "aac",
                "-ar",
                "48000",
                "-movflags",
                "+faststart",
            ])
            .arg(&path),
        "Экспорт участка",
        Unit::Micros,
        (duration * 1e6) as u64,
    )?;
    export(job, &path, to, previous)
}
pub(super) fn export(
    job: &Job,
    from: &Path,
    to: &Path,
    previous: Option<ExistingMp4>,
) -> Result<()> {
    use std::io::{Read, Write};
    let mut src = std::fs::File::open(from)?;
    let total = src.metadata()?.len();
    job.stage("Копирование MP4", Unit::Bytes, total);
    let mut tmp = tempfile::NamedTempFile::new_in(to.parent().context("Папка экспорта")?)?;
    let mut buf = vec![0; 1024 * 1024];
    let mut done = 0;
    loop {
        job.check()?;
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        tmp.write_all(&buf[..n])?;
        done += n as u64;
        job.update(done);
    }
    ensure!(done == total, "Не удалось скопировать MP4 целиком");
    tmp.as_file().sync_all()?;
    job.check()?;
    if let Some(old) = previous {
        ensure!(
            ExistingMp4::read(to)?.as_ref() == Some(&old),
            "Файл изменился во время экспорта. Повторите сохранение."
        );
        drop(old);
        job.check()?;
        tmp.persist(to).context("Не удалось заменить MP4")?;
    } else {
        tmp.persist_noclobber(to)
            .context("Не удалось сохранить MP4 без перезаписи")?;
    }
    Ok(())
}
#[test]
#[ignore = "Requires STUDIO_INPUT, FFmpeg and an audio output"]
fn muted_playback_clock() {
    let path = std::env::var_os("STUDIO_INPUT").unwrap();
    let mut c = Clip::load_source(&Job::default(), Path::new(&path), None).unwrap();
    let stream = OutputStreamBuilder::open_default_stream().unwrap();
    let sink = Sink::connect_new(stream.mixer());
    sink.pause();
    sink.set_volume(0.);
    c.audio.append(&sink).unwrap();
    c.sink = Some((sink, stream));
    c.toggle().unwrap();
    std::thread::sleep(Duration::from_millis(400));
    c.tick();
    println!("initial position {}", c.pos);
    assert!(c.pos > 0.1 && c.pos < 1.);
    c.toggle().unwrap();
    assert!(!c.playing());
    c.seek(3.).unwrap();
    c.toggle().unwrap();
    std::thread::sleep(Duration::from_millis(400));
    c.tick();
    println!("after seek {}", c.pos);
    assert!(c.pos > 3.1 && c.pos < 4.);

    c.reset_playback();
    let first = c.times.partition_point(|&t| t < 1.);
    let last = c.times.partition_point(|&t| t < 2.);
    c.marks.bounds.first = Some(first);
    c.marks.bounds.last = Some(last);
    c.pos = c.times[last];
    c.toggle().unwrap();
    assert_eq!(c.pos, c.times[first]);
    std::thread::sleep(Duration::from_millis(250));
    c.tick();
    c.toggle().unwrap();
    let paused = c.pos;
    assert!(paused > c.times[first] && paused < c.times[last]);
    c.toggle().unwrap();
    assert_eq!(c.pos, paused);
    c.sink.as_ref().unwrap().0.sleep_until_end();
    c.tick();
    assert!(!c.playing());
    assert_eq!(c.frame_index(), last);
    c.toggle().unwrap();
    assert_eq!(c.pos, c.times[first]);
    c.seek(3.).unwrap();
    assert!(!c.playing());
    c.toggle().unwrap();
    assert_eq!(c.pos, c.times[first]);

    c.reset_playback();
    c.marks.bounds.last = Some(first);
    c.toggle().unwrap();
    c.sink.as_ref().unwrap().0.sleep_until_end();
    c.tick();
    assert_eq!(c.frame_index(), first);
    assert!(!c.playing());
}

#[test]
fn jpeg_boundary_crosses_read_buffer() {
    let mut writer = PreviewWriter {
        out: Vec::new(),
        ends: vec![0],
        offset: 0,
        prev: 0,
    };
    writer.write_all(&[0, 255]).unwrap();
    writer.write_all(&[217, 0, 255, 217]).unwrap();
    assert_eq!(writer.ends, vec![0, 3, 6]);
    assert_eq!(writer.out, [0, 255, 217, 0, 255, 217]);
}
