# README banner, badges & docs

## Banner (first screen)

Option order of preference (zero-cost, all static):
1. If project has a logo/banner image (`docs/assets/banner.png`, `.github/assets/banner.svg`) →
   use it with `<p align="center"><picture>…</picture></p>`.
2. Else generate a banner **as an SVG committed to the repo** (`.github/assets/banner.svg`) —
   pure SVG with project name, tagline, accent gradient; no external image service needed, renders
   on GitHub, works on Pages.
3. Else fallback: centered `<h1>` + tagline + one-line ASCII/SVG divider.

## Badge block (right under banner — real, live badges only)

shields.io static endpoint badges (free, no account):

```markdown
[![Release](https://img.shields.io/github/v/release/<OWNER>/<REPO>?style=flat-square)](https://github.com/<OWNER>/<REPO>/releases/latest)
[![CI](https://github.com/<OWNER>/<REPO>/actions/workflows/ci.yml/badge.svg?branch=main)](…/actions)
[![Release Please](https://github.com/<OWNER>/<REPO>/actions/workflows/release-please.yml/badge.svg)](…)
[![CodeQL](https://github.com/<OWNER>/<REPO>/actions/workflows/codeql.yml/badge.svg)](…)
[![License](https://img.shields.io/github/license/<OWNER>/<REPO>?style=flat-square)](LICENSE)
[![Downloads](https://img.shields.io/github/downloads/<OWNER>/<REPO>/total?style=flat-square)](…/releases)
[![Last Commit](https://img.shields.io/github/last-commit/<OWNER>/<REPO>?style=flat-square)](…)
```

Ecosystem extras (only where applicable):
- Crates.io: `img.shields.io/crates/v/<crate>` · PyPI: `img.shields.io/pypi/v/<pkg>`
- npm: `img.shields.io/npm/v/<pkg>` · Maven Central: `img.shields.io/maven-central/v/g/a`
- Discord/social, stars/forks, `docs.rs`, `codecov` — add only if they exist/work.
- Never add badges for services the project doesn't use (no dead badges).

Version badge inside README is a **secondary version surface** — format the line as
`version-<x.y.z>-` so `scripts/version.py` can sync it on release PRs.

## Docs structure (create missing ones, keep existing)

```
README.md            banner, badges, one-paragraph pitch, quickstart (copy-paste runnable),
                     install (per detected platform), feature list, screenshot/GIF if UI,
                     docs link, license
CONTRIBUTING.md      per commit-convention.md
CHANGELOG.md         owned by Release Please — create empty if absent
CODE_OF_CONDUCT.md   Contributor Covenant if absent
SECURITY.md          contact + supported versions table
LICENSE              keep existing; if absent and user approves, MIT default
.github/PULL_REQUEST_TEMPLATE.md
COMMIT_CONVENTION.md
```

## README rules

- Keep every existing section/content — only ADD missing pieces (banner, badges, quickstart,
  install, contributing pointer). Never delete user content.
- Quickstart must be copy-pasteable and derived from the real build/install commands detected.
- Add a "Installation" matrix table for multi-platform apps (Windows/Linux/macOS/Android) linking
  the GitHub Releases assets by name.
- Link badges to the pages they prove (workflow runs, releases, LICENSE).
