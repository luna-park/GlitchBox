"""Check a trusted GlitchBox ZIP in a disposable, offline Windows Sandbox."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess as sp
import sys
import tempfile
import time
import uuid
import zipfile


def wsb(*args, timeout=30):
    proc = sp.run(["wsb.exe", *args, "--raw"], capture_output=True, timeout=timeout)
    text = (proc.stdout + proc.stderr).decode("utf-8-sig", "replace").strip()
    if proc.returncode:
        raise RuntimeError(text or f"wsb exit {proc.returncode}")
    if not text:
        return {}
    try:
        return json.loads(text)
    except ValueError as exc:
        raise RuntimeError(text) from exc


def fixture(archive, inputs):
    with zipfile.ZipFile(archive) as z:
        manifest = json.loads(z.read("GlitchBox/manifest.json"))
        for file in ("GlitchBox.exe", "glitchbox-cli.exe", "ffprobe.exe"):
            if hashlib.sha256(z.read("GlitchBox/" + file)).hexdigest() != manifest["files"][file]:
                raise ValueError(f"Bad checksum: {file}")
    shutil.copyfile(archive, inputs/"app.zip")
    source = inputs/"source.mp4"
    sp.run(["ffmpeg", "-v", "error", "-n", "-f", "lavfi", "-i",
            "testsrc2=size=160x96:rate=25:duration=2", "-f", "lavfi", "-i",
            "sine=frequency=440:sample_rate=48000:duration=2", "-c:v", "libx264",
            "-c:a", "aac", source], check=True, timeout=30)
    settings = dict(mode="E", interval=4, copies=2, millis=160, seed=42)
    project = dict(version=5, source=source.name, frames=50, cursor=0,
                   sha256=hashlib.sha256(source.read_bytes()).hexdigest(),
                   settings=settings, region_settings=settings, selection=None,
                   blocks=[dict(start=10, end=14, copies=2, effect="stutter")])
    (inputs/"test.mhr").write_text(json.dumps(project), encoding="utf-8")
    return manifest["version"]


class Sandbox:
    def __init__(self, report):
        self.report = report
        self.id = str(uuid.uuid4())
        self.owned = False

    def start(self, inputs, disable_vgpu):
        gpu = "<VGpu>Disable</VGpu>" if disable_vgpu else ""
        config = ("<Configuration><Networking>Disable</Networking>"
                  "<ClipboardRedirection>Disable</ClipboardRedirection>"
                  f"{gpu}</Configuration>")
        result = wsb("start", "--id", self.id, "--config", config, timeout=120)
        if result.get("Id", "").lower() != self.id:
            raise RuntimeError("Sandbox ownership not confirmed")
        self.owned = True
        sp.Popen(["wsb.exe", "connect", "--id", self.id], creationflags=sp.CREATE_NO_WINDOW,
                 stdout=sp.DEVNULL, stderr=sp.DEVNULL)
        for path, dest, flags in [(inputs, r"C:\Input", []),
                                  (self.report, r"C:\Report", ["--allow-write"])]:
            wsb("share", "--id", self.id, "--host-path", str(path),
                "--sandbox-path", dest, *flags)
        self.run(r"mkdir C:\App && tar.exe -xf C:\Input\app.zip -C C:\App", timeout=90)

    def run(self, command, user="System", timeout=30):
        result = wsb("exec", "--id", self.id, "--run-as", user,
                     "-c", "cmd.exe /c " + command, timeout=timeout)
        if result.get("ExitCode") != 0:
            raise RuntimeError(f"{user}: {command} -> {result}")

    def cli(self):
        self.run(r"cd /d C:\App && GlitchBox\glitchbox-cli.exe generate C:\Input\source.mp4 "
                 r"result 42 E 4 2 160 > C:\Report\cli.log 2>&1", timeout=120)
        self.run(r"cd /d C:\App && GlitchBox\ffprobe.exe -v error -count_frames "
                 r"-show_entries stream=codec_type,nb_read_frames,duration -of json "
                 r"result\E.mp4 > C:\Report\probe.json")
        probe = json.loads((self.report/"probe.json").read_bytes())
        tracks = {t["codec_type"]: t for t in probe["streams"]}
        if int(tracks["video"]["nb_read_frames"]) != 58 or any(
                not abs(float(tracks[k]["duration"]) - 2.32) < 0.002 for k in ("video", "audio")):
            raise ValueError(f"Unexpected tracks: {tracks}")
        return "PASS 58 frames, video and audio 2.32 s"

    def stop(self):
        if not self.owned:
            return
        wsb("stop", "--id", self.id, timeout=45)
        remaining = wsb("list")["WindowsSandboxEnvironments"]
        if any(box["Id"].lower() == self.id for box in remaining):
            raise RuntimeError(f"Still running: {self.id}")
        self.owned = False

    def gui(self, seconds):
        deadline = time.monotonic() + seconds
        last = "no interactive login"
        while time.monotonic() < deadline:
            try:
                self.run("ver", "ExistingLogin", timeout=5)
                break
            except (RuntimeError, sp.TimeoutExpired) as exc:
                last = str(exc)
                time.sleep(1)
        else:
            raise RuntimeError(f"ExistingLogin unavailable: {last}")
        self.run(r"start C:\App\GlitchBox\GlitchBox.exe C:\Input\test.mhr", "ExistingLogin")
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            self.run(r"if exist C:\App\GlitchBox\data\recent.json type "
                     r"C:\App\GlitchBox\data\recent.json > C:\Report\recent.json")
            recent = self.report/"recent.json"
            if recent.exists() and recent.stat().st_size:
                history = json.loads(recent.read_bytes())
                if history and history[0].lower() == r"c:\input\test.mhr":
                    self.run(r"tasklist | findstr /I GlitchBox.exe > C:\Report\gui.txt",
                             "ExistingLogin")
                    return "PASS GUI process and loaded test.mhr"
            time.sleep(1)
        raise RuntimeError("Project load timeout")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("zip", type=Path)
    parser.add_argument("--reports", type=Path, required=True)
    parser.add_argument("--disable-vgpu", action="store_true")
    parser.add_argument("--timeout", type=int, default=45, choices=range(5, 181), metavar="5..180")
    args = parser.parse_args()
    if not args.zip.is_file() or not shutil.which("wsb.exe") or not shutil.which("ffmpeg"):
        parser.error("Expected an existing ZIP, wsb.exe and ffmpeg on PATH")
    root = args.reports.resolve()
    root.mkdir(exist_ok=True, parents=True)
    run = Path(tempfile.mkdtemp(prefix="sandbox-", dir=root))
    report = run/"output"
    report.mkdir()
    box = Sandbox(report)
    status = dict(id=box.id, disable_vgpu=args.disable_vgpu, cli="SKIP", gui="SKIP")
    print(run, box.id, flush=True)
    try:
        with tempfile.TemporaryDirectory() as temp:
            inputs = Path(temp)
            status["version"] = fixture(args.zip, inputs)
            status["sha256"] = hashlib.sha256((inputs/"app.zip").read_bytes()).hexdigest()
            try:
                box.start(inputs, args.disable_vgpu)
                for name, check in [("cli", box.cli), ("gui", lambda: box.gui(args.timeout))]:
                    try:
                        status[name] = check()
                    except Exception as exc:
                        status[name] = f"FAIL {exc}"
                    print(name, status[name], flush=True)
                if not status["gui"].startswith("PASS"):
                    for cmd in [r"query session > C:\Report\sessions.txt",
                                r"wevtutil qe Microsoft-Windows-TerminalServices-LocalSessionManager/Operational "
                                r"/c:4 /rd:true /f:text > C:\Report\events.txt"]:
                        try:
                            box.run(cmd)
                        except (RuntimeError, sp.TimeoutExpired):
                            pass
            finally:
                if box.owned:
                    box.stop()
                    status["stop"] = "confirmed"
    except Exception as exc:
        status["error"] = str(exc)
        print(exc, file=sys.stderr)
    finally:
        (run/"result.json").write_text(json.dumps(status, indent=2), encoding="utf-8")
    return int("error" in status or not all(status[k].startswith("PASS") for k in ("cli", "gui")))


if __name__ == "__main__":
    raise SystemExit(main())
