# E2E, DAST (OWASP ZAP) & AI Code Review (CodeRabbit)

All three are **free on public repositories**. Detect before generating anything.

## Detection additions

| Signature | Meaning | What to add |
|---|---|---|
| `playwright.config.*` or `@playwright/test` dep | Playwright E2E | Playwright job in CI + browser cache |
| `cypress.config.*` or `cypress` dep | Cypress E2E | cypress-io/github-action job |
| `e2e/`, `tests/e2e/`, `spec/e2e/` dirs | E2E tests exist | wire into CI |
| `selenium` / `puppeteer` / `webdriverio` deps | browser automation | treat as E2E (custom runner) |
| `index.html` / SPA / docs site / API server | deployable target | OWASP ZAP DAST (weekly + manual + post-deploy) |
| No `.coderabbit.yaml` | AI review not configured | add `.coderabbit.yaml` + setup note |
| `lighthouserc.*` or web UI | performance testing | optional Lighthouse CI job |

## 1. E2E in CI (e2e.yml, or a job inside ci.yml)

Separate file `e2e.yml` — it's slow; keep it out of the fast PR feedback loop:
trigger on `pull_request` + `push` to default branch, `concurrency` cancel-in-progress,
paths-ignore docs, timeout-minutes: 30.

### Playwright (preferred default for new setups)

```yaml
jobs:
  e2e:
    if: github.repository == '<OWNER>/<REPO>'
    strategy:
      fail-fast: false
      matrix:
        shard: [1/2, 2/2]          # only if suite is large; drop for small suites
    runs-on: ubuntu-latest
    timeout-minutes: 30
    steps:
      - uses: actions/checkout@v5
      - uses: actions/setup-node@v6
        with: { node-version-file: ".nvmrc", cache: <pm> }
      - run: <pm> ci
      - name: Cache Playwright browsers
        uses: actions/cache@v5
        with:
          path: ~/.cache/ms-playwright
          key: playwright-${{ runner.os }}-${{ hashFiles('**/package-lock.json') }}   # or pnpm-lock.yaml
      - run: npx playwright install --with-deps chromium
      - name: Build & serve
        run: |
          <pm> run build
          npx vite preview --port 4173 &      # or: npm start / python -m http.server — detect real server cmd
          npx wait-on http://localhost:4173   # detect real port from playwright.config baseURL
      - name: Run E2E
        run: npx playwright test --shard=${{ matrix.shard }}
        env: { PLAYWRIGHT_BASE_URL: "http://localhost:4173" }
      - name: Upload failure artifacts
        if: failure()
        uses: actions/upload-artifact@v7
        with:
          name: playwright-report-${{ matrix.shard }}
          path: |
            playwright-report/
            test-results/
          retention-days: 7
```

Playwright config must have (generate/patch if missing):
`use: { baseURL: process.env.PLAYWRIGHT_BASE_URL ?? 'http://localhost:4173' }`,
`retries: process.env.CI ? 2 : 0`, `trace: 'retain-on-failure'`, `reporter: [['html'], ['github']]`.

### Cypress

```yaml
      - uses: cypress-io/github-action@v6        # verify latest major before writing
        with: { build: "<pm> run build", start: "<start cmd>", browser: chrome }
      - { if: failure(), uses: actions/upload-artifact@v7,
          with: { name: cypress-screenshots, path: cypress/screenshots } }
      - { if: failure(), uses: actions/upload-artifact@v7,
          with: { name: cypress-videos, path: cypress/videos, retention-days: 7 } }
```

Rules: E2E never blocks a tiny docs PR (paths-ignore); failure artifacts ALWAYS uploaded;
never retry flaky tests more than 2x; if no E2E framework detected but the project is a web UI,
initialize a minimal Playwright scaffold (`tests/e2e/smoke.spec.ts` with 1 smoke test: page loads,
title correct) — a runnable smoke suite beats none.

## 2. OWASP ZAP DAST (zap.yml) — free dynamic security scan

Three triggers: `workflow_dispatch` (input `target_url`), weekly schedule, and automatically
after Pages deployment (`workflow_run` on the Pages workflow, completed/success).

