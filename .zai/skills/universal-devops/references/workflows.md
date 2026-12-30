# Workflow Templates

Verified action pins (checked Dec 2026; runners dropped Node20 on 2026-09-23, so these are all
Node24-compatible majors — do not pin older majors):

| Action | Pin |
|---|---|
| actions/checkout | `@v5` |
| actions/setup-node | `@v6` |
| actions/setup-python | `@v7` (no `pip-install` input anymore) |
| actions/setup-go | `@v6` |
| actions/cache | `@v5` |
| actions/upload-artifact / download-artifact | `@v7` |
| actions/configure-pages / upload-pages-artifact / deploy-pages | `@v5` |
| github/codeql-action (init/analyze/autobuild) | `@v4` (v3 deprecated Dec 2026) |
| actions/dependency-review-action | `@v4` |
| googleapis/release-please-action | `@v4` |
| softprops/action-gh-release | `@v2` |
| Swatinem/rust-cache | `@v2` |
| gradle/actions/setup-gradle | `@v4` |
| gitleaks/gitleaks-action | `@v2` |
| aquasecurity/trivy-action | `@0.33.x` (pin minor) |
| google/osv-scanner-action | latest minor |

Before writing files, quickly confirm any pin you are unsure about against the action's releases
page — majors move faster than this table.

E2E (Playwright/Cypress), DAST (OWASP ZAP `zap.yml`), CodeRabbit config and Lighthouse templates
live in [testing.md](testing.md) — generate them whenever the detection matrix finds a web UI,
E2E framework, or deployable URL.

## 1. ci.yml — Core CI

```yaml
name: CI
on:
  push:
    branches: [main]          # actual default branch
    paths-ignore: ["docs/**", "**.md", "**.mdx"]
  pull_request:
    paths-ignore: ["docs/**", "**.md", "**.mdx"]

concurrency:
  group: ci-${{ github.ref }}
  cancel-in-progress: true

permissions:
  contents: read

jobs:
  <language-matrix-jobs>:
    runs-on: ${{ os }}        # ubuntu-latest default; matrix only if project is multi-platform
    timeout-minutes: 30
    steps:
      - uses: actions/checkout@v5
      # language setup + cache (see per-language block below)
      # 1. format check  2. lint/static check  3. tests  4. release-mode build
```

Per-language setup blocks (choose the detected ones):

```yaml
# Rust
      - uses: dtolnay/rust-toolchain@stable
        with: { components: "rustfmt, clippy" }
      - uses: Swatinem/rust-cache@v2
      - run: cargo fmt --check
      - run: cargo clippy --all-targets -- -D warnings
      - run: cargo test --all-features
      - run: cargo build --release

# Node
      - uses: actions/setup-node@v6
        with: { node-version-file: ".nvmrc", cache: "<npm|pnpm|yarn|bun>" }  # omit cache for bun
      - run: <pm> ci          # or pnpm install --frozen-lockfile
      - run: <pm> run lint
      - run: <pm> test --if-present
      - run: <pm> run build

# Python
      - uses: actions/setup-python@v7
        with: { python-version: "3.13", cache: pip }
      - run: pip install -e ".[dev]"   # or: pip install -r requirements-dev.txt
      - run: ruff format --check
      - run: ruff check
      - run: pytest

# Go
      - uses: actions/setup-go@v6
        with: { go-version-file: go.mod }
      - run: test -z "$(gofmt -l .)"
      - run: go vet ./...
      - run: go test -race ./...
      - run: go build ./...

# Java/Kotlin (Android variant: gradle assembleDebug)
      - uses: actions/setup-java@v4
        with: { distribution: temurin, java-version: "17" }
      - uses: gradle/actions/setup-gradle@v4
      - run: ./gradlew check      # or: ./gradlew build

# Flutter
      - uses: subosito/flutter-action@v2
        with: { channel: stable }
      - run: dart format --set-exit-if-changed --output=none .
      - run: flutter analyze
      - run: flutter test
```

## 2. commit-convention.yml — Colorful conventional commits

```yaml
name: Commit Convention
on:
  pull_request:
    types: [opened, edited, reopened, synchronize, labeled, unlabeled]

permissions:
  pull-requests: read
  contents: read

concurrency:
  group: commit-convention-${{ github.event.pull_request.number }}
  cancel-in-progress: true

jobs:
  validate-title:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - uses: actions/checkout@v5
      - run: python3 -I scripts/commit_validator.py "${{ github.event.pull_request.title }}"
```

Regex (see commit-convention.md): `^(feat|fix|refactor|perf|docs|test|build|ci|style|chore|revert)(\([a-z0-9._/-]+\))?!?: (✨|🐛|♻️|⚡|📚|🧪|🔧|🤖|🎨|🧹|⏪) .+$`

