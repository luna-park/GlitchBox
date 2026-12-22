"""Run from the project root after check.ps1. Requires numpy, ffmpeg and ffprobe."""
import argparse
import json
import subprocess as sp
import sys
import tempfile
from pathlib import Path
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[2]/"scripts"))
from qa_cli import resolve_cli

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--cli", type=Path)
exe = resolve_cli("debug", parser.parse_args().cli)

root = Path(__file__).parent / "runs"
root.mkdir(exist_ok=True)
d = Path(tempfile.mkdtemp(dir=root))
print(d, flush=True)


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

# Mode E remains an unrestricted control for individual effects. Mix requires speech.
def verify_effects(mode, micro_frames, copies):
    folder = d / (mode + str(micro_frames))
    sp.check_call([exe, "generate", d/"markers.mp4", folder, "42", "E", "4",
                   str(copies), "160", mode, str(micro_frames)])
    events = json.loads((folder/"plan.json").read_text())["variants"]["E"]
    kinds = {e["effect"] for e in events}
    assert kinds == (set() if mode == "mix" else {mode})
    ids, pulses = [], []
    last = 0
    for event in events:
        start, end = event["start"], event["end"]
        append = list(range(start, end))
        kind = event["effect"]
        assert len(append) == (micro_frames if kind == "micro" else 4)
        ids.extend(range(last, end))
        pulses.extend([480]*(end-last))
        assert abs(len(ids)/25 - event["first_insert_s"]) < 1e-5
        for _ in range(copies):
            if kind == "reverse":
                ids.extend(reversed(append))
                pulses.extend([1919-480]*len(append))
            if kind == "freeze":
                ids.extend([end-1]*len(append))
                pulses.extend([-1]*len(append))
            else:
                ids.extend(append)
                pulses.extend([480]*len(append))
        last = end
    ids.extend(range(last, len(idx)))
    pulses.extend([480]*(len(idx)-last))
    out = folder/"E.mp4"
    raw = ff("-i", out, "-fps_mode", "passthrough", "-pix_fmt", "gray", "-f", "rawvideo", "-")
    bars = np.frombuffer(raw, "u1").reshape(-1, 64, 144)[:, 32, 8::16] > 128
    np.testing.assert_array_equal(bars @ (1 << np.arange(9)), ids)
    pts = json.loads(sp.check_output(["ffprobe", "-v", "error", "-select_streams", "v",
        "-show_entries", "frame=best_effort_timestamp_time", "-of", "json", out]))["frames"]
    np.testing.assert_allclose([float(f["best_effort_timestamp_time"]) for f in pts],
                               np.arange(len(ids))/25, atol=1e-5)
    pcm = np.abs(np.frombuffer(ff("-i", out, "-f", "f32le", "-"), "<f4"))
    sound = pcm[:len(ids)*1920].reshape(-1, 1920)
    actual = np.where(sound.max(axis=1) > 0.1, sound.argmax(axis=1), -1)
    np.testing.assert_array_equal(actual, pulses)
    print(mode, len(ids), "frames and audio markers OK")


verify_effects("mix", 2, 2)
verify_effects("stutter", 2, 2)
verify_effects("micro", 1, 3)
verify_effects("reverse", 2, 1)
verify_effects("freeze", 2, 3)

# After C the three-frame Freeze Loop must play B A B C without changing the markers.
folder = d/"ping-pong"
sp.check_call([exe, "generate", d/"markers.mp4", folder, "42", "E", "4", "2",
               "160", "freeze", "2", "all", "loop,audio"])
events = json.loads((folder/"plan.json").read_text())["variants"]["E"]
assert len(events) == 4
ids = list(idx)
for e in reversed(events):
    stop = e["end"]
    ids[stop:stop] = [stop-2, stop-3, stop-2, stop-1]*2
out = folder/"E.mp4"
raw = ff("-i", out, "-fps_mode", "passthrough", "-pix_fmt", "gray", "-f", "rawvideo", "-")
bars = np.frombuffer(raw, "u1").reshape(-1, 64, 144)[:, 32, 8::16] > 128
np.testing.assert_array_equal(bars @ (1 << np.arange(9)), ids)
pcm = np.abs(np.frombuffer(ff("-i", out, "-f", "f32le", "-"), "<f4"))
for e in events:
    offset = round(e["first_insert_s"]*48000)
    grain = pcm[offset:offset+8*1920].reshape(-1, 1536)
    assert np.min(grain.max(axis=1)) > 0.1
    assert np.all(grain.argmax(axis=1) == 480)
    after = offset+8*1920
    assert np.argmax(pcm[after:after+1920]) == 480
print("Freeze Loop + Audio", len(ids), "frames and 32 ms audio markers OK")
