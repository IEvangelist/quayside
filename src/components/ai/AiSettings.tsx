import { useQuery } from "@tanstack/react-query";
import { ChevronDown, Download, KeyRound, PlugZap, RefreshCw, Sparkles, Trash2 } from "lucide-react";
import { useEffect, useId, useMemo, useState, type ReactNode } from "react";
import {
  Button as AriaButton,
  ComboBox,
  Input,
  Label,
  ListBox,
  ListBoxItem,
  Popover,
  Radio,
  RadioGroup,
  Select,
  SelectValue,
  TextField,
  type Key,
} from "react-aria-components";
import { useActivity } from "../../lib/activity";
import { credentialStore } from "../../lib/platform";
import { aiApi, useAi, type AiSettings, type AiView, type ConnectionTest, type CopilotStatus, type LocalPreset, type ProviderKind, type WireApi } from "../../lib/ai";
import { useAiUpdate } from "../../lib/aiAssist";
import type { EngineErrorPayload } from "../../lib/api";
import { useEngine } from "../../lib/engine";
import { useFeature } from "../../lib/features";
import { formatBytes } from "../../lib/format";
import { t, useT } from "../../lib/i18n";
import { readString, writeString } from "../../lib/storage";
import { useUi } from "../../lib/ui";
import { LockTag } from "../LockTag";
import { FoundModels } from "../models/FoundModels";
import { Button } from "../ui";
import { FormDialog, SwitchControl } from "../pageControls";

/** A setup row on the AI page, in the same shape as a Settings row. */
export interface AiRow {
  id: string;
  label: string;
  hint?: string;
  keywords?: string;
  tag?: string;
  wide?: boolean;
  render: () => ReactNode;
  preview?: () => ReactNode;
}

/** Remembers that the "AI is on" toast was shown, so it's shown once. */
const ANNOUNCED = "quayside.ai.announced";

/** The Provider row's choices, in order. */
const providerOptions = (): { id: ProviderKind; label: string }[] => [
  { id: "off", label: t("aiSettings.provider.off", "Off") },
  // i18n-ignore: a product name
  { id: "copilot", label: "GitHub Copilot" },
  { id: "openAi", label: t("aiSettings.provider.openAi", "OpenAI-Compatible") },
  { id: "local", label: t("aiSettings.provider.local", "Local Model") },
];

const PRESET_ADDRESS: Record<LocalPreset, string> = {
  ollama: "http://localhost:11434/v1",
  foundryLocal: "http://localhost:5273/v1",
  other: "http://localhost:8000/v1",
};

/** Models people commonly run, offered until Test Connection lists the real ones. */
const SUGGESTED: Record<"openAi" | LocalPreset, string[]> = {
  openAi: ["gpt-5-mini", "gpt-5", "gpt-4.1-mini", "gpt-4o-mini"],
  ollama: ["llama3.2", "qwen2.5-coder", "mistral", "phi4-mini"],
  foundryLocal: ["Phi-4-mini-instruct-generic-cpu:5", "qwen2.5-coder-7b-instruct-generic-cpu:4", "qwen2.5-0.5b-instruct-generic-cpu:4"],
  other: [],
};

/** What the Provider row says and blocks when an organization's managed settings turn AI off or allow only some providers. */
export function managedProviders(managed: AiView["managed"], provider: ProviderKind): { note: string | null; disabled: ProviderKind[] | undefined; lock: string | null } {
  if (!managed) return { note: null, disabled: undefined, lock: null };
  const options = providerOptions();
  const allowed = options.filter((p) => managed.allowed.includes(p.id)).map((p) => p.label);
  const [first = "", second = "", third = "", fourth = ""] = allowed;
  return {
    note:
      allowed.length === 0
        ? t("aiSettings.managed.off", "Your organization turned off AI in Quayside.")
        : t(
            "aiSettings.managed.allows",
            {
              "=1": "Your organization allows {{first}} here.",
              "=2": "Your organization allows {{first}} or {{second}} here.",
              "=3": "Your organization allows {{first}}, {{second}} or {{third}} here.",
              other: "Your organization allows {{first}}, {{second}}, {{third}} or {{fourth}} here.",
            },
            { count: allowed.length, first, second, third, fourth },
          ),
    disabled: options.map((p) => p.id).filter((id) => id !== "off" && !managed.allowed.includes(id)),
    lock: provider === "off" && allowed.length === 0 ? t("aiSettings.managed.set", "Set by your organization") : t("aiSettings.managed.limited", "Limited by your organization"),
  };
}

