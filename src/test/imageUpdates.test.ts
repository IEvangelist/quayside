import { describe, expect, it } from "vitest";
import type { Image } from "../lib/api";
import {
  checkFor,
  checkForContainer,
  digestGroups,
  foldPreview,
  leftOutSetting,
  leftOutText,
  mergeChecks,
  nameList,
  outcomeToast,
  sizeDelta,
  summaryText,
  summaryToast,
  undoableFor,
  updateLamp,
  type AppliedUpdate,
  type ImageUpdates,
  type UpdateCheck,
  type UpdatePreview,
} from "../lib/imageUpdates";
import { due, freshToast, freshUpdates } from "../lib/updatesRunner";

const ID = `sha256:${"a1".repeat(32)}`;
const NOW = Date.parse("2026-12-28T12:00:00Z");

const image = (over: Partial<Image> = {}): Image => ({ id: ID, repository: "postgres", tag: "17-alpine", sizeBytes: 1, createdAt: 1, containers: 0, ...over });
const check = (over: Partial<UpdateCheck> = {}): UpdateCheck => ({
  reference: "postgres:17-alpine",
  imageId: ID,
  status: "updateAvailable",
  current: `sha256:${"0c".repeat(32)}`,
  latest: `sha256:${"4f".repeat(32)}`,
  published: "2026-12-25T12:00:00Z",
  message: null,
  registry: "docker.io",
  checkedMs: NOW - 2 * 3_600_000,
  ...over,
});
const updates = (checks: UpdateCheck[], undoable: AppliedUpdate[] = []): ImageUpdates => ({ checks, checkedMs: NOW, undoable });

describe("matching results to images", () => {
  it("matches a row by reference and image ID, however the engine shortens the ID", () => {
    const list = updates([check()]);
    expect(checkFor(list, image())).not.toBeNull();
    expect(checkFor(list, image({ id: "a1a1a1a1a1a1" }))).not.toBeNull();
    expect(checkFor(list, image({ id: "a1".repeat(32) }))).not.toBeNull();
  });

  it("drops a result once the tag points at another image, since it was about the old one", () => {
    expect(checkFor(updates([check()]), image({ id: `sha256:${"b2".repeat(32)}` }))).toBeNull();
    expect(checkFor(updates([check()]), image({ tag: "16-alpine" }))).toBeNull();
    expect(checkFor(updates([check()]), image({ tag: null }))).toBeNull();
  });

  it("finds a container's image by its reference, with :latest when it names none", () => {
    const list = updates([check(), check({ reference: "redis:latest" })]);
    expect(checkForContainer(list, "postgres:17-alpine")?.reference).toBe("postgres:17-alpine");
    expect(checkForContainer(list, "redis")?.reference).toBe("redis:latest");
    expect(checkForContainer(list, "localhost:5000/redis")).toBeNull();
  });

  it("finds a container created with Docker Hub's full name, as WSL Containers lists it", () => {
    const list = updates([check(), check({ reference: "redis:latest" })]);
    expect(checkForContainer(list, "docker.io/library/postgres:17-alpine")?.reference).toBe("postgres:17-alpine");
    expect(checkForContainer(list, "docker.io/library/redis")?.reference).toBe("redis:latest");
    expect(checkForContainer(list, "quay.io/library/redis")).toBeNull();
  });

  it("offers a roll back only until the previous image's hold ends", () => {
    const applied: AppliedUpdate = { engine: "docker", reference: "postgres:17-alpine", previousId: ID, previousDigest: null, id: ID, digest: ID, containers: [], atMs: NOW - 1000, untilMs: NOW + 1000, rolledBackMs: null };
    expect(undoableFor(updates([], [applied]), "postgres:17-alpine", NOW)).toBe(applied);
    expect(undoableFor(updates([], [applied]), "postgres:17-alpine", NOW + 2000)).toBeNull();
    expect(undoableFor(updates([], [applied]), "nginx:1.29", NOW)).toBeNull();
  });
});

