# Contributing to NetPulse

Thanks for improving NetPulse! 🎉

## Setup

Prerequisites: Rust 1.80+ (`rustup`), Windows 10/11 for full functionality
(the library and tests also build on Linux/macOS with stubbed platform APIs).

```powershell
git clone https://github.com/SudhirDevOps1/NETPULSE.git
cd NETPULSE
cargo test --all-targets
cargo run
```

## Commit format

All commit messages and PR titles must follow
[COMMIT_CONVENTION.md](COMMIT_CONVENTION.md):

```
<type>(<scope>): <emoji> <subject>
```

Example: `feat(ui): ✨ add sparkline trend deltas`

CI validates every PR title with `scripts/commit_validator.py`.

## Pull request process

1. Fork / create a feature branch.
2. Run the local checks below — all must pass.
3. Open the PR with a conventional title; fill the PR template.
4. CI (build, tests, clippy, security scans, CodeQL) must be green.
5. One maintainer review is required before merge.

## Local checks before pushing

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets
python3 -I scripts/version.py --check
```

## Ground rules

- No fake data, no nonfunctional buttons, no TODO placeholders in core features.
- Never claim a test passed unless it actually ran.
- Keep monitoring honest: real Windows APIs, real measurements, real errors.