export function Choice<T extends string>({ label, value, options, onChange, disabled }: { label: string; value: T; options: { id: T; label: string }[]; onChange: (v: T) => void; disabled?: T[] }) {
  return (
    <RadioGroup className="segmented choice" aria-label={label} value={value} onChange={(v) => onChange(v as T)} orientation="horizontal">
      {options.map((o) => (
        <Radio key={o.id} value={o.id} className="segment" isDisabled={disabled?.includes(o.id)}>
          {o.label}
        </Radio>
      ))}
    </RadioGroup>
  );
}

/** A text setting that saves when you leave it or press Enter. */
function CommitField({ label, value, placeholder, onCommit, mono = true }: { label: string; value: string; placeholder?: string; onCommit: (v: string) => void; mono?: boolean }) {
  const [draft, setDraft] = useState(value);
  useEffect(() => setDraft(value), [value]);
  const commit = () => draft.trim() !== value && onCommit(draft.trim());
  return (
    <TextField className="ai-field" aria-label={label} value={draft} onChange={setDraft} onBlur={commit} onKeyDown={(e) => (e.key === "Enter" ? commit() : e.continuePropagation())}>
      <Input className={mono ? "input mono" : "input"} placeholder={placeholder} spellCheck={false} autoComplete="off" />
    </TextField>
  );
}

/** A model name: pick a suggestion or type any name the provider knows. */
function ModelField({ label, value, suggestions, onCommit }: { label: string; value: string; suggestions: string[]; onCommit: (v: string) => void }) {
  const t = useT();
  const [draft, setDraft] = useState(value);
  useEffect(() => setDraft(value), [value]);
  const items = [...new Set(suggestions)].map((id) => ({ id }));
  const commit = (next: string) => next.trim() !== value && onCommit(next.trim());
  return (
    <ComboBox
      className="ai-field"
      aria-label={label}
      allowsCustomValue
      inputValue={draft}
      onInputChange={setDraft}
      onSelectionChange={(k) => {
        if (k == null) return;
        setDraft(String(k));
        commit(String(k));
      }}
      onBlur={() => commit(draft)}
      onKeyDown={(e) => e.key === "Enter" && commit(draft)}
      menuTrigger="focus"
      items={items}
    >
      <div className="combo">
        <Input className="input mono" placeholder={t("aiSettings.model.placeholder", "Model name")} spellCheck={false} autoComplete="off" />
        <AriaButton className="btn btn-icon btn-quiet btn-sm combo-toggle" aria-label={t("aiSettings.model.showList", "Show models")}>
          <ChevronDown size={14} aria-hidden="true" />
        </AriaButton>
      </div>
      <Popover className="popover combo-popover" placement="bottom start">
        <ListBox className="menu">
          {(o: { id: string }) => (
            <ListBoxItem id={o.id} className="menu-item" textValue={o.id}>
              <span className="menu-item-label mono">{o.id}</span>
            </ListBoxItem>
          )}
        </ListBox>
      </Popover>
    </ComboBox>
  );
}

/** Where AI stands: off, almost ready (and what's missing), or ready with provider and model. */
export interface AiReadiness {
  state: "loading" | "off" | "setup" | "ready";
  /** "GitHub Copilot · Auto" when ready; what to do next while setting up. */
  line: string;
}

