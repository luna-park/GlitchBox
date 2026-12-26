"""Run the editor's external-media tests from the project root."""
import argparse
import os
import sys
from pathlib import Path
import subprocess
import tempfile

# Each Rust test has one input requirement and one or more focused groups.
TESTS = {
    "tests::regressions::legacy_algorithm_ids": ("SYNTHETIC", "project"),
    "tests::regressions::remote_insert_markers": ("SYNTHETIC", "insert"),
    "tests::regressions::export_markers": ("SYNTHETIC", "export"),
    "tests::visual_render_roundtrip": ("SYNTHETIC", "visuals project export"),
    "tests::datamosh_scene_cut": ("SYNTHETIC", "visuals"),
    "tests::same_datamosh_for_style_and_filter": ("SYNTHETIC", "visuals freeze"),
    "tests::saved_render_equivalence": ("SYNTHETIC", "project export"),
    "recovery::tests::recover_edits": ("STUDIO_INPUT", "project"),
    "player::muted_playback_clock": ("STUDIO_INPUT", "player"),
    "tests::reuse_automatic_render": ("STUDIO_INPUT", "player"),
    "tests::render_and_save": ("STUDIO_INPUT", "project export"),
    "tests::manual_edit_export": ("STUDIO_INPUT", "edit export"),
    "tests::regenerate_region": ("STUDIO_INPUT", "edit"),
    "tests::project_roundtrip": ("STUDIO_INPUT", "project"),
    "tests::recent_menu_protects_edits": ("STUDIO_INPUT", "project"),
    "tests::mixed_edit_project": ("STUDIO_INPUT", "project edit"),
    "tests::random_insert_roundtrip": ("STUDIO_INPUT", "insert"),
    "tests::unified_mix_roundtrip": ("STUDIO_INPUT", "insert edit"),
    "tests::freeze_block_roundtrip": ("STUDIO_INPUT", "freeze"),
    "tests::changing_to_mix_must_not_save_old_insert_plan_as_mix": ("STUDIO_INPUT", "insert project"),
    "tests::long_preview_reports_frame_progress_and_cancels": ("STUDIO_LONG", "player"),
    "tests::apply_saved_mix": ("STUDIO_PROJECT", "project export"),
}
GROUPS = sorted({group for _, labels in TESTS.values() for group in labels.split()})


def unavailable(key):
    if key == "SYNTHETIC":
        return None
    source = os.getenv(key)
    if not source or not Path(source).is_file():
        return f"set {key} to an existing file"
    if key == "STUDIO_PROJECT":
        if Path(source).suffix.lower() != ".mhr":
            return "STUDIO_PROJECT must be a .mhr file"
        dest = os.getenv("STUDIO_EXPORT_DIR")
        if not dest or os.path.lexists(dest) or not Path(dest).parent.is_dir():
            return "set STUDIO_EXPORT_DIR to a new directory under an existing parent"
    return None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--group", choices=GROUPS)
    group = parser.parse_args().group
    requested = [name for name, (_, labels) in TESTS.items()
                 if group is None or group in labels.split()]
    if not requested:
        parser.error("Empty media test selection")
    if group:
        print("Focused run:", group, "Other groups not covered in full:",
              ", ".join(g for g in GROUPS if g != group), flush=True)
    selected = []
    for name in requested:
        reason = unavailable(TESTS[name][0])
        if reason:
            print(f"SKIP {name}: {reason}")
        else:
            selected.append(name)
    audio = group in (None, "freeze")
    print(f"Selected {len(selected)+audio}/{len(requested)+audio} requested scenarios", flush=True)
    if not selected and not audio:
        return 2
    expected = set(TESTS)
    cargo = ["cargo", "test", "--locked", "--release", "--bin", "studio", "--", "--ignored"]
    listing = subprocess.check_output([*cargo, "--list"], text=True)
    actual = {line.removesuffix(": test") for line in listing.splitlines() if line.endswith(": test")}
    if actual != expected:
        raise SystemExit(f"Update TESTS for changed tests: {sorted(actual ^ expected)}")
    with tempfile.TemporaryDirectory() as profile:
        env = dict(os.environ, LOCALAPPDATA=profile, APPDATA=profile)
        if audio or "tests::regressions::legacy_algorithm_ids" in selected:
            subprocess.run(["cargo", "build", "--locked", "--release", "--bin", "glitchbox-cli"],
                           check=True)
        if audio:
            subprocess.run([sys.executable, "-B", "scripts/verify_inserts.py", "--freeze-audio"],
                           env=env, check=True)
        if not selected:
            return 2
        result = subprocess.run([*cargo, "--test-threads=1", "--nocapture", "--exact", *selected],
                                env=env, check=False)
    return result.returncode or (0 if len(selected) == len(requested) else 2)


if __name__ == "__main__":
    raise SystemExit(main())
