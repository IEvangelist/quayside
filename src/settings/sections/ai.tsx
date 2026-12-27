import { Sparkles } from "lucide-react";
import { useNavigate } from "react-router";
import { Button } from "../../components/ui";
import { aiStateLine, useAi } from "../../lib/ai";
import { mcpStateLine, useMcpStatus } from "../../lib/mcp";
import type { SettingsSection } from "../types";

export const id = "ai";
export const order = 120;

/** AI and the MCP server in one line, under Settings' pointer to the AI page. */
function AiStatusLine() {
  const ai = aiStateLine(useAi().data);
  const mcp = mcpStateLine(useMcpStatus().data);
  if (!ai) return null;
  const said = ai.tone === "idle" ? "AI is off." : ai.tone === "ok" ? `AI is ${ai.text.replace(/^Ready/, "ready")}.` : "AI is almost ready.";
  return (
    <span className="setting-hint ai-status" data-tone={ai.tone === "idle" ? undefined : ai.tone}>
      {said}
      {mcp && ` ${mcp}.`}
    </span>
  );
}

// AI and the MCP server live on the AI page; this row is how searching Settings finds them.
export function useSection(): SettingsSection {
  const navigate = useNavigate();
  return {
    id,
    title: "AI and Agents",
    rows: [
      {
        id: "ai-page",
        label: "AI and agents",
        hint: "The AI provider and model, GitHub sign-in, what Quayside can explain right now, and the MCP server that lets agents use Quayside are all on the AI page.",
        keywords:
          "ai artificial intelligence assist explain copilot github sign in token openai azure foundry ollama local model llm provider api key endpoint runtime preview mcp model context protocol server agent agents claude vscode tools",
        preview: () => <AiStatusLine />,
        render: () => (
          <Button size="sm" icon={Sparkles} onPress={() => navigate("/ai")}>
            Open AI
          </Button>
        ),
      },
    ],
  };
}