/** The AI page's setup rows. Off by default; every other row appears once a provider is chosen. */
export function useAiSection(): { id: string; title: string; rows: AiRow[]; readiness: AiReadiness } {
  const t = useT();
  const ai = useAi();
  const update = useAiUpdate();
  const { notify, runTask } = useActivity();
  const { confirm } = useUi();
  const { active } = useEngine();
  const modelsOn = useFeature("local-models");
  const [test, setTest] = useState<ConnectionTest | null>(null);
  const [tokenOpen, setTokenOpen] = useState(false);
  const [token, setToken] = useState("");
  const [keyDraft, setKeyDraft] = useState("");
  const [replacingKey, setReplacingKey] = useState(false);
  const tokenId = useId();

  const view = ai.data;
  const settings = view?.settings;
  const provider = settings?.provider ?? "off";
  const runtimeReady = !!view?.runtime.installed;

  const copilot = useQuery({
    queryKey: ["ai", "copilot-status", settings?.githubAuth, view?.hasGithubToken],
    queryFn: aiApi.copilotStatus,
    enabled: provider === "copilot" && runtimeReady,
    staleTime: 60_000,
    retry: false,
  });
  const copilotModels = useQuery({
    queryKey: ["ai", "models", "copilot", copilot.data?.login],
    queryFn: aiApi.models,
    enabled: provider === "copilot" && runtimeReady && !!copilot.data?.signedIn,
    staleTime: 10 * 60_000,
    retry: false,
  });
  useEffect(() => setTest(null), [provider, settings?.endpoint, settings?.localEndpoint, settings?.localPreset]);

  const fail = (title: string) => (e: unknown) => notify({ tone: "danger", title, description: (e as EngineErrorPayload).message }, "failure");
  const save = (patch: Partial<AiSettings>) => {
    if (!settings) return;
    void update(aiApi.save({ ...settings, ...patch })).catch(fail(t("aiSettings.saveFailed", "Couldn't save the AI settings")));
  };
  const saveWith = (change: Promise<AiView>, title: string) => update(change).catch(fail(title));

  const section = { id: "ai", title: t("aiSettings.title", "AI"), rows: [] as AiRow[], readiness: { state: "loading", line: "" } as AiReadiness };
  if (!view || !settings) return section;
  const rows = section.rows;
  const modelLabel = t("aiSettings.model.label", "Model");
  const signedOut = provider === "copilot" && !!copilot.data && !copilot.data.signedIn;
  section.readiness =
    provider === "off"
      ? { state: "off", line: t("aiSettings.readiness.off", "Off") }
      : !view.runtime.installed
        ? { state: "setup", line: t("aiSettings.readiness.runtime", "Almost ready: download the Copilot runtime below.") }
        : !view.ready
          ? { state: "setup", line: t("aiSettings.readiness.settings", "Almost ready: finish the settings below.") }
          : signedOut
            ? { state: "setup", line: t("aiSettings.readiness.signIn", "Almost ready: sign in to GitHub below.") }
            : { state: "ready", line: view.ready };

  // The organization's managed settings can turn AI off or allow only some providers.
  const managedAi = managedProviders(view.managed, provider);
  const providerHint = {
    off: t("aiSettings.provider.hintOff", "AI is off. Quayside sends nothing to any model, and no assists appear, until you choose a provider."),
    copilot: t("aiSettings.provider.hintCopilot", "Assists ask GitHub Copilot, signed in with your GitHub account. Requests count toward your Copilot plan."),
    openAi: t(
      "aiSettings.provider.hintOpenAi",
      "Assists ask the endpoint below with your key: OpenAI, Azure OpenAI, Microsoft Foundry, or anything that speaks the OpenAI API. Nothing goes to GitHub.",
    ),
    local: t("aiSettings.provider.hintLocal", "Assists ask a model server running on this PC, so requests stay here. Nothing goes to GitHub."),
  }[provider];
  rows.push({
    id: "ai-provider",
    label: t("aiSettings.provider.label", "Provider"),
    hint: managedAi.note && provider === "off" ? managedAi.note : providerHint,
    keywords: t(
      "aiSettings.provider.keywords",
      "ai artificial intelligence copilot openai azure foundry ollama local model llm assist explain provider ready status managed organization policy",
    ),
    preview: () => (
      <>
        {view.managed && managedAi.lock && <LockTag source={view.managed.source} label={managedAi.lock} />}
        {section.readiness.state === "setup" && (
          <span className="setting-hint ai-status" data-tone="warn" role="status">
            {section.readiness.line}
          </span>
        )}
      </>
    ),
    render: () => (
      <Choice
        label={t("aiSettings.provider.choice", "AI provider")}
        value={provider}
        options={providerOptions()}
        disabled={managedAi.disabled}
        onChange={(next) => {
          save({ provider: next });
          if (provider === "off" && next !== "off" && !readString(ANNOUNCED)) {
            writeString(ANNOUNCED, "1");
            notify(
              {
                tone: "info",
                title: t("aiSettings.announce.title", "AI is on"),
                description: t(
                  "aiSettings.announce.body",
                  "Press Ctrl+J or select the sparkle by search to ask Quayside anything. Insights on the AI page list what needs attention, and Diagnose, Fix with AI and Optimize buttons appear next to what they can help with.",
                ),
              },
              "info",
            );
          }
          if (next === "local" && !settings.localEndpoint) void aiApi.detectLocal(settings.localPreset).then((e) => e && save({ provider: next, localEndpoint: e }));
        }}
      />
    ),
  });
  if (provider === "off") return section;

  const runtime = view.runtime;
  rows.push({
    id: "ai-runtime",
    label: t("aiSettings.runtime.label", "Copilot runtime"),
    tag: runtime.installed ? t("aiSettings.runtime.installed", "Installed") : undefined,
    hint: runtime.installed
      ? runtime.source === "sdk"
        ? t(
            "aiSettings.runtime.hintSdk",
            "Every provider is reached through the GitHub Copilot SDK's runtime {{version}}, from the copy a development build left on this PC. It starts when you ask for an explanation and stops after a few idle minutes.",
            { version: runtime.version },
          )
        : t(
            "aiSettings.runtime.hint",
            "Every provider is reached through the GitHub Copilot SDK's runtime {{version}}. It starts when you ask for an explanation and stops after a few idle minutes.",
            { version: runtime.version },
          )
      : runtime.supported
        ? runtime.downloadBytes
          ? t(
              "aiSettings.runtime.hintDownload",
              "Every provider is reached through the GitHub Copilot SDK's runtime: a one-time {{size}} download from GitHub, checked against its published checksum and kept in Quayside's own folder.",
              { size: formatBytes(runtime.downloadBytes) },
            )
          : t(
              "aiSettings.runtime.hintDownloadAbout",
              "Every provider is reached through the GitHub Copilot SDK's runtime: a one-time about 120 MB download from GitHub, checked against its published checksum and kept in Quayside's own folder.",
            )
        : t("aiSettings.runtime.hintUnsupported", "The Copilot runtime isn't available for this system, so assists can't run here yet."),
    keywords: t("aiSettings.runtime.keywords", "runtime download copilot sdk install remove"),
    render: () =>
      runtime.installed ? (
        runtime.source === "quayside" && (
          <Button
            size="sm"
            variant="quiet"
            icon={Trash2}
            onPress={async () => {
              const ok = await confirm({
                title: t("aiSettings.runtime.remove.title", "Remove the Copilot runtime?"),
                body: t("aiSettings.runtime.remove.body", "Quayside deletes its copy of the runtime. Your AI settings stay; the next explanation asks to download it again."),
                confirmLabel: t("aiSettings.runtime.remove.confirm", "Remove Runtime"),
              });
              if (ok) void saveWith(aiApi.removeRuntime(), t("aiSettings.runtime.remove.failed", "Couldn't remove the runtime"));
            }}
          >
            {t("aiSettings.runtime.remove.label", "Remove")}
          </Button>
        )
      ) : (
        <Button
          size="sm"
          icon={Download}
          isDisabled={!runtime.supported}
          onPress={() =>
            runTask(
              active?.kind ?? "wslc",
              t("aiSettings.runtime.download.task", "Download the Copilot runtime"),
              (jobId, onOutput) => update(aiApi.installRuntime(jobId, onOutput)).then(() => undefined),
              {
                title: t("aiSettings.runtime.download.done", "The Copilot runtime is ready"),
                invalidate: [],
              },
            )
          }
        >
          {t("aiSettings.runtime.download.label", "Download Runtime")}
        </Button>
      ),
  });

  if (provider === "copilot") {
    const status = copilot.data;
    const usingToken = settings.githubAuth === "token" && view.hasGithubToken;
    const signedInLine = (signedIn: CopilotStatus) => {
      const source = signedIn.source ?? "GitHub";
      return signedIn.login != null
        ? t("aiSettings.github.signedIn", "Signed in as {{login}} through {{source}}.", { login: signedIn.login, source })
        : t("aiSettings.github.signedInAccount", "Signed in as your account through {{source}}.", { source });
    };
    const signInHow = t(
      "aiSettings.github.signInHow",
      "Run {{copilot}} or {{gh}} in a terminal, then Check Again, or use a token.",
      // i18n-ignore: commands
      { copilot: "copilot login", gh: "gh auth login" },
    );
    rows.push({
      id: "ai-github",
      label: t("aiSettings.github.label", "GitHub sign-in"),
      hint: t(
        "aiSettings.github.hint",
        "Quayside uses your Copilot CLI sign-in, then GitHub CLI's. If neither is signed in, use a token with Copilot access; it's kept in {{store}}.",
        { store: credentialStore },
      ),
      keywords: t("aiSettings.github.keywords", "github sign in login token copilot cli gh auth account"),
      preview: () => (
        <span className="setting-hint ai-status" data-tone={status?.signedIn ? "ok" : copilot.error || status ? "warn" : undefined} aria-live="polite">
          {!runtimeReady
            ? t("aiSettings.github.noRuntime", "Download the runtime to check.")
            : copilot.isFetching && !status
              ? t("aiSettings.github.checking", "Checking…")
              : copilot.error
                ? (copilot.error as unknown as EngineErrorPayload).message
                : status?.signedIn
                  ? signedInLine(status)
                  : `${status?.message ?? t("aiSettings.github.signedOut", "Not signed in.")} ${signInHow}`}
        </span>
      ),
      render: () => (
        <span className="ai-buttons">
          <Button size="sm" variant="quiet" icon={RefreshCw} isDisabled={!runtimeReady} isPending={copilot.isFetching} onPress={() => void copilot.refetch()}>
            {t("aiSettings.github.checkAgain", "Check Again")}
          </Button>
          {usingToken ? (
            <Button
              size="sm"
              variant="quiet"
              onPress={() =>
                void saveWith(
                  aiApi.forgetSecret("gitHubToken").then(() => aiApi.save({ ...settings, githubAuth: "automatic" })),
                  t("aiSettings.github.forgetFailed", "Couldn't forget the token"),
                )
              }
            >
              {t("aiSettings.github.forget", "Forget Token")}
            </Button>
          ) : (
            <Button size="sm" icon={KeyRound} isDisabled={!view.credentialStore} onPress={() => setTokenOpen(true)}>
              {t("aiSettings.github.useToken", "Use a Token…")}
            </Button>
          )}
          <FormDialog
            isOpen={tokenOpen}
            onOpenChange={(open) => {
              setTokenOpen(open);
              if (!open) setToken("");
            }}
            title={t("aiSettings.github.token.title", "Use a GitHub token")}
            submitLabel={t("aiSettings.github.token.save", "Save Token")}
            onSubmit={async () => {
              if (!token.trim()) return false;
              const saved = await saveWith(
                aiApi.saveSecret("gitHubToken", token).then(() => aiApi.save({ ...settings, githubAuth: "token" })),
                t("aiSettings.github.token.saveFailed", "Couldn't save the token"),
              );
              setToken("");
              return saved !== undefined;
            }}
          >
            <TextField className="field" value={token} onChange={setToken} type="password" autoFocus aria-describedby={`${tokenId}-hint`}>
              <Label className="field-label">{t("aiSettings.github.token.label", "Token")}</Label>
              <Input className="input mono" spellCheck={false} autoComplete="off" />
              <span className="field-description" id={`${tokenId}-hint`}>
                {t("aiSettings.github.token.hint", "A GitHub token for an account with Copilot. Quayside keeps it in {{store}} and uses it only to sign in to Copilot.", {
                  store: credentialStore,
                })}
              </span>
            </TextField>
          </FormDialog>
        </span>
      ),
    });
    const models = copilotModels.data ?? [];
    const chosen = settings.copilotModel || "auto";
    const items = [{ id: "auto", name: t("aiSettings.copilotModel.auto", "Auto") }, ...models.filter((m) => m.id !== "auto")];
    if (!items.some((m) => m.id === chosen)) items.push({ id: chosen, name: chosen });
    rows.push({
      id: "ai-copilot-model",
      label: modelLabel,
      hint: models.length
        ? t("aiSettings.copilotModel.hint", "Auto lets Copilot choose. The list is what your Copilot plan offers.")
        : t("aiSettings.copilotModel.hintSignedOut", "Auto lets Copilot choose. The full list appears once you're signed in."),
      keywords: t("aiSettings.copilotModel.keywords", "model copilot claude gpt auto"),
      render: () => (
        <Select
          className="ai-field"
          aria-label={t("aiSettings.copilotModel.select", "Copilot model")}
          selectedKey={chosen}
          onSelectionChange={(k: Key | null) => k != null && save({ copilotModel: k === "auto" ? "" : String(k) })}
        >
          <AriaButton className="input select-trigger">
            <SelectValue>{({ selectedText }) => <span className="truncate">{selectedText}</span>}</SelectValue>
            <ChevronDown size={14} aria-hidden="true" className="subtle" />
          </AriaButton>
          <Popover className="popover" placement="bottom end">
            <ListBox className="menu" items={items}>
              {(m) => (
                <ListBoxItem id={m.id} className="menu-item" textValue={m.name}>
                  <span className="menu-item-label">{m.name}</span>
                </ListBoxItem>
              )}
            </ListBox>
          </Popover>
        </Select>
      ),
    });
  }

  const testRow = (): AiRow => ({
    id: "ai-test",
    label: t("aiSettings.test.label", "Test connection"),
    hint: t("aiSettings.test.hint", "Asks the endpoint which models it has. No prompt is sent."),
    keywords: t("aiSettings.test.keywords", "test connection check endpoint models"),
    preview: () =>
      test && (
        <span className="setting-hint ai-status" data-tone={test.ok ? "ok" : "warn"} role="status">
          {test.message}
        </span>
      ),
    render: () => (
      <Button size="sm" icon={PlugZap} onPress={() => void aiApi.test().then(setTest, fail(t("aiSettings.test.failed", "Couldn't test the connection")))}>
        {t("aiSettings.test.button", "Test Connection")}
      </Button>
    ),
  });

  if (provider === "openAi") {
    const endpointLabel = t("aiSettings.endpoint.label", "Endpoint");
    const keyLabel = t("aiSettings.key.label", "API key");
    const apiLabel = t("aiSettings.wireApi.label", "API");
    rows.push({
      id: "ai-endpoint",
      label: endpointLabel,
      hint: t(
        "aiSettings.endpoint.hint",
        "An OpenAI-compatible address, such as {{example}}, or an Azure OpenAI or Microsoft Foundry resource ({{path}}).",
        { example: "https://api.openai.com/v1", path: "…/openai/v1" },
      ),
      keywords: t("aiSettings.endpoint.keywords", "endpoint url address azure openai foundry base"),
      // i18n-ignore: an example address
      render: () => <CommitField label={endpointLabel} value={settings.endpoint} placeholder="https://api.openai.com/v1" onCommit={(endpoint) => save({ endpoint })} />,
    });
    rows.push({
      id: "ai-key",
      label: keyLabel,
      tag: view.hasProviderKey ? t("aiSettings.key.saved", "Saved") : undefined,
      hint: view.credentialStore
        ? t("aiSettings.key.hint", "Kept in {{store}}, never in Quayside's settings or logs, and sent only to the endpoint above.", { store: credentialStore })
        : t("aiSettings.key.hintNoStore", "Quayside can't keep keys on this system yet."),
      keywords: t("aiSettings.key.keywords", "api key secret credential token azure openai"),
      render: () =>
        view.hasProviderKey && !replacingKey ? (
          <span className="ai-buttons">
            <Button size="sm" variant="quiet" onPress={() => setReplacingKey(true)}>
              {t("aiSettings.key.replace", "Replace…")}
            </Button>
            <Button size="sm" variant="quiet" onPress={() => void saveWith(aiApi.forgetSecret("providerKey"), t("aiSettings.key.forgetFailed", "Couldn't forget the key"))}>
              {t("aiSettings.key.forget", "Forget")}
            </Button>
          </span>
        ) : (
          <form
            className="ai-key-form"
            onSubmit={(e) => {
              e.preventDefault();
              if (!keyDraft.trim()) return;
              void saveWith(aiApi.saveSecret("providerKey", keyDraft), t("aiSettings.key.saveFailed", "Couldn't save the key")).then(() => {
                setKeyDraft("");
                setReplacingKey(false);
              });
            }}
          >
            <TextField className="ai-field" aria-label={keyLabel} type="password" value={keyDraft} onChange={setKeyDraft} isDisabled={!view.credentialStore}>
              <Input className="input mono" placeholder={t("aiSettings.key.placeholder", "Paste the key")} spellCheck={false} autoComplete="off" />
            </TextField>
            <Button size="sm" type="submit" isDisabled={!keyDraft.trim()}>
              {t("aiSettings.key.save", "Save Key")}
            </Button>
          </form>
        ),
    });
    rows.push({
      id: "ai-endpoint-model",
      label: modelLabel,
      hint: t("aiSettings.endpointModel.hint", "The model, or for Azure OpenAI and Foundry the deployment name."),
      keywords: t("aiSettings.endpointModel.keywords", "model deployment gpt name"),
      render: () => <ModelField label={modelLabel} value={settings.endpointModel} suggestions={test?.models.length ? test.models : SUGGESTED.openAi} onCommit={(endpointModel) => save({ endpointModel })} />,
    });
    rows.push({
      id: "ai-wire-api",
      label: apiLabel,
      hint: t("aiSettings.wireApi.hint", "Most servers speak Chat Completions. Some newer OpenAI and Foundry models need Responses."),
      keywords: t("aiSettings.wireApi.keywords", "api chat completions responses wire"),
      render: () => (
        <Choice<WireApi>
          label={apiLabel}
          value={settings.wireApi}
          options={[
            // i18n-ignore-start: the names of OpenAI's two APIs
            { id: "completions", label: "Chat Completions" },
            { id: "responses", label: "Responses" },
            // i18n-ignore-end
          ]}
          onChange={(wireApi) => save({ wireApi })}
        />
      ),
    });
    rows.push(testRow());
  }

  if (provider === "local") {
    const preset = settings.localPreset;
    const serverLabel = t("aiSettings.localServer.label", "Model server");
    const addressLabel = t("aiSettings.localAddress.label", "Address");
    const presets: { id: LocalPreset; label: string }[] = [
      // i18n-ignore-start: product names
      { id: "ollama", label: "Ollama" },
      { id: "foundryLocal", label: "Foundry Local" },
      // i18n-ignore-end
      { id: "other", label: t("aiSettings.localServer.otherServer", "Other") },
    ];
    if (modelsOn) {
      rows.push({
        id: "ai-local-found",
        label: t("aiSettings.localFound.label", "Found on this PC"),
        hint: t("aiSettings.localFound.hint", "Chat models the model servers on this computer keep. Choosing one fills in the server, address and model below."),
        keywords: t("aiSettings.localFound.keywords", "found local models ollama lm studio foundry model runner llama.cpp ai lab"),
        render: () => <FoundModels view={view} onChoose={(patch) => save(patch)} />,
      });
    }
    rows.push({
      id: "ai-local-server",
      label: serverLabel,
      hint:
        preset === "foundryLocal"
          ? t("aiSettings.localServer.hintFoundry", "Foundry Local picks its own port; Quayside asks it which, when its CLI is installed.")
          : t("aiSettings.localServer.hint", "Choose what's serving the model on this PC."),
      keywords: t("aiSettings.localServer.keywords", "ollama foundry local server preset"),
      render: () => (
        <Choice<LocalPreset>
          label={serverLabel}
          value={preset}
          options={presets}
          onChange={(next) =>
            void aiApi.detectLocal(next).then(
              (found) => save({ localPreset: next, localEndpoint: found ?? "" }),
              () => save({ localPreset: next, localEndpoint: "" }),
            )
          }
        />
      ),
    });
    rows.push({
      id: "ai-local-endpoint",
      label: addressLabel,
      hint: t("aiSettings.localAddress.hint", "Where the server answers OpenAI-style requests. Leave it empty to use the usual address."),
      keywords: t("aiSettings.localAddress.keywords", "address endpoint url port localhost"),
      render: () => <CommitField label={addressLabel} value={settings.localEndpoint} placeholder={PRESET_ADDRESS[preset]} onCommit={(localEndpoint) => save({ localEndpoint })} />,
    });
    rows.push({
      id: "ai-local-model",
      label: modelLabel,
      hint:
        preset === "ollama"
          ? // i18n-ignore: a command
            t("aiSettings.localModel.hintOllama", "A model you've pulled with {{command}}.", { command: "ollama pull" })
          : preset === "foundryLocal"
            ? // i18n-ignore: a command
              t("aiSettings.localModel.hintFoundry", "A downloaded model's id (not its alias), from {{command}}.", { command: "foundry cache ls" })
            : t("aiSettings.localModel.hint", "A model the server has loaded."),
      keywords: t("aiSettings.localModel.keywords", "model llama phi qwen mistral"),
      render: () => <ModelField label={modelLabel} value={settings.localModel} suggestions={test?.models.length ? test.models : SUGGESTED[preset]} onCommit={(localModel) => save({ localModel })} />,
    });
    rows.push(testRow());
  }

  const previewLabel = t("aiSettings.preview.label", "Show each request before sending");
  rows.push({
    id: "ai-preview",
    label: previewLabel,
    hint: t(
      "aiSettings.preview.hint",
      "Off by default: Diagnose and Explain start right away, and each answer has What was sent. On, the panel first shows the instructions and facts, secrets already hidden, and waits for Send.",
    ),
    keywords: t("aiSettings.preview.keywords", "preview privacy confirm request redact secrets show before sending"),
    render: () => <SwitchControl label={previewLabel} isSelected={settings.preview} onChange={(preview) => save({ preview })} />,
  });

  const backgroundLabel = t("aiSettings.background.label", "Diagnose new problems in the background");
  rows.push({
    id: "ai-background",
    label: backgroundLabel,
    hint:
      provider === "copilot"
        ? t("aiSettings.background.hintCopilot", "Looks into each new problem Insights finds with read-only tools, using Copilot AI credits. It never changes anything.")
        : t("aiSettings.background.hint", "Looks into each new problem Insights finds with read-only tools, using this provider. It never changes anything."),
    keywords: t("aiSettings.background.keywords", "background diagnose diagnosis insights problems automatic notify notification read only credits"),
    render: () => <SwitchControl label={backgroundLabel} isSelected={settings.backgroundDiagnosis} onChange={(backgroundDiagnosis) => save({ backgroundDiagnosis })} />,
  });

  return section;
}

