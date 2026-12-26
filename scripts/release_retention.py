"""Keep two published stable releases. No tag or local archive operations."""
import argparse
import json
from pathlib import Path
import re
import subprocess
import tempfile

from build_portable import digest, package_contents, require

REPO = "luna-park/GlitchBox"


def api(path, *args):
    return json.loads(subprocess.check_output(
        ["gh", "api", f"repos/{REPO}/{path}", *args]))


def stable(rows):
    items = [r for r in rows if not r["draft"] and not r["prerelease"]]
    require(all(r["published_at"] for r in items), "Missing publication time")
    require(len({r["id"] for r in items}) == len(items), "Duplicate releases")
    return sorted(items, key=lambda r: (r["published_at"], r["id"]), reverse=True)


def releases():
    pages = api("releases?per_page=100", "--paginate", "--slurp")
    # Ignore counters such as download_count, which change during verification.
    return [{"id": r["id"], "tag_name": r["tag_name"],
             "assets": [{k: a[k] for k in ("id", "name", "state", "size")}
                        for a in r["assets"]]}
            for r in stable(r for page in pages for r in page)]


def verify(release):
    tag = release["tag_name"]
    require(re.fullmatch(r"v\d+\.\d+\.\d+", tag), "Unexpected stable tag")
    name = f"GlitchBox-{tag[1:]}-win64.zip"
    checksum = name + ".sha256"
    files = {f["name"]: f for f in release["assets"] if f["state"] == "uploaded"}
    require(name in files and checksum in files, "Missing release assets")
    with tempfile.TemporaryDirectory() as tmp:
        subprocess.run(["gh", "release", "download", tag, "-R", REPO,
                        "-D", tmp, "-p", name, "-p", checksum], check=True)
        archive = Path(tmp) / name
        sha = digest(archive)
        require(files[name]["size"] == archive.stat().st_size > 0, "Incomplete ZIP")
        require((Path(tmp) / checksum).read_text("ascii").split() == [sha, name],
                "Incorrect SHA-256 file")
        manifest = package_contents(archive, "release")
        require(manifest["version"] == tag[1:] and
                manifest["git"]["commit"] == api(f"commits/{tag}")["sha"],
                "Release version or commit mismatch")


def prune(release_id=None):
    rows = releases()
    keep = rows[:2]
    print("Keep:", [r["tag_name"] for r in keep])
    print("Candidates:", [r["tag_name"] for r in rows[2:]])
    if release_id is None:
        return
    require(rows and rows[0]["id"] == release_id, "Stale publication event")
    verify(rows[0])
    for old in rows[2:]:
        # A concurrent publication, asset replacement or draft change invalidates the plan.
        current = releases()
        require(current[:2] == keep and old in current[2:], "Release list changed")
        require(api("releases/latest")["id"] == release_id, "Unexpected Latest release")
        print("Delete release only:", old["tag_name"], flush=True)
        subprocess.run(["gh", "api", "--method", "DELETE",
                        f"repos/{REPO}/releases/{int(old['id'])}"], check=True)
    require(releases() == keep, "Review remaining stable releases")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--apply", type=int, metavar="NEW_RELEASE_ID",
                        help="Verify the newest stable release and delete older releases")
    prune(parser.parse_args().apply)
