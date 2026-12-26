use anyhow::{Context, Result, ensure};
use std::{
    io::{BufRead, BufReader, Read},
    process::{Command, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Frames,
    Bytes,
    Micros,
    Steps,
}

#[derive(Clone, Copy, Debug)]
pub struct Progress {
    pub label: &'static str,
    pub done: u64,
    pub total: u64,
    pub unit: Unit,
    pub started: Instant,
    pub updated: Instant,
}
impl Progress {
    pub fn fraction(&self) -> Option<f32> {
        (self.total > 0).then(|| (self.done as f32 / self.total as f32).min(1.))
    }
}

pub struct Job {
    cancelled: AtomicBool,
    progress: Mutex<Progress>,
}
impl Default for Job {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            cancelled: AtomicBool::new(false),
            progress: Mutex::new(Progress {
                label: "Подготовка",
                done: 0,
                total: 0,
                unit: Unit::Steps,
                started: now,
                updated: now,
            }),
        }
    }
}

impl Job {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed)
    }
    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
    pub fn check(&self) -> Result<()> {
        ensure!(!self.cancelled(), "Отменено");
        Ok(())
    }
    pub fn snapshot(&self) -> Progress {
        *self.progress.lock().unwrap()
    }
    pub fn stage(&self, label: &'static str, unit: Unit, total: u64) {
        let mut p = self.progress.lock().unwrap();
        *p = Progress {
            label,
            unit,
            total,
            done: 0,
            started: p.started,
            updated: Instant::now(),
        };
    }
    pub fn step(&self, label: &'static str) {
        self.stage(label, Unit::Steps, 0)
    }
    pub fn update(&self, n: u64) {
        let mut p = self.progress.lock().unwrap();
        if n > p.done {
            p.done = n;
            p.updated = Instant::now()
        }
    }
    pub fn ffmpeg(
        &self,
        c: &mut Command,
        label: &'static str,
        unit: Unit,
        total: u64,
    ) -> Result<Vec<u8>> {
        self.ffmpeg_output(c, label, unit, total, None)
    }

    pub fn ffmpeg_output(
        &self,
        c: &mut Command,
        label: &'static str,
        unit: Unit,
        total: u64,
        output: Option<&mut (dyn std::io::Write + Send)>,
    ) -> Result<Vec<u8>> {
        self.stage(label, unit, total);
        c.args(["-nostats", "-stats_period", "0.25", "-progress", "pipe:2"]);
        self.execute(c, Some(unit), false, output)
    }
    pub(crate) fn probe(&self, c: &mut Command, frames: u64) -> Result<Vec<u8>> {
        self.stage("Чтение временных меток", Unit::Frames, frames);
        self.execute(c, None, true, None)
    }
    pub fn run(&self, c: &mut Command) -> Result<Vec<u8>> {
        self.execute(c, None, false, None)
    }

    fn execute(
        &self,
        c: &mut Command,
        measure: Option<Unit>,
        probe: bool,
        output: Option<&mut (dyn std::io::Write + Send)>,
    ) -> Result<Vec<u8>> {
        self.check()?;
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x08000000);
        }
        let mut child = c
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("Не удалось запустить {:?}", c.get_program()))?;
        let mut stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        thread::scope(|scope| -> Result<Vec<u8>> {
            let out = scope.spawn(move || -> std::io::Result<Vec<u8>> {
                let mut bytes = Vec::new();
                if let Some(file) = output {
                    std::io::copy(&mut stdout, file)?;
                } else if probe {
                    let mut reader = BufReader::new(stdout);
                    let mut count = 0;
                    loop {
                        let from = bytes.len();
                        if reader.read_until(b'\n', &mut bytes)? == 0 {
                            break;
                        }
                        if bytes[from..]
                            .trim_ascii_start()
                            .starts_with(b"\"best_effort_timestamp_time\"")
                        {
                            count += 1;
                            self.update(count);
                        }
                    }
                } else {
                    stdout.read_to_end(&mut bytes)?;
                }
                Ok(bytes)
            });
            let err = scope.spawn(move || -> std::io::Result<Vec<u8>> {
                let mut errors = Vec::new();
                let mut reader = BufReader::new(stderr);
                let mut line = Vec::new();
                while reader.read_until(b'\n', &mut line)? > 0 {
                    let msg = String::from_utf8_lossy(&line);
                    if let Some(unit) = measure
                        && let Some(n) = progress_value(&msg, unit)
                    {
                        self.update(n)
                    } else if measure.is_none()
                        || !msg.split_once('=').is_some_and(|(key, _)| {
                            key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                        })
                    {
                        errors.extend_from_slice(&line)
                    }
                    line.clear();
                }
                Ok(errors)
            });
            let status = loop {
                if self.cancelled() {
                    let _ = child.kill();
                    break child.wait()?;
                }
                if let Some(result) = child.try_wait()? {
                    break result;
                }
                thread::sleep(Duration::from_millis(25));
            };
            let bytes = out.join().map_err(|_| anyhow::anyhow!("stdout"))??;
            let errors = err.join().map_err(|_| anyhow::anyhow!("stderr"))??;
            self.check()?;
            ensure!(
                status.success(),
                "{:?}: {}",
                c.get_program(),
                String::from_utf8_lossy(&errors)
            );
            Ok(bytes)
        })
    }
}
fn progress_value(line: &str, unit: Unit) -> Option<u64> {
    let key = match unit {
        Unit::Frames => "frame=",
        Unit::Micros => "out_time_us=",
        _ => return None,
    };
    line.strip_prefix(key)?.trim().parse().ok()
}
#[test]
fn measurements_are_stage_local() {
    let job = Job::default();
    let start = job.snapshot().started;
    assert_eq!(job.snapshot().fraction(), None);
    job.stage("test", Unit::Frames, 200);
    job.update(50);
    job.update(40);
    assert_eq!(job.snapshot().fraction(), Some(0.25));
    job.step("wait");
    assert_eq!(job.snapshot().started, start);
    assert_eq!(job.snapshot().done, 0);
    assert_eq!(progress_value("frame= 101\r\n", Unit::Frames), Some(101));
    assert_eq!(progress_value("out_time_us=1234", Unit::Micros), Some(1234));
    assert_eq!(progress_value("out_time_us=N/A", Unit::Micros), None);
    assert_eq!(progress_value("fps=30", Unit::Frames), None);
}
