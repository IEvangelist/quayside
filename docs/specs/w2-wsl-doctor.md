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
