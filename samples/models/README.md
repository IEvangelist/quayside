# Compose models samples

Small apps that declare AI models with Compose's `models:` element, which Quayside provides on every engine once **Local models** is on in **Settings** > **Labs**: through Docker Model Runner when the engine has it running, and through Ollama in a container of the app's own otherwise ([docs](https://ievangelist.github.io/quayside/docs/local-models#models-in-compose-files)).

- `chat` asks a small model one question with the short syntax, so it gets `LLM_URL` and `LLM_MODEL`, prints the answer in its logs and exits.
- `notes` uses a chat model and an embedding model with the long syntax, under the variable names it reads, with a context size and Model Runner's runtime flags for each.

`src-tauri/src/models/compose.rs`'s tests read each `compose.yaml`, plan it for Model Runner and for Ollama (with and without a GPU), and compare what the runner would start with the files in `src-tauri/tests/golden/models/`. After changing the runner on purpose, write them again:

```powershell
$env:QUAYSIDE_GOLDEN = "update"; cargo test --manifest-path src-tauri/Cargo.toml --lib models::compose
```
