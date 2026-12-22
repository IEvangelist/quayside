---
applyTo: ".github/workflows/**,.github/dependabot.yml,.github/labeler.yml"
---

# GitHub Actions workflows

`workflow-lint.yml` runs `actionlint` (with shellcheck) and `zizmor` on the whole repo. Run both locally before pushing: `actionlint` and `zizmor .` with shellcheck on `PATH`.

- Pin every third-party action to a full commit SHA with a version comment (`uses: owner/action@<sha> # v4.2.0`). Dependabot keeps them current.
- Set `permissions:` at the top level to the least the job needs, usually `contents: read`, and widen per job only where needed.
- Never interpolate `${{ github.event.* }}`, `${{ github.head_ref }}` or other pull request data straight into `run:`. Pass it through `env:` and quote the variable.
- `pull_request_target` and `workflow_run` never check out or run pull request code with write tokens or secrets.
- Set `persist-credentials: false` on `actions/checkout` unless a later step pushes.
- New build inputs need a glob in `ci.yml`'s `changes` job path filters, or CI skips the job that should build them. The single required check is "CI passed".
