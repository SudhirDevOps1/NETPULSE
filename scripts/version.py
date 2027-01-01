#!/usr/bin/env python3
"""Version single-source-of-truth (SSOT) checker/syncer. Stdlib only, py3.11+.

SSOT resolution order (first file that exists wins):
  Cargo.toml -> package.json -> pyproject.toml -> gradle.properties -> VERSION -> pubspec.yaml

Secondary surfaces (every other version-holding file found) must equal SSOT.

Usage:
  version.py --check      exit 1 with a mismatch list (for CI)
  version.py --sync       rewrite secondary surfaces to SSOT (for release PRs)
  version.py --self-test  run built-in fixtures
"""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

SEMVER = re.compile(r"^\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?$")

# (filename, regex with capture, replacement template)
# Templates match ONLY the captured span so the rest of the file is never touched.
SSOT_CANDIDATES = [
    ("Cargo.toml", r'(?m)^(?<=^version = ")(\d+\.\d+\.\d+)(?=")'),  # simplified below
]

SURFACES = {
    "Cargo.toml": [
        (re.compile(r'(?m)^version = "(\d+\.\d+\.\d+)"\s*$'), 'version = "{}"'),
    ],
    "package.json": [
        (re.compile(r'"version"\s*:\s*"(\d+\.\d+\.\d+)"'), '"version": "{}"'),
    ],
    "pyproject.toml": [
        (re.compile(r'(?m)^version = "(\d+\.\d+\.\d+)"'), 'version = "{}"'),
    ],
    "gradle.properties": [
        (re.compile(r"(?m)^version\s*=\s*(\d+\.\d+\.\d+)"), 'version={}'),
    ],
    "VERSION": [
        (re.compile(r"^(\d+\.\d+\.\d+)"), "{}"),
    ],
    "pubspec.yaml": [
        (re.compile(r"(?m)^version:\s*(\d+\.\d+\.\d+)"), "version: {}"),
    ],
    "tauri.conf.json": [
        (re.compile(r'"version"\s*:\s*"(\d+\.\d+\.\d+)"'), '"version": "{}"'),
    ],
    "src-tauri/tauri.conf.json": [
        (re.compile(r'"version"\s*:\s*"(\d+\.\d+\.\d+)"'), '"version": "{}"'),
    ],
    "manifest.json": [
        (re.compile(r'"version"\s*:\s*"(\d+\.\d+\.\d+)"'), '"version": "{}"'),
    ],
    "src/version.rs": [
        (re.compile(r'version\s*:\s*&?str\s*=\s*"(\d+\.\d+\.\d+)"'), 'version: &str = "{}"'),
        (re.compile(r'pub const VERSION:\s*&?str\s*=\s*"(\d+\.\d+\.\d+)"'), 'pub const VERSION: &str = "{}"'),
    ],
    "__version__.py": [
        (re.compile(r'__version__\s*=\s*["\'](\d+\.\d+\.\d+)["\']'), '__version__ = "{}"'),
    ],
    "installer/netpulse.iss": [
        (
            re.compile(r'(?m)^#define MyAppVersion "(\d+\.\d+\.\d+)"\s*$'),
            '#define MyAppVersion "{}"',
        ),
    ],
}

SSOT_ORDER = ["Cargo.toml", "package.json", "pyproject.toml",
              "gradle.properties", "VERSION", "pubspec.yaml"]


def find_version(text: str) -> str | None:
    m = re.search(r"(\d+\.\d+\.\d+)", text)
    return m.group(1) if m else None


def resolve_ssot(root: Path) -> tuple[str, str] | None:
    for name in SSOT_ORDER:
        p = root / name
        if p.exists():
            text = p.read_text(encoding="utf-8")
            v = find_version(text)
            if v and SEMVER.match(v):
                return name, v
    return None


