# Detection Matrix

Read the repo, match signatures, and record: language → runtime version → package manager →
project type → build/test/lint commands → release type → artifacts to publish.

## Language signatures

| Signature file(s) | Language | PM | Release type | Test/lint/format commands |
|---|---|---|---|---|
| `Cargo.toml` | Rust | cargo | `rust` | `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test` |
| `package.json` (+ `pnpm-lock.yaml`/`yarn.lock`/`bun.lockb`/`package-lock.json`) | Node/TS | npm/pnpm/yarn/bun | `node` | `prettier --check`, `eslint`, `tsc --noEmit`, `npm test` |
| `pyproject.toml` / `requirements.txt` | Python | pip/uv/poetry | `python` | `ruff format --check`, `ruff check`, `pytest` |
| `go.mod` | Go | go modules | `go` | `gofmt -l .`, `go vet`, `golangci-lint run`, `go test ./...` |
| `build.gradle*` / `pom.xml` | Java/Kotlin (incl. Android) | gradle/maven | `maven` / `gradle` | `gradle check` / `mvn verify` |
| `CMakeLists.txt` / `Meson.build` | C/C++ | vcpkg/conan | `simple` | `cmake --build`, ctest |
| `*.csproj` / `*.sln` | C#/.NET | nuget | `dotnet` (or `simple`) | `dotnet format --verify`, `dotnet test` |
| `pubspec.yaml` | Flutter/Dart | pub | `flutter` | `dart format --set-exit-if-changed .`, `flutter test` |
| `Package.swift` | Swift | SPM | `swift` | `swift test` |
| `Dockerfile` | Docker image | — | `simple` | hadolint, build |
| `manifest.json` with `manifest_version` | Browser extension | any | `node`/`simple` | zip + lint manifest |
| `*.gemspec` | Ruby | bundler | `ruby` | `rake` |
| `Mix.exs` | Elixir | hex | `elixir` | `mix test` |

Runtime version resolution: read `rust-toolchain.toml`, `.nvmrc`/`engines.node`, `.python-version`,
`.tool-versions`, `go.mod` go directive, `gradle wrapper` — pin `setup-*` to that version.
If absent, use current stable: Rust `stable`, Node `lts/*`, Python `3.13`, Go latest stable.

## Project type detection

- **Library/package** → CI + release-please + registry publish job (commented until secrets exist).
- **CLI / desktop app** (e.g. tauri.conf.json, electron-builder.yml, src-tauri, main binary) →
  matrix build on windows-latest + ubuntu-latest + macos-latest; SHA256SUMS.txt; size report.
- **Android** (`android/`, `app/build.gradle*`) → APK/AAB build on ubuntu-latest with
  `gradle/actions/setup-gradle`; signing guarded behind secrets.
- **iOS/macOS** (`*.xcodeproj`) → macos-latest `xcodebuild` (basic, signing optional).
- **Web app / static site** (`index.html`, `vite.config.*`, `next.config.*`, `docs/`) →
  build + Pages deploy + SEO/OpenGraph phase is **mandatory**.
- **Backend API** (`Dockerfile`, `server/`, health endpoints) → build + docker image job (commented).
- **Monorepo** (multiple manifests) → release-please `packages` config with per-package
  release-types; CI matrix over changed packages (turbo/nx/pnpm filter if present).
- **Browser extension** → zip artifact + manifest lint + store-ready notes.

## SEO/web surface audit (only if web surface exists)

Check for: `favicon.ico`, `favicon.svg`, `apple-touch-icon.png`, `icons/` or `assets/icons/`,
og:/twitter: meta tags in HTML templates, `robots.txt`, `sitemap.xml`, `site.webmanifest`,
canonical URL, `<html lang>`, JSON-LD structured data. Report missing items; generate per
[seo-assets.md](seo-assets.md). Use the repo's actual URL: `https://<owner>.github.io/<repo>/`
unless a custom domain (`CNAME`) exists.

## Testing surface audit (always)

- E2E frameworks: `playwright.config.*` + `@playwright/test`, `cypress.config.*` + `cypress`,
  `e2e/`, `tests/e2e/`, `spec/` dirs, selenium/puppeteer/webdriverio deps → see
  [testing.md](testing.md). Record the real dev-server command + port (from the config's
  `baseURL` or package.json scripts).
- Coverage tooling: `vitest --coverage`, `jest --coverage`, `cargo tarpaulin`, `go test -cover`,
  `pytest --cov` → surface a coverage summary step in CI.
- Deployable target for DAST: Pages URL, a `serve`/`preview` command, or an API with
  `openapi.json` → decides whether OWASP ZAP gets a schedule or dispatch-only gating.
- AI review: `.coderabbit.yaml` present? If absent, add it (public repo) — see [testing.md](testing.md).

## Existing-automation audit

- `.github/workflows/*` → list each; keep unrelated ones; merge/replace only where the new suite
  overlaps (say so explicitly in the report).
- `release-please-config.json` / `.release-please-manifest.json` → read current version and keep it.
- No manifest but a `VERSION` file → SSOT is `VERSION` (release type `simple`, versioning-strategy
  `always-bump-minor` off; use `initial-version` = current VERSION content).
- `CHANGELOG.md` with existing "Keep a Changelog" hand-maintained format → warn: Release Please
  will take ownership going forward; do not edit old entries.
- `dependabot.yml` exists → extend ecosystems instead of replacing.

## Output

Print the summary table before generating anything:

| Detected | Evidence | Will generate | Skip + why |
