# Commit Convention — Colorful Conventional Commits

## Format (hard rule)

```
<type>(<scope>)!: <emoji> <subject>
```

Emoji comes **AFTER** the colon and space — never before the type. Release Please reads
`<type>(<scope>)` from the line prefix; an emoji before the type breaks version detection.

## Mapping

| Type | Emoji | Changelog section |
|---|---|---|
| feat | ✨ | ✨ Features |
| fix | 🐛 | 🐛 Bug Fixes |
| refactor | ♻️ | ♻️ Refactors |
| perf | ⚡ | ⚡ Performance |
| docs | 📚 | 📚 Documentation |
| test | 🧪 | 🧪 Tests |
| build | 🔧 | 🔧 Build System |
| ci | 🤖 | 🤖 CI |
| style | 🎨 | 🎨 Style |
| chore | 🧹 | 🧹 Miscellaneous |
| revert | ⏪ | ⏪ Reverts |

## Rules

- Subject: lowercase, imperative, no trailing period, ≤ 72 chars total line.
- Scope optional, `[a-z0-9._/-]+`; `!` before `:` = breaking change (also add a
  `BREAKING CHANGE:` footer so Release Please bumps the major version).
- PR titles must match the same regex (squash-merge turns the PR title into the commit).

## Examples

```
feat(widget): ✨ add click-through floating mode
fix(monitor): 🐛 zero out throughput spikes after sleep/resume
feat(monitor)!: ⚡ switch ping engine to ICMP-based probing
docs: 📚 document setup.exe build steps
ci(bot): 🤖 tune windows build matrix
```

## Local validation

```powershell
python3 scripts/commit_validator.py "feat(ui): ✨ add sparklines"
python3 scripts/commit_validator.py --self-test
```

History note: commits made before this convention was adopted are left untouched (no history
rewrites); Release Please starts versioning from commits made after adoption.
