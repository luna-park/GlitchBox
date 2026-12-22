// Adapted from Cartoon Lip Sync 66ae85e (LICENSE-CartoonLipSync).
use std::{env, path::PathBuf, process::Command};

fn resource_compiler() -> PathBuf {
    if let Some(rc) = env::var_os("RC") {
        return rc.into();
    }
    let sdk = env::var_os("WindowsSdkDir")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let root = env::var_os("ProgramFiles(x86)").expect("Set RC to the Windows SDK rc.exe");
            PathBuf::from(root).join("Windows Kits/10")
        });
    let mut compilers: Vec<_> = std::fs::read_dir(sdk.join("bin"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path().join("x64/rc.exe"))
        .filter(|p| p.is_file())
        .collect();
    compilers.sort();
    compilers.pop().unwrap_or_else(|| "rc.exe".into())
}

fn main() {
    // The compatibility tests also run on the 0.x tree, before the editor
    // relabelled A/D and added Shift selection on rendered clips.
    println!("cargo:rustc-check-cfg=cfg(studio_v1)");
    if env::var("CARGO_PKG_VERSION_MAJOR").unwrap() != "0" {
        println!("cargo:rustc-cfg=studio_v1");
    }
    println!("cargo:rerun-if-changed=assets/brand/tv.ico");
    println!("cargo:rerun-if-env-changed=RC");
    println!("cargo:rerun-if-env-changed=WindowsSdkDir");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc")
    {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let rc = out.join("tv.rc");
    let res = out.join("tv.res");
    std::fs::write(&rc, "1 ICON \"assets/brand/tv.ico\"\n").unwrap();
    let status = Command::new(resource_compiler())
        .args(["/nologo", "/fo"])
        .arg(&res)
        .arg(&rc)
        .status()
        .expect("Install Windows SDK or set RC to its rc.exe path");
    assert!(status.success(), "Windows SDK could not compile tv.ico");
    println!("cargo:rustc-link-arg-bin=studio={}", res.display());
}