def collect(root: Path) -> dict[str, str]:
    """Map every existing version-holding file to its current version."""
    found: dict[str, str] = {}
    for rel, rules in SURFACES.items():
        p = root / rel
        if not p.exists():
            continue
        text = p.read_text(encoding="utf-8")
        for rx, _ in rules:
            m = rx.search(text)
            if m:
                found[rel] = m.group(1)
                break
    # README version badge
    readme = root / "README.md"
    if readme.exists():
        m = re.search(r"version-(\d+\.\d+\.\d+)-", readme.read_text(encoding="utf-8"))
        if m:
            found["README.md (badge)"] = m.group(1)
    return found


def check(root: Path) -> int:
    ssot = resolve_ssot(root)
    if not ssot:
        print("version.py: no SSOT version file found", file=sys.stderr)
        return 2
    ssot_file, ssot_ver = ssot
    print(f"SSOT: {ssot_file} = {ssot_ver}")
    bad = 0
    for path, ver in sorted(collect(root).items()):
        if path == ssot_file or path.startswith(ssot_file + " "):
            continue
        status = "ok" if ver == ssot_ver else f"MISMATCH (found {ver})"
        if ver != ssot_ver:
            bad += 1
        print(f"  {path}: {status}")
    if bad:
        print(f"{bad} mismatch(es); run: python3 -I scripts/version.py --sync", file=sys.stderr)
        return 1
    print("all version surfaces match")
    return 0


def sync(root: Path) -> int:
    ssot = resolve_ssot(root)
    if not ssot:
        print("version.py: no SSOT version file found", file=sys.stderr)
        return 2
    ssot_file, ssot_ver = ssot
    changed = 0
    for rel, rules in SURFACES.items():
        p = root / rel
        if not p.exists() or rel == ssot_file:
            continue
        text = p.read_text(encoding="utf-8")
        new = text
        for rx, tpl in rules:
            new = rx.sub(lambda m: tpl.format(ssot_ver), new, count=1)
        if new != text:
            p.write_text(new, encoding="utf-8")
            print(f"synced {rel} -> {ssot_ver}")
            changed += 1
    readme = root / "README.md"
    if readme.exists():
        text = readme.read_text(encoding="utf-8")
        new = re.sub(r"version-(\d+\.\d+\.\d+)-", f"version-{ssot_ver}-", text)
        if new != text:
            readme.write_text(new, encoding="utf-8")
            print(f"synced README.md badge -> {ssot_ver}")
            changed += 1
    print("sync complete" if changed else "nothing to sync")
    return 0


def self_test() -> int:
    import tempfile
    with tempfile.TemporaryDirectory() as td:
        root = Path(td)
        (root / "VERSION").write_text("1.2.3\n", encoding="utf-8")
        (root / "tauri.conf.json").write_text('{"version": "0.0.9", "productName": "x"}\n', encoding="utf-8")
        (root / "src").mkdir()
        (root / "src" / "version.rs").write_text('pub const VERSION: &str = "0.0.9";\n', encoding="utf-8")
        fails = []
        if check(root) == 0:
            fails.append("check() should have detected mismatches")
        sync(root)
        if check(root) != 0:
            fails.append("check() should pass after sync()")
        if 'pub const VERSION: &str = "1.2.3";' not in (root / "src" / "version.rs").read_text():
            fails.append("version.rs not rewritten correctly")
        cfg = json.loads((root / "tauri.conf.json").read_text())
        if cfg["version"] != "1.2.3" or cfg["productName"] != "x":
            fails.append("tauri.conf.json rewrite damaged other keys")
    if fails:
        for f in fails:
            print(f"FAIL {f}", file=sys.stderr)
        return 1
    print("self-test ok: check + sync + file preservation verified")
    return 0


def main(argv: list[str]) -> int:
    root = Path.cwd()
    if "--root" in argv:
        i = argv.index("--root")
        root = Path(argv[i + 1])
        argv = argv[:i] + argv[i + 2:]
    if not argv or argv[0] in ("-h", "--help"):
        print(__doc__)
        return 2
    if argv[0] == "--check":
        return check(root)
    if argv[0] == "--sync":
        return sync(root)
    if argv[0] == "--self-test":
        return self_test()
    print(f"unknown flag {argv[0]}", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
