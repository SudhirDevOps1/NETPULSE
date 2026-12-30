# Colorful Conventional Commits

## Format (hard rule)

```
<type>(<scope>)!: <emoji> <subject>
```

Emoji comes **AFTER** the colon and space — never before the type. Release Please's parser reads
`<type>(<scope>)` from the line prefix; an emoji before the type breaks version detection.

## Mapping

| Type | Emoji | Section |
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

Rules:
- Subject: lowercase, imperative, no trailing period, ≤ 72 chars total line.
- Scope optional, `[a-z0-9._/-]+`; `!` before `:` = breaking change (also add `BREAKING CHANGE:`
  footer for release-please to bump major).
- Type and subject on separate lines allowed (multi-line body/footer fine).

## Regex

```
^(feat|fix|refactor|perf|docs|test|build|ci|style|chore|revert)(\([a-z0-9._/-]+\))?!?: (✨|🐛|♻️|⚡|📚|🧪|🔧|🤖|🎨|🧹|⏪) \S.{0,60}$
```

## Validator + self-test

Ship `scripts/commit_validator.py` (stdlib only). Modes:
- `commit_validator.py "<title>"` → exit 0/1 with a helpful message + suggested fix (auto-insert
  the right emoji for the detected type).
- `commit_validator.py --self-test` → assert 8 valid cases pass and 8 invalid cases fail:
  - valid: `feat: ✨ add x`, `fix(core): 🐛 handle empty input`, `feat(api)!: ⚡ new endpoint`,
    `docs: 📚 update readme`, `ci(bot): 🤖 tune matrix`, `chore: 🧹 cleanup`, `revert: ⏪ undo abc`,
    `test(utils): 🧪 cover edge cases`
  - invalid: `✨ feat: x` (emoji before type), `feature: ✨ x` (unknown type), `feat: add x`
    (missing emoji), `feat(core): ✨` (empty subject), `FEAT: ✨ x` (uppercase), `feat(): ✨ x`
    (empty scope), empty string, 100-char line.

## Files to generate in the repo

1. **COMMIT_CONVENTION.md** — the mapping table above + examples + why emoji-after-colon.
2. **CONTRIBUTING.md** — sections: setup (from detected stack), commit format (link to
   COMMIT_CONVENTION.md), PR process (PR title must match the same regex; CI list), local checks
   before pushing (format/lint/test commands from detection).
3. **.github/PULL_REQUEST_TEMPLATE.md**:

```markdown
<!-- PR title must match: type(scope): emoji description — e.g. feat(core): ✨ add retry -->
## What
<!-- what changed -->

## Why
<!-- link the issue / motivation -->

## Checklist
- [ ] Commit messages follow [COMMIT_CONVENTION.md](COMMIT_CONVENTION.md)
- [ ] `format`, `lint`, `tests` pass locally
- [ ] Docs/README updated if behavior changed
```

Also generate **.github/workflows/commit-convention.yml** (see workflows.md) and a merge-queue
note: if squash-merging, the PR title becomes the commit — same regex must pass.

## Retro-commit hygiene (do NOT rewrite history)

If the repo's history doesn't follow the convention: leave history alone. Release Please
version-bumps from the point you enable it (manifest holds the current version, first release
PR lands from commits made after adoption). Optionally add a "pre-convention" note to
CONTRIBUTING.md.