```yaml
name: DAST (OWASP ZAP)
on:
  workflow_dispatch:
    inputs:
      target_url: { description: "URL to scan", required: true, default: "https://<owner>.github.io/<repo>/" }
  schedule: [{ cron: "0 3 * * 6" }]     # weekly Saturday
  workflow_run:
    workflows: [Pages]
    types: [completed]

permissions: { contents: read, issues: write }

jobs:
  baseline:
    if: >-
      github.repository == '<OWNER>/<REPO>' &&
      (github.event_name != 'workflow_run' || github.event.workflow_run.conclusion == 'success')
    runs-on: ubuntu-latest
    timeout-minutes: 30
    steps:
      - uses: actions/checkout@v5
      - name: Resolve target
        id: tgt
        run: echo "url=${{ inputs.target_url || 'https://<owner>.github.io/<repo>/' }}" >> "$GITHUB_OUTPUT"
      - name: ZAP Baseline Scan
        uses: zaproxy/action-baseline@v2        # verify latest major
        with:
          target: ${{ steps.tgt.outputs.url }}
          rules_file_name: ".zap/rules.tsv"      # optional, created empty with docs
          cmd_options: "-a -I"                    # active scan; ignore scanner noise tags
      - name: Upload report
        if: always()
        uses: actions/upload-artifact@v7
        with: { name: zap-report, path: "report_html/report.html" }
      - name: Summarize
        if: always()
        run: |
          if [ -f report_md/report.md ]; then head -100 report_md/report.md >> "$GITHUB_STEP_SUMMARY"; fi
```

Notes:
- Baseline scan is passive+light active — safe for a public site; full-scan
  (`zaproxy/action-full-scan@v2`) only via manual dispatch on staging URLs, never on production.
- `.zap/rules.tsv` ships pre-seeded with common FALSE-POSITIVE rules commented out, so the first
  run isn't a wall of noise. Never suppress a real HIGH finding to make CI green — document it in
  SECURITY.md instead.
- For API-only backends use ZAP's OpenAPI import: `cmd_options: "-I" ` + target the `/openapi.json`,
  or switch to action-af with an automation plan.
- If the repo has no deployable URL yet: generate zap.yml anyway but leave the job gated behind
  `workflow_dispatch` input only (no schedule), and note it in the final report.

## 3. CodeRabbit — AI code review (free on public repos)

CodeRabbit is a **GitHub App**, not a workflow — do not fake it with a marketplace action.
Deliverable: `.coderabbit.yaml` + a setup note in the final report.

```yaml
# .coderabbit.yaml — CodeRabbit is FREE (Team features) on public repositories.
# One-time setup: install the app at https://github.com/apps/coderabbitai (grant access to this repo).
reviews:
  profile: "chill"            # | assertive — start chill, tighten later
  request_changes_workflow: false
  high_level_summary: true
  poem: false
  review_status: true
  auto_review:
    enabled: true
    drafts: false
    base_branches: ["main"]   # actual default branch
  path_filters:
    - "!**/package-lock.json"
    - "!**/pnpm-lock.yaml"
    - "!**/Cargo.lock"
    - "!**/*.min.js"
chat:
  auto_reply: true
```

Final-report note to maintainer: install the app → first PR gets a summary + line-by-line
review + one-click commit suggestions. Free tier = unlimited on public repos.

## 4. Optional: Lighthouse CI (web UI performance)

Only when a real web UI exists and a URL is deployable:

```yaml
  lighthouse:
    runs-on: ubuntu-latest
    timeout-minutes: 15
    steps:
      - uses: actions/checkout@v5
      - run: npm ci && npm run build && npx serve dist & npx wait-on http://localhost:3000
      - run: npx -p @lhci/cli@0.14.x autorun --collect.url=http://localhost:3000
      - name: Assert budgets
        run: |
          # fail PRs that regress performance score below 80 (budgets configured in lighthouserc.json)
```

Generate `lighthouserc.json` with sane budgets (perf ≥ 80, a11y ≥ 90, seo ≥ 90) only if the
project can meet them on first run — budgets that always fail get ignored forever.

## Verification checklist

- [ ] E2E suite runs green on the PR (or scaffold smoke test green)
- [ ] Failure artifacts uploaded and downloadable
- [ ] ZAP manual dispatch against the deployed URL produces a report artifact
- [ ] `.coderabbit.yaml` valid (CodeRabbit validates on first PR)
- [ ] No scheduled job runs against a URL that doesn't exist yet
