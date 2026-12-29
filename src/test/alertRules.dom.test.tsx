// @vitest-environment jsdom
// The alert rules dialog on a Kubernetes app, a Podman pod and a dev container
// (docs/specs/log-alerts-everywhere.md): which rules it lists, what it says they follow, and the
// scope a new rule saves with.
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { AlertDraft, AlertFiring, AlertRuleView, AlertsView, AlertTarget } from "../lib/logalerts";
import type { QueryScope } from "../lib/logquery";

vi.mock("@tauri-apps/api/event", () => ({ listen: () => Promise.resolve(() => {}) }));

let view: AlertsView;
const call = vi.fn(async (command: string, args?: Record<string, unknown>) => {
  switch (command) {
    case "log_alerts_list":
      return view;
    case "logs_query_check":
      return { empty: !String(args?.query ?? "").trim(), hasTime: false };
    case "log_alert_preview":
      return { firings: [], count: 0, matches: 0, from: null, to: null };
    case "logs_fields":
      return { fields: [], values: [], sources: [] };
    case "log_alert_save": {
      const draft = args?.draft as AlertDraft;
      const saved = rule(draft.id ?? `new-${view.rules.length}`, draft.name, draft.scope, draft.query);
      view = { ...view, rules: draft.id ? view.rules.map((r) => (r.id === draft.id ? saved : r)) : [...view.rules, saved] };
      return view;
    }
    default:
      throw { code: "invalidInput", message: `No fixture for ${command}`, detail: null };
  }
});
vi.mock("../lib/api", async (original) => ({ ...(await original<typeof import("../lib/api")>()), call }));

const { default: AlertRules } = await import("../components/logs/AlertRules");

function rule(id: string, name: string, scope: QueryScope, query: string, status: Partial<AlertRuleView["status"]> = {}): AlertRuleView {
  return { id, name, scope, query, when: { kind: "atLeast", count: 3, minutes: 10 }, enabled: true, createdMs: 0, status: { following: [], fired: [], ...status } };
}

function firing(scope: QueryScope, query: string, more: Partial<AlertFiring>): AlertFiring {
  return { rule: "r1", ruleName: "", at: Date.now() - 120_000, scope, kind: "atLeast", matches: 3, minutes: 10, query, lines: [], changes: [], ...more };
}

function show(target: AlertTarget, rules: AlertRuleView[], query = "") {
  view = { on: true, rules };
  call.mockClear();
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <MemoryRouter>
        <AlertRules target={target} view="v1" query={query} onClose={() => undefined} />
      </MemoryRouter>
    </QueryClientProvider>,
  );
  return screen.getByRole("dialog");
}

/** The names of the rules the dialog lists, once they've loaded. */
async function listed(dialog: HTMLElement): Promise<string[]> {
  await waitFor(() => expect(dialog.querySelector(".alert-rule-list")).not.toBeNull());
  return [...dialog.querySelectorAll(".alert-rule .alert-rule-name")].map((n) => n.textContent ?? "");
}

/** Adds a rule named `name` from the dialog's list, on the query it was opened with, and returns the draft it saved. */
async function addRule(dialog: HTMLElement, name: string): Promise<AlertDraft> {
  const user = userEvent.setup();
  await user.click(within(dialog).getByRole("button", { name: "New Rule" }));
  await user.type(within(dialog).getByRole("textbox", { name: "Name" }), name);
  const add = within(dialog).getByRole("button", { name: "Add Rule" });
  await waitFor(() => expect(add.hasAttribute("disabled")).toBe(false));
  await user.click(add);
  await waitFor(() => expect(call).toHaveBeenCalledWith("log_alert_save", expect.anything()));
  const saved = call.mock.calls.find(([command]) => command === "log_alert_save");
  return (saved?.[1] as { draft: AlertDraft }).draft;
}

afterEach(cleanup);

