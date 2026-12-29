# Security review 4 fixes

Backlog id `sec-review-4`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None (the features stay behind `local-domains` and `linux-machines`) |
| Depends on | Everything that landed between a941fb56 and 733bdeb5 |
| Touches | `domains/names.rs`, `domains/mod.rs`, `stacks/`, `mcp/tools/machines.rs`, `mcp/confirm.rs`, `machines/` (snapshots, wsl, lima, mod), `places.rs`, `storage.rs`, `programs.rs` and the places that run downloaded programs |

Why: a security review of the code that landed between a941fb56 and 733bdeb5 (Test sessions, local domains, Linux machines, the CLI sweep) found three issues, each medium. The review found nothing to exploit in the CA's name constraints, the listeners, request handling, Test sessions or the new CLI commands.

## A label can take another app's name

`domains/names.rs` hands out names from labels first, then services, then container names, and the first claim wins. The `dev.quayside.domain` label comes from the container's `Config.Labels`, which include labels the image sets. A third-party image with `LABEL dev.quayside.domain="web.shop.localhost,*.shop.localhost"` that publishes any port takes `web.shop.localhost` from the shop app's web service, with a certificate the browser trusts. It then gets that app's cookies, logins and OAuth redirects. A label can also take an unused name under an app (`x.shop.localhost`) with no conflict shown; that name is the same site as the app's. An image that sets `com.docker.compose.project` and `com.docker.compose.service` passes as a replica of the service and reports no conflict.

