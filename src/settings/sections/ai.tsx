import { Sparkles } from "lucide-react";
import { useNavigate } from "react-router";
import { Button } from "../../components/ui";
import { aiStateLine, useAi } from "../../lib/ai";
import { useT, type Translate } from "../../lib/i18n";
import { mcpStateLine, useMcpStatus } from "../../lib/mcp";
import type { SettingsSection, SettingsGroupId } from "../types";

export const id = "ai";
export const order = 120;
export const group: SettingsGroupId = "developer";
export const heading = (t: Translate) => t("settings.ai.title", "AI and Agents");

/** AI and the MCP server in one line, under Settings' pointer to the AI page. */
function AiStatusLine() {
  const t = useT();
  const ai = aiStateLine(useAi().data);
  const mcp = mcpStateLine(useMcpStatus().data);
  if (!ai) return null;
  const said =
    ai.tone === "idle"
      ? t("settings.ai.status.off", "AI is off.")
      : ai.tone === "ok"
        ? t("settings.ai.status.ready", "AI is {{state}}.", { state: ai.text.replace(/^Ready/, "ready") })
        : t("settings.ai.status.almost", "AI is almost ready.");
  return (
    <span className="setting-hint ai-status" data-tone={ai.tone === "idle" ? undefined : ai.tone}>
      {said}
      {mcp && ` ${t("settings.ai.status.mcp", "{{status}}.", { status: mcp })}`}
    </span>
  );
}

// AI and the MCP server live on the AI page; this row is how searching Settings finds them.
export function useSection(): SettingsSection {
  const t = useT();
  const navigate = useNavigate();
  return {
    id,
    title: heading(t),
    rows: [
      {
        id: "ai-page",
        label: t("settings.ai.aiPage.label", "AI and agents"),
        hint: t(
          "settings.ai.aiPage.hint",
          "The AI provider and model, GitHub sign-in, what Quayside can explain right now, and the MCP server that lets agents use Quayside are all on the AI page.",
        ),
        keywords: t(
          "settings.ai.aiPage.keywords",
          "ai artificial intelligence assist explain copilot github sign in token openai azure foundry ollama local model llm provider api key endpoint runtime preview mcp model context protocol server agent agents claude vscode tools",
        ),
        preview: () => <AiStatusLine />,
        render: () => (
          <Button size="sm" icon={Sparkles} onPress={() => navigate("/ai")}>
            {t("settings.ai.aiPage.open", "Open AI")}
          </Button>
        ),
      },
    ],
  };
}
