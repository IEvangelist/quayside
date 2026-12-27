# Labs flags and managed settings

Backlog id `w0-flags-policy`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | Not applicable |
| Depends on | [w0-conflict-reducers](w0-conflict-reducers.md) |
| Touches | settings, state, mcp-catalog |

Why: a safe path for opt-in features, and the IT controls Docker Business, Podman Desktop and Rancher Desktop offer.

Backend:
- `src-tauri/src/features.rs`: `FeatureId` (serde kebab-case) and a metadata table per flag: title, summary, effects (listens on, downloads, asks for admin, runs in the background, writes to), availability per OS and engine with a reason, docs slug, and whether it needs a restart. State in `features.json` through `persist`; everything off by default.
- Commands `features_list` (metadata, state, lock source, availability) and `features_set(id, on)` (refuses locked or unavailable flags with the reason); event `features-changed`. `features::enabled(app, id)` gates backend work. A disabled feature's tools are left out of MCP `tools/list` and refuse calls with a clear message, and its CLI subcommands do the same.
- `QUAYSIDE_FEATURES=all` (or a comma list) turns flags on for CI smoke and `perf.mjs`; Diagnostics shows when it's in effect.
- `src-tauri/src/policy.rs` reads the effective policy, in order, from:
  - Windows: `HKLM\SOFTWARE\Policies\Quayside`, then `HKCU\SOFTWARE\Policies\Quayside` (a `Policy` JSON string value plus typed values).
  - macOS: managed preferences, `/Library/Managed Preferences/<user>/dev.quayside.app.plist` and then the machine-wide file.
  - Linux: `/etc/quayside/policy.json`.
  - `QUAYSIDE_POLICY_FILE`, for tests.
- Policy schema version 1: `features` (on, off, hidden), `settings` (value and locked), `registries` (allow list, mirrors, requireSigned), `updates` (channel, mode), `ai` (allowed providers, off), `mcp` (enabled, default policy per scope), `tools` (mirror URL), `reporting` (endpoint, headers, interval). Unknown keys show in Diagnostics and are never fatal. Command `policy_get` returns the effective policy and the source of each key.

Frontend:
- `src/lib/features.ts`: `useFeature(id)` and `useFeatures()` on React Query, refreshed by `features-changed`.
- Settings > Labs (a new section file): one row per flag with its name, a PREVIEW chip, the summary, a "What changes" disclosure listing each effect as an icon and a few words ("Listens on 127.0.0.1:443", "Downloads about 25 MB", "Asks for administrator rights once", "Runs in the background"), the switch and a docs link. Locked rows show a lock and "Set by your organization"; unavailable rows say why ("Windows only", "Needs Podman").
- The first time a flag is turned on, a confirmation card repeats the effects, with Turn On and Cancel (Cancel focused).
- Command palette: "Turn On <feature>" and "Turn Off <feature>".
- Locked settings: a `useSetting` helper returns the value and its lock. Locked rows show a lock with a tooltip naming the source, and Reset skips them.
- Settings > About: "Managed by your organization" with View Policy, a dialog of the effective policy and the source of each key, secrets masked.
- Demo: `?flags=` and `?policy=` scenarios.

Agents and CLI: `get_engines` reports enabled features; no new tools.
Tests: Rust (defaults, persistence, policy beating your choice, unknown keys, the environment override, each policy source parser against fixtures in `src-tauri/tests/fixtures/v0.12.0/`); Vitest (`useFeature`); DOM (Labs rows, locked state, first switch-on); flows (turn a flag on and see its entry appear; a locked-policy scenario); audit routes for Labs and a locked Settings section.
Performance: one `features_list` at startup, cached; policy read in under 10 ms at startup; no polling.
Docs: a new `labs` page (every flag, linked from Settings); a new `managed-settings` page for IT (keys, Intune and Group Policy registry examples, a macOS profile, the Linux file); `settings.md`; `privacy.md` (policy never leaves the machine). Shots `settings-labs`, `settings-labs-confirm`, `settings-managed`. CHANGELOG.