/** Every place an assist appears in Quayside, with what it explains. */
export function AssistPlaces() {
  const t = useT();
  const places = useMemo(
    () => [
      {
        id: "ask",
        name: t("aiSettings.places.ask.name", "Ask Quayside"),
        where: t("aiSettings.places.ask.where", "Anywhere: the sparkle in the title bar, Ctrl+J, the AI page, or the command palette once you type."),
        what: t("aiSettings.places.ask.what", "Takes any question about what's on screen or the whole engine, looks into it with Quayside's tools, and keeps the conversation while you move around."),
      },
      {
        id: "optimize",
        name: t("aiSettings.places.optimize.name", "Optimize Dockerfile"),
        where: t("aiSettings.places.optimize.where", "A build's page, and an image built by Quayside."),
        what: t(
          "aiSettings.places.optimize.what",
          "Finds where the size and build time go, proposes a smaller, better-cached Dockerfile and .dockerignore as diffs, rebuilds, and reports the size before and after.",
        ),
      },
      {
        id: "harden",
        name: t("aiSettings.places.harden.name", "Harden This App"),
        where: t("aiSettings.places.harden.where", "An app's page."),
        what: t("aiSettings.places.harden.what", "Adds health checks, restart policies, limits, pinned images and safer mounts to the compose file as diffs, then checks the app again."),
      },
      {
        id: "freeUpSpace",
        name: t("aiSettings.places.freeUpSpace.name", "Free Up Space"),
        where: t("aiSettings.places.freeUpSpace.where", "The Storage page."),
        what: t("aiSettings.places.freeUpSpace.what", "Lists what's safe to delete with the evidence for each, and removes it one item at a time once you approve."),
      },
      {
        id: "slow",
        name: t("aiSettings.places.slow.name", "Why Is It Slow?"),
        where: t("aiSettings.places.slow.where", "A running container's Stats tab."),
        what: t("aiSettings.places.slow.what", "Compares its CPU and memory with its limits, reads its logs, and recommends or makes the change."),
      },
      {
        id: "diagnoseFailures",
        name: t("aiSettings.places.diagnoseFailures.name", "Diagnose (failures)"),
        where: t("aiSettings.places.diagnoseFailures.where", "Failed pulls, builds and app actions in Activity, a failed build's page, and a failed call in Diagnostics' call log."),
        what: t("aiSettings.places.diagnoseFailures.what", "Finds out why it failed, from its error, the command and its output, and looks further when that isn't enough."),
      },
      {
        id: "diagnoseContainers",
        name: t("aiSettings.places.diagnoseContainers.name", "Diagnose (containers)"),
        where: t(
          "aiSettings.places.diagnoseContainers.where",
          "A container that exited with an error, ran out of memory, keeps restarting or fails its health check: its page and its row's menu.",
        ),
        what: t("aiSettings.places.diagnoseContainers.what", "Reads its state, health checks, logs and stats to find the cause, and offers the fix."),
      },
      {
        id: "diagnoseApps",
        name: t("aiSettings.places.diagnoseApps.name", "Diagnose (apps)"),
        where: t("aiSettings.places.diagnoseApps.where", "An app that's unhealthy, partly running, or whose init step failed: next to its status."),
        what: t("aiSettings.places.diagnoseApps.what", "Works out which service is at fault and why, from its logs, files and checks."),
      },
      {
        id: "diagnoseTraces",
        name: t("aiSettings.places.diagnoseTraces.name", "Diagnose (traces)"),
        where: t("aiSettings.places.diagnoseTraces.where", "A network trace that ends in a warning or failure."),
        what: t("aiSettings.places.diagnoseTraces.what", "Why the request didn't get through, from each step's evidence, and what to change."),
      },
      {
        id: "fix",
        name: t("aiSettings.places.fix.name", "Fix with AI"),
        where: t("aiSettings.places.fix.where", "Problems and warnings in an app's Checks tab."),
        what: t("aiSettings.places.fix.what", "Changes the compose file once you approve the diff, then checks the problem is gone."),
      },
      {
        id: "refine",
        name: t("aiSettings.places.refine.name", "Refine with AI"),
        where: t("aiSettings.places.refine.where", "Containerize a Folder, on the Builds page."),
        what: t(
          "aiSettings.places.refine.what",
          "Tailors the drafted Dockerfile, .dockerignore and compose.yaml to what your project needs, as diffs Quayside checks before you use them.",
        ),
      },
      {
        id: "explainLogs",
        name: t("aiSettings.places.explainLogs.name", "Explain (logs)"),
        where: t("aiSettings.places.explainLogs.where", "Error and warning entries in container and app logs, once opened."),
        what: t("aiSettings.places.explainLogs.what", "What the entry means, from its trace, fields and the lines around it."),
      },
      {
        id: "explainVulnerabilities",
        name: t("aiSettings.places.explainVulnerabilities.name", "Explain (vulnerabilities)"),
        where: t("aiSettings.places.explainVulnerabilities.where", "Each finding in an image's Security tab."),
        what: t("aiSettings.places.explainVulnerabilities.what", "What it means for this image, whether it's running, and the upgrade that fixes it."),
      },
    ],
    [t],
  );
  return (
    <dl className="ai-places">
      {places.map((p) => (
        <div key={p.id} className="ai-place">
          <dt>
            <Sparkles size={14} aria-hidden="true" /> {p.name}
          </dt>
          <dd>
            {p.what} <span className="subtle">{p.where}</span>
          </dd>
        </div>
      ))}
    </dl>
  );
}
