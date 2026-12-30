# Release Please configs & Version SSOT

## Choosing release-type

| Ecosystem | release-type | Version file |
|---|---|---|
| Node | `node` | package.json |
| Rust | `rust` | Cargo.toml (+ Cargo.lock extra-files) |
| Python | `python` | pyproject.toml / setup.py |
| Go | `go` (module path in extra-files) | — uses tags; or `simple` + VERSION |
| Java/Gradle | `gradle` | gradle.properties (version=...) |
| Maven | `maven` | pom.xml |
| Ruby | `ruby` | *.gemspec |
| Anything else (CLI, desktop, extension) | `simple` + VERSION file | VERSION |

Never set `initial-version` lower than the repo's current version — read the current manifest
version and put exactly that into `.release-please-manifest.json`.

## release-please-config.json (single package, desktop/CLI example)

```json
{
  "$schema": "https://raw.githubusercontent.com/googleapis/release-please/main/schemas/config.json",
  "release-type": "simple",
  "packages": {
    ".": {
      "extra-files": [
        { "type": "generic", "path": "VERSION" },
        { "type": "generic", "path": "src/version.rs", "glob": true }
      ],
      "changelog-path": "CHANGELOG.md"
    }
  },
  "changelog-sections": [
    { "type": "feat", "section": "✨ Features" },
    { "type": "fix", "section": "🐛 Bug Fixes" },
    { "type": "perf", "section": "⚡ Performance" },
    { "type": "refactor", "section": "♻️ Refactors" },
    { "type": "docs", "section": "📚 Documentation" },
    { "type": "test", "section": "🧪 Tests", "hidden": false },
    { "type": "build", "section": "🔧 Build System" },
    { "type": "ci", "section": "🤖 CI", "hidden": true },
    { "type": "style", "section": "🎨 Style", "hidden": true },
    { "type": "chore", "section": "🧹 Miscellaneous", "hidden": true },
    { "type": "revert", "section": "⏪ Reverts" }
  ],
  "include-component-in-tag": false,
  "include-v-in-tag": true,
  "bump-minor-pre-major": true,
  "pull-request-title-pattern": "chore(release): 🧹 v${version}",
  "pull-request-header": "🚀 Release bot — merge this PR to publish"
}
```

- `include-component-in-tag: false` → tags become `v1.2.3` not `app-v1.2.3` (single-package repos).
- Monorepo: `packages` gets multiple keys; leave `include-component-in-tag: true` or set
  `component-no-underscore` per package; manifest then holds `{".": "1.2.3", "packages/x": "0.1.0"}`.
- For `generic` extra-files, Release Please replaces a line containing `{{version}}` — so write
  `src/version.rs` with `pub const VERSION: &str = "{{version}}";` style templated lines, or let
  scripts/version.py handle secondary surfaces instead.

## scripts/version.py — SSOT checker/sync

Purpose: one source of truth; every other version surface must match or be synced.

Detection order of SSOT (first found wins):
`Cargo.toml` → `package.json` → `pyproject.toml` → `gradle.properties` → `VERSION` → `pubspec.yaml`.

Secondary surfaces it knows how to parse:
- `Cargo.toml` `version = "x.y.z"` (under `[package]`)
- `package.json` `"version"` key
- `pyproject.toml` `version = "x.y.z"` (project table or poetry)
- `VERSION` file (whole content)
- `gradle.properties` `version=x.y.z`
- `pubspec.yaml` `version: x.y.z`
- `tauri.conf.json` `version`
- `src-tauri/tauri.conf.json`
- `manifest.json` (browser extension) `version`
- README.md badge line: `version-<x.y.z>-` (shields style)
- Installer scripts: `*.iss` `AppVersion=x.y.z`, `*.wxs` `Version="x.y.z"`, `*.spec` version string
- `src/version.rs` / `__version__.py` / `version.py` via `{{version}}` or `__version__ = "..."` regex

CLI:
- `--check` → exit 1 listing mismatches (for version-check.yml)
- `--sync` → rewrite all secondary surfaces to SSOT (for release-PR sync step)
- `--self-test` → built-in fixture assertions, run in CI before use

Core implementation sketch (write the full script, ~200 lines, stdlib only):

```python
import json, re, sys, pathlib, tomllib  # tomllib: py3.11+

SEMVER = re.compile(r"^(\d+)\.(\d+)\.(\d+)(?:[-+].*)?$")
# each surface = (path-glob, read-regex, write-template)
SURFACES = [
    ("Cargo.toml",       r'(?m)^version\s*=\s*"(\d+\.\d+\.\d+)"',        'version = "{}"'),
    ("package.json",     r'"version"\s*:\s*"(\d+\.\d+\.\d+)"',           '"version": "{}"'),
    ("pyproject.toml",   r'(?m)^version\s*=\s*"(\d+\.\d+\.\d+)"',        'version = "{}"'),
    ("gradle.properties",r'(?m)^version\s*=\s*(\d+\.\d+\.\d+)',          'version={}'),
    ("VERSION",          r'^(\d+\.\d+\.\d+)',                            "{}"),
    ("pubspec.yaml",     r'(?m)^version:\s*(\d+\.\d+\.\d+)',             'version: {}'),
    ("tauri.conf.json",  r'"version"\s*:\s*"(\d+\.\d+\.\d+)"',           '"version": "{}"'),
    ("manifest.json",    r'"version"\s*:\s*"(\d+\.\d+\.\d+)"',           '"version": "{}"'),
]
```

Rules: preserve file encoding/newlines; only rewrite the matched span (never reformat whole
files); in Cargo.lock bump the root `[package] name` entry's version too when Cargo.toml is SSOT.

## Maintainer setup checklist (include in the final report)

1. Settings → Actions → General → Workflow permissions: **Read and write** (or per-workflow
   permissions already handle it) + check **Allow GitHub Actions to create and approve pull
   requests** (required for Release Please to open its PR on protected repos; else use a PAT).
2. Branch protection on main: allow bypass list to include release-please bot PR, or protect
   with required checks that the release PR can pass.
3. Optional secrets: `RELEASE_PAT` (fine-grained: contents+PR write), registry tokens
   (`NPM_TOKEN`, `PYPI_TOKEN`, `CARGO_TOKEN`, `DOCKERHUB_TOKEN`), signing
   (`WINDOWS_SIGNING_PFX`, `MACOS_CERTIFICATE`, `ANDROID_KEYSTORE`).
4. Pages: Settings → Pages → Source: **GitHub Actions** (only if pages.yml was added).
