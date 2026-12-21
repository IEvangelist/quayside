// window.ddClient for a Docker Desktop extension running in Quayside. Everything goes to Quayside
// through postMessage; Quayside checks each call against this extension before running it.
// Served by src-tauri/src/extensions/server.rs, which puts EXTENSION in front of this file.
(() => {
  if (window.ddClient) return;
  const host = window.parent;
  let next = 1;
  const pending = new Map();
  const streams = new Map();
  const send = (message) => host.postMessage({ quayside: "dd", ...message }, "*");

  window.addEventListener("message", (event) => {
    if (event.source !== host) return;
    const m = event.data;
    if (!m || m.quayside !== "dd-reply") return;
    if (m.stream) {
      const s = streams.get(m.id);
      if (!s) return;
      if (m.event === "stdout") s.onOutput?.({ stdout: m.data });
      else if (m.event === "stderr") s.onOutput?.({ stderr: m.data });
      else if (m.event === "error") s.onError?.(m.data);
      else if (m.event === "close") {
        streams.delete(m.id);
        s.onClose?.(m.data);
      }
      return;
    }
    const p = pending.get(m.id);
    if (!p) return;
    pending.delete(m.id);
    if ("error" in m) p.reject(m.error);
    else p.resolve(m.result);
  });

  const call = (method, params) =>
    new Promise((resolve, reject) => {
      const id = next++;
      pending.set(id, { resolve, reject });
      send({ id, method, params });
    });

  const result = (r) => ({
    ...r,
    lines: () => r.stdout.split("\n").filter((l) => l !== ""),
    parseJsonLines: () =>
      r.stdout
        .split("\n")
        .filter((l) => l.trim() !== "")
        .map((l) => JSON.parse(l)),
    parseJsonObject: () => JSON.parse(r.stdout),
  });

  // exec(cmd, args) resolves with the result, or rejects with it when the command fails, as
  // Docker Desktop does. With options.stream, output arrives as it's written.
  const exec = (target) => (cmd, args = [], options = {}) => {
    if (options.stream) {
      const id = next++;
      streams.set(id, options.stream);
      send({ id, method: "exec", params: { target, cmd, args, stream: true } });
      return { close: () => send({ id, method: "close" }) };
    }
    return call("exec", { target, cmd, args }).then((r) => {
      const out = result(r);
      if (r.code !== 0) throw out;
      return out;
    });
  };

  const service = {
    request: (config) => call("service", config),
    get: (url) => call("service", { method: "GET", url }),
    post: (url, data) => call("service", { method: "POST", url, data }),
    put: (url, data) => call("service", { method: "PUT", url, data }),
    patch: (url, data) => call("service", { method: "PATCH", url, data }),
    delete: (url) => call("service", { method: "DELETE", url }),
    head: (url) => call("service", { method: "HEAD", url }),
  };

  const toast = (tone) => (message) => void call("toast", { tone, message: String(message) });
  const navigate = (route, params = {}) => call("navigate", { route, ...params });

  const docker = {
    cli: { exec: exec("docker") },
    listContainers: (options = {}) => call("list", { what: "containers", options }),
    listImages: (options = {}) => call("list", { what: "images", options }),
  };

  window.ddClient = {
    docker,
    extension: {
      image: EXTENSION.image,
      id: EXTENSION.id,
      vm: { cli: { exec: exec("vm") }, service },
      host: { cli: { exec: exec("host") } },
    },
    desktopUI: {
      toast: { success: toast("ok"), warning: toast("warn"), error: toast("danger") },
      dialog: { showOpenDialog: (options = {}) => call("openDialog", options) },
      navigate: {
        viewContainers: () => navigate("containers"),
        viewContainer: (id) => navigate("container", { id }),
        viewContainerLogs: (id) => navigate("container", { id, tab: "logs" }),
        viewContainerInspect: (id) => navigate("container", { id, tab: "inspect" }),
        viewContainerTerminal: (id) => navigate("container", { id, tab: "terminal" }),
        viewContainerStats: (id) => navigate("container", { id, tab: "stats" }),
        viewImages: () => navigate("images"),
        viewImage: (id, tag) => navigate("image", { id, tag }),
        viewVolumes: () => navigate("volumes"),
        viewVolume: (volume) => navigate("volume", { id: volume }),
      },
    },
    host: {
      platform: EXTENSION.platform,
      arch: EXTENSION.arch,
      hostname: EXTENSION.hostname,
      openExternal: (url) => void call("openExternal", { url: String(url) }),
    },
    // Version 0.2 of the SDK put these at the top level.
    backend: service,
    extension_vm: { cli: { exec: exec("vm") } },
    toastSuccess: toast("ok"),
    toastWarning: toast("warn"),
    toastError: toast("danger"),
    openExternal: (url) => void call("openExternal", { url: String(url) }),
    execHostCmd: exec("host"),
  };
})();
