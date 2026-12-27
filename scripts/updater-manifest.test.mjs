import { createHash, generateKeyPairSync, randomBytes, sign as signEd25519 } from "node:crypto";
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { addWindows, parseSignature, verify, windowsInstaller } from "./updater-manifest.mjs";

const QUAYSIDE_KEY = JSON.parse(readFileSync(new URL("../src-tauri/tauri.conf.json", import.meta.url), "utf8")).plugins.updater.pubkey;

// `tauri signer sign --app-version 9.9.9` (tauri-cli 2.13.1) over the bytes "hello installer",
// with a key made for this test by `tauri signer generate --ci`.
const TEST_KEY =
  "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEFFNjc0NjU5N0UwMTg1MTEKUldRUmhRRitXVVpucnJVaUNUbnMrTkhTYkxHSmFvNWowNVo4TTJOODE4WUlGdFNZMEFlT1BWL3UK";
const TEST_SIG =
  "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVRUmhRRitXVVpucnRTQTBXc2ZJTEhnbWlRUXNiQ29QcEVqRkpFYk5aNEpjUG9zWEYrUzZNc0V5N3JQZGxoakU1b3hacW9XenJacjFNMVp0K0NhY1c5ZXI1aFJ3YUU3bVF3PQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk4NDEzMzI4CWZpbGU6UXVheXNpZGVfOS45LjlfeDY0LXNldHVwLmV4ZQl2ZXJzaW9uOjkuOS45CnJOZVRUNmFQR3pGUysvRHlWODU1MFg5TjVIYlI0TEUzTkpjZW5hRC9hTnVmcFI0ZlNabHpxNlBMTW92K1RtN0JIaUNkT3NzVy9LZ01oWHV3QXhwVEJnPT0K";
const TEST_DATA = Buffer.from("hello installer");

// windows-x86_64's signature in v0.11.2's latest.json, made by the release build with Quayside's key.
const V0_11_2_SIG =
  "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVSM0dTMG1UQ2xROHBkQktoeFBPSGtMRjNudkx3bHNiSzM3T3JJYzFoUVh1bXdSZFovRmdUWEliK284d3Y3a1p3QWlwUHBlUWZGdWZPZzV0dXNmbjhrQ2JiWDlJVllobXdNPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk4Mzg2NzA2CWZpbGU6UXVheXNpZGVfMC4xMS4yX3g2NC1zZXR1cC5leGUJdmVyc2lvbjowLjExLjIKd0ZTSjRjMEhpT0J2L0NBTG1rdHhKMFM1U0t0U2gzUWp3SzFMN1U3Qlh1T0xRY2U3WE82ZFFkSFVySVc1b3RKS0swditJTTZnR2FKbkxianpneEtoRFE9PQo=";

const b64 = (text) => Buffer.from(text).toString("base64");
const failure = (fn) => {
  try {
    fn();
  } catch (error) {
    return error.message;
  }
  return "";
};

// A minisign key made here, for signatures tauri signer can't produce.
function minisignKey() {
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  const keyId = randomBytes(8);
  const raw = publicKey.export({ format: "der", type: "spki" }).subarray(12);
  const pub = b64(`untrusted comment: minisign public key\n${Buffer.concat([Buffer.from("Ed"), keyId, raw]).toString("base64")}\n`);
  const sign = (data, { algorithm = "ED", comment = "timestamp:1\tfile:a.exe\tversion:1.0.0", signedComment = comment } = {}) => {
    const message = algorithm === "ED" ? createHash("blake2b512").update(data).digest() : data;
    const sig = signEd25519(null, message, privateKey);
    const global = signEd25519(null, Buffer.concat([sig, Buffer.from(signedComment)]), privateKey);
    const line = Buffer.concat([Buffer.from(algorithm), keyId, sig]).toString("base64");
    return b64(`untrusted comment: signature\n${line}\ntrusted comment: ${comment}\n${global.toString("base64")}\n`);
  };
  return { pub, sign };
}