describe("alert rules on a Kubernetes app", () => {
  const PAYMENTS = "k8s/payments/payments";
  const target: AlertTarget = { kind: "kube", id: PAYMENTS, name: "payments", context: "kind-quayside" };
  const crash = (status: Partial<AlertRuleView["status"]>) => rule("r1", "Worker crash", { kind: "app", name: PAYMENTS }, "MemoryError", status);
  const others = [
    rule("r2", "Shop errors", { kind: "app", name: "k8s/shop/shop" }, "error"),
    // A Compose app of the same name is another app.
    rule("r3", "Compose payments", { kind: "app", name: "payments" }, "error"),
  ];

  it("lists the app's rules with the pods they follow and where they fired", async () => {
    const fired = firing({ kind: "app", name: PAYMENTS }, "MemoryError", { context: "kind-quayside", container: "worker", pod: "worker-6c8d9e7f5-m4n5b" });
    const dialog = show(target, [crash({ following: ["worker-6c8d9e7f5-m4n5b/worker", "api-7d9f8b6c5-x2x9q/api"], context: "kind-quayside", fired: [fired] }), ...others]);
    expect(within(dialog).getByRole("heading", { name: "Alert rules for the payments app" })).toBeTruthy();
    expect(dialog.querySelector(".alert-rules-lead")?.textContent).toMatch(/^A rule here follows every container in the app's pods on kind-quayside, with one watch of the pods/);
    expect(await listed(dialog)).toEqual(["Worker crash"]);
    const row = dialog.querySelector(".alert-rule")!;
    expect(row.getAttribute("data-state")).toBe("fired");
    expect(row.querySelector(".alert-rule-when")?.textContent).toBe("At least 3 matches in 10 minutes of MemoryError on every container in the pods of payments");
    const following = within(row as HTMLElement).getByText("Following 2 containers in 2 pods on kind-quayside");
    expect(following.getAttribute("title")).toBe("worker-6c8d9e7f5-m4n5b/worker\napi-7d9f8b6c5-x2x9q/api");
    expect(row.querySelector(".alert-firing-text")?.textContent).toBe("3 lines matched MemoryError within 10 minutes on worker in pod worker-6c8d9e7f5-m4n5b.");
    expect(within(row as HTMLElement).getByRole("link", { name: "View Logs" }).getAttribute("href")).toBe("/apps/k8s/payments/payments?tab=logs&q=MemoryError");
  });

  it("says why a rule can't follow a cluster it can't reach", async () => {
    const problem = "Can't reach the cluster: Unable to connect to the server: dial tcp 127.0.0.1:43521: connect: connection refused";
    const dialog = show(target, [crash({ problem, context: "kind-quayside" })]);
    expect(await listed(dialog)).toEqual(["Worker crash"]);
    const row = dialog.querySelector(".alert-rule")!;
    expect(row.getAttribute("data-state")).toBe("problem");
    expect(row.querySelector(".lamp")?.textContent).toBe("Can't follow");
    expect(row.querySelector(".alert-rule-problem")?.textContent).toBe(problem);
    expect(row.querySelector(".alert-rule-meta")).toBeNull();
  });

  it("saves a new rule on the app's id, which every pod of the app comes under", async () => {
    const dialog = show(target, others, "OOMKilled");
    expect(await within(dialog).findByText(/^No rules yet\./)).toBeTruthy();
    const draft = await addRule(dialog, "Out of memory");
    expect(draft).toMatchObject({ id: null, name: "Out of memory", scope: { kind: "app", name: PAYMENTS }, query: "OOMKilled" });
    expect(await listed(dialog)).toEqual(["Out of memory"]);
  });
});

describe("alert rules on a pod", () => {
  const target: AlertTarget = { kind: "pod", name: "ledger" };

  it("lists only the pod's rules and links a firing to the pod's Logs tab", async () => {
    const fired = firing({ kind: "pod", name: "ledger" }, "panic", { engine: "podman", container: "ledger-api", containerId: "c0ffee" });
    const dialog = show(target, [
      rule("p1", "Ledger panics", { kind: "pod", name: "ledger" }, "panic", { following: ["ledger-api", "ledger-db"], fired: [fired] }),
      rule("p2", "Other pod", { kind: "pod", name: "billing" }, "panic"),
      // A rule on one of the pod's containers stays on that container's own Logs tab.
      rule("p3", "API only", { kind: "container", name: "ledger-api" }, "panic"),
    ]);
    expect(within(dialog).getByRole("heading", { name: "Alert rules for pod ledger" })).toBeTruthy();
    expect(dialog.querySelector(".alert-rules-lead")?.textContent).toMatch(/^A rule here covers every container in pod ledger, each read on its own/);
    expect(await listed(dialog)).toEqual(["Ledger panics"]);
    const row = dialog.querySelector(".alert-rule") as HTMLElement;
    expect(row.querySelector(".alert-rule-when")?.textContent).toBe("At least 3 matches in 10 minutes of panic on every container in pod ledger");
    expect(within(row).getByText("Following ledger-api and ledger-db")).toBeTruthy();
    expect(row.querySelector(".alert-firing-text")?.textContent).toBe("3 lines matched panic within 10 minutes on ledger-api.");
    expect(within(row).getByRole("link", { name: "View Logs" }).getAttribute("href")).toBe("/pods/ledger?tab=logs&q=panic");
  });

  it("saves a new rule on the pod", async () => {
    const dialog = show(target, [], "panic");
    expect(await within(dialog).findByText(/^No rules yet\./)).toBeTruthy();
    const draft = await addRule(dialog, "Ledger panics");
    expect(draft.scope).toEqual({ kind: "pod", name: "ledger" });
  });
});

describe("alert rules on a dev container", () => {
  const scope: QueryScope = {
    kind: "devContainer",
    name: "storefront",
    folder: "C:\\src\\storefront",
    config: "C:\\src\\storefront\\.devcontainer\\devcontainer.json",
    key: "98d2827c1e55",
  };
  const target: AlertTarget = { kind: "devContainer", name: "storefront", folder: scope.folder, config: scope.config ?? "", key: scope.key, containers: ["storefront-dev-1"] };

  it("lists its rules, and a rule from before on its container, but not another dev container's", async () => {
    const dialog = show(target, [
      rule("d1", "Dev server errors", scope, "level>=error", { following: ["storefront-dev-2"] }),
      rule("d2", "Old rule", { kind: "container", name: "storefront-dev-1" }, "panic"),
      rule("d3", "Docs site", { ...scope, name: "docs", key: "0123456789ab" }, "error"),
    ]);
    expect(within(dialog).getByRole("heading", { name: "Alert rules for the storefront dev container" })).toBeTruthy();
    expect(dialog.querySelector(".alert-rules-lead")?.textContent).toMatch(/so it keeps working after Rebuild makes a new one/);
    expect(await listed(dialog)).toEqual(["Dev server errors", "Old rule"]);
    expect(dialog.querySelector(".alert-rule .alert-rule-when")?.textContent).toBe("At least 3 matches in 10 minutes of level>=error on the storefront dev container");
  });

  it("saves a new rule on the dev container, and an old rule keeps its own scope when edited", async () => {
    const user = userEvent.setup();
    const dialog = show(target, [rule("d2", "Old rule", { kind: "container", name: "storefront-dev-1" }, "panic")], "level>=error");
    expect(await listed(dialog)).toEqual(["Old rule"]);
    const draft = await addRule(dialog, "Dev server errors");
    expect(draft.scope).toEqual(scope);
    expect(await listed(dialog)).toEqual(["Old rule", "Dev server errors"]);

    call.mockClear();
    await user.click(within(dialog).getByRole("button", { name: "Edit Old rule" }));
    const save = within(dialog).getByRole("button", { name: "Save Rule" });
    await waitFor(() => expect(save.hasAttribute("disabled")).toBe(false));
    await user.click(save);
    await waitFor(() => expect(call).toHaveBeenCalledWith("log_alert_save", { draft: expect.objectContaining({ id: "d2", scope: { kind: "container", name: "storefront-dev-1" } }) }));
  });
});
