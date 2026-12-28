/**
 * Subnet math for the create network dialog, which checks fields as you type: the same rules and
 * words as `src-tauri/src/subnets/cidr.rs` and `engine/networks.rs`, which check them again.
 * Addresses are bigints, so IPv4 and IPv6 share one shape.
 */

export type Family = "ipv4" | "ipv6";

export interface Block {
  family: Family;
  start: bigint;
  len: number;
}

const bits = (family: Family) => (family === "ipv4" ? 32 : 128);
const hostMask = (family: Family, len: number) => (1n << BigInt(bits(family) - Math.min(len, bits(family)))) - 1n;

export const end = (b: Block) => b.start | hostMask(b.family, b.len);

function parseV4(text: string): bigint | null {
  const parts = text.split(".");
  if (parts.length !== 4) return null;
  let value = 0n;
  for (const part of parts) {
    // No leading zeros, as Rust's parser: 010 would be octal to some tools.
    if (!/^(0|[1-9]\d{0,2})$/.test(part)) return null;
    const octet = Number(part);
    if (octet > 255) return null;
    value = (value << 8n) | BigInt(octet);
  }
  return value;
}

function parseV6(text: string): bigint | null {
  if (!/^[0-9a-fA-F:.]+$/.test(text) || text.split("::").length > 2) return null;
  const groups = (side: string): number[] | null => {
    if (side === "") return [];
    const out: number[] = [];
    const pieces = side.split(":");
    for (let i = 0; i < pieces.length; i++) {
      const piece = pieces[i];
      if (i === pieces.length - 1 && piece.includes(".")) {
        const v4 = parseV4(piece);
        if (v4 === null) return null;
        out.push(Number(v4 >> 16n), Number(v4 & 0xffffn));
      } else if (/^[0-9a-fA-F]{1,4}$/.test(piece)) out.push(parseInt(piece, 16));
      else return null;
    }
    return out;
  };
  const [head, tail] = text.split("::");
  const left = groups(head);
  const right = tail === undefined ? [] : groups(tail);
  if (!left || !right) return null;
  const compressed = tail !== undefined;
  const count = left.length + right.length;
  if (compressed ? count > 7 : count !== 8) return null;
  const all = [...left, ...Array<number>(8 - count).fill(0), ...right];
  return all.reduce((acc, g) => (acc << 16n) | BigInt(g), 0n);
}

export function parseAddress(text: string): { family: Family; value: bigint } | null {
  const t = text.trim();
  if (t.includes(":")) {
    const value = parseV6(t);
    return value === null ? null : { family: "ipv6", value };
  }
  const value = parseV4(t);
  return value === null ? null : { family: "ipv4", value };
}

export function formatAddress(family: Family, value: bigint): string {
  if (family === "ipv4") return [24n, 16n, 8n, 0n].map((s) => Number((value >> s) & 0xffn)).join(".");
  const groups = Array.from({ length: 8 }, (_, i) => Number((value >> BigInt((7 - i) * 16)) & 0xffffn));
  // RFC 5952: the longest run of two or more zero groups becomes ::, the first when runs tie.
  let best = { at: -1, len: 0 };
  for (let i = 0; i < 8; ) {
    if (groups[i] !== 0) {
      i++;
      continue;
    }
    let j = i;
    while (j < 8 && groups[j] === 0) j++;
    if (j - i > best.len && j - i >= 2) best = { at: i, len: j - i };
    i = j;
  }
  const hex = (gs: number[]) => gs.map((g) => g.toString(16)).join(":");
  if (best.at < 0) return hex(groups);
  return `${hex(groups.slice(0, best.at))}::${hex(groups.slice(best.at + best.len))}`;
}

export const formatBlock = (b: Block) => `${formatAddress(b.family, b.start)}/${b.len}`;

export type Parsed = { ok: true; block: Block } | { ok: false; error: "format" } | { ok: false; error: "hostBits"; block: Block };

/** `10.20.0.0/24` or `fd00:1::/64`. The prefix length is required. */
export function parseCidr(text: string): Parsed {
  const t = text.trim();
  const slash = t.indexOf("/");
  if (slash < 0) return { ok: false, error: "format" };
  const addr = parseAddress(t.slice(0, slash));
  const lenText = t.slice(slash + 1);
  if (!addr || !/^(0|[1-9]\d{0,2})$/.test(lenText)) return { ok: false, error: "format" };
  const len = Number(lenText);
  if (len > bits(addr.family)) return { ok: false, error: "format" };
  const block: Block = { family: addr.family, start: addr.value & ~hostMask(addr.family, len), len };
  return block.start === addr.value ? { ok: true, block } : { ok: false, error: "hostBits", block };
}

export const overlaps = (a: Block, b: Block) => a.family === b.family && a.start <= end(b) && b.start <= end(a);
export const contains = (outer: Block, inner: Block) => outer.family === inner.family && outer.len <= inner.len && outer.start <= inner.start && end(inner) <= end(outer);
export const holds = (b: Block, family: Family, value: bigint) => b.family === family && value >= b.start && value <= end(b);

/** The `n`th address in the block, counting its own address as 0, or null past its end. */
export function nth(b: Block, n: bigint): string | null {
  const value = b.start + n;
  return value > end(b) ? null : formatAddress(b.family, value);
}

/** How many addresses the block holds. */
export const size = (b: Block) => hostMask(b.family, b.len) + 1n;

const PRIVATE: Block[] = [
  { family: "ipv4", start: 10n << 24n, len: 8 },
  { family: "ipv4", start: (172n << 24n) | (16n << 16n), len: 12 },
  { family: "ipv4", start: (192n << 24n) | (168n << 16n), len: 16 },
  { family: "ipv6", start: 0xfcn << 120n, len: 7 },
];

/** The IPv4 private ranges: 10.0.0.0/8, 172.16.0.0/12 and 192.168.0.0/16. */
export const PRIVATE_V4 = PRIVATE.slice(0, 3);

/** In 10/8, 172.16/12, 192.168/16, or IPv6's unique local fc00::/7. */
export const isPrivate = (b: Block) => PRIVATE.some((p) => contains(p, b));

/**
 * A slice at the top of a LAN for a macvlan or ipvlan network's containers, away from the router
 * (usually first) and DHCP's pool (often low): the last /27 of a /24 or bigger, or the top quarter
 * of a smaller network.
 */
export function topRange(lan: Block): Block | null {
  if (lan.family !== "ipv4" || lan.len > 28) return null;
  const len = Math.max(27, lan.len + 2);
  const start = end(lan) - (size({ family: "ipv4", start: 0n, len }) - 1n);
  return { family: "ipv4", start, len };
}
