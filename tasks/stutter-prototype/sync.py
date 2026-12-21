"""Run from the project root after check.ps1. Requires numpy, ffmpeg and ffprobe."""
import json
import subprocess as sp
import tempfile
from pathlib import Path
import numpy as np

root = Path(__file__).parent / "runs"
root.mkdir(exist_ok=True)
d = Path(tempfile.mkdtemp(dir=root))
print(d, flush=True)
exe = Path("target/debug/max-headroom-effect.exe")


def ff(*args, data=None):
    return sp.check_output(["ffmpeg", "-v", "error", "-n", *args], input=data)


# Frame index as nine black/white bars, with an audio pulse 10 ms into every frame.
idx = np.arange(400)
bits = (idx[:, None] >> np.arange(9)) & 1
frames = np.repeat(bits, 16, axis=1)[:, None, :].repeat(64, axis=1)
ff("-f", "rawvideo", "-pix_fmt", "gray", "-s", "144x64", "-r", "25", "-i", "-",
   "-c:v", "libx264", "-pix_fmt", "yuv420p", d/"video.mp4",
   data=(frames*255).astype("u1").tobytes())
err = sp.run([exe, "compare", d/"video.mp4", d/"none"], capture_output=True)
assert err.returncode and "Нет аудиодорожки" in err.stderr.decode()
for case, expr, duration in [("markers", "if(eq(mod(n,1920),480),0.9,0)", "16"),
                             ("silent", "0", "2"), ("short", "0", "0.04")]:
    path = d/(case+".mp4")
    ff("-i", d/"video.mp4", "-f", "lavfi", "-i", f"aevalsrc='{expr}':s=48000",
       "-t", duration, "-c:v", "libx264" if case == "short" else "copy", "-c:a", "alac", path)
    sp.check_call([exe, "compare", path, d/case])
    report = json.loads((d/case/"plan.json").read_text())
    plans = report["variants"]
    if case == "short":
        assert report["duration"] == 0.04 and not plans["E"]
    if case != "markers":
        assert all(not plans[m] for m in "ABCD")
        continue
    ids = list(idx)
    assert len(plans["E"]) == 4
    for e in reversed(plans["E"]):
        ids[e["end"]:e["end"]] = list(range(e["start"], e["end"]))*e["copies"]
    out = d/case/"E.mp4"
    raw = ff("-i", out, "-fps_mode", "passthrough", "-pix_fmt", "gray", "-f", "rawvideo", "-")
    bars = np.frombuffer(raw, "u1").reshape(-1, 64, 144)[:, 32, 8::16] > 128
    np.testing.assert_array_equal(bars @ (1 << np.arange(9)), ids)
    pts = json.loads(sp.check_output(["ffprobe", "-v", "error", "-select_streams", "v",
        "-show_entries", "frame=best_effort_timestamp_time", "-of", "json", out]))["frames"]
    audio = np.frombuffer(ff("-i", out, "-f", "f32le", "-"), "<f4")[:len(ids)*1920].reshape(-1,1920)
    assert np.min(np.abs(audio).max(axis=1)) > 0.1
    peaks = np.abs(audio).argmax(axis=1) + np.arange(len(ids))*1920
    drift = (peaks-480)/48 - np.array([float(f["best_effort_timestamp_time"]) for f in pts])*1000
    print(len(ids), "frames, max drift ms", abs(drift).max(), "first/middle/last", drift[[0,len(ids)//2,-1]])
    assert abs(drift).max() < 1
