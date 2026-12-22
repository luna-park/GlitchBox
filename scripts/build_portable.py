"""Build the standalone Windows x64 distribution. Only packaging requires Python."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import time
import tempfile
import zipfile

import portable_checks as checks

# Build path remapping, CRT discovery and notice collection adapted from
# Cartoon Lip Sync 66ae85e. See LICENSE-CartoonLipSync.
ROOT = Path(__file__).resolve().parents[1]
BUILD = Path(os.getenv("GLITCHBOX_BUILD_DIR", ROOT/"target/portable")).resolve()
OUTPUT = Path(os.getenv("GLITCHBOX_RELEASE_DIR", ROOT/"outputs/releases")).resolve()
MODELS_DIR = Path(os.getenv("GLITCHBOX_MODELS", ROOT.parent/"CartoonLipSync/models")).resolve()
CLI = "glitchbox-cli.exe"


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def require(condition, message):
    if not condition:
        raise ValueError(message)


TARGET = "x86_64-pc-windows-msvc"
APP = "GlitchBox.exe"
MODELS = {
    "offline.onnx": "68d62f6a738ec41ce09b5caeed7fe947ef01bc45d328641f696266c22a38952f",
    "silero-vad-6.3-sequence.onnx": "b8918bcf4e9e13870dd43a6eda22ab4faaa0afcb22b9c7cd6bc85900d30cffca",
}
CRT_FILES = ("msvcp140.dll", "msvcp140_1.dll", "vcruntime140.dll", "vcruntime140_1.dll")


def private_paths():
    home = Path.home()
    roots = {"home": home, "cargo": Path(os.getenv("CARGO_HOME", home / ".cargo")),
             "rustup": Path(os.getenv("RUSTUP_HOME", home / ".rustup")),
             "tmp": Path(tempfile.gettempdir()), "source": ROOT,
             "target": BUILD}
    return {name: path.absolute() for name, path in roots.items()}


def build_env():
    env = os.environ.copy()
    extra = env.get("CARGO_ENCODED_RUSTFLAGS")
    flags = extra.split("\x1f") if extra else env.get("RUSTFLAGS", "").split()
    for name, path in private_paths().items():
        for prefix in (str(path), path.as_posix()):
            flags.append(f"--remap-path-prefix={prefix}=/build/{name}")
    flags.append("-Clink-arg=/PDBALTPATH:%_PDB%")
    env["CARGO_TARGET_DIR"] = str(BUILD)
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(flags)
    return env


def check_paths(data):
    # Compare both common separator and encoding forms. Do not log local paths.
    lower = data.lower()
    for name, path in private_paths().items():
        for prefix in (str(path), path.as_posix()):
            for encoding in ("utf-8", "utf-16le"):
                require(prefix.encode(encoding).lower() not in lower,
                        f"Local {name} path in {APP} ({encoding})")


def find_crt():
    if os.environ.get("GLITCHBOX_CRT_DIR"):
        return Path(os.environ["GLITCHBOX_CRT_DIR"])
    vswhere = Path(os.environ["ProgramFiles(x86)"]) / "Microsoft Visual Studio/Installer/vswhere.exe"
    vs = subprocess.check_output([vswhere, "-latest", "-products", "*", "-requires",
                                  "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
                                  "-property", "installationPath", "-utf8"], encoding="utf-8").strip()
    require(vs, "Install the MSVC x64 build tools or specify GLITCHBOX_CRT_DIR")
    base = Path(vs) / "VC/Redist/MSVC"
    for path in sorted(base.glob("*/x64/Microsoft.VC*.CRT"), reverse=True):
        if all((path / name).is_file() for name in CRT_FILES):
            return path
    raise ValueError("Set GLITCHBOX_CRT_DIR to the x64 Microsoft.VC*.CRT redistributable directory")


def find_ffmpeg():
    # A Chocolatey shim is a launcher, not a standalone encoder.
    if os.environ.get("GLITCHBOX_FFMPEG"):
        return Path(os.environ["GLITCHBOX_FFMPEG"]).resolve(strict=True)
    choco = Path(os.environ.get("ChocolateyInstall", "C:/ProgramData/chocolatey"))
    bundled = choco / "lib/ffmpeg-full/tools/ffmpeg/bin/ffmpeg.exe"
    if bundled.is_file():
        return bundled
    exe = shutil.which("ffmpeg.exe")
    require(exe, "Set GLITCHBOX_FFMPEG to the static Gyan ffmpeg.exe")
    return Path(exe).resolve(strict=True)


def package_notices(folder, packages, put):
    shared = ROOT / "licenses/rust"
    catalog = json.loads((shared / "workspaces.json").read_text(encoding="utf-8"))
    report = {}
    missing = []
    for package in sorted(packages, key=lambda p: (p["name"], p["version"])):
        if not package["source"]:
            continue
        key = package["name"] + "-" + package["version"]
        base = Path(package["manifest_path"]).parent
        origin = f"https://crates.io/crates/{package['name']}/{package['version']}"
        sources = {}
        for path in sorted(base.iterdir()):
            if path.is_file() and path.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE")):
                sources[path] = origin
        if not sources:
            vcs = base / ".cargo_vcs_info.json"
            rev = json.loads(vcs.read_bytes())["git"]["sha1"] if vcs.is_file() else ""
            workspace = catalog.get(rev, {})
            if key in workspace.get("packages", []):
                for record in workspace["files"]:
                    path = shared / record["name"]
                    require(digest(path) == record["sha256"], f"changed license: {key}")
                    sources[path] = f"https://github.com/{workspace['repo']}/blob/{rev}/{path.name}"
        if not sources:
            missing.append(key)
        if package["name"] == "epaint_default_fonts":
            for name in ("Hack-Regular.txt", "UFL.txt", "OFL.txt", "emoji-icon-font-mit-license.txt"):
                sources[base / "fonts" / name] = origin + " (fonts/)"
        for path in sources:
            put(path, f"licenses/rust/{key}/{path.name}")
        report[key] = dict(license=package["license"], crate=origin,
                           sources={path.name: url for path, url in sources.items()})
    coverage = dict(packages=report, missing=missing)
    log = folder / "licenses/license-coverage.json"
    log.write_text(json.dumps(coverage, indent=2), encoding="utf-8")
    require(not missing, f"Missing license sources: {missing}. See {log.name}")
    notices = [f"{key}  {item['license']}  {item['crate']}" for key, item in report.items()]
    (folder / "licenses/Rust.txt").write_text("\n".join(notices) + "\n", encoding="utf-8")


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, text=True, encoding="utf-8").strip()


def git_state():
    return dict(commit=git("rev-parse", "HEAD"), dirty=bool(git("status", "--porcelain", "-uall")))


def versions(folder, packages):
    def version(*args):
        text = subprocess.check_output(args, cwd=ROOT, stderr=subprocess.STDOUT,
                                       timeout=20, encoding="utf-8").strip()
        require(text, f"Empty version for {Path(args[0]).name}")
        return text.splitlines()[0]
    dlls = subprocess.check_output(
        ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command",
         "Get-ChildItem -File -Filter *.dll | ForEach-Object {"
         "[pscustomobject]@{name=$_.Name; version=$_.VersionInfo.FileVersion}} | ConvertTo-Json"],
        cwd=folder, encoding="utf-8")
    native = {item["name"]: item["version"] for item in json.loads(dlls)}
    require(len(native) == len(CRT_FILES) + 1 and all(native.values()), "missing DLL versions")
    return dict(rustc=version("rustc", "--version"), cargo=version("cargo", "--version"),
                ffmpeg=version(folder / "ffmpeg.exe", "-version"),
                ffprobe=version(folder / "ffprobe.exe", "-version"),
                ort=next(p["version"] for p in packages if p["name"] == "ort"),
                dlls=native)


def build():
    require(f"host: {TARGET}" in subprocess.check_output(["rustc", "-vV"], text=True),
            "Use the Windows x64 MSVC toolchain")
    for name, sha in MODELS.items():
        require(digest(MODELS_DIR/name) == sha, f"Unexpected model: {name}")
    env = build_env()
    subprocess.run(["cargo", "build", "--locked", "--release", "--features", "portable",
                    "--bins"], cwd=ROOT, env=env, check=True)
    return json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--offline", "--format-version", "1",
         "--features", "portable", "--filter-platform", TARGET], cwd=ROOT, env=env))


def assemble(folder, meta, revision, kind):
    def put(src, name):
        dest = folder/name
        dest.parent.mkdir(parents=True, exist_ok=True)
        require(not dest.exists(), f"Duplicate entry {name}")
        # Dereference the DirectML link that Cargo places in target/release.
        shutil.copyfile(src, dest)

    packages = meta["packages"]
    version = next(p["version"] for p in packages if p["id"] == meta["resolve"]["root"])
    release = Path(meta["target_directory"])/"release"
    for src, name in (("studio.exe", APP), (CLI, CLI)):
        check_paths((release/src).read_bytes())
        put(release/src, name)
    crt = find_crt()
    for name in CRT_FILES:
        put(crt/name, name)
    dml = release/"DirectML.dll"
    require(digest(dml) == "9c9e6d822561c6c41b90e6994b3e8857cf1d66dbfb1e0c4c799c7c89b4e92da1",
            "Review DirectML version and notices before packaging")
    put(dml, dml.name)
    ff = find_ffmpeg()
    for src in (ff, ff.with_name("ffprobe.exe")):
        require(src.stat().st_size > 10_000_000, f"Use the static binary, not a shim: {src.name}")
        put(src, src.name)
    for name in MODELS:
        put(MODELS_DIR/name, "models/"+name)
    put(ff.parent.parent/"LICENSE", "licenses/FFmpeg.txt")
    put(ff.parent.parent/"README.txt", "licenses/FFmpeg-build.txt")
    put(ROOT/"LICENSE-CartoonLipSync", "licenses/CartoonLipSync.txt")
    for name in ("Apache-2.0.txt", "Silero-VAD.txt", "ONNX-Runtime.txt", "ONNX-ThirdPartyNotices.txt",
                 "DirectML-LICENSE.txt", "DirectML-ThirdPartyNotices.txt", "Components.txt"):
        put(ROOT/"licenses"/name, "licenses/"+name)
    package_notices(folder, packages, put)
    for dest, src in checks.GUIDES.items():
        put(ROOT/src, dest)
    files = {f.relative_to(folder).as_posix(): digest(f)
             for f in sorted(folder.rglob("*")) if f.is_file()}
    manifest = dict(version=version, platform=TARGET, git=revision, portable=True, kind=kind,
                    versions=versions(folder, packages), files=files)
    (folder/"manifest.json").write_text(json.dumps(manifest, indent=2), encoding="utf-8")
    return manifest


def smoke(folder, work):
    # The source tree, developer profile and PATH must not be required for playback.
    env = os.environ.copy()
    env.update(PATH="", LOCALAPPDATA=str(work/"local"), APPDATA=str(work/"roaming"),
               GLITCHBOX_MODELS=str(work/"absent"),
               HEADROOM_MODELS=str(work/"absent"))
    def run(*args):
        return subprocess.check_output(args, cwd=work, env=env, timeout=120)

    source = work/"Проба с пробелами.mp4"
    run(folder/"ffmpeg.exe", "-v", "error", "-n", "-f", "lavfi", "-i",
        "testsrc2=size=160x96:rate=25:duration=2", "-f", "lavfi", "-i",
        "sine=frequency=440:sample_rate=48000:duration=2", "-c:v", "libx264", "-c:a", "aac", source)
    out = work/"Проверка CLI"
    run(folder/CLI, "generate", source, out, "42", "E", "4", "2", "160")
    plan = json.loads((out/"plan.json").read_bytes())
    events = plan["variants"]["E"]
    require(len(events) == 1 and len(plan["vad_32ms"]) > 50, "Unexpected analysis result")
    require(events[0]["end"] - events[0]["start"] == 4, "Unexpected edit length")
    probe = json.loads(run(folder/"ffprobe.exe", "-v", "error", "-count_frames",
                           "-show_entries", "stream=codec_type,nb_read_frames,duration", "-of",
                           "json", out/"E.mp4"))
    tracks = {s["codec_type"]: s for s in probe["streams"]}
    require(int(tracks["video"]["nb_read_frames"]) == 58, "Expected 58 decoded frames")
    require(abs(float(tracks["audio"]["duration"]) - 2.32) < 0.002, "Unexpected audio duration")
    project = dict(version=5, source=source.name, sha256=digest(source), frames=50,
                   settings=plan["settings"], cursor=0, selection=None, region_settings=plan["settings"],
                   blocks=[{key: e[key] for key in ("start", "end", "effect", "copies", "freeze")}
                           for e in events])
    test = work/"Тест проекта.mhr"
    test.write_text(json.dumps(project), encoding="utf-8")
    launch(folder, work, env, test)
    preset = dict(version=1, name="Эхо", settings=plan["settings"])
    transfer = work/"Настройки.gbpreset"
    transfer.write_text(json.dumps(preset), encoding="utf-8")
    rerun = work/"Проверка пресета"
    run(folder/CLI, "preset", source, rerun, transfer)
    require(json.loads((rerun/"plan.json").read_bytes()) == plan, "Preset changed plan")
    require(digest(rerun/"E.mp4") == digest(out/"E.mp4"), "Preset changed output")
    preset["settings"]["seed"] = 987
    (folder/"data/presets.json").write_text(json.dumps([preset]), encoding="utf-8")
    second = work/"Второй проект.mhr"
    shutil.copyfile(test, second)
    names = {str(second).lower(): "Перенос"}
    (folder/"data/export-names.json").write_text(json.dumps(names), encoding="utf-8")
    moved = work/"После переноса"
    require(folder.resolve().is_relative_to(work.resolve()) and not moved.exists(),
            "Invalid relocation path")
    # Windows can briefly keep the extracted files open after the GUI exits.
    deadline = time.monotonic() + 10
    while True:
        try:
            folder.rename(moved)
            break
        except PermissionError as exc:
            if (getattr(exc, "winerror", None) not in (5, 32)
                    or moved.exists() or time.monotonic() >= deadline):
                raise
            time.sleep(0.25)
    launch(moved, work, env, second)
    history = json.loads((moved/"data/recent.json").read_bytes())
    require(list(map(Path, history)) == [second, test], "Lost portable history")
    # Exercise the editor's export suggestion without automating a native Save dialog.
    artifacts = subprocess.check_output(
        ["cargo", "test", "--release", "--locked", "--features", "portable", "--bin", "studio",
         "--no-run", "--message-format=json"], env=build_env(), cwd=ROOT)
    harness, = [item["executable"] for item in map(json.loads, artifacts.splitlines())
                if item.get("executable") and item["target"]["name"] == "studio"]
    probe = moved/"preferences-test.exe"
    shutil.copyfile(harness, probe)
    env["GB_TEST_PROJECT"] = str(second)
    report = run(probe, "--ignored", "--exact", "tests::relocated_preferences")
    require(b"1 passed" in report, "Portable preferences test did not run")
    for profile in ("local", "roaming"):
        require(not (work/profile/"GlitchBox").exists(), "Unexpected user profile writes")
    print("PASS: empty PATH, 58 frames, audio 2.32 s, local DLLs, preset replay, relocated history, presets and export name")


def launch(folder, work, env, test):
    history = folder/"data/recent.json"
    previous = history.read_bytes() if history.exists() else None
    shell = Path(os.environ["SystemRoot"])/"System32/WindowsPowerShell/v1.0/powershell.exe"
    env["GB_FOLDER"] = str(folder)
    check_script = (
        "$p=Get-Process -Id $env:GB_PID -ErrorAction Stop; "
        "$p.Modules | Where-Object { $_.FileName -like '*.dll' -and "
        "[IO.Path]::GetDirectoryName($_.FileName) -eq $env:GB_FOLDER } | "
        "ForEach-Object { $_.ModuleName.ToLowerInvariant() }; "
        "[void]$p.CloseMainWindow()"
    )
    startup = subprocess.STARTUPINFO()
    startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
    startup.wShowWindow = subprocess.SW_HIDE
    proc = subprocess.Popen([folder/APP, test], cwd=work, env=env, startupinfo=startup)
    try:
        deadline = time.monotonic() + 60
        while not history.exists() or history.read_bytes() == previous:
            require(proc.poll() is None and time.monotonic() < deadline, "GUI project load failed")
            time.sleep(0.1)
        env["GB_PID"] = str(proc.pid)
        modules = subprocess.check_output(
            [shell, "-NoProfile", "-NonInteractive", "-Command", check_script],
            env=env, cwd=work, timeout=15, text=True).splitlines()
        require(set(modules) == set(CRT_FILES) | {"directml.dll"}, f"Wrong local DLLs: {modules}")
        require(proc.wait(timeout=10) == 0, "GUI failed on exit")
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
    recent = json.loads((folder/"data/recent.json").read_bytes())
    require(Path(recent[0]) == test, "Portable history did not record test project")



def verify(archive, manifest, work):
    files = manifest["files"]
    root = work/"Распакованный редактор"
    with zipfile.ZipFile(archive) as z:
        names = {"GlitchBox/"+name for name in files} | {"GlitchBox/manifest.json"}
        require(set(z.namelist()) == names and len(z.infolist()) == len(names), "ZIP list mismatch")
        z.extractall(root)
    folder = root/"GlitchBox"
    require(json.loads((folder/"manifest.json").read_bytes()) == manifest, "Manifest mismatch")
    for name, expected in files.items():
        require(digest(folder/name) == expected, f"Checksum mismatch: {name}")
    smoke(folder, work)


def package_contents(path, kind):
    """Read without extracting. Do not trust a matching pair of embedded manifests."""
    print(f"{kind}: {path}, SHA-256 {digest(path)}")
    with zipfile.ZipFile(path) as archive:
        names = set(archive.namelist())
        require(len(names) == len(archive.infolist()), f"{kind}: duplicate ZIP entries")
        manifest = json.loads(archive.read("GlitchBox/manifest.json"))
        require(manifest["kind"] == kind, f"Expected {kind} archive: {path}")
        require(manifest["portable"] is True and manifest["platform"] == TARGET,
                f"{kind}: unexpected platform or non-portable package")
        require(manifest["version"] and manifest["versions"] and manifest["git"]["commit"],
                f"{kind}: missing version or revision")
        require(isinstance(manifest["git"]["dirty"], bool), f"{kind}: invalid Git status")
        if kind == "release":
            require(not manifest["git"]["dirty"], "Release built from a dirty tree")
        declared = manifest["files"]
        require(isinstance(declared, dict), f"{kind}: invalid file list")
        for required in (APP, CLI):
            require(required in declared, f"{kind}: missing required {required}")
        expected = {"GlitchBox/" + f for f in declared} | {"GlitchBox/manifest.json"}
        errors = [f"{kind}: missing {f}" for f in sorted(expected - names)]
        errors.extend(f"{kind}: unexpected {f}" for f in sorted(names - expected))
        for name, sha in declared.items():
            entry = "GlitchBox/" + name
            if entry not in names:
                continue
            h = hashlib.sha256()
            with archive.open(entry) as stream:
                for chunk in iter(lambda: stream.read(1024 * 1024), b""):
                    h.update(chunk)
            if h.hexdigest() != sha:
                errors.append(f"{kind}: checksum mismatch for {name}")
        require(not errors, "\n".join(errors))
        return manifest


def compare_packages(preview, release):
    left = package_contents(preview, "preview")
    right = package_contents(release, "release")
    print("Allowed metadata: kind preview -> release, git", left["git"], "->", right["git"])
    errors = []
    for key in sorted((left.keys() | right.keys()) - {"git", "kind", "files"}):
        if key not in left or key not in right or left[key] != right[key]:
            errors.append(f"Changed metadata {key}: {left.get(key)} -> {right.get(key)}")
    a, b = left["files"], right["files"]
    errors.extend(f"Removed: {f}" for f in sorted(a.keys() - b.keys()))
    errors.extend(f"Added: {f}" for f in sorted(b.keys() - a.keys()))
    errors.extend(f"Changed: {f}" for f in sorted(a.keys() & b.keys()) if a[f] != b[f])
    require(not errors, "\n".join(errors))
    print(f"PASS: {right['version']}, {len(b)} matching files")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--preview", action="store_true", help="Allow local changes in a preview ZIP")
    mode.add_argument("--compare", type=Path, nargs=2, metavar=("PREVIEW", "RELEASE"),
                      help="Compare existing ZIPs without rebuilding or extracting")
    args = parser.parse_args()
    if args.compare:
        try:
            compare_packages(*args.compare)
        except (ValueError, KeyError, TypeError, OSError, zipfile.BadZipFile) as exc:
            raise SystemExit(f"Comparison failed: {exc}") from exc
        return
    preview = args.preview
    revision = git_state()
    require(preview or not revision["dirty"], "Commit changes or use make portable-check")
    inputs = checks.snapshot(ROOT) if preview else None
    package, = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-deps", "--offline", "--format-version", "1"],
        cwd=ROOT))["packages"]
    version = package["version"]
    guides = checks.check_docs(ROOT, version)
    suffix = "-preview" if preview else ""
    name = f"GlitchBox-{version}-win64{suffix}.zip"
    dest = OUTPUT/name
    checksum = OUTPUT/(name+".sha256")
    require(not dest.exists() and not checksum.exists(),
            "Archive already exists, use a new GLITCHBOX_RELEASE_DIR")
    report = OUTPUT/(name+".inputs.json")
    require(not preview or not report.exists(), "Preview inventory already exists")
    meta = build()
    OUTPUT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="package-", dir=BUILD) as tmp:
        folder = Path(tmp)/"stage"/"GlitchBox"
        manifest = assemble(folder, meta, revision, "preview" if preview else "release")
        require(manifest["version"] == version, "Version changed during build")
        checks.check_bundle(guides, lambda f: (folder/f).read_bytes(), set(manifest["files"]))
        archive = Path(tmp)/name
        with zipfile.ZipFile(archive, "x", zipfile.ZIP_DEFLATED, compresslevel=6) as z:
            for path in sorted(folder.rglob("*")):
                if path.is_file():
                    z.write(path, path.relative_to(folder.parent).as_posix())
        with zipfile.ZipFile(archive) as packed:
            checks.check_bundle(guides, lambda f: packed.read("GlitchBox/" + f),
                                {f.removeprefix("GlitchBox/") for f in packed.namelist()})
        with tempfile.TemporaryDirectory(prefix="glitchbox-") as work:
            verify(archive, manifest, Path(work).resolve())
        require(git_state() == revision, "Revision changed during build")
        if preview:
            checks.verify_snapshot(ROOT, inputs)
        with dest.open("xb") as target, archive.open("rb") as src:
            shutil.copyfileobj(src, target)
        sha = digest(archive)
        require(digest(dest) == sha, "Output copy mismatch")
        with checksum.open("x", encoding="ascii") as f:
            f.write(f"{sha}  {name}\n")
        if preview:
            with report.open("x", encoding="utf-8") as f:
                json.dump(dict(git=revision, version=version, archive_sha256=sha, inputs=inputs),
                          f, sort_keys=True, indent=2)
            print(f"Local preview inventory: {report}")
        print(f"{dest} ({dest.stat().st_size} bytes)\nSHA-256 {sha}")


if __name__ == "__main__":
    main()