## 3. release-please.yml

```yaml
name: Release Please
on:
  push:
    branches: [main]

permissions:
  contents: write
  pull-requests: write

concurrency:
  group: release-please-${{ github.ref }}
  cancel-in-progress: false

jobs:
  release-please:
    if: github.repository == '<OWNER>/<REPO>'
    runs-on: ubuntu-latest
    timeout-minutes: 10
    outputs:
      release_created: ${{ steps.rp.outputs.release_created }}
      tag_name: ${{ steps.rp.outputs.tag_name }}
      prs_created: ${{ steps.rp.outputs.prs_created }}
    steps:
      - uses: googleapis/release-please-action@v4
        id: rp
        with:
          config-file: release-please-config.json
          manifest-file: .release-please-manifest.json
          token: ${{ secrets.GITHUB_TOKEN }}   # or RELEASE_PAT if branch protection blocks GITHUB_TOKEN PRs

  sync-versions:                    # only when release-please opens its PR
    needs: release-please
    if: needs.release-please.outputs.prs_created == 'true'
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - uses: actions/checkout@v5
        with: { ref: main }
      - run: |
          # find the release PR branch (chore/release-...), pull it, run:
          python3 -I scripts/version.py --sync
          # commit to that branch with: chore(release): 🧹 sync secondary version surfaces

  dispatch-builds:
    needs: release-please
    if: needs.release-please.outputs.release_created == 'true'
    runs-on: ubuntu-latest
    timeout-minutes: 5
    permissions: { contents: read }
    steps:
      - uses: actions/checkout@v5
      - run: |
          gh workflow run build.yml --ref "${{ needs.release-please.outputs.tag_name }}" -f tag="${{ needs.release-please.outputs.tag_name }}"
        env:
          GH_TOKEN: ${{ secrets.GITHUB_TOKEN }}
```

## 4. version-check.yml

```yaml
name: Version Check
on:
  push: { branches: [main], paths: ["VERSION", "Cargo.toml", "package.json", "pyproject.toml", "manifest.json", "release-please-config.json", ".release-please-manifest.json"] }
  pull_request: { paths: [same list] }
  push: { tags: ["v*"] }   # separate job validates tag == manifest version

permissions: { contents: read }
jobs:
  check:
    if: github.repository == '<OWNER>/<REPO>'
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - uses: actions/checkout@v5
      - run: python3 -I scripts/version.py --check
      # tag job: compare `git describe --tags` / GITHUB_REF_NAME to SSOT, fail on mismatch
```

## 5. build.yml — Multi-platform release builds

```yaml
name: Release Build
on:
  push: { tags: ["v*"] }
  workflow_dispatch:
    inputs: { tag: { description: "Tag to build", required: true } }

permissions: { contents: write }

concurrency:
  group: release-build-${{ github.ref }}
  cancel-in-progress: false

jobs:
  <windows|linux|macos|android|docker|package>:
    if: github.repository == '<OWNER>/<REPO>'
    strategy: { fail-fast: false, matrix: { os: [...] } }
    runs-on: ${{ matrix.os }}
    timeout-minutes: 45
    steps:
      - uses: actions/checkout@v5
        with: { ref: "${{ inputs.tag || github.ref }}" }
      - <setup + build with signing hooks guarded: if secrets.CERT_PFX == '' skip step via id/has()>
      - id: has-signing
        if: runner.os == 'Windows'
        run: echo "ok=${{ secrets.WINDOWS_SIGNING_PFX != '' }}" >> "$GITHUB_OUTPUT"
      - <sign step: if: steps.has-signing.outputs.ok == 'true'>
      - name: Checksums
        run: |
          cd dist && sha256sum * > ../SHA256SUMS.txt && cd ..
      - name: Size report
        run: |
          {
            echo "# 📦 Package size report ($TAG)"
            echo
            echo '| Artifact | Size |'
            echo '|---|---|'
            for f in dist/*; do printf '| %s | %s |\n' "$(basename "$f")" "$(du -h "$f" | cut -f1)"; done
          } > PACKAGE_SIZE_REPORT.md
      - uses: actions/upload-artifact@v7
        with: { name: artifacts-${{ matrix.os }}, path: "dist/**" }
  release:
    needs: [<build jobs>]
    runs-on: ubuntu-latest
    timeout-minutes: 10
    steps:
      - uses: actions/download-artifact@v7
        with: { path: artifacts, merge-multiple: true }
      - uses: softprops/action-gh-release@v2
        with:
          tag_name: ${{ inputs.tag || github.ref_name }}
          files: |
            artifacts/**
            SHA256SUMS.txt
            PACKAGE_SIZE_REPORT.md
          prerelease: ${{ startsWith(github.ref_name, 'nightly') || startsWith(github.ref_name, 'canary') }}
          make_latest: "false"     # only on nightly/canary
```

