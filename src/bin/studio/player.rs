use anyhow::{Context, Result, ensure};
use eframe::egui::{self, ColorImage, TextureHandle};
use glitchbox::{Event, Job, Settings, Unit, generate};
use rodio::{OutputStream, OutputStreamBuilder, Sink, buffer::SamplesBuffer};
use std::io::{Read, Seek, SeekFrom};
use std::ops::Range;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::TempDir;

fn index_frames(job: &Job, file: &mut std::fs::File) -> Result<Vec<usize>> {
    let mut ends = vec![0];
    let mut offset = 0;
    let mut prev = 0;
    let mut buf = vec![0; 128 * 1024];
    loop {
        job.check()?;
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        for (i, &byte) in buf[..n].iter().enumerate() {
            if prev == 255 && byte == 217 {
                ends.push(offset + i + 1);
            }
            prev = byte;
        }
        offset += n;
        job.update((ends.len() - 1) as u64);
    }
    Ok(ends)
}

pub struct Clip {
    pub file: PathBuf,
    pub sha256: String,
    pub times: Vec<f64>,
    pub settings: Option<Settings>,
    pub events: Vec<Event>,
    pub levels: Vec<f32>,
    pub duration: f64,
    pub pos: f64,
    _folder: Option<TempDir>,
    audio: SamplesBuffer,
    frames: std::fs::File,
    pub(super) marks: super::export_range::Marks,
    ends: Vec<usize>,
    texture: Option<(usize, TextureHandle)>,
    sink: Option<(Sink, OutputStream)>,
}

impl Clip {
    pub fn load(job: &Job, source: &Path, settings: Option<Settings>) -> Result<Self> {
        if settings.is_none() {
            return Self::load_source(job, source, None);
        }
        Self::prepare(job, source, settings, None)
    }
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
        for e in &self.events {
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
        let mut clip = Self::prepare(job, source, None, None)?;
        clip.sha256 = hash;
        Ok(clip)
    }
    pub fn prepare(
        job: &Job,
        source: &Path,
        settings: Option<Settings>,
        edits: Option<Vec<glitchbox::manual::Block>>,
    ) -> Result<Self> {
        let input = source.to_str().context("Путь к файлу")?;
        let (file, folder, events) = if let Some(blocks) = edits {
            let tmp = tempfile::tempdir()?;
            let file = tmp.path().join("manual.mp4");
            let events = glitchbox::manual::apply_visuals(
                job,
                input,
                &file,
                &blocks,
                settings.unwrap_or_default().visuals,
            )?;
            (file, Some(tmp), events)
        } else if let Some(opts) = settings {
            let tmp = tempfile::tempdir()?;
            let output = tmp.path().join("render");
            let events = generate(job, input, &output, opts, false)?;
            (output.join(format!("{}.mp4", opts.mode)), Some(tmp), events)
        } else {
            (source.to_owned(), None, vec![])
        };
        let (times, delta) = glitchbox::timeline(job, file.to_str().context("Путь к файлу")?)?;
        let sound = glitchbox::audio(delta, *times.last().unwrap());
        let raw = job
            .ffmpeg(
                glitchbox::media_tool("ffmpeg")?
                    .args(["-v", "error", "-i"])
                    .arg(&file)
                    .args([
                        "-map", "0:a:0", "-af", &sound, "-ac", "2", "-ar", "48000", "-f", "f32le",
                        "-",
                    ]),
                "Подготовка звука",
                Unit::Micros,
                (*times.last().unwrap() * 1e6) as u64,
            )
            .context("Не удалось прочитать звук. Проверьте наличие аудиодорожки")?;
        let audio: Vec<_> = raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&x| f32::from_le_bytes(x))
            .collect();
        drop(raw);
        ensure!(!audio.is_empty(), "Нет звука");
        let levels = audio
            .chunks(1920)
            .map(|p| (p.iter().map(|x| x * x).sum::<f32>() / p.len() as f32).sqrt())
            .collect();
        let filter = "scale=768:432:force_original_aspect_ratio=decrease:force_divisible_by=2";
        let mut frames = tempfile::tempfile()?;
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
            Some(&mut frames),
        )?;
        job.stage("Индексация кадров", Unit::Frames, (times.len() - 1) as u64);
        // The encoder writes a stream of JPEGs without embedded thumbnails.
        frames.rewind()?;
        let ends = index_frames(job, &mut frames)?;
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
            settings,
            events,
            levels,
            duration,
            pos: 0.,
            _folder: folder,
            audio: SamplesBuffer::new(2, 48000, audio),
            marks: Default::default(),
            frames,
            ends,
            texture: None,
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
    pub fn seek(&mut self, t: f64) -> Result<()> {
        self.pos = t.clamp(0., self.duration);
        if let Some((sink, _)) = &self.sink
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
        if self.pos >= self.duration {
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
            sink.append(self.audio.clone());
            self.sink = Some((sink, stream));
            self.seek(self.pos)?;
        }
        self.sink.as_ref().unwrap().0.play();
        Ok(())
    }
    pub fn tick(&mut self) {
        if let Some((sink, _)) = &self.sink {
            if sink.empty() {
                self.sink = None;
                self.pos = self.duration;
            } else if !sink.is_paused() {
                self.pos = sink.get_pos().as_secs_f64().min(self.duration);
            }
        }
    }
    #[cfg(test)]
    pub fn save(&self, to: &Path) -> Result<()> {
        ensure!(self.settings.is_some(), "Сначала создайте эффект");
        export(&Job::default(), &self.file, to)
    }
}
pub(super) fn export_region(job: &Job, from: &Path, to: &Path, range: Range<f64>) -> Result<()> {
    ensure!(
        range.start >= 0. && range.end.is_finite() && range.end > range.start,
        "Пустой участок"
    );
    ensure!(!to.exists(), "Выберите новое имя файла");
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
    export(job, &path, to)
}
pub(super) fn export(job: &Job, from: &Path, to: &Path) -> Result<()> {
    use std::io::{Read, Write};
    ensure!(!to.exists(), "Выберите новое имя файла");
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
    tmp.persist_noclobber(to)
        .context("Не удалось сохранить MP4 без перезаписи")?;
    Ok(())
}
#[test]
#[ignore = "Requires STUDIO_INPUT, FFmpeg and an audio output"]
fn muted_playback_clock() {
    let path = std::env::var_os("STUDIO_INPUT").unwrap();
    let mut c = Clip::load(&Job::default(), Path::new(&path), None).unwrap();
    let stream = OutputStreamBuilder::open_default_stream().unwrap();
    let sink = Sink::connect_new(stream.mixer());
    sink.pause();
    sink.set_volume(0.);
    sink.append(c.audio.clone());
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
}

#[test]
fn jpeg_boundary_crosses_read_buffer() {
    use std::io::Write;
    let mut file = tempfile::tempfile().unwrap();
    let n = 128 * 1024;
    file.write_all(&vec![0; n - 1]).unwrap();
    file.write_all(&[255, 217, 0, 255, 217]).unwrap();
    file.rewind().unwrap();
    assert_eq!(
        index_frames(&Job::default(), &mut file).unwrap(),
        vec![0, n + 1, n + 4]
    );
}
