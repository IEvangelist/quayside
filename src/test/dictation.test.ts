import { describe, expect, it } from "vitest";
import type { VoiceStatus } from "../lib/ai";
import { pickEngine, toPcm16, voiceProgress } from "../lib/dictation";

const status = (system: boolean, installed: boolean, supported = true): VoiceStatus => ({
  system: { kind: "windows", available: system, note: null },
  model: { installed, supported, name: "Nemotron 3.5 ASR", runtime: "sherpa-onnx 2.0.4", downloadBytes: 1, diskBytes: null, folder: null },
});

describe("dictation", () => {
  it("prefers the system recognizer on Auto, and falls back to the on-device model", () => {
    expect(pickEngine("auto", status(true, false), false)).toEqual({ engine: "windows", needsModel: false });
    expect(pickEngine("auto", status(false, true), false)).toEqual({ engine: "model", needsModel: false });
    expect(pickEngine("auto", status(false, false), false)).toEqual({ engine: "model", needsModel: true });
    expect(pickEngine("auto", { ...status(false, false), system: { kind: null, available: false, note: null } }, true)).toEqual({ engine: "webkit", needsModel: false });
  });

  it("keeps to an explicit choice, and offers nothing it can't run", () => {
    expect(pickEngine("model", status(true, true), true)).toEqual({ engine: "model", needsModel: false });
    expect(pickEngine("system", status(false, true), false)).toEqual({ engine: null, needsModel: false });
    expect(pickEngine("auto", status(false, false, false), false)).toEqual({ engine: null, needsModel: false });
    expect(pickEngine("off", status(true, true), true)).toEqual({ engine: null, needsModel: false });
    expect(pickEngine("auto", undefined, true)).toEqual({ engine: null, needsModel: false });
  });

  it("reads the speech model download's progress from its latest line", () => {
    expect(voiceProgress([])).toBeNull();
    expect(voiceProgress(["Downloading the speech recognizer (30 MB)…"])).toBeNull();
    expect(voiceProgress(["Downloaded 10 of 484 MB", "Downloading Nemotron 3.5 ASR (453 MB)…", "Downloaded 120 of 484 MB", "Checksums verified. Unpacking…"])).toEqual({ done: 120, of: 484 });
    expect(voiceProgress(["Downloaded 0 of 0 MB"])).toBeNull();
  });

  it("turns recorded audio into 16 kHz 16-bit PCM", () => {
    const pcm = toPcm16([new Float32Array([0, 1, -1, 2]), new Float32Array([0.5, 0.5, 0.5, 0.5])], 32_000);
    const samples = new Int16Array(pcm.buffer);
    expect(Array.from(samples)).toEqual([0, -32768, 16383, 16383]);
  });
});
