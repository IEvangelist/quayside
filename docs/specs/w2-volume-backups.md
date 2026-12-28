# Save points and backups

Backlog id `w2-volume-backups`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None (schedules are explicit) |
| Depends on | [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | volumes, apps hooks |

Why: Docker charges for scheduled and cloud backups.
- Save points: copy a volume into a hidden volume, `quayside-sp-<volume>-<time>`, through a pinned helper (BusyBox `cp -a`, keeping owners, modes, times, hard links and special files). List them with sizes; Restore (stops the containers using the volume, swaps the data back and starts them, with a confirmation naming what's replaced); Delete; keep the last N within a size cap.
- Automatic save points before risky actions: an Apply Changes that recreates a service with a volume, an image update with recreate, and an agent's Apply Changes or rebuild. Other features call `savepoints::before(action, volumes)`, and the toast says "Save point taken" with Restore.
- Backups: to a folder (tar with zstd and a manifest) on a schedule (hourly, daily or weekly, keeping N); to a registry as an OCI artifact (`application/vnd.quayside.volume.v1.tar+zstd`); import from a file or a registry; optional encryption with age, with the passphrase in the keyring.
- App save point: every volume of an app at once, stopping or pausing the app first if you choose.
- Tests: unit, live on each engine, flows, DOM. Performance: a save point of a 1 GB volume in under 20 s on an SSD; backups stream.
- Docs: `volumes.md` (save points and backups). Shots `volume-save-points`, `volume-backups`. CHANGELOG.

## Decisions made while building it

- Extended attributes: BusyBox's `cp -a` doesn't copy them, and its `getfattr` can't read binary values back. A save point counts the files that had any and the row says so; owners, modes, times (directories too), hard links, FIFOs and sticky bits survive, which a live test checks.
- Limits, all in Settings > Save points and volume backups: automatic save points are on, keep 3 per volume, skip volumes over 1 GB and stop at 10 GB in all, deleting the oldest automatic ones first and never a volume's newest. No save point, automatic or taken by hand, is taken when it would leave less than 5% of the engine's disk free (at least 2 GB, at most 10 GB), checked on the engine's disk and on the host drive it lives on.
- Move doesn't take one. It keeps the source until the target answers, and a move between engines leaves the source in place and skips volumes the target already has, so a save point would only double the disk Move uses.
- AI fixes to a compose file don't touch data until they're applied, and Apply Changes takes the save point then. An agent's `apply_app_changes` and `rebuild_service` take one under the agent's name.
- Watch rebuilds and Remove don't take one: Watch rebuilds on every save, and Remove is how you free the room.
- Image updates (`w1-image-updates-trust`) run in `savepoints::guarding` and call `before_recreate` before replacing each container, as Apply Changes does. `savepoints::guarded` tells the update which group it took, and Roll Back restores that group when asked.
