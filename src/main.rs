use anyhow::{Result, ensure};
use max_headroom_effect::{Job, Settings, generate, review};
use std::{env, path::Path};
fn main() -> Result<()> {
    let a: Vec<_> = env::args().collect();
    if a.len() == 3 && a[1] == "review" {
        return review::create(Path::new(&a[2]));
    }
    let compare = (4..=5).contains(&a.len()) && a[1] == "compare";
    ensure!(
        compare || (a.len() == 9 && a[1] == "generate"),
        "Usage: compare INPUT NEW_DIRECTORY [SEED] | generate INPUT NEW_DIRECTORY SEED MODE INTERVAL_S COPIES LENGTH_MS | review DIRECTORY"
    );
    let mut settings = Settings {
        seed: a.get(4).map_or(Ok(42), |v| v.parse())?,
        ..Default::default()
    };
    if !compare {
        settings.mode = a[5].parse()?;
        settings.interval = a[6].parse()?;
        settings.copies = a[7].parse()?;
        settings.millis = a[8].parse()?;
    }
    generate(&Job::default(), &a[2], Path::new(&a[3]), settings, compare)?;
    Ok(())
}
