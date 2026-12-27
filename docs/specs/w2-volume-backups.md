# Save points and backups

Backlog id `w2-volume-backups`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None (schedules are explicit) |
| Depends on | [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | volumes, apps hooks |

Why: Docker charges for scheduled and cloud backups.
- Save points: copy a volume into a hidden volume, `quayside-sp-<volume>-<time>`, through a pinned helper (busybox `cp -a`, keeping owners and extended attributes). List them with sizes; Restore (stops the containers using the volume, swaps the data back and starts them, with a confirmation naming what's replaced); Delete; keep the last N within a size cap.
- Automatic save points before risky actions: an Apply Changes that recreates a service with a volume, an image update with recreate, AI fixes that touch volumes, and Move. Other features call `savepoints::before(action, volumes)`, and the toast says "Save point taken" with Restore.
- Backups: to a folder (tar with zstd and a manifest) on a schedule (hourly, daily or weekly, keeping N); to a registry as an OCI artifact (`application/vnd.quayside.volume.v1.tar+zstd`); import from a file or a registry; optional encryption with age, with the passphrase in the keyring.
- App save point: every volume of an app at once, stopping or pausing the app first if you choose.
- Tests: unit, live on each engine, flows, DOM. Performance: a save point of a 1 GB volume in under 20 s on an SSD; backups stream.
- Docs: `volumes.md` (save points and backups). Shots `volume-save-points`, `volume-backups`. CHANGELOG.
