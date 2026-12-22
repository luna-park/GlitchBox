"""Local documentation checks and deterministic, non-distributed preview inventory."""
import hashlib
from pathlib import Path
import posixpath
import re
from urllib.parse import unquote, urlsplit

ROOT = Path(__file__).resolve().parents[1]
GUIDES = {"README.md": "README-portable.md", "docs/editor.md": "docs/editor.md",
          "docs/cli.md": "docs/cli.md"}
# Include only project-owned build inputs. Models and external binaries have
# their own digests in the package manifest.
FIXED = ("Cargo.toml", "Cargo.lock", "build.rs", "LICENSE-CartoonLipSync", "README.md",
         "scripts/build_portable.py", "scripts/portable_checks.py", *GUIDES.values())


def snapshot(root):
    paths = {root/name for name in FIXED}
    for directory, suffixes in [("src", {".rs", ".html"}), ("assets", {".ico", ".png"}),
                                ("licenses", {".txt", ".json"})]:
        for path in (root/directory).rglob("*"):
            if path.is_file() and (path.suffix in suffixes or
                                   (directory == "licenses" and path.name.startswith("LICENSE"))):
                paths.add(path)
    result = {}
    for path in sorted(paths):
        name = path.relative_to(root).as_posix()
        if not path.resolve(strict=True).is_relative_to(root.resolve()):
            raise ValueError(f"Build input outside project: {name}")
        result[name] = hashlib.sha256(path.read_bytes()).hexdigest()
    return result


def verify_snapshot(root, before):
    after = snapshot(root)
    changed = sorted(k for k in before.keys() | after.keys() if before.get(k) != after.get(k))
    if changed:
        raise ValueError("Build inputs changed: " + ", ".join(changed))


def markdown(text):
    # The guides use inline links, ATX headings and fenced command examples.
    return re.sub(r"(?ms)^ *~~~.*?^ *~~~ *$|^ *```.*?^ *``` *$", "", text)


def anchors(text):
    found = set()
    for title in re.findall(r"^#{1,6}\s+(.+)$", markdown(text), re.M):
        base = re.sub(r"[^\w -]", "", re.sub("<[^>]+>", "", title).strip().lower()).replace(" ", "-")
        slug = base
        n = 0
        while slug in found:
            n += 1
            slug = f"{base}-{n}"
        found.add(slug)
    return found


def links(docs, exists, read):
    count = 0
    for name, text in docs.items():
        for number, line in enumerate(markdown(text).splitlines(), 1):
            targets = re.findall(r'\]\(\s*<?([^)\s>]+)', line)
            targets += re.findall(r'<(?:img|a)\b[^>]*?\b(?:src|href)=["\x27]([^"\x27]+)', line)
            for href in targets:
                uri = urlsplit(href)
                if uri.scheme in ("https", "http", "mailto"):
                    continue
                path = unquote(uri.path).replace("\\", "/")
                target = posixpath.normpath(posixpath.join(posixpath.dirname(name), path)) if path else name
                if (uri.scheme or uri.netloc or target.startswith(("/", "../"))
                        or target == ".." or not exists(target)):
                    raise ValueError(f"{name}:{number}: missing local target {href}")
                if uri.fragment and unquote(uri.fragment).lower() not in anchors(read(target)):
                    raise ValueError(f"{name}:{number}: missing anchor {href}")
                count += 1
    return count


def check_docs(root, version):
    def read(name):
        return (root/name).read_text(encoding="utf-8-sig")

    docs = {name: read(name) for name in ("README.md", *GUIDES.values())}
    if not re.search(r"\bGlitchBox\s+" + re.escape(version) + r"(?![\d.])", docs["README.md"]):
        raise ValueError(f"README.md: expected GlitchBox {version}")
    count = links(docs, lambda name: (root/name).is_file(), read)
    print(f"Repository documentation: {count} local links")
    return {dest: (root/src).read_bytes()
            for dest, src in GUIDES.items()}


def check_bundle(guides, read, names):
    docs = {}
    for name, expected in guides.items():
        if name not in names or read(name) != expected:
            raise ValueError(f"Missing or changed guide: {name}")
        docs[name] = expected.decode("utf-8-sig")
    count = links(docs, names.__contains__, lambda name: read(name).decode("utf-8-sig"))
    print(f"Bundle documentation: {count} local links")


if __name__ == "__main__":
    version = re.search(r'^version\s*=\s*"([^"]+)"', (ROOT/"Cargo.toml").read_text(), re.M)[1]
    check_docs(ROOT, version)
