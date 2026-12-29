# Hello, a sample Quayside extension

Hello shows what an extension can do with the [extension API](https://ievangelist.github.io/quayside/docs/extension-api):

- a page, **Hello**, that counts your running containers and opens one in Quayside
- a **Hello** tab on every container's page, with the container's details
- a command in the command palette, **Say Hello to Running Containers**, that shows a notification
- a tool for agents, `ext_hello_count_containers`, in a toolset named `hello`
- a request to `api.github.com`, the one host it may reach

It's plain HTML and JavaScript with no build step. Quayside injects `window.quayside` before `main.js` runs; [`@quayside/extension-sdk`](../../packages/extension-sdk) types it.

## Try it

1. Turn on **Quayside extensions** in **Settings** > **Labs**.
2. In **Extensions**, choose **Install from a Folder** and pick this folder.
3. Review what it asks for, then choose **Install**.

Quayside serves the folder as it is and reloads the extension's frames when a file changes, so edit `main.js` and watch the page follow.

The **Restart It** button on the container tab fails on purpose: Hello isn't granted `containers:act`, and the message says so. Add `containers:act` to `permissions` in `quayside-extension.json` and save: Quayside asks you to review the update before Hello gets it.

## Ship it as an image

```sh
docker build -t ghcr.io/<you>/quayside-hello:1.0.0 .
docker push ghcr.io/<you>/quayside-hello:1.0.0
```

The `dev.quayside.extension` label names the folder in the image that holds the extension. Install it in Quayside with **Install from an Image**; the review shows who signed the image when it's signed with cosign.
