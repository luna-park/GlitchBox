use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use std::{collections::BTreeMap, fs, io::Write, path::Path};

#[derive(Deserialize)]
struct Report {
    duration: f64,
    variants: BTreeMap<char, Vec<Insert>>,
}

#[derive(Deserialize)]
struct Insert {
    source_s: [f64; 2],
    first_insert_s: f64,
    copies: usize,
}

fn page(json: &str) -> Result<String> {
    let report: Report = serde_json::from_str(json)?;
    ensure!(report.duration > 0., "Некорректная длительность");
    for mode in 'A'..='E' {
        let events = report
            .variants
            .get(&mode)
            .with_context(|| format!("Нет плана {mode}"))?;
        let mut last = 0.;
        let mut offset = 0.;
        for event in events {
            let [a, b] = event.source_s;
            ensure!(
                a >= last
                    && a < b
                    && b <= report.duration
                    && event.copies > 0
                    && (event.first_insert_s - b - offset).abs() < 0.0001,
                "Некорректная вставка {mode}"
            );
            last = b;
            offset += (b - a) * event.copies as f64;
        }
    }
    // Never let a string in a local report close the data script.
    let icon = STANDARD.encode(include_bytes!("../assets/brand/tv.png"));
    Ok(include_str!("review.html")
        .replace("__TV__", &icon)
        .replace("__PLAN__", &json.replace('<', "\\u003c")))
}

pub fn create(dir: &Path) -> Result<()> {
    for mode in 'A'..='E' {
        ensure!(
            dir.join(format!("{mode}.mp4")).is_file(),
            "Нет файла {mode}.mp4"
        );
    }
    let html = page(&fs::read_to_string(dir.join("plan.json")).context("Чтение plan.json")?)?;
    let path = dir.join("review.html");
    fs::File::create_new(&path)
        .with_context(|| format!("Не удалось создать {} без перезаписи", path.display()))?
        .write_all(html.as_bytes())?;
    println!("{}", path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn embedded_data_cannot_close_script() {
        let data = r#"{"duration":2,"variants":{"A":[],"B":[],"C":[],"D":[],"E":[]},"note":"</script><img>"}"#;
        assert!(page(data).unwrap().contains(r#"\u003c/script>\u003cimg>"#));
        assert!(page(&data.replace("\"D\"", "\"X\"")).is_err());
    }
    #[test]
    fn invalid_offset_is_rejected() {
        let data = r#"{"duration":2,"variants":{"A":[{"source_s":[0,1],"first_insert_s":1.5,"copies":2}],"B":[],"C":[],"D":[],"E":[]}}"#;
        assert!(page(data).is_err());
    }
}
