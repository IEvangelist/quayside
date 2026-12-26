// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DockerfileCode, FindingsList } from "../components/DockerfileChecks";
import type { DockerfileCheck, DockerfileFinding } from "../lib/craft";

vi.mock("../components/DetailLayout", () => ({ CopyButton: () => null }));
vi.mock("../lib/activity", () => ({ useActivity: () => ({ notify: vi.fn() }) }));

afterEach(cleanup);
Element.prototype.scrollIntoView = vi.fn();

const finding = (id: string, severity: DockerfileFinding["severity"], line: number, title: string, fixable = false): DockerfileFinding => ({
  id,
  rule: id.split(":")[0],
  category: severity === "problem" ? "security" : "correctness",
  severity,
  line,
  endLine: line,
  title,
  detail: `${title} because`,
  fix: "Do this.",
  snippet: null,
  dockerCheck: null,
  fixable,
});

const check: Pick<DockerfileCheck, "text" | "findings" | "instructions"> = {
  text: "FROM node:22\nENV API_TOKEN=x\nCMD npm start\n",
  instructions: [
    { keyword: "FROM", line: 1, endLine: 1, stage: 0 },
    { keyword: "ENV", line: 2, endLine: 2, stage: 0 },
    { keyword: "CMD", line: 3, endLine: 3, stage: 0 },
  ],
  findings: [finding("secret-in-arg-or-env:2", "problem", 2, "API_TOKEN looks like a secret"), finding("shell-form-cmd:3", "warning", 3, "CMD uses shell form", true)],
};

function Workbench({ onFix }: { onFix: (ids: string[]) => void }) {
  const [selected, setSelected] = useState<string | null>(null);
  return (
    <QueryClientProvider client={new QueryClient()}>
      <DockerfileCode check={check} selected={selected} onSelect={setSelected} />
      <FindingsList check={check} selected={selected} onSelect={setSelected} onFix={onFix} />
    </QueryClientProvider>
  );
}

describe("Dockerfile workbench", () => {
  it("marks each finding's line and selects it in the list", () => {
    render(<Workbench onFix={vi.fn()} />);
    const marker = screen.getByRole("button", { name: "Line 3: Warning, CMD uses shell form" });
    fireEvent.click(marker);
    const card = screen.getByRole("button", { name: /CMD uses shell form/, current: true });
    expect(card).toBeTruthy();
    expect(document.querySelector('[data-line="3"]')?.hasAttribute("data-selected")).toBe(true);
    expect(document.querySelector('[data-line="2"]')?.hasAttribute("data-selected")).toBe(false);
  });

  it("explains an instruction from its keyword", () => {
    render(<Workbench onFix={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "What CMD does" }));
    const help = screen.getByRole("dialog", { name: "What CMD does" });
    expect(within(help).getByText(/default command when a container starts/)).toBeTruthy();
  });

  it("offers fixes only where Quayside can make them", () => {
    const onFix = vi.fn();
    render(<Workbench onFix={onFix} />);
    expect(screen.getAllByRole("button", { name: "Fix This" })).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "Review 1 Fix…" }));
    expect(onFix).toHaveBeenCalledWith(["shell-form-cmd:3"]);
    expect(screen.getByRole("status").textContent).toBe("1 problem · 1 warning");
  });
});
