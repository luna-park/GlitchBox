"""Generate and check Random Insert examples on a local CFR file with speech and pauses."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess as sp
import tempfile

from qa_cli import resolve_cli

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
    transformed = []
    last = shift = 0
    for e in events:
        start, end = e["start"], e["end"]
        assert last <= start < end <= len(v)
        last = end
        local = isinstance(e["effect"], str)
        at = end if local else start
        assert abs(e["first_insert_s"]*rate - (at + shift)) < 0.01
        if local:
            shift += (end-start)*e["copies"]*(2 if e["effect"] == "reverse" else 1)
        elif e["effect"]["insert"]["extend"]:
            shift += end-start
    for e in reversed(events):
        start, end = e["start"], e["end"]
        if isinstance(e["effect"], str):
            kind = e["effect"]
            kinds.append(kind)
            donor = np.arange(start, end)
            sound = a[donor]
            if kind == "reverse":
                donor = np.concatenate([donor[::-1], donor])
                sound = np.concatenate([sound[::-1, ::-1], sound])
            elif kind == "freeze":
                style = e["freeze"]
                length = len(donor)*e["copies"]
                at = round(e["first_insert_s"]*rate)
                frames = np.arange(at, at+length)
                if style["jitter"] or style["zoom"]:
                    transformed.extend(frames)
                elif style["glitch"]:
                    transformed.extend(frames[length//3:length//3+1+int(length>=8)])
                if style["ping_pong"] and len(donor) >= 3:
                    donor = end-1-np.resize([1, 2, 1, 0], length)
                else:
                    donor = np.full(length, end-1)
                if style["audio"]:
                    pcm = sound.flatten()
                    size = min(len(pcm), 1536)
                    stop = len(pcm)-size
                    offset = max([*range(0, stop+1, 48), stop],
                                 key=lambda i: np.sum(pcm[i:i+size]**2))
                    grain = pcm[offset:offset+size].copy()
                    grain[:48] *= np.arange(48)/48
                    grain[-48:] *= np.arange(48, 0, -1)/48
                    sound = np.resize(grain*0.8, (length, a.shape[1]))
                else:
                    sound = np.zeros((length, a.shape[1]))
                ids[end:end] = donor.tolist()
                audio = np.concatenate([audio[:end], sound, audio[end:]])
                continue
            ids[end:end] = donor.tolist()*e["copies"]
            audio = np.concatenate([audio[:end]] + [sound]*e["copies"] + [audio[end:]])
            continue
        ins = e["effect"]["insert"]
        n, d = end-start, ins["donor"]
        kind = ins["kind"]
        kinds.append("insert/" + kind)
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
    mae = np.abs(v[ids]-vo).mean(axis=1)
    if transformed:
        assert mae[transformed].max() > 0.8, "No visible transform on this fixture"
    error = np.delete(mae, transformed).max() if transformed else mae.max()
    correlation = np.corrcoef(ao.flatten(), audio.flatten())[0, 1]
    print(path, len(events), len(ids), "max MAE", round(error, 3),
          "audio corr.", round(correlation, 6), kinds[::-1], flush=True)
    assert error < 2 and correlation > 0.99
    trim = 200
    for e in events:
        start = round(e["first_insert_s"]*rate)
        end = start+e["end"]-e["start"]
        if e["effect"] == "freeze":
            end = start+(end-start)*e["copies"]
            if e["freeze"]["audio"]:
                wave = ao[start:end].flatten()[240:-240]
                assert np.corrcoef(wave[:-1536], wave[1536:])[0, 1] > 0.92
        ref = audio[start:end, trim:-trim].flatten()
        actual = ao[start:end, trim:-trim].flatten()
        if np.max(np.abs(ref)) == 0:
            assert np.max(np.abs(actual)) < 0.01
        elif np.std(ref) > 0.001:
            assert np.corrcoef(actual, ref)[0, 1] > 0.9


def check_freeze_audio(events, pcm, requested):
    """The input is a tone except for source seconds [4, 8)."""
    if len(events) != 6:
        raise ValueError(f"Expected six Freeze blocks, got {len(events)}")
    quiet = 0
    for index, event in enumerate(events, 1):
        if event["effect"] != "freeze" or event["freeze"]["audio"] is not requested:
            raise ValueError(f"Block {index}: expected Freeze audio={requested}")
        start, end = event["source_s"]
        silent = 4 <= start < end <= 8
        if not silent and not (end <= 4 or start >= 8):
            raise ValueError(f"Block {index}: crosses fixture boundary")
        quiet += silent
        at = round(event["first_insert_s"] * 48000)
        length = round((end - start) * event["copies"] * 48000)
        if at < 0 or length <= 2880 or at + length > len(pcm):
            raise ValueError(f"Block {index}: invalid audio range")
        # Exclude 30 ms of AAC bleed and fades at each boundary.
        wave = pcm[at+1440:at+length-1440]
        rms = np.sqrt(np.mean(wave**2))
        audible = requested and not silent
        if not np.isfinite(rms) or (rms < 0.02 if audible else rms > 0.002):
            raise ValueError(f"Block {index}: expected audible={audible}, RMS={rms}")
    if quiet != 2:
        raise ValueError(f"Expected two blocks in the silent section, got {quiet}")


def freeze_audio_fixture(cli):
    with tempfile.TemporaryDirectory() as work:
        source = Path(work)/"tone.mp4"
        sp.check_call(["ffmpeg", "-v", "error", "-f", "lavfi", "-i",
                       "testsrc2=s=160x96:r=25:d=12", "-f", "lavfi", "-i",
                       "sine=frequency=440:sample_rate=48000:duration=12",
                       "-af", "volume=0:enable='between(t,4,8)'",
                       "-c:v", "libx264", "-c:a", "alac", source])
        for requested in (True, False):
            out = Path(work)/str(requested)
            styles = "random,jitter,loop,zoom,glitch" + (",audio" if requested else "")
            sp.check_call([cli, "generate", source, out, "42", "E", "2", "3",
                           "200", "freeze", "2", "all", styles])
            plan = json.loads((out/"plan.json").read_bytes())
            pcm = np.frombuffer(sp.check_output(["ffmpeg", "-v", "error", "-i", out/"E.mp4",
                "-map", "0:a:0", "-ar", "48000", "-ac", "1", "-f", "f32le", "-"]), "<f4")
            check_freeze_audio(plan["variants"]["E"], pcm, requested)
            print(f"PASS: random Freeze audio={requested}, 4 tone + 2 silent blocks")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, nargs="?")
    parser.add_argument("folder", type=Path, nargs="?")
    parser.add_argument("--cli", type=Path)
    mode = parser.add_mutually_exclusive_group()
    for flag in ("--mix", "--freeze", "--freeze-audio"):
        mode.add_argument(flag, action="store_true")
    args = parser.parse_args()
    cli = resolve_cli("release", args.cli)
    if args.freeze_audio:
        if args.source or args.folder:
            parser.error("--freeze-audio generates its own fixture")
        freeze_audio_fixture(cli)
        return
    if not args.source or not args.folder:
        parser.error("provide SOURCE and NEW_DIRECTORY")
    source = args.source.resolve(strict=True)
    folder = args.folder
    folder.mkdir(parents=True)
    meta = json.loads(sp.check_output(["ffprobe", "-v", "error", "-show_entries",
        "stream=codec_type,r_frame_rate,start_time", "-of", "json", source]))["streams"]
    v, a = (next(s for s in meta if s["codec_type"] == kind) for kind in ("video", "audio"))
    num, den = map(int, v["r_frame_rate"].split("/"))
    rate = num//den
    assert num % den == 0 and 48000 % rate == 0
    original = media(source, 48000//rate, float(a["start_time"])-float(v["start_time"]))
    digest = hashlib.sha256(source.read_bytes()).hexdigest()
    cases = [
        ("Pause", "stutter,microfreeze,silent", "keep", 75, 300, 42),
        ("Mix", "mix", "keep", 65, 260, 42),
        ("Silent", "silent", "keep", 80, 320, 55),
        ("Extend", "stutter,microfreeze,micro", "extend", 55, 240, 73),
    ]
    if args.mix:
        cases = [("Unified", "mix", "keep", 65, 160, 42)]
    if args.freeze:
        cases = [(s, s, "", 0, 160, 42) for s in
                 ("classic", "jitter", "loop", "zoom", "glitch", "audio",
                  "jitter,glitch,audio", "jitter,loop,zoom,glitch,audio")]
    for name, mode, timing, probability, ms, seed in cases:
        out = folder/name
        if args.freeze:
            sp.check_call([cli, "generate", source, out, str(seed), "D", "4", "2",
                           str(ms), "freeze", "2", "all", mode])
        elif name == "Unified":
            sp.check_call([cli, "generate", source, out, str(seed), "D", "4", "2", str(ms), "mix"])
        else:
            sp.check_call([cli, "insert", source, out, str(seed), str(ms), str(probability),
                           "2000", mode, timing, "sound"])
        plan = json.loads((out/"plan.json").read_text())
        verify(plan, original, out/"D.mp4", rate)
        blocks = [{k: e[k] for k in ("start", "end", "effect", "copies", "freeze")}
                  for e in plan["variants"]["D"]]
        project = dict(source=str(source), version=5, frames=len(original[0]), sha256=digest,
                       cursor=0, settings=plan["settings"], region_settings=plan["settings"],
                       blocks=blocks, selection=None)
        (out/(name+".mhr")).write_text(json.dumps(project, ensure_ascii=False, indent=2),
                                       encoding="utf-8")


if __name__ == "__main__":
    main()
