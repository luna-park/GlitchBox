use anyhow::{Context, Result, ensure};
use eframe::egui::{self, ColorImage, TextureHandle};
use max_headroom_effect::{Event, Job, Settings, generate};
use rodio::{OutputStream, OutputStreamBuilder, Sink, buffer::SamplesBuffer};
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use tempfile::TempDir;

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
    audio: Vec<f32>,
    frames: Vec<u8>,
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
    pub fn source_position(&self) -> f64 {
        let mut pos = self.pos;
        let mut offset = 0.;
        for e in &self.events {
            let width = e.source_s[1] - e.source_s[0];
            if self.pos < e.first_insert_s {
                break;
            }
            if self.pos < e.first_insert_s + width * e.copies as f64 {
                pos = e.source_s[0] + (self.pos - e.first_insert_s) % width;
                offset = 0.;
                break;
            }
            offset += width * e.copies as f64;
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
        edits: Option<Vec<max_headroom_effect::manual::Block>>,
    ) -> Result<Self> {
        let input = source.to_str().context("Путь к файлу")?;
        let (file, folder, events) = if let Some(blocks) = edits {
            let tmp = tempfile::tempdir()?;
            let file = tmp.path().join("manual.mp4");
            let events = max_headroom_effect::manual::apply(job, input, &file, &blocks)?;
            (file, Some(tmp), events)
        } else if let Some(opts) = settings {
            let tmp = tempfile::tempdir()?;
            let output = tmp.path().join("render");
            let events = generate(job, input, &output, opts, false)?;
            (output.join(format!("{}.mp4", opts.mode)), Some(tmp), events)
        } else {
            (source.to_owned(), None, vec![])
        };
        let times = max_headroom_effect::timeline(job, file.to_str().context("Путь к файлу")?)?.0;
        let raw = job
            .run(
                Command::new("ffmpeg")
                    .args(["-v", "error", "-i"])
                    .arg(&file)
                    .args([
                        "-map",
                        "0:a:0",
                        "-af",
                        "aresample=async=1:first_pts=0",
                        "-ac",
                        "2",
                        "-ar",
                        "48000",
                        "-f",
                        "f32le",
                        "-",
                    ]),
            )
            .context("Не удалось прочитать звук. Проверьте наличие аудиодорожки")?;
        let audio: Vec<_> = raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&x| f32::from_le_bytes(x))
            .collect();
        ensure!(!audio.is_empty(), "Нет звука");
        let levels = audio
            .chunks(1920)
            .map(|p| (p.iter().map(|x| x * x).sum::<f32>() / p.len() as f32).sqrt())
            .collect();
        let filter = "scale=768:432:force_original_aspect_ratio=decrease:force_divisible_by=2";
        let frames = job.run(
            Command::new("ffmpeg")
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
                    "image2pipe",
                    "-",
                ]),
        )?;
        // The encoder writes a stream of JPEGs without embedded thumbnails.
        let mut ends = vec![0];
        for (i, pair) in frames.windows(2).enumerate() {
            if pair == [255, 217] {
                ends.push(i + 2)
            }
        }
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
            audio,
            frames,
            ends,
            texture: None,
            sink: None,
        })
    }
    pub fn frame(&mut self, ctx: &egui::Context) -> Result<&TextureHandle> {
        let i = self
            .times
            .partition_point(|&v| v <= self.pos)
            .saturating_sub(1)
            .min(self.ends.len() - 2);
        if self.texture.as_ref().is_none_or(|(last, _)| *last != i) {
            let im =
                image::load_from_memory(&self.frames[self.ends[i]..self.ends[i + 1]])?.into_rgb8();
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
            sink.append(SamplesBuffer::new(2, 48000, self.audio.clone()));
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
    pub fn save(&self, to: &Path) -> Result<()> {
        ensure!(self.settings.is_some(), "Сначала создайте эффект");
        let mut src = std::fs::File::open(&self.file)?;
        let mut dest = std::fs::File::create_new(to).context("Выберите новое имя файла")?;
        std::io::copy(&mut src, &mut dest)?;
        Ok(())
    }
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
    sink.append(SamplesBuffer::new(2, 48000, c.audio.clone()));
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
