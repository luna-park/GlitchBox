use anyhow::{Context, Result, ensure};
use std::{
    io::Read,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

#[derive(Default)]
pub struct Job(AtomicBool);
impl Job {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed)
    }
    pub fn cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
    pub fn run(&self, c: &mut Command) -> Result<Vec<u8>> {
        ensure!(!self.cancelled(), "Отменено");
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
        let drain = |mut pipe: Box<dyn Read + Send>| {
            thread::spawn(move || {
                let mut data = Vec::new();
                pipe.read_to_end(&mut data).map(|_| data)
            })
        };
        let out = drain(Box::new(child.stdout.take().unwrap()));
        let err = drain(Box::new(child.stderr.take().unwrap()));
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
        ensure!(!self.cancelled(), "Отменено");
        ensure!(
            status.success(),
            "{:?}: {}",
            c.get_program(),
            String::from_utf8_lossy(&errors)
        );
        Ok(bytes)
    }
}
