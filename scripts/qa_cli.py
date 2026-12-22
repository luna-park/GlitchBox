"""Resolve the CLI before creating any media verification output."""
import os
from pathlib import Path


def resolve_cli(profile, explicit=None):
    target = Path(os.environ.get("CARGO_TARGET_DIR") or "target")
    path = (Path(explicit) if explicit is not None else target/profile/"glitchbox-cli.exe").resolve()
    if not path.is_file():
        raise SystemExit(f"Missing GlitchBox CLI: {path}. Build {profile} or pass --cli PATH.")
    print(f"Using CLI: {path}", flush=True)
    return path
