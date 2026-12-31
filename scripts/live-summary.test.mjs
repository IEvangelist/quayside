import { describe, expect, it } from "vitest";
import { parseLog, summarize } from "./live-summary.mjs";

const lines = (...l) => l.join("\n");

describe("the live suite's summary", () => {
  it("counts a finished suite and lists what failed", () => {
    const log = lines(
      "running 3 tests",
      "test live::compose_app::docker ... ok",
      "test layers::updates::live::live_update_and_roll_back::docker ... FAILED",
      "test savepoints::live::backups_go_to_a_folder_and_come_back::docker ... ok",
      "",
      "failures:",
      "thread 'layers::updates::live::live_update_and_roll_back::docker' panicked at src/layers/updates/live.rs:40:5:",
      "test result: FAILED. 2 passed; 1 failed; 0 ignored; 0 measured; 2960 filtered out; finished in 1812.40s",
    );
    const text = summarize(log, { title: "Live suite (docker)", elapsed: 1830, limit: 100 });
    expect(text).toMatch(/^### Live suite \(docker\)\n\n❌ 2 passed, \*\*1 failed\*\* in 30 min\.\n/);
    expect(text).toContain("| `layers::updates::live::live_update_and_roll_back::docker` |");
    expect(text).not.toContain("limit");
  });

  // Seven runs since 26 December ended with no test failed: the suite had run out of time.
  it("says when the suite hit its time limit, and which test was running", () => {
    const log = lines(
      "running 120 tests",
      "test host::gpu::live::check_gpu_says_what_works::podman ... ok",
      "test kube::cluster::live::k3d_end_to_end::podman ... ",
    );
    const text = summarize(log, { elapsed: 6000, limit: 100 });
    expect(text).toContain("⏱️ **The suite hit its 100-minute limit** while `kube::cluster::live::k3d_end_to_end::podman` was running. 1 test passed before that.");
    expect(text).toContain("test kube::cluster::live::k3d_end_to_end::podman ... (still running)");
  });

  it("tells a suite that stopped early from one that ran out of time", () => {
    const log = lines("running 120 tests", "test live::compose_app::docker ... ok", "test live::outside_compose::docker ... ");
    expect(summarize(log, { elapsed: 600, limit: 100 })).toContain("⚠️ **The suite stopped after 10 min without finishing**, while `live::outside_compose::docker` was running. 1 test passed before that.");
    expect(summarize("", { elapsed: 60, limit: 100 })).toContain("The suite didn't start");
  });

  it("reads a result printed after a program the test ran wrote to the log", () => {
    const { tests, complete, running } = parseLog(lines("running 1 test", "test dockerapi::testcontainers::node::docker ... npm warn deprecated glob@7.2.3", "ok", "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 31.00s"));
    expect(tests).toEqual([{ name: "dockerapi::testcontainers::node::docker", result: "ok" }]);
    expect(complete).toBe(true);
    expect(running).toBeNull();
  });

  it("adds lines holding an --also phrase as plain text, not a pattern", () => {
    const log = lines("running 1 test", "pulled (a.b) in 3s", "pulled abxb in 3s", "noise", "test live::x::wslc ... ok");
    const text = summarize(log, { also: "(a.b)|woke in" });
    expect(text).toContain("pulled (a.b) in 3s");
    expect(text).not.toContain("abxb");
    expect(text).not.toContain("noise");
  });
});
