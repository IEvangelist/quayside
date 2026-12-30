// A job's progress (docs/specs/retro-0.12.md, retro-activity): an agent's pull through Quayside's MCP
// server reports its layers, and the status bar's job chip and the Activity panel follow each report
// to the pull's result. The render budget test (src/test/perf/jobProgress.dom.test.tsx) holds the
// rest of the window to no renders at all meanwhile.

const JOB = "flow-pull";
const AGENT = { engine: "wslc", client: "Claude" };
const TITLE = "Pull library/redis:7";
const MB = 1 << 20;

const layer = (i, phase, done, total) => ({ id: `sha256:${i}`, phase, currentBytes: done, totalBytes: total });
const report = (layers) => ({ emit: "mcp://job", payload: { phase: "progress", jobId: JOB, progress: { layers, message: null } } });
const chip = (summary) => ({ role: "button", name: `${TITLE} · asked by Claude · ${summary}, Activity`, exact: true });
const panel = { role: "dialog", name: "Activity" };

export const flows = [
  {
    id: "job-progress",
    title: "Follow an agent's pull in the status bar and in Activity, layer by layer, to its result",
    route: "#/containers",
    steps: [
      { emit: "mcp://job", payload: { phase: "started", jobId: JOB, kind: "pull", title: TITLE, ...AGENT } },
      { expect: chip("Resolving image…") },
      report([layer(0, "downloading", 4 * MB, 31 * MB), layer(1, "queued", 0, 12 * MB)]),
      { expect: chip("0 of 2 layers · Downloading") },
      report([layer(0, "done", 31 * MB, 31 * MB), layer(1, "extracting", 6 * MB, 12 * MB)]),
      { expect: chip("1 of 2 layers · Extracting") },
      { click: chip("1 of 2 layers · Extracting") },
      { expect: panel, text: "1 of 2 layers · Extracting" },
      { shot: "extracting" },
      report([layer(0, "done", 31 * MB, 31 * MB), layer(1, "done", 12 * MB, 12 * MB)]),
      { expect: panel, text: "2 of 2 layers · Finishing" },
      { emit: "mcp://job", payload: { phase: "finished", jobId: JOB, status: "succeeded", title: TITLE, error: null, ...AGENT } },
      { expect: panel, text: "2 layers pulled." },
      { shot: "pulled" },
      { press: "Escape" },
      { expect: panel, state: "hidden" },
      { expect: { role: "button", name: "Activity and notifications", exact: true } },
    ],
  },
];