describe("updater signatures", () => {
  it("accepts what tauri signer sign writes, and reads its signed comment", () => {
    expect(verify(TEST_DATA, TEST_SIG, TEST_KEY)).toEqual({
      timestamp: "1798413328",
      file: "Quayside_9.9.9_x64-setup.exe",
      version: "9.9.9",
    });
  });

  it("refuses a file that changed after it was signed, as signing an installer does", () => {
    expect(failure(() => verify(Buffer.from("hello installer, signed"), TEST_SIG, TEST_KEY))).toBe("The signature doesn't match the file.");
  });

  it("names both keys when the signing key isn't the updater's", () => {
    expect(failure(() => verify(TEST_DATA, TEST_SIG, QUAYSIDE_KEY))).toBe(
      "It's signed with key AE6746597E018511, but the updater trusts key F250294C262D1977.",
    );
  });

  it("reads the signatures Quayside's release builds make with its key", () => {
    const sig = parseSignature(V0_11_2_SIG);
    expect(sig.algorithm).toBe("ED");
    expect(sig.fields).toMatchObject({ file: "Quayside_0.11.2_x64-setup.exe", version: "0.11.2" });
    // The key check passes and the signature check is what fails, since the data isn't the installer.
    expect(failure(() => verify(TEST_DATA, V0_11_2_SIG, QUAYSIDE_KEY))).toBe("The signature doesn't match the file.");
  });

  it("refuses a signed comment that was edited, and accepts the older unhashed form", () => {
    const { pub, sign } = minisignKey();
    const data = randomBytes(64);
    const edited = sign(data, { comment: "timestamp:1\tfile:a.exe\tversion:9.9.9", signedComment: "timestamp:1\tfile:a.exe\tversion:1.0.0" });
    expect(failure(() => verify(data, edited, pub))).toBe("The signature's signed comment was changed.");
    expect(verify(data, sign(data, { algorithm: "Ed" }), pub).version).toBe("1.0.0");
  });
});

describe("Windows entries in latest.json", () => {
  const asset = (name, id) => ({ name, state: "uploaded", apiUrl: `https://api.github.com/repos/IEvangelist/quayside/releases/assets/${id}` });
  const manifest = {
    version: "0.12.0",
    notes: "Notes",
    pub_date: "2027-01-02T03:04:05.000Z",
    platforms: {
      "darwin-aarch64": { signature: "mac", url: "https://api.github.com/repos/IEvangelist/quayside/releases/assets/1" },
      "linux-x86_64": { signature: "linux", url: "https://api.github.com/repos/IEvangelist/quayside/releases/assets/2" },
    },
  };
  const installers = [
    { name: "Quayside_0.12.0_x64-setup.exe", signature: "x64-nsis" },
    { name: "Quayside_0.12.0_x64_en-US.msi", signature: "x64-msi" },
    { name: "Quayside_0.12.0_arm64_en-US.msi", signature: "arm64-msi" },
    { name: "Quayside_0.12.0_arm64-setup.exe", signature: "arm64-nsis" },
  ];
  const assets = {
    assets: [
      asset("Quayside_0.12.0_x64-setup.exe", 10),
      asset("Quayside_0.12.0_x64_en-US.msi", 11),
      asset("Quayside_0.12.0_arm64-setup.exe", 12),
      asset("Quayside_0.12.0_arm64_en-US.msi", 13),
    ],
  };

  it("adds each installer as tauri-action does, with NSIS as the default for each architecture", () => {
    const url = (id) => `https://api.github.com/repos/IEvangelist/quayside/releases/assets/${id}`;
    const updated = addWindows(manifest, installers, assets);
    expect(updated.platforms).toEqual({
      ...manifest.platforms,
      "windows-x86_64": { signature: "x64-nsis", url: url(10) },
      "windows-x86_64-nsis": { signature: "x64-nsis", url: url(10) },
      "windows-x86_64-msi": { signature: "x64-msi", url: url(11) },
      "windows-aarch64": { signature: "arm64-nsis", url: url(12) },
      "windows-aarch64-nsis": { signature: "arm64-nsis", url: url(12) },
      "windows-aarch64-msi": { signature: "arm64-msi", url: url(13) },
    });
    expect(updated).toMatchObject({ version: "0.12.0", notes: "Notes", pub_date: manifest.pub_date });
    expect(manifest.platforms["windows-x86_64"]).toBeUndefined();
  });

  it("refuses an installer the release doesn't have yet", () => {
    const partial = { assets: [asset("Quayside_0.12.0_x64-setup.exe", 10), { ...asset("Quayside_0.12.0_x64_en-US.msi", 11), state: "starter" }] };
    expect(failure(() => addWindows(manifest, installers.slice(0, 2), partial))).toBe(
      "The release has no uploaded Quayside_0.12.0_x64_en-US.msi. Upload it before adding it to latest.json.",
    );
    expect(failure(() => addWindows(manifest, [{ name: "Quayside_0.12.0_x64.app.tar.gz", signature: "" }], assets))).toBe(
      "Quayside_0.12.0_x64.app.tar.gz isn't a Windows installer Tauri makes.",
    );
  });

  it("knows Tauri's Windows installer names", () => {
    expect(windowsInstaller("Quayside_0.12.0-preview.1_arm64-setup.exe")).toEqual({ arch: "aarch64", bundle: "nsis" });
    expect(windowsInstaller("Quayside_0.12.0_x64_zh-CN.msi")).toEqual({ arch: "x86_64", bundle: "msi" });
    expect(windowsInstaller("Quayside_0.12.0_x64.msi.sig")).toBeNull();
  });
});
