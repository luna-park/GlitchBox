use anyhow::{Result, ensure};
use glitchbox::{Job, Unit};
use rodio::{Sink, Source, buffer::SamplesBuffer, source::SeekError};
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::{fs::File, path::Path, time::Duration};
use tempfile::NamedTempFile;

const RATE: u32 = 48000;
const CHANNELS: u16 = 2;
const FRAME: u64 = 8; // two little-endian f32 samples
const WINDOW: usize = 1920; // 20 ms of interleaved audio
const RAM_LIMIT: u64 = 32 * 1024 * 1024;

pub(super) enum Audio {
    Short(SamplesBuffer),
    Long(NamedTempFile, u64),
}
impl Audio {
    pub fn load(job: &Job, file: &Path, filter: &str, duration: f64) -> Result<(Self, Vec<f32>)> {
        let mut cmd = glitchbox::media_tool("ffmpeg")?;
        cmd.args(["-v", "error", "-i"]).arg(file).args([
            "-map", "0:a:0", "-af", filter, "-ac", "2", "-ar", "48000", "-f", "f32le", "-",
        ]);
        let total = (duration * 1e6) as u64;
        let mut disk = if duration * RATE as f64 * FRAME as f64 > RAM_LIMIT as f64 {
            Some(NamedTempFile::new()?)
        } else {
            None
        };
        let bytes = job.ffmpeg_output(
            &mut cmd,
            "Подготовка звука",
            Unit::Micros,
            total,
            disk.as_mut()
                .map(|f| f.as_file_mut() as &mut (dyn std::io::Write + Send)),
        )?;
        let mut levels = Vec::new();
        let rms = |s: &[f32]| (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt();
        let audio = if let Some(file) = disk {
            let len = file.as_file().metadata()?.len();
            ensure!(len > 0 && len % FRAME == 0, "Неполная звуковая дорожка");
            let mut reader = BufReader::with_capacity(128 * 1024, file.reopen()?);
            let mut buf = [0u8; WINDOW * 4];
            let mut samples = [0f32; WINDOW];
            job.stage("Подготовка звуковой волны", Unit::Bytes, len);
            let mut remaining = len as usize;
            while remaining != 0 {
                job.check()?;
                let count = remaining.min(buf.len());
                reader.read_exact(&mut buf[..count])?;
                for (s, &b) in samples.iter_mut().zip(buf[..count].as_chunks::<4>().0) {
                    *s = f32::from_le_bytes(b);
                }
                levels.push(rms(&samples[..count / 4]));
                remaining -= count;
                job.update(len - remaining as u64);
            }
            Self::Long(file, len)
        } else {
            ensure!(!bytes.is_empty(), "Нет звука");
            let audio: Vec<_> = bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&x| f32::from_le_bytes(x))
                .collect();
            levels.extend(audio.chunks(WINDOW).map(rms));
            Self::Short(SamplesBuffer::new(CHANNELS, RATE, audio))
        };
        Ok((audio, levels))
    }
    pub fn append_region(&self, sink: &Sink, start: f64, end: f64) -> Result<()> {
        match self {
            Self::Short(samples) => sink.append(segment(samples.clone(), start, end)?),
            Self::Long(file, len) => {
                sink.append(segment(Stream::new(file.reopen()?, *len), start, end)?)
            }
        }
        Ok(())
    }
    pub fn append(&self, sink: &Sink) -> Result<()> {
        match self {
            Self::Short(samples) => sink.append(samples.clone()),
            Self::Long(file, len) => sink.append(Stream::new(file.reopen()?, *len)),
        }
        Ok(())
    }
}

// Cut on whole stereo frames, independently of the UI repaint frequency.
struct Segment<S>(std::iter::Take<S>);

fn segment<S: Source>(mut source: S, start: f64, end: f64) -> Result<Segment<S>> {
    source
        .try_seek(Duration::from_secs_f64(start))
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let frame = |t: f64| (t * RATE as f64).round() as usize;
    Ok(Segment(
        source.take((frame(end) - frame(start)) * CHANNELS as usize),
    ))
}

impl<S: Source> Iterator for Segment<S> {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        self.0.next()
    }
}

impl<S: Source> Source for Segment<S> {
    fn channels(&self) -> u16 {
        CHANNELS
    }
    fn sample_rate(&self) -> u32 {
        RATE
    }
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

struct Stream {
    reader: BufReader<File>,
    len: u64,
    channel: u64,
}
impl Stream {
    fn new(file: File, len: u64) -> Self {
        Self {
            reader: BufReader::with_capacity(128 * 1024, file),
            len,
            channel: 0,
        }
    }
}
impl Iterator for Stream {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        let mut bytes = [0; 4];
        self.reader.read_exact(&mut bytes).ok()?;
        self.channel ^= 1;
        Some(f32::from_le_bytes(bytes))
    }
}
impl Source for Stream {
    fn channels(&self) -> u16 {
        CHANNELS
    }
    fn sample_rate(&self) -> u32 {
        RATE
    }
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn total_duration(&self) -> Option<Duration> {
        Some(Duration::from_secs_f64(
            self.len as f64 / FRAME as f64 / RATE as f64,
        ))
    }
    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        let frame = (pos.as_secs_f64() * RATE as f64).round() as u64;
        let offset = (frame.min(self.len / FRAME) * FRAME + self.channel * 4).min(self.len);
        self.reader
            .seek(SeekFrom::Start(offset))
            .map_err(|e| SeekError::Other(Box::new(e)))?;
        Ok(())
    }
}
#[test]
fn seek_stereo_pcm() {
    use std::io::Write;
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(
        &(0..96000)
            .flat_map(|x| (x as f32).to_le_bytes())
            .collect::<Vec<_>>(),
    )
    .unwrap();
    file.rewind().unwrap();
    let mut s = Stream::new(file, 96000 * 4);
    let slice = segment(&mut s, 0.25, 0.5).unwrap().collect::<Vec<_>>();
    assert_eq!(slice.len(), 24000);
    assert_eq!(slice.first(), Some(&24000.));
    assert_eq!(slice.last(), Some(&47999.));
    s.try_seek(Duration::from_millis(500)).unwrap();
    assert_eq!(s.next(), Some(48000.));
    s.try_seek(Duration::ZERO).unwrap();
    assert_eq!(s.next(), Some(1.));
    s.try_seek(Duration::from_secs(2)).unwrap();
    assert_eq!(s.next(), None);
}