describe("the Updates column", () => {
  it("says each state in words, with the update's age and the reason a check couldn't finish", () => {
    expect(updateLamp(check(), false, NOW)).toMatchObject({ spec: { label: "Update available", tone: "info" }, detail: "published 3 days ago" });
    expect(updateLamp(check({ status: "upToDate" }), false, NOW)?.spec.label).toBe("Up to date");
    expect(updateLamp(check({ status: "local" }), false, NOW)?.spec.label).toBe("Built here");
    const signIn = updateLamp(check({ status: "needsSignIn", message: "ghcr.io wants a sign-in." }), false, NOW);
    expect(signIn).toMatchObject({ spec: { label: "Can't check", tone: "warn" }, title: "ghcr.io wants a sign-in." });
    expect(updateLamp(check({ status: "error", message: null }), false, NOW)?.title).toBe("Quayside couldn't check this image");
  });

  it("shows Checking only for a row without an answer yet", () => {
    expect(updateLamp(null, true, NOW)?.spec.label).toBe("Checking…");
    expect(updateLamp(check({ status: "upToDate" }), true, NOW)?.spec.label).toBe("Up to date");
    expect(updateLamp(null, false, NOW)).toBeNull();
  });

  it("replaces a tag's earlier result as a check streams in", () => {
    const before = updates([check({ status: "upToDate" }), check({ reference: "nginx:1.29-alpine" })]);
    const after = mergeChecks(before, [check({ status: "updateAvailable" })]);
    expect(after.checks.map((c) => [c.reference, c.status])).toEqual([
      ["nginx:1.29-alpine", "updateAvailable"],
      ["postgres:17-alpine", "updateAvailable"],
    ]);
    expect(mergeChecks(undefined, [check()]).checks).toHaveLength(1);
  });
});

