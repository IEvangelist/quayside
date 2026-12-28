import { describe, expect, it } from "vitest";
import { contains, formatAddress, formatBlock, isPrivate, nth, overlaps, parseAddress, parseCidr, topRange, type Block } from "../lib/cidr";

const block = (text: string): Block => {
  const parsed = parseCidr(text);
  if (!parsed.ok) throw new Error(`${text}: ${parsed.error}`);
  return parsed.block;
};

describe("subnet math", () => {
  it("parses both families and prints them the way engines and Rust do", () => {
    for (const text of ["10.20.0.0/24", "172.16.0.0/12", "0.0.0.0/0", "192.168.1.7/32", "fd00:1:2::/64", "::/0", "fe80::/10", "2001:db8:0:1::/64"]) {
      expect(formatBlock(block(text))).toBe(text);
    }
    expect(formatBlock(block(" fd00:0001:0002:0000::/64 "))).toBe("fd00:1:2::/64");
    // RFC 5952: the longest run of zeros shortens, the first when two runs tie, and a lone zero stays.
    expect(formatAddress("ipv6", parseAddress("2001:db8:0:0:1:0:0:1")!.value)).toBe("2001:db8::1:0:0:1");
    expect(formatAddress("ipv6", parseAddress("2001:db8:0:1:1:1:1:1")!.value)).toBe("2001:db8:0:1:1:1:1:1");
  });

  it("refuses what isn't a block, and names the block meant when the host part is set", () => {
    for (const text of ["10.20.0.0", "10.20.0/24", "10.20.0.0/33", "10.20.0.0/", "10.20.0.0/024", "fd00::/129", "/24", "host/24", "10.0.0.256/24", "010.0.0.0/8", "fd00:::1/64", "1:2:3:4:5:6:7:8:9/64", "fd00::1::2/64"]) {
      expect(parseCidr(text), text).toEqual({ ok: false, error: "format" });
    }
    expect(parseCidr("10.231.9.5/24")).toEqual({ ok: false, error: "hostBits", block: block("10.231.9.0/24") });
    expect(parseCidr("fd00:1:2::9/64")).toEqual({ ok: false, error: "hostBits", block: block("fd00:1:2::/64") });
  });

  it("overlaps and contains only within a family", () => {
    expect(overlaps(block("10.0.0.0/8"), block("10.20.0.0/24"))).toBe(true);
    expect(contains(block("10.0.0.0/8"), block("10.20.0.0/24"))).toBe(true);
    expect(contains(block("10.20.0.0/24"), block("10.0.0.0/8"))).toBe(false);
    expect(overlaps(block("10.20.1.0/24"), block("10.20.0.0/24"))).toBe(false);
    expect(overlaps(block("10.20.0.255/32"), block("10.20.0.0/24"))).toBe(true);
    expect(overlaps(block("::/0"), block("10.0.0.0/8"))).toBe(false);
  });

  it("knows the private ranges", () => {
    expect(isPrivate(block("172.22.0.0/24"))).toBe(true);
    expect(isPrivate(block("fd12:3456:789a::/48"))).toBe(true);
    expect(isPrivate(block("8.8.8.0/24"))).toBe(false);
    expect(isPrivate(block("172.32.0.0/16"))).toBe(false);
  });

  it("counts addresses into a block and puts a LAN's container range at its top", () => {
    expect(nth(block("172.22.0.0/24"), 1n)).toBe("172.22.0.1");
    expect(nth(block("172.22.0.0/24"), 256n)).toBeNull();
    expect(formatBlock(topRange(block("192.168.1.0/24"))!)).toBe("192.168.1.224/27");
    expect(formatBlock(topRange(block("10.10.0.0/16"))!)).toBe("10.10.255.224/27");
    expect(formatBlock(topRange(block("192.168.1.0/26"))!)).toBe("192.168.1.48/28");
    expect(topRange(block("192.168.1.0/30"))).toBeNull();
  });
});
