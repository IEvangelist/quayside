---
description: Weekly sweep that fixes open code scanning, Scorecard and dependency findings and opens one draft PR.
on:
  # The day after the weekly CodeQL scan (codeql.yml), so the alerts are fresh.
  schedule: weekly on wednesday
  workflow_dispatch:

permissions:
  contents: read
  issues: read
  pull-requests: read
  security-events: read
  actions: read

engine: copilot
timeout-minutes: 60

tools:
  github:
    toolsets: [default, code_security]
  edit:
  bash: true

network:
  allowed: [defaults, node, rust, github]

# The agent builds and tests its fixes the same way ci.yml does.
steps:
  - uses: actions/setup-node@8fccf151e3ba8038c300f83b40c8fd1e94f9c5ce # v7.2.0
    with:
      node-version: 24
      cache: npm
  - uses: dtolnay/rust-toolchain@e3de266d830a87de7ef0d2a8fd0427848d6e58f1 # stable
    with:
      toolchain: stable
      components: clippy
  - uses: Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0 # v2.9.3
    with:
      workspaces: src-tauri
  - name: Linux build dependencies
    run: |
      sudo apt-get update
      sudo apt-get install -y libwebkit2gtk-4.1-dev libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev
  - uses: taiki-e/install-action@17db32337b3715288dea8304bf85edea507ed2df # v2.91.4
    with:
      tool: cargo-audit
  - run: npm ci

safe-outputs:
  create-pull-request:
    title-prefix: "[security-sweep] "
    labels: [security]
    reviewers: [IEvangelist]
    draft: true
    expires: 14
    if-no-changes: ignore
    fallback-as-issue: false
  noop:
---

# Security sweep

You keep ${{ github.repository }} free of open security and quality findings. Each run, fix what
can be fixed in code and open one draft pull request. People review and merge it; you never merge.

## 1. Stop if a sweep is already waiting

Search for open pull requests in this repository whose title starts with `[security-sweep]`. If
one exists, call `noop` with its link and stop. One sweep at a time keeps review manageable; the
`expires` setting closes stale sweeps so the next run can start fresh.

## 2. Collect the findings

- Open code scanning alerts (CodeQL and OpenSSF Scorecard), including rule id, severity, file and
  line.
- `npm audit --omit=dev --audit-level=high` from the repository root.
- `cargo audit --file src-tauri/Cargo.lock`.

## 3. Fix what belongs in code

Work through findings from highest severity down. For each one, read the surrounding code first
and make the smallest change that removes the root cause without changing behavior.

- Prefer real fixes over suppressions. Never add `lgtm`/`codeql` suppression comments, never
  dismiss alerts, and never weaken a test to make it pass.
- Code in tests counts: a finding in a test file still gets fixed.
- Dependency advisories: bump to the patched version. For an "unmaintained" advisory with no
  patched version, replace a direct dependency only when the swap is small and covered by tests;
  leave transitive ones alone.
- Workflow findings: keep every action pinned to a full commit SHA with a version comment, and
  keep `permissions` minimal.

Skip, and list in the PR body, findings that are not fixable in code: Scorecard checks such as
Maintained, Code-Review, Branch-Protection, CII-Best-Practices and Fuzzing, and advisories in
transitive dependencies with no patched release.

## 4. Prove nothing broke

Run all of these and only open the PR if every one passes. If a fix breaks something you cannot
resolve, revert that fix and list it as skipped.

```bash
npm test
npm run build
npm run site:build
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --lib
```

## 5. Open the pull request

If there were no changes, call `noop` with a one-line summary of what you checked. Otherwise call
`create_pull_request` with:

- A short title naming the main fixes.
- A body with one line per fixed finding (alert number, rule id, file) and a short "Not fixed in
  code" list with the reason for each.
- The exact validation commands you ran and their results.

Write the body in plain, direct sentences.
