"""Run the editor's external-media tests from the project root."""
import os
from pathlib import Path
import subprocess
import tempfile

GROUPS = {
    "SYNTHETIC": ["tests::visual_render_roundtrip", "tests::datamosh_scene_cut", "tests::same_datamosh_for_style_and_filter"],
    "SYNTHETIC_COMPAT": ["tests::regressions::legacy_algorithm_ids", "tests::regressions::export_markers"],
    "STUDIO_INPUT": [
        "recovery::tests::recover_edits", "player::muted_playback_clock", "tests::render_and_save", "tests::manual_edit_export",
        "tests::regenerate_region", "tests::project_roundtrip", "tests::recent_menu_protects_edits",
        "tests::mixed_edit_project", "tests::random_insert_roundtrip", "tests::unified_mix_roundtrip",
        "tests::freeze_block_roundtrip", "tests::changing_to_mix_must_not_save_old_insert_plan_as_mix",
    ],
    "STUDIO_LONG": ["tests::long_preview_reports_frame_progress_and_cancels"],
    "STUDIO_PROJECT": ["tests::apply_saved_mix"],
}


def unavailable(key):
    if key in ("SYNTHETIC", "SYNTHETIC_COMPAT"):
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
    selected = []
    expected = {name for group in GROUPS.values() for name in group}
    for key, names in GROUPS.items():
        reason = unavailable(key)
        if reason:
            print(f"SKIP {len(names)} ({reason}): {', '.join(names)}")
        else:
            selected.extend(names)
    print(f"Selected {len(selected)}/{len(expected)} media tests", flush=True)
    if not selected:
        return 2
    subprocess.run(["cargo", "build", "--release", "--locked", "--bin", "glitchbox-cli"], check=True)
    cargo = ["cargo", "test", "--locked", "--release", "--bin", "studio", "--", "--ignored"]
    listing = subprocess.check_output([*cargo, "--list"], text=True)
    actual = {line.removesuffix(": test") for line in listing.splitlines() if line.endswith(": test")}
    if actual != expected:
        raise SystemExit(f"Update GROUPS for changed tests: {sorted(actual ^ expected)}")
    with tempfile.TemporaryDirectory() as profile:
        env = dict(os.environ, LOCALAPPDATA=profile, APPDATA=profile)
        result = subprocess.run([*cargo, "--test-threads=1", "--nocapture", "--exact", *selected],
                                env=env, check=False)
    return result.returncode or (0 if len(selected) == len(expected) else 2)


if __name__ == "__main__":
    raise SystemExit(main())
