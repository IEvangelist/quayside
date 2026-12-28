# WSL disk and memory

Backlog id `w2-wsl-doctor`. See [README.md](README.md) for the definition of done every item meets.

| | |
|---|---|
| Flag | None |
| Depends on | [w0-test-perf-infra](w0-test-perf-infra.md) |
| Touches | storage, wsl |

Why: [microsoft/WSL#4699](https://github.com/microsoft/WSL/issues/4699) has 1,200 reactions, [docker/desktop-feedback#705](https://github.com/docker/desktop-feedback/issues/705) has 221 and [docker/for-win#12944](https://github.com/docker/for-win/issues/12944) has 78.
- Disk: for every WSL-backed store (the WSL Containers session disk, Quayside's Docker distro, the k3s distro, data disks and the Podman machine; your own distros read-only), the size on disk against the space used inside (`df`), and what could be reclaimed.
  - Make Sparse: `wsl --manage <distro> --set-sparse true`, with the distro stopped.
  - Compact Now: stop the engine, run `fstrim` inside, then `Optimize-VHD` when the Hyper-V module is present or `diskpart compact vdisk` otherwise. Both need administrator rights, and Quayside says so up front.
  - The preview reads "Frees about 18 GB. Docker Engine stops while it runs." Compaction can also be scheduled for the next time the engine is idle.
- Memory: the WSL VM's working set (`vmmem` or `vmmemWSL`) and the memory used inside each distro. `.wslconfig` memory and `autoMemoryReclaim` get a switch (gradual or dropcache, applying after `wsl --shutdown`, said plainly; edits keep comments). Reclaim Now drops caches in Quayside's distros.
- Insights: a disk several times larger than its data, with Compact; the VM holding far more memory than its containers use.
- Tests: parsers, `.wslconfig` editing, live on a throwaway distro (the sparse switch and compaction), flows, DOM. Performance: the breakdown takes under 2 s; nothing runs outside the Storage page.
- Docs: `storage.md` (WSL disk and memory); troubleshooting. Shots `storage-wsl-doctor`, `storage-wsl-memory`. CHANGELOG.

## Decisions made while building it

- WSL keeps a stopped distro's own disk open for as long as its VM runs, even right after `wsl --import`, and `wsl --manage <distro> --set-sparse true` then fails with `ERROR_SHARING_VIOLATION` (checked on WSL 3.1.0). So Make Sparse, and Compact on a distro's own disk, shut WSL down; the plan names every distro that stops and which Quayside starts again. A data disk is let go with `wsl --unmount <path>` and a WSL Containers session disk by ending the session, so compacting those stops only their engine.
- Quayside never passes `--allow-unsafe`. An older WSL that asks for it gets "update WSL" in place of a sparse disk.
- The administrator step is one elevated PowerShell started with `Start-Process -Verb RunAs` before anything stops, with its script passed inline as `-EncodedCommand`; it waits on marker files in `<data>/wsl-compact/<job>` until the disks are free, so declining Windows' prompt changes nothing. Its commands, `Optimize-VHD -Mode Full` or `diskpart`'s `compact vdisk`, are unit-tested; tests never ask for administrator rights.
- The breakdown is two looks. From outside it reads WSL's registry entries, each file's size and the VMs' memory, starting no process; inside it runs one `sh` per running distro and session (`df`, `/proc/meminfo`, the cgroup's `memory.current`) side by side, as the distro's own user, never inside Docker Desktop's or other programs' distros. The page shows the first and fills in from the second; what was read inside is kept, with when, for stopped disks.
- Reclaimable is the file's size less what's used, a 5% margin and 256 MiB, so a disk that's mostly full never says there's a gigabyte to free.
- Reclaim Now drops the page cache as root inside one of Quayside's own distros (Docker Engine's, the cluster's or a Podman machine) or WSL Containers' CLI session, since they share WSL's VM. With none of them running, the row says why and the `.wslconfig` switch is the way.
- `.wslconfig` edits change only the lines they set, keep comments, inline comments, unknown keys and CRLF or UTF-16 as they were, and refuse to save over a file that changed since the preview. `autoMemoryReclaim` is under `[experimental]`; WSL's default is `dropCache`.
- Insights read Storage's last look, within half an hour, and never measure. The disk insight speaks in the Storage page's decimal units, so it and the Compact preview it opens agree; memory is in binary units, as Task Manager and `.wslconfig` write it.
- The breakdown is asked for when Storage opens and on Refresh, never on a timer or when the window comes back; `src/test/perf/polling.dom.test.tsx` holds it to the Storage page.
