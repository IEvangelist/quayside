// The Hello sample: a page, a tab on every container's page, a palette command and a tool for
// agents, all through window.quayside, which Quayside injects before this script runs. Types for
// it are in @quayside/extension-sdk.
(() => {
  const q = window.quayside;
  const $ = (id) => document.getElementById(id);
  if (!q) {
    $("outside").hidden = false;
    return;
  }

  // A tool for agents: Quayside lists it as ext_hello_count_containers.
  q.tools.handle("count_containers", async () => {
    const all = await q.containers.list();
    const running = all.filter((c) => c.state === "running").length;
    return { running, stopped: all.length - running, total: all.length };
  });

  // A command in Quayside's command palette.
  q.commands.handle("greet", async () => {
    const running = await q.containers.list({ all: false });
    const names = running.slice(0, 3).map((c) => c.name);
    const more = running.length > names.length ? ` and ${running.length - names.length} more` : "";
    await q.notify({ title: `Hello to ${running.length} running ${running.length === 1 ? "container" : "containers"}`, body: names.length ? `${names.join(", ")}${more}.` : undefined, tone: "ok" });
  });

  const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;
  const hello = (now = new Date()) => (now.getHours() < 12 ? "Good morning" : now.getHours() < 18 ? "Good afternoon" : "Good evening");
  const show = (id, text) => {
    $(id).textContent = text;
    $(id).hidden = !text;
  };

  async function showPage() {
    $("page").hidden = false;
    $("greeting").textContent = `${hello()}.`;
    try {
      const all = await q.containers.list();
      const running = all.filter((c) => c.state === "running");
      $("summary").textContent = `${plural(running.length, "container", "containers")} of ${all.length} running.`;
      $("running").replaceChildren(
        ...running.map((c) => {
          const item = document.createElement("li");
          const open = document.createElement("button");
          open.type = "button";
          open.className = "link";
          open.textContent = c.name;
          open.title = `Open ${c.name} in Quayside`;
          open.addEventListener("click", () => q.navigate({ to: "container", id: c.id }));
          const image = document.createElement("span");
          image.className = "muted mono";
          image.textContent = c.image;
          item.append(open, image);
          return item;
        }),
      );
    } catch (e) {
      show("error", e.message);
    }
  }

  async function showTab(context) {
    $("tab").hidden = false;
    $("tab-title").textContent = `Hello, ${context.name}`;
    show("tab-error", "");
    try {
      const details = await q.containers.inspect(context.id);
      const facts = [
        ["Image", details.Config?.Image ?? "—"],
        ["State", details.State?.Status ?? "—"],
        ["Started", details.State?.StartedAt ? new Date(details.State.StartedAt).toLocaleString() : "—"],
      ];
      $("facts").replaceChildren(
        ...facts.flatMap(([term, value]) => {
          const dt = document.createElement("dt");
          dt.textContent = term;
          const dd = document.createElement("dd");
          dd.textContent = value;
          return [dt, dd];
        }),
      );
    } catch (e) {
      show("tab-error", e.message);
    }
  }

  let context = q.context;
  $("say").addEventListener("click", () => {
    const n = $("running").childElementCount;
    q.notify({ title: "Hello from the Hello extension", body: `${plural(n, "container is", "containers are")} running.`, tone: "info" }).catch((e) => show("error", e.message));
  });
  $("zen").addEventListener("click", async () => {
    show("error", "");
    try {
      const answer = await q.net.fetch("https://api.github.com/zen");
      show("zen-text", answer.body.trim());
    } catch (e) {
      show("error", e.message);
    }
  });
  // Hello isn't granted containers:act, so Quayside refuses this and says why.
  $("restart").addEventListener("click", () => {
    show("tab-error", "");
    q.containers.restart(context.id).then(
      () => showTab(context),
      (e) => show("tab-error", e.message),
    );
  });
  $("logs").addEventListener("click", () => q.navigate({ to: "container", id: context.id, tab: "logs" }));

  const render = (next) => {
    context = next;
    $("page").hidden = $("tab").hidden = true;
    if (next.kind === "tab") void showTab(next);
    else if (next.kind === "page") void showPage();
  };
  q.ready().then(() => render(q.context));
  q.onContext(render);
})();
