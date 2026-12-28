# Templates

The catalog behind Quayside's **Templates** page. Quayside builds it into the app, so a template is code: it ships in a release and changes with a pull request. Nothing here downloads until someone launches a template.

- `catalog.json` lists every template. `catalog.schema.json` describes each field.
- `stacks/` holds the Compose files of templates that run more than one container.

## Add a template

1. Find the image's current tag and what its config sets:

   ```powershell
   node scripts/templates-refresh.mjs --tags docker.io/library/postgres
   node scripts/templates-refresh.mjs --inspect docker.io/library/postgres:18.7-alpine
   ```

   `--inspect` prints the ports, volumes, environment, user and health check the image declares.
2. Add the template to `catalog.json` with its tag and no digest, and leave `platforms` and `size` empty.
3. Run `node scripts/templates-refresh.mjs`. It pins each image to the digest its tag points at, and records the platforms the image runs on and its download size on x64 and Arm. Commit what it writes.
4. Run the template's tests: `cargo test --manifest-path src-tauri/Cargo.toml templates::` and `pnpm test`.
5. Launch it on every engine you have and connect with each connection string.

`node scripts/templates-refresh.mjs --check` changes nothing and fails when a tag has moved since its digest was pinned. It runs by hand: a moving tag isn't a reason for CI to fail.

## Values

Each template names its values once and uses them by `{id}` in `env`, `command`, `hostname`, `open.path` and `connections`. `{port.<id>}` is the host port Quayside picked for that port, and `{name}` is the name the launch gets.

- `value` is fixed text, such as a user name.
- `generate` is made for each launch: `password` (24 letters and digits, with at least one capital, one lowercase letter and one digit, which meets SQL Server's rules), `secret` (40 letters and digits), `access-key` (20 capitals and digits) or `cluster-id` (a Kafka cluster ID).
- `input` is typed in by the person launching it, such as LocalStack's auth token.

Mark passwords, tokens and keys `secret`. Quayside keeps secret values in the OS credential store, never in a file, and masks them until someone chooses **Show**.

## Stacks

A stack's Compose file reads its values as variables. Quayside copies the file into its data folder for each launch, sets `name:` to the launch's name, and writes a `.env` beside the copy:

| Variable | Holds |
|---|---|
| `QS_NAME` | The launch's name |
| `QS_BIND` | `127.0.0.1`, or `0.0.0.0` when the launch is reachable from other devices |
| `QS_<ID>_PORT` | The host port picked for the port `<id>`, such as `QS_PGADMIN_PORT` |
| `QS_<ID>` | The value `<id>`, such as `QS_USER` |
| `QS_ACCEPT` | The template's `accept.value`, once its licenses are accepted |

Secret values are left out of `.env`: Quayside reads them from the credential store whenever it reads the file, so starting the app later from the **Apps** page works too. Write each one as `${QS_<ID>:?isn't in the credential store}`, so a missing secret stops the app with that message rather than starting it with an empty password.

A stack keeps its data in the named volumes its file declares.

## Licenses

List each license with `licenses`. When an image has a license to accept, add `accept`: Quayside shows the licenses with their links and keeps **Launch** off until they're accepted. It sets `accept.env` (or `QS_ACCEPT` in a stack) only then, and never for an agent: an agent can launch such a template only after the person has accepted its licenses in Quayside once.
