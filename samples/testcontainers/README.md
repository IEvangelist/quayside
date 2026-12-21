# Testcontainers for .NET against Quayside

A console program that runs Testcontainers for .NET 4.17 through Quayside's Docker API and prints which checks pass:

- the PostgreSQL and Redis modules
- a container on a random host port with an HTTP wait strategy, then `CopyAsync`, `ExecAsync`, `ReadFileAsync` and `GetLogsAsync`
- a network with aliases
- a bind mount of a folder on this PC
- an image built from a Dockerfile
- `ExposeHostPortsAsync`, so a container reaches a port on this PC

Ryuk, Testcontainers' clean-up container, removes everything when the program ends.

## Run it

With Quayside running and its Docker API on (the default), Testcontainers finds Windows' default pipe on its own:

```powershell
dotnet run
```

To use Quayside's own pipe, give .NET's two-slash form of it:

```powershell
$env:DOCKER_HOST = "npipe://./pipe/quayside-docker"
dotnet run
```

`cargo test --lib -- --ignored dockerapi::live::live_testcontainers_dotnet` (from `src-tauri`) runs this program against a private Quayside endpoint on WSL Containers.
