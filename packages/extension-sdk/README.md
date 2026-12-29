# @quayside/extension-sdk

Types and a client for [Quayside extensions](https://ievangelist.github.io/quayside/docs/extension-api): pages, tabs, palette commands and agent tools that run inside [Quayside](https://github.com/IEvangelist/quayside) with only the permissions you grant.

```sh
npm install @quayside/extension-sdk
```

Quayside puts `window.quayside` on every page it serves, before the page's own scripts run. This package types it, and `createClient()` returns it, or throws `NotInQuaysideError` when the page runs anywhere else.

```ts
import { createClient, isQuaysideError } from "@quayside/extension-sdk";

const quayside = createClient();
await quayside.ready();

quayside.tools.handle("count_containers", async () => {
  const all = await quayside.containers.list();
  return { running: all.filter((c) => c.state === "running").length, total: all.length };
});

try {
  await quayside.containers.restart("web");
} catch (e) {
  if (isQuaysideError(e) && e.code === "permission") console.warn(e.message);
}
```

`createMockClient()` answers from containers, images, logs and fetch answers you give it, and refuses calls the permissions you list don't allow, so tests and browser previews see what Quayside would do:

```ts
import { createMockClient } from "@quayside/extension-sdk";

const quayside = createMockClient({ permissions: ["containers:read"], containers: [] });
await quayside.containers.restart("web"); // rejects with code "permission"
```

`@quayside/extension-sdk/schema.json` is the JSON schema for `quayside-extension.json`. A manifest can name it as `$schema`:

```json
{ "$schema": "https://ievangelist.github.io/quayside/schemas/quayside-extension.json" }
```

[samples/extension-hello](https://github.com/IEvangelist/quayside/tree/main/samples/extension-hello) is an extension to start from, and the [extension API docs](https://ievangelist.github.io/quayside/docs/extension-api) cover the manifest, the permissions, dev mode and shipping an extension as an image.
