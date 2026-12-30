/**
 * Bulk confirmations (docs/specs/dialogs.md): the rows a selection bar's action builds for its
 * confirmation, and why it leaves any of them alone.
 */
import { describe, expect, it } from "vitest";
import type { Container, Image, Network, Volume } from "../lib/api";
import { imageItems, inShownOrder, nameList, networkItems, shortName, volumeItems } from "../lib/dialogs";
import { t } from "../lib/i18n";

const HEX = "4f3c2a1b0e9d8c7b6a5f4e3d2c1b0a9f8e7d6c5b4a3f2e1d0c9b8a7f6e5d4c3b";
const container = (name: string, image: string, networks: string[] = []): Container => ({ id: name, name, image, command: null, state: "running", health: null, status: "Up", createdAt: null, ports: [], composeProject: null, composeService: null, networks });
const image = (repository: string | null, tag: string | null, extra: Partial<Image> = {}): Image => ({ id: `sha256:${HEX}`, repository, tag, sizeBytes: 52_428_800, createdAt: null, containers: null, ...extra });
const volume = (name: string): Volume => ({ name, driver: "local", mountpoint: null, createdAt: null });
const network = (name: string, extra: Partial<Network> = {}): Network => ({ id: name, name, driver: "bridge", internal: false, ipv6: false, builtin: false, createdAt: null, ...extra });

describe("shortName", () => {
  it("shortens a 64-character id, with or without sha256:, to its first 12 characters", () => {
    expect(shortName(HEX)).toBe("4f3c2a1b0e9d");
    expect(shortName(`sha256:${HEX}`)).toBe("4f3c2a1b0e9d");
  });

  it("leaves any other name alone", () => {
    expect(shortName("shop_pgdata")).toBeUndefined();
    expect(shortName(HEX.slice(0, 63))).toBeUndefined();
    expect(shortName(HEX.toUpperCase())).toBeUndefined();
  });
});

describe("nameList", () => {
  it("joins up to three names in a sentence, and counts the rest", () => {
    expect(nameList(["shop-api-1"], t)).toBe("shop-api-1");
    expect(nameList(["shop-api-1", "shop-db-1", "shop-web-1"], t)).toBe("shop-api-1, shop-db-1, and shop-web-1");
    expect(nameList(["a", "b", "c", "d", "e"], t)).toBe("a, b, c, and 2 more");
  });
});

describe("inShownOrder", () => {
  it("orders the chosen items as the list shows them, with any filtered out of view last", () => {
    const [a, b, c, hidden] = ["a", "b", "c", "hidden"].map(volume);
    expect(inShownOrder([hidden, c, a], [a, b, c])).toEqual([a, c, hidden]);
  });
});

describe("volumeItems", () => {
  const users = (...names: string[]) => names.map((name) => ({ name }));

  it("keeps a volume a container mounts, says which, and lists it after the ones it deletes", () => {
    const items = volumeItems([volume("shop_pgdata"), volume(HEX), volume("cache")], { shop_pgdata: users("shop-db-1", "shop-db-2") }, t);
    expect(items.map((i) => i.name)).toEqual([HEX, "cache", "shop_pgdata"]);
    expect(items[2].skip).toBe("In use by shop-db-1 and shop-db-2, so it stays");
    expect(items[0]).toEqual({ name: HEX, short: "4f3c2a1b0e9d", detail: "local", skip: undefined, warn: undefined });
  });

  it("deletes a volume whose list of users is empty", () => {
    expect(volumeItems([volume("cache")], { cache: [] }, t)[0].skip).toBeUndefined();
  });

  it("deletes a part of Quayside's cluster when asked, and says in its row that the cluster can't start without it", () => {
    const [taken, kept] = volumeItems([{ ...volume("k3d-quayside-images"), cluster: true }, { ...volume("k3d-quayside-server-0-data"), cluster: true }], { "k3d-quayside-server-0-data": users("k3d-quayside-server-0") }, t);
    expect(taken).toMatchObject({ name: "k3d-quayside-images", warn: "Quayside's Kubernetes cluster can't start without it", skip: undefined });
    expect(kept).toMatchObject({ skip: "In use by k3d-quayside-server-0, so it stays", warn: undefined });
  });
});

describe("imageItems", () => {
  it("keeps a pinned image and one a container runs, naming the container, even by its untagged name", () => {
    const items = imageItems(
      [
        { image: image("nginx", "latest"), name: "nginx:latest" },
        { image: image("dashboard", "latest", { pin: "user" }), name: "dashboard:latest" },
        { image: image("python", "3.13"), name: "python:3.13" },
      ],
      [container("shop-web-1", "nginx")],
      t,
    );
    expect(items.map((i) => [i.name, i.skip])).toEqual([
      ["python:3.13", undefined],
      ["nginx:latest", "In use by shop-web-1, so it stays"],
      ["dashboard:latest", "Pinned, so it stays"],
    ]);
    expect(items[0].detail).toBe("52.4 MB");
  });

  it("knows a container that runs an image by its id", () => {
    const items = imageItems([{ image: image(null, null), name: `sha256:${HEX}` }], [container("scratchpad", HEX.slice(0, 12))], t);
    expect(items[0]).toMatchObject({ short: "4f3c2a1b0e9d", skip: "In use by scratchpad, so it stays" });
  });

  it("falls back to the engine's count when the container list can't say which", () => {
    const items = imageItems([{ image: image("redis", "7", { containers: 2 }), name: "redis:7" }], [], t);
    expect(items[0].skip).toBe("In use by 2 containers, so it stays");
  });
});

describe("networkItems", () => {
  it("keeps built-in networks and ones a container is connected to, each saying why", () => {
    const items = networkItems([network("none", { builtin: true, driver: "null" }), network("shop_backend"), network("scratch-net")], [container("shop-api-1", "shop-api", ["shop_backend"])], t);
    expect(items.map((i) => [i.name, i.detail, i.skip])).toEqual([
      ["scratch-net", "bridge", undefined],
      ["none", undefined, "Built-in, so it stays"],
      ["shop_backend", "bridge", "In use by shop-api-1, so it stays"],
    ]);
  });

  it("removes the cluster's network when nothing is on it, and says in its row that the cluster can't start without it", () => {
    const [row] = networkItems([network("k3d-quayside", { cluster: true })], [], t);
    expect(row).toMatchObject({ skip: undefined, warn: "Quayside's Kubernetes cluster can't start without it" });
  });
});
