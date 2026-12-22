use anyhow::{Result, ensure};
use glitchbox::{Job, Settings, generate, review};
use std::{env, path::Path};
fn main() -> Result<()> {
    let mut a: Vec<_> = env::args().collect();
    if a.get(1).is_some_and(|s| s == "preset") {
        ensure!(
            (5..=6).contains(&a.len()),
            "preset INPUT NEW_DIRECTORY FILE.gbpreset [SEED]"
        );
        let preset = glitchbox::preset::Preset::read(Path::new(&a[4]))?;
        let settings = preset.with_seed(a.get(5).map(|s| s.parse()).transpose()?);
        generate(&Job::default(), &a[2], Path::new(&a[3]), settings, false)?;
        return Ok(());
    }
    let mut visuals = glitchbox::Visuals::default();
    if matches!(a.get(1).map(String::as_str), Some("generate" | "insert"))
        && let Some(flags) = a.last().and_then(|x| x.strip_prefix("--fx="))
    {
        for flag in flags.split(',') {
            match flag {
                "rgb" => visuals.rgb = true,
                "vhs" => visuals.vhs = true,
                "datamosh" => visuals.datamosh = true,
                "digital" => visuals.digital = true,
                "whole" => visuals.whole = true,
                "strong" => visuals.strong = true,
                _ => anyhow::bail!("Unknown --fx option: {flag}"),
            }
        }
        ensure!(
            visuals.count() > 0
                || (a[1] == "generate"
                    && visuals.strong
                    && !visuals.whole
                    && a.get(12)
                        .is_some_and(|names| names.split(',').any(|name| name == "datamosh"))),
            "--fx requires at least one visual effect"
        );
        a.pop();
    }
    if a.len() == 3 && a[1] == "review" {
        return review::create(Path::new(&a[2]));
    }
    if a.get(1).is_some_and(|s| s == "insert") {
        use glitchbox::{
            Effect,
            insert::{Kind, Options},
        };
        ensure!(
            a.len() == 11,
            "insert INPUT NEW_DIRECTORY SEED DURATION_MS PROBABILITY GAP_MS MODES keep|extend sound|mute [--fx=LIST]"
        );
        let mut o = Options {
            duration_ms: a[5].parse()?,
            probability: a[6].parse()?,
            gap_ms: a[7].parse()?,
            ..Default::default()
        };
        if a[8] != "mix" {
            o.allowed.fill(false);
            for mode in a[8].split(',') {
                let i = Kind::ALL
                    .iter()
                    .position(|k| k.name().eq_ignore_ascii_case(mode))
                    .ok_or_else(|| anyhow::anyhow!("Unknown insert mode: {mode}"))?;
                o.allowed[i] = true;
            }
        }
        ensure!(
            matches!(a[9].as_str(), "keep" | "extend")
                && matches!(a[10].as_str(), "sound" | "mute"),
            "Expected keep|extend and sound|mute"
        );
        o.extend = a[9] == "extend";
        o.sound = a[10] == "sound";
        let settings = Settings {
            visuals,
            effect: Some(Effect::Insert(Default::default())),
            insert: o,
            seed: a[4].parse()?,
            ..Default::default()
        };
        generate(&Job::default(), &a[2], Path::new(&a[3]), settings, false)?;
        return Ok(());
    }
    let compare = (4..=5).contains(&a.len()) && a[1] == "compare";
    ensure!(
        compare || ((9..=13).contains(&a.len()) && a[1] == "generate"),
        "Usage: preset INPUT NEW_DIRECTORY FILE.gbpreset [SEED] | compare INPUT NEW_DIRECTORY [SEED] | generate INPUT NEW_DIRECTORY SEED MODE INTERVAL_S COPIES LENGTH_MS [stutter|micro|freeze|reverse|mix] [MICRO_FRAMES] [MIX_TYPES|all] [FREEZE_STYLES] [--fx=LIST] | insert INPUT NEW_DIRECTORY SEED DURATION_MS PROBABILITY GAP_MS MODES keep|extend sound|mute [--fx=LIST] | review DIRECTORY"
    );
    let mut settings = Settings {
        visuals,
        seed: a.get(4).map_or(Ok(42), |v| v.parse())?,
        ..Default::default()
    };
    if !compare {
        settings.mode = a[5].parse()?;
        settings.interval = a[6].parse()?;
        settings.copies = a[7].parse()?;
        settings.millis = a[8].parse()?;
        if let Some(name) = a.get(9) {
            use glitchbox::Effect;
            settings.effect = match name.as_str() {
                "stutter" => Some(Effect::Stutter),
                "micro" => Some(Effect::Micro),
                "freeze" => Some(Effect::Freeze),
                "reverse" => Some(Effect::Reverse),
                "mix" => None,
                _ => anyhow::bail!("Unknown effect: {name}"),
            };
        }
        if let Some(n) = a.get(10) {
            settings.micro_frames = n.parse()?;
        }
        if let Some(types) = a.get(11).filter(|v| v.as_str() != "all") {
            ensure!(settings.effect.is_none(), "MIX_TYPES requires mix");
            settings.mix.speech.fill(false);
            settings.mix.random_insert = false;
            for name in types.split(',') {
                match name {
                    "insert" => settings.mix.random_insert = true,
                    "stutter" => settings.mix.speech[0] = true,
                    "micro" => settings.mix.speech[1] = true,
                    "freeze" => settings.mix.speech[2] = true,
                    "reverse" => settings.mix.speech[3] = true,
                    _ => anyhow::bail!("Unknown Mix effect: {name}"),
                }
            }
        }
        if let Some(names) = a.get(12) {
            let mut style = glitchbox::FreezeStyle::default();
            for name in names.split(',') {
                match name {
                    "classic" if names == "classic" => {}
                    "random" => settings.random_freeze = true,
                    "jitter" => style.jitter = true,
                    "loop" => style.ping_pong = true,
                    "zoom" => style.zoom = true,
                    "glitch" => style.glitch = true,
                    "audio" => style.audio = true,
                    "datamosh" => style.datamosh = true,
                    _ => anyhow::bail!("Unknown Freeze style: {name}"),
                }
            }
            ensure!(
                !settings.random_freeze || style.count() > 0,
                "random requires at least one Freeze style"
            );
            if settings.effect.is_none() {
                settings.mix.freeze = style
            } else {
                ensure!(
                    settings.effect == Some(glitchbox::Effect::Freeze),
                    "Expected freeze or mix"
                );
                settings.freeze = style
            }
        }
    }
    generate(&Job::default(), &a[2], Path::new(&a[3]), settings, compare)?;
    Ok(())
}
