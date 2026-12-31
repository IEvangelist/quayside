import { CompletionContext, type CompletionResult } from "@codemirror/autocomplete";
import { EditorState } from "@codemirror/state";
import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: async () => null }));

const { localSource } = await import("../../lib/dockerfileCompletion/local");
const { queryClient } = await import("../../lib/queryClient");

/**
 * The 1,000-line Dockerfile `src-tauri/benches/hot_paths.rs` checks (`dockerfile/check_1000_lines`):
 * arguments, stages copying from each other, installs with continuations, heredocs, environment,
 * labels and comments.
 */
function benchDockerfile(lines: number): string {
  let s = "# syntax=docker/dockerfile:1\nARG NODE_VERSION=22\nARG DEBIAN=bookworm\n";
  for (let stage = 0; s.split("\n").length < lines; stage++) {
    const from = stage === 0 ? "node:${NODE_VERSION}-${DEBIAN}" : `stage-${stage - 1}`;
    const port = 3000 + stage;
    s += `\n# Stage ${stage}: builds part ${stage} of the app.\nFROM ${from} AS stage-${stage}\nWORKDIR /app/part-${stage}\nENV PART=${stage} \\\n    NODE_ENV=production\nLABEL org.opencontainers.image.title="part ${stage}"\nCOPY package*.json ./\nRUN apt-get update && \\\n    apt-get install -y curl git build-essential && \\\n    npm ci --omit=dev\nRUN <<EOF\nset -e\necho building part ${stage}\nnpm run build -- --part ${stage}\nEOF\nCOPY --from=stage-${stage} /app/part-${stage}/dist ./dist\nADD https://example.com/assets/part-${stage}.tar.gz /tmp/\nRUN chmod -R 777 /app/part-${stage} && rm -rf /tmp/*\nEXPOSE ${port}\nHEALTHCHECK --interval=30s CMD curl -f http://localhost:${port}/health || exit 1\nUSER node\nCMD npm start -- --part ${stage}\n`;
  }
  return s;
}

const median = (xs: number[]) => [...xs].sort((a, b) => a - b)[Math.floor(xs.length / 2)];

describe("local completion on the 1,000-line Dockerfile", () => {
  it("answers in under 5 ms median at line 900, rebuilding its model after each keystroke", async () => {
    queryClient.setQueryData(
      ["docker", "images"],
      Array.from({ length: 300 }, (_, i) => ({ id: String(i), repository: `team/service-${i}`, tag: "1.0", sizeBytes: 1, createdAt: 1, containers: 0 })),
    );
    const source = localSource({ engine: () => "docker" });
    const base = benchDockerfile(1_000);
    expect(base.split("\n").length).toBeGreaterThanOrEqual(1_000);
    const start = EditorState.create({ doc: base });
    const at = start.doc.line(900).from;
    // What a person types at the start of line 900, one keystroke at a time: each makes a new document.
    const probes = ["R", "FROM ", "FROM team/service-12:", "RUN --", "RUN --mount=", "RUN --mount=type=cache,", "RUN echo $", "COPY --from=", "USER ", "EXPOSE 80/"];
    const times: number[] = [];
    let answered = 0;
    for (let round = 0; round < 30; round++) {
      for (const probe of probes) {
        const typed = `${probe}\n`;
        const state = start.update({ changes: { from: at, insert: typed } }).state;
        const pos = at + probe.length;
        const t0 = performance.now();
        const result = (await source(new CompletionContext(state, pos, true))) as CompletionResult | null;
        times.push(performance.now() - t0);
        if (result?.options.length) answered++;
      }
    }
    const ms = median(times);
    console.log(`local completion at line 900 of a ${start.doc.lines}-line Dockerfile: median ${ms.toFixed(2)} ms, p95 ${[...times].sort((a, b) => a - b)[Math.floor(times.length * 0.95)].toFixed(2)} ms over ${times.length} answers`);
    expect(answered).toBe(times.length);
    expect(ms).toBeLessThan(5);
  });
});