describe("what a check and an update say", () => {
  it("sums a check up for Activity and the toast", () => {
    const found = { checked: 40, available: 3, problems: 1, cached: 0, elapsedMs: 4200 };
    expect(summaryText(found)).toBe("3 of 40 tags can be updated, checked in 4.2 s. 1 tag couldn't be checked.");
    expect(summaryToast(found)).toMatchObject({ tone: "info", title: "3 images can be updated", action: { href: "/images?show=updates" } });
    expect(summaryText({ ...found, available: 0, problems: 0 })).toBe("All 40 tags are up to date, checked in 4.2 s.");
    expect(summaryToast({ ...found, available: 0, problems: 0 }).title).toBe("Every image is up to date");
    expect(summaryToast({ ...found, available: 0 })).toMatchObject({ tone: "warn", title: "1 tag couldn't be checked" });
  });

  it("names the containers an update recreated, and warns about any it couldn't", () => {
    const outcome = { reference: "postgres:17-alpine", digest: ID, imageId: ID, previousId: ID, keptUntilMs: NOW, recreated: ["shop-db-1"], failed: [], savePoint: null, restored: [] };
    expect(outcomeToast(outcome, false)).toMatchObject({ tone: "ok", title: "Updated postgres:17-alpine", action: { href: "/images/postgres%3A17-alpine?tab=updates" } });
    expect(outcomeToast(outcome, false).description).toMatch(/^Recreated shop-db-1\. The previous image is kept until/);
    const partly = outcomeToast({ ...outcome, failed: [{ name: "shop-db-2", message: "port 5432 is taken" }] }, true);
    expect(partly).toMatchObject({ tone: "warn", title: "Rolled back postgres:17-alpine, but 1 container wasn't recreated", description: "shop-db-2: port 5432 is taken" });
    const two = [
      { name: "shop-db-2", message: "port 5432 is taken" },
      { name: "pg-scratch", message: "This container is a sandbox." },
    ];
    expect(outcomeToast({ ...outcome, failed: two }, false).title).toBe("Updated postgres:17-alpine, but 2 containers weren't recreated");
    expect(outcomeToast({ ...outcome, failed: two }, true).title).toBe("Rolled back postgres:17-alpine, but 2 containers weren't recreated");
    expect(outcomeToast({ ...outcome, keptUntilMs: null, restored: ["shop_pgdata"] }, true).description).toBe("Recreated shop-db-1. shop_pgdata has the data from before the update again.");
    expect(nameList(["a", "b", "c", "d", "e"])).toBe("a, b, c and 2 more");
    expect(nameList(["web", "worker"])).toBe("web and worker");
  });

  it("says what a container recreated on its own leaves out, as one list with each setting's flag", () => {
    expect(leftOutText([{ key: "restartLimit", value: "1", detail: null }])).toBe("Leaves out the limit of 1 restart");
    expect(
      leftOutText([
        { key: "restartLimit", value: "5", detail: null },
        { key: "publishAll", value: "", detail: null },
        { key: "address", value: "10.0.0.9", detail: "shop_back" },
      ]),
    ).toBe("Leaves out the limit of 5 restarts, every port the image exposes, on a random host port (--publish-all) and the fixed address 10.0.0.9 on shop_back");
    expect(leftOutSetting({ key: "tuning", value: "--cpuset-cpus 0-1", detail: null })).toEqual({ text: "resource settings", flag: "--cpuset-cpus 0-1" });
    expect(leftOutSetting({ key: "mount", value: "/run/docker.sock", detail: "npipe" }).text).toBe("the npipe mount at /run/docker.sock");
    // A key a newer backend sends is shown as it came, rather than dropped.
    expect(leftOutSetting({ key: "logDriver", value: "syslog", detail: null })).toEqual({ text: "logDriver", flag: "syslog" });
  });

  it("builds a preview from its streamed parts, whatever order the scans finish in", () => {
    const overview = { reference: "postgres:17-alpine", packages: null, vulnerabilities: null } as unknown as UpdatePreview;
    let state = foldPreview(undefined, { part: "status", message: "Reading…" });
    state = foldPreview(state, { part: "overview", preview: overview });
    state = foldPreview(state, { part: "vulnerabilities", vulnerabilities: null, note: "Install Grype on the Security page to compare vulnerabilities." });
    expect(state).toMatchObject({ status: "Reading…", packagesDone: false, vulnerabilitiesDone: true, preview: { vulnerabilitiesNote: "Install Grype on the Security page to compare vulnerabilities." } });
    state = foldPreview(state, { part: "packages", packages: null, note: "No SBOM" });
    expect(state).toMatchObject({ packagesDone: true, preview: { packagesNote: "No SBOM", vulnerabilitiesNote: "Install Grype on the Security page to compare vulnerabilities." } });
  });

  it("stencils digests in groups of four and says how the size moves", () => {
    expect(digestGroups(`sha256:${"0123456789abcdef".repeat(4)}`)).toEqual({ algorithm: "sha256", groups: ["0123", "4567", "89ab", "cdef"] });
    const bytes = (n: number) => `${n} B`;
    expect(sizeDelta(100, 150, bytes)).toBe("+50 B");
    expect(sizeDelta(150, 100, bytes)).toBe("−50 B");
    expect(sizeDelta(100, 100, bytes)).toBe("same size");
    expect(sizeDelta(null, 100, bytes)).toBeNull();
  });
});

describe("automatic checks", () => {
  const DAY = 24 * 3_600_000;

  it("are due once the last check is older than the schedule, or there's never been one", () => {
    expect(due(null, DAY, NOW)).toBe(true);
    expect(due(NOW - DAY + 1, DAY, NOW)).toBe(false);
    expect(due(NOW - DAY, DAY, NOW)).toBe(true);
  });

  it("speak up only for updates that weren't known before", () => {
    const before = updates([check()]);
    expect(freshUpdates(before, before)).toEqual([]);
    const after = updates([check(), check({ reference: "nginx:1.29-alpine" }), check({ reference: "redis:8-alpine", status: "upToDate" })]);
    expect(freshUpdates(before, after)).toEqual(["nginx:1.29-alpine"]);
    // A newer update to a tag that already had one is news too.
    expect(freshUpdates(before, updates([check({ latest: `sha256:${"9e".repeat(32)}` })]))).toEqual(["postgres:17-alpine"]);
    expect(freshToast([])).toBeNull();
    expect(freshToast(["nginx:1.29-alpine"])).toMatchObject({ title: "nginx:1.29-alpine can be updated", action: { href: "/images/nginx%3A1.29-alpine?tab=updates" } });
    expect(freshToast(["a:1", "b:2"])).toMatchObject({ title: "2 images can be updated", action: { href: "/images?show=updates" } });
  });
});
