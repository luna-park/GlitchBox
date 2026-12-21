"""Generate and check Random Insert examples on a local CFR file with speech and pauses."""
import hashlib
import json
from pathlib import Path
import subprocess as sp
import sys

import numpy as np


def media(path, samples_per_frame, offset=0):
    def ff(*args):
        return sp.check_output(["ffmpeg", "-v", "error", "-i", path, *args, "-"])
    frames = np.frombuffer(ff("-map", "0:v:0", "-vf", "scale=48:48", "-fps_mode",
                              "passthrough", "-pix_fmt", "gray", "-f", "rawvideo"), "u1")
    frames = frames.reshape(-1, 2304).astype(float)
    pcm = np.frombuffer(ff("-map", "0:a:0", "-af", "aresample=48000", "-ar", "48000",
                           "-ac", "1", "-f", "f32le"), "<f4")
    shift = round(offset * 48000)
    pcm = np.pad(pcm[max(0, -shift):], (max(0, shift), 0))
    n = len(frames) * samples_per_frame
    pcm = np.pad(pcm, (0, max(0, n-len(pcm))))[:n]
    return frames, pcm.reshape(len(frames), samples_per_frame)


def verify(plan, original, path, rate):
    v, a = original
    ids, audio = list(range(len(v))), a.copy()
    events = plan["variants"]["D"]
    assert events, "The fixture must contain enough speech and pauses"
    kinds = []
    for e in reversed(events):
        start, end = e["start"], e["end"]
        ins = e["effect"]["insert"]
        n, d = end-start, ins["donor"]
        kind = ins["kind"]
        kinds.append(kind)
        gap = max(start-d-n, d-end) / rate
        assert gap >= ins["gap_ms"] / 1000 - 0.00001
        donor = np.arange(d, d+n)
        sound = a[donor]
        if kind == "reverse":
            donor, sound = donor[::-1], sound[::-1, ::-1]
        elif kind == "freeze":
            donor = np.full(n, d+n-1)
        elif kind == "micro_freeze":
            donor = d + np.minimum((np.arange(n)//3)*3+2, n-1)
        elif kind in ("micro", "stutter"):
            unit = 1 if kind == "micro" else (n+2)//3
            donor = d + np.arange(n) % unit
            sound = a[donor]
        if not ins["sound"]:
            sound = np.zeros_like(sound)
        if kind == "silent":
            assert not ins["sound"]
            assert np.sqrt(np.mean(a[donor]**2)) < 0.014
        resume = start if ins["extend"] else end
        ids[start:resume] = donor.tolist()
        audio = np.concatenate([audio[:start], sound, audio[resume:]])
    vo, ao = media(path, 48000//rate)
    assert len(vo) == len(ids), (len(vo), len(ids))
    error = np.abs(v[ids]-vo).mean(axis=1).max()
    correlation = np.corrcoef(ao.flatten(), audio.flatten())[0, 1]
    print(path, len(events), len(ids), "max MAE", round(error, 3),
          "audio corr.", round(correlation, 6), kinds[::-1], flush=True)
    assert error < 2 and correlation > 0.99
    trim = 200
    for e in events:
        start = round(e["first_insert_s"]*rate)
        end = start+e["end"]-e["start"]
        ref = audio[start:end, trim:-trim].flatten()
        actual = ao[start:end, trim:-trim].flatten()
        if np.max(np.abs(ref)) == 0:
            assert np.max(np.abs(actual)) < 0.01
        elif np.std(ref) > 0.001:
            assert np.corrcoef(actual, ref)[0, 1] > 0.9


def main():
    source = Path(sys.argv[1]).resolve(strict=True)
    folder = Path(sys.argv[2])
    folder.mkdir(parents=True)
    meta = json.loads(sp.check_output(["ffprobe", "-v", "error", "-show_entries",
        "stream=codec_type,r_frame_rate,start_time", "-of", "json", source]))["streams"]
    v, a = (next(s for s in meta if s["codec_type"] == kind) for kind in ("video", "audio"))
    num, den = map(int, v["r_frame_rate"].split("/"))
    rate = num//den
    assert num % den == 0 and 48000 % rate == 0
    original = media(source, 48000//rate, float(a["start_time"])-float(v["start_time"]))
    digest = hashlib.sha256(source.read_bytes()).hexdigest()
    for name, mode, timing, probability, ms, seed in [
        ("Pause", "stutter,microfreeze,silent", "keep", 75, 300, 42),
        ("Mix", "mix", "keep", 65, 260, 42),
        ("Silent", "silent", "keep", 80, 320, 55),
        ("Extend", "stutter,microfreeze,micro", "extend", 55, 240, 73),
    ]:
        out = folder/name
        sp.check_call(["target/release/max-headroom-effect.exe", "insert", source, out,
                       str(seed), str(ms), str(probability), "2000", mode, timing, "sound"])
        plan = json.loads((out/"plan.json").read_text())
        verify(plan, original, out/"D.mp4", rate)
        blocks = [{k: e[k] for k in ("start", "end", "effect", "copies")}
                  for e in plan["variants"]["D"]]
        project = dict(source=str(source), version=3, frames=len(original[0]), sha256=digest,
                       cursor=0, settings=plan["settings"], region_settings=plan["settings"],
                       blocks=blocks, selection=None)
        (out/(name+".mhr")).write_text(json.dumps(project, ensure_ascii=False, indent=2),
                                       encoding="utf-8")


if __name__ == "__main__":
    main()
