//! One replaceable, local MP4 cache. Only used for a validated saved timeline.
use anyhow::{Result, ensure};
use glitchbox::{Job, Unit, Visuals, manual::Block};
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom, Write};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};

const LIMIT: u64 = 512 * 1024 * 1024;
const HEADER: u64 = 64;

pub(super) struct Cache {
    path: PathBuf,
    key: [u8; 32],
}

impl Cache {
    pub fn new(dir: &Path, source_hash: &str, blocks: &[Block], visuals: Visuals) -> Result<Self> {
        // Bump the format marker for any incompatible render change within a release.
        let mut hash = Sha256::new();
        hash.update(b"GlitchBox render v2");
        hash.update(env!("CARGO_PKG_VERSION"));
        hash.update(source_hash);
        serde_json::to_writer(&mut hash, &(blocks, visuals))?;
        Ok(Self {
            path: dir.join("last-render.bin"),
            key: hash.finalize().into(),
        })
    }

    pub fn restore(&self, job: &Job, to: &Path) -> Result<bool> {
        let Ok(mut file) = File::open(&self.path) else {
            return Ok(false);
        };
        let length = file.metadata()?.len();
        if !(HEADER + 1..=LIMIT + HEADER).contains(&length) {
            return Ok(false);
        }
        let mut key = [0; 32];
        file.read_exact(&mut key)?;
        if key != self.key {
            return Ok(false);
        }
        let mut expected = [0; 32];
        file.read_exact(&mut expected)?;
        let mut tmp = tempfile::NamedTempFile::new_in(to.parent().unwrap())?;
        let actual = transfer(
            job,
            "Проверка готового монтажа",
            &mut file,
            tmp.as_file_mut(),
            length - HEADER,
        )?;
        if expected != actual {
            return Ok(false);
        }
        tmp.persist_noclobber(to)?;
        Ok(true)
    }

    pub fn store(&self, job: &Job, from: &Path) -> Result<()> {
        let mut file = File::open(from)?;
        let len = file.metadata()?.len();
        if len == 0 || len > LIMIT {
            return Ok(());
        }
        let dir = self.path.parent().unwrap();
        fs::create_dir_all(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.seek(SeekFrom::Start(HEADER))?;
        let digest = transfer(
            job,
            "Сохранение готового монтажа",
            &mut file,
            tmp.as_file_mut(),
            len,
        )?;
        tmp.rewind()?;
        tmp.write_all(&self.key)?;
        tmp.write_all(&digest)?;
        job.check()?;
        tmp.persist(&self.path)?;
        Ok(())
    }
}

fn transfer(
    job: &Job,
    label: &'static str,
    src: &mut File,
    dest: &mut File,
    len: u64,
) -> Result<[u8; 32]> {
    job.stage(label, Unit::Bytes, len);
    let mut hash = Sha256::new();
    let mut buf = vec![0; 256 * 1024];
    let mut done = 0;
    while done < len {
        job.check()?;
        let n = src.read(&mut buf)?;
        ensure!(n != 0, "Неполный файл кэша");
        dest.write_all(&buf[..n])?;
        hash.update(&buf[..n]);
        done += n as u64;
        job.update(done);
    }
    job.check()?;
    ensure!(done == len, "Размер файла изменился");
    Ok(hash.finalize().into())
}

#[test]
fn validate_before_reuse() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let source = path.join("original.mp4");
    let dest = path.join("restored.mp4");
    let job = Job::default();
    let cache = Cache::new(path, "one", &[], Visuals::default()).unwrap();
    fs::write(&source, b"render").unwrap();
    cache.store(&job, &source).unwrap();
    for other in [
        Cache::new(path, "two", &[], Visuals::default()).unwrap(),
        Cache::new(
            path,
            "one",
            &[],
            Visuals {
                rgb: true,
                ..Default::default()
            },
        )
        .unwrap(),
        Cache::new(
            path,
            "one",
            &[Block {
                effect: Default::default(),
                start: 1,
                end: 3,
                copies: 2,
                freeze: Default::default(),
            }],
            Visuals::default(),
        )
        .unwrap(),
    ] {
        assert!(!other.restore(&job, &dest).unwrap());
    }
    let cancelled = Job::default();
    cancelled.cancel();
    assert!(cache.store(&cancelled, &source).is_err());
    assert!(cache.restore(&job, &dest).unwrap());
    assert_eq!(fs::read(&dest).unwrap(), b"render");
    let mut bytes = fs::read(&cache.path).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(&cache.path, bytes).unwrap();
    assert!(!cache.restore(&job, &path.join("bad")).unwrap());
    assert!(!path.join("bad").exists());
}
