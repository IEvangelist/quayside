# Sandbox recorder fixtures

Stats documents from the engines' Docker APIs, byte for byte, and what `docker stats --no-stream --format '{{json .}}'` printed for each very document. `readings_agree_with_docker_stats_for_the_same_documents` in `src/sandbox/recorder/api.rs` reads every document the recorder's way and checks it against the CLI's numbers.

| Folder | Documents | Source |
|---|---|---|
| `docker-29.10.2` | `quayside-rec-stats`, a container limited to 256 MiB, read through Docker Desktop 29.10.2's pipe. `no-stream` is the CLI's own request, taken through a tee between the CLI and the engine | Test PC |
| `podman-6.2.1` | `quayside-live-busy-core`, a container keeping one core busy, read through rootless Podman 6.2.1's socket by `sandbox::live::busy_core`, which prints the documents it reads | `live.yml` on GitHub's Ubuntu runner, [run 52534854503](https://github.com/IEvangelist/quayside/actions/runs/52534854503) |

In each folder, `stats-one-shot-1` and `stats-one-shot-2` are `stream=0&one-shot=1` readings, as the recorder takes them, 1 second apart for Docker and 2 for Podman. `stats-stream-1` and `stats-stream-2` are the first two documents of one `stream=1` request. `docker-stats.json` has the CLI's output for each, with the engine's version and the API version it served. The CLI, Docker 29.10.2 on the test PC, saw each document from a stand-in pipe that served only that document. `one-shot-pair` in it is `stats-one-shot-2` with `stats-one-shot-1`'s `cpu_stats` as its `precpu_stats`, which is how the recorder measures one reading against the one before.

To add an engine, run `busy_core` on it (`cargo test --lib -- --ignored sandbox::live::busy_core::<engine> --test-threads=1`), save the four documents it prints as `stats-<name>.json`, serve each to the CLI the same way, and add the folder's name to the test.
