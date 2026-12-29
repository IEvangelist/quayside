/**
 * AI setup's Found on This PC row (Labs flag `local-models`, docs: local-models): the chat models
 * the servers on this computer keep. Choosing one fills in the model server, its address and the
 * model, the same three settings typing them would. It asks the servers only while the row shows.
 */
import { ChevronDown } from "lucide-react";
import { Button as AriaButton, Link, ListBox, ListBoxItem, Popover, Select, SelectValue, type Key } from "react-aria-components";
import type { AiSettings, AiView } from "../../lib/ai";
import { useT } from "../../lib/i18n";
import { aiPatch, foundServers, isRunning, usedForAi, useModels } from "../../lib/models";

/** A model by server and name, as the list keys it. */
const keyOf = (provider: string, model: string) => `${provider}\u0000${model}`;

export function FoundModels({ view, onChoose }: { view: AiView; onChoose: (patch: Partial<AiSettings>) => void }) {
  const t = useT();
  const models = useModels();
  const options = foundServers(models.data)
    .filter(isRunning)
    .flatMap((server) => server.models.filter((m) => m.kind === "chat").map((model) => ({ id: keyOf(server.provider, model.id), server, model })));
  if (models.isPending) return <span className="subtle">{t("foundModels.loading", "Looking on this computer…")}</span>;
  if (options.length === 0) {
    return (
      <span className="subtle">
        {t("foundModels.empty.body", "No chat models on this computer's model servers.")}{" "}
        <Link className="link" href="/models">
          {t("foundModels.empty.open", "Open Models")}
        </Link>
      </span>
    );
  }
  const chosen = options.find((o) => usedForAi(view, o.server, o.model.id))?.id ?? null;
  const placeholder = t("foundModels.placeholder", "Choose a model");
  return (
    <Select
      className="ai-field"
      aria-label={t("foundModels.label", "Found on this PC")}
      placeholder={placeholder}
      selectedKey={chosen}
      onSelectionChange={(k: Key | null) => {
        const o = options.find((x) => x.id === k);
        if (o) onChoose(aiPatch(o.server, o.model.id));
      }}
    >
      <AriaButton className="input select-trigger">
        <SelectValue>{({ selectedText, isPlaceholder }) => <span className={isPlaceholder ? "truncate subtle" : "truncate"}>{isPlaceholder ? placeholder : selectedText}</span>}</SelectValue>
        <ChevronDown size={14} aria-hidden="true" className="subtle" />
      </AriaButton>
      <Popover className="popover" placement="bottom end">
        <ListBox className="menu" items={options}>
          {(o) => (
            <ListBoxItem id={o.id} className="menu-item" textValue={t("foundModels.option", "{{model}} on {{server}}", { model: o.model.id, server: o.server.name })}>
              <span className="menu-item-label mono">{o.model.id}</span>
              <span className="menu-item-hint">{o.server.name}</span>
            </ListBoxItem>
          )}
        </ListBox>
      </Popover>
    </Select>
  );
}