Fix:
- Names a service or a container name generates always win over a label. A label that asks for one of them is a conflict the page shows, and the label's container doesn't get it.
- A label claims names only inside its container's own space: under its Compose project (`<project>.localhost` and every name under it) or its own container name (`<name>.localhost` and below). A service of a parallel stack also gets the stack's space (`<branch>.<project>.localhost`), read from Quayside's own record of the stack in `apps.json` rather than from a label. Anything else is refused, with the reason shown under the names ("dev.quayside.domain: A label can only name hosts under promo.localhost, so *.shop.localhost was left out.").
- Labels the image sets are ignored: compare the container's `dev.quayside.domain`, `com.docker.compose.project` and `com.docker.compose.service` with the image's own labels (inspect the image once per image ID and keep it with the container's entry), and use a value only when the container set it. The docs say to set the label in Compose's `labels:` or `docker run --label`, never in a Dockerfile. A container Quayside hasn't read yet gets only its container name.
- A container is a replica of a service only when its Compose labels weren't set by its image.
- Tests: the review's attack as a test (an image label taking `web.shop.localhost`, `*.shop.localhost` and `x.shop.localhost`), a label inside its own project that still works, an image-set label ignored, a Compose file's label honored, and the forged-replica case. Update `labels_beat_services_beat_containers_and_replicas_dont_conflict`, which shows an imposter label winning today.

## One session grant lets an agent prune every snapshot

`machine_action` asks once per machine (`machine:<id>`) for start, stop and snapshot alike, so "Allow for this session" on Start also covers Stop and Snapshot. Each snapshot prunes the oldest archives past the keep count (`snapshots::take` -> `Store::prune`), including the user's own and the "Before restoring" copies, and Lima does the same through `lima::prune`. The prompt never says anything is deleted. A prompt-injected agent with that grant can take five snapshots in a row and delete every restore point, or stop the distro that runs Docker Engine.

Fix:
- Grants cover a tool and its action: `machine:<id>:start` and so on, so a grant for Start covers only Start.
- Snapshots an agent takes (`Reason::Agent`) never push out snapshots the user took or `BeforeRestore` copies: prune only agent snapshots past the count, and when the count is full of the user's, keep them and say so in the result. Lima keeps no reason of its own, so Quayside ends the tag of an agent's snapshot with `-agent`.
- When an agent's snapshot will delete one, the prompt names it ("Deletes the snapshot from 12 December, which an agent took") and the call is destructive, so a session grant doesn't cover it.
- Tests: a grant for Start doesn't cover Stop or Snapshot; five agent snapshots keep every user snapshot and `BeforeRestore` copy; the prompt names the snapshot it deletes.

## Folders under the data folder take the drive's permissions

When the user picks a data folder in Storage (the hint suggests `D:\Containers`), `places::under` puts `builds`, `tools`, `ai`, `downloads`, `layers`, `sboms`, and Linux machines' `machines` and `snapshots` under it. They're made with `create_dir_all` and no ACL of their own, so they inherit the drive's. A non-system drive's root usually lets Authenticated Users modify what's under it. Another account on the same PC can then:
- read full-distro snapshots for SSH keys, cloud credentials and registry tokens;
- swap a snapshot for an archive whose `/etc/wsl.conf` runs a program at boot, which restore imports unchecked; with WSL's interop, that program runs Windows programs as the user;
- replace a program in `tools` or `ai` (the Docker CLI Quayside puts on the PATH, scanners, the AI runtime) and have it run as the user.

The rootfs a new machine starts from is checked against its pinned hash, then imported from the file afterwards, so it can be swapped in between.

Fix:
- On Windows, every folder Quayside makes under a chosen data folder gets a protected DACL: full control for the user, SYSTEM and Administrators, inherited by what's inside (the pipe in `mcp/pipe.rs` uses the same SDDL pattern). The chosen folder itself keeps its ACL, since Quayside didn't make it. Check that WSL still imports, exports and runs a distro whose disk is in such a folder (`wsl --import`, `--export` and `--import-in-place`), live. Folders that exist already get the DACL the next time Quayside starts, on a background thread. On Linux and macOS the folders are made with mode 0700, and existing ones are changed to it.
- Snapshots: record each archive's SHA-256 in `machines.json`, which sits in the private config folder, while it's written, and check it while restoring. A snapshot that doesn't match isn't restored, and the page says it changed since it was taken. Restoring in place checks the file before it removes anything, then again as WSL reads it. A snapshot taken before this change has no hash and restores as before.
- The rootfs: hash it while streaming it into `wsl --import` (stdin), and stop the import if it doesn't match, instead of checking the file first and importing it afterwards. The check after the download stays, so a bad download fails before an import starts. The last MiB is held back until the hash matches, so WSL never reads a whole file that differs. Lima and Podman start from images their own tools download and check, with no hash of Quayside's, so nothing changes there.
- Programs in `tools` and `ai` that Quayside downloaded with a pinned hash are checked again before their first run after Quayside starts (once per program per run of Quayside), so one swapped while Quayside was closed is caught. Measure what it costs and record it in performance.md.
- As built, after measuring (150 ms for the largest scanner): the protected DACL is what stops another account, and whoever can change a program in a protected folder can change Quayside's records too. So a program in a protected folder (`places::is_protected`: owned by the user, SYSTEM or administrators, and its DACL, its own or inherited, names nobody else; on Unix, the user's with mode 0700) runs without being hashed, at no cost per run. Only a folder Quayside couldn't protect (FAT, exFAT, a share, a policy that blocks the DACL) has each program hashed on its first run after Quayside starts, with callers that arrive together sharing one hash and the docker CLI's plugins hashed beside it. When Quayside closes up a folder that was there already, as on the first start after the upgrade, it counts as open until every program recorded in it has been hashed once in the background. Quayside records each program's SHA-256 in `programs.json` in the config folder as it installs it; a program an older Quayside installed is recorded the first time it's checked, and has no record to catch a change made before that. A program found changed is deleted, so its download shows again, and refused with the reason until it's downloaded again. A folder of programs (the AI runtime, voice) is checked whole, and native code in it that Quayside didn't install is refused.
- Tests: the DACL Quayside sets (read back with `GetNamedSecurityInfo`, no other account has access), mode 0700 on Unix, a changed snapshot refused, a rootfs changed mid-stream refused, a swapped tool refused before it runs. A live test on this PC's WSL that imports, snapshots and restores a throwaway distro in a folder with the new DACL.

## Docs

- [local-domains.md](../../website/content/docs/local-domains.md): which names a label may claim, that image labels are ignored, and the conflict message.
- [machines.md](../../website/content/docs/machines.md) and [mcp-server.md](../../website/content/docs/mcp-server.md): what an agent's snapshot may delete, and that each action asks on its own.
- [storage.md](../../website/content/docs/storage.md) (or wherever the data folder is documented): who can read what's in it.
- [privacy.md](../../website/content/docs/privacy.md) if it describes the data folder.
- `CHANGELOG.md` under Unreleased, in the Security section if there is one.