## 6. nightly.yml — Manual rolling pre-release

`workflow_dispatch` only (NO cron unless explicitly requested) with input
`channel: [nightly, canary]`. Moves the rolling tag: `git tag -f nightly && git push -f origin nightly`
(never touches `v*` tags), builds from default-branch HEAD, publishes a GitHub pre-release with
`prerelease: true`, `make_latest: "false"`, release name `Nightly <sha> (<date>)`. Guard with
`github.repository == '<OWNER>/<REPO>'`.

## 7. security.yml — Supply chain

```yaml
name: Security
on:
  push: { branches: [main] }
  pull_request: { branches: [main] }
  schedule: [{ cron: "0 6 * * 1" }]   # weekly Monday

permissions: { contents: read }
jobs:
  gitleaks:
    runs-on: ubuntu-latest
    timeout-minutes: 10
    steps:
      - { uses: actions/checkout@v5, with: { fetch-depth: 0 } }
      - uses: gitleaks/gitleaks-action@v2
        env: { GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }} }
  trivy:
    runs-on: ubuntu-latest
    timeout-minutes: 10
    steps:
      - uses: actions/checkout@v5
      - uses: aquasecurity/trivy-action@0.33.0
        with: { scan-type: fs, severity: "CRITICAL,HIGH", exit-code: "1", ignore-unfixed: true }
  osv-scanner:
    runs-on: ubuntu-latest
    timeout-minutes: 10
    steps:
      - uses: actions/checkout@v5
      - uses: google/osv-scanner-action/osv-scanner-action@<pin minor>
```

## 8. codeql.yml

```yaml
name: CodeQL
on:
  push: { branches: [main] }
  pull_request: { branches: [main] }
  schedule: [{ cron: "0 8 * * 1" }]

permissions: { contents: read, security-events: write }
jobs:
  analyze:
    if: github.repository == '<OWNER>/<REPO>'
    runs-on: ubuntu-latest    # cpp/java need larger: use default ubuntu, raise timeout
    timeout-minutes: 45
    strategy: { fail-fast: false, matrix: { language: [<detected> e.g. "javascript-typescript", "python", "go", "rust", "java-kotlin", "cpp", "csharp", "actions"] } }
    steps:
      - uses: actions/checkout@v5
      - uses: github/codeql-action/init@v4
        with: { languages: "${{ matrix.language }}" }
      - uses: github/codeql-action/autobuild@v4   # compiled languages only
      - uses: github/codeql-action/analyze@v4
        with: { category: "/language:${{ matrix.language }}" }
```

Note to maintainer: on **public repos CodeQL is free**; on private repos prefer GitHub's
"Default setup" (repo Settings → Code security) instead of this workflow to save minutes.

## 9. dependency-review.yml

```yaml
name: Dependency Review
on: { pull_request: { branches: [main] } }
permissions: { contents: read }
jobs:
  review:
    runs-on: ubuntu-latest
    timeout-minutes: 10
    steps:
      - uses: actions/checkout@v5
      - uses: actions/dependency-review-action@v4
```

## 10. dependabot.yml

```yaml
version: 2
updates:
  - package-ecosystem: github-actions
    directory: /
    schedule: { interval: weekly }
    groups: { actions: { patterns: ["*"] } }
  # + one block per detected ecosystem (cargo, npm, pip, gomod, gradle, pub, docker, npm for extensions)
```

## 11. pages.yml — only if docs/site exists

```yaml
name: Pages
on:
  push: { branches: [main], paths: ["docs/**", "index.html", "site/**"] }
permissions: { contents: read, pages: write, id-token: write }
concurrency:
  group: pages
  cancel-in-progress: false
jobs:
  build:
    if: github.repository == '<OWNER>/<REPO>'
    runs-on: ubuntu-latest
    environment: { name: github-pages }
    steps:
      - uses: actions/checkout@v5
      - <docs build: mkdocs/vite/docusaurus/next export → site-dir>
      - { uses: actions/upload-pages-artifact@v5, with: { path: <site-dir> } }
  deploy:
    needs: build
    runs-on: ubuntu-latest
    environment: { name: github-pages, url: "${{ steps.deployment.outputs.page_url }}" }
    steps:
      - { id: deployment, uses: actions/deploy-pages@v5 }
```

Requires maintainer: repo Settings → Pages → Source: **GitHub Actions**.
