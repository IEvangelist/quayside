import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ChevronDown, Download, KeyRound, PlugZap, RefreshCw, Sparkles, Trash2 } from "lucide-react";
import { useEffect, useId, useState, type ReactNode } from "react";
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
import { credentialStore, isMac, platform } from "../../lib/platform";
import { aiApi, useAi, useAiUpdate, useVoice, VOICE_KEY, type AiSettings, type AiView, type ConnectionTest, type Dictation, type LocalPreset, type ProviderKind, type WireApi } from "../../lib/ai";
import type { EngineErrorPayload } from "../../lib/api";
import { hasWebkitSpeech } from "../../lib/dictation";
import { useEngine } from "../../lib/engine";
import { formatBytes } from "../../lib/format";
import { readString, writeString } from "../../lib/storage";
import { useUi } from "../../lib/ui";
import { Button, FormDialog, SwitchControl } from "../ui";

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

const PROVIDERS: { id: ProviderKind; label: string }[] = [
  { id: "off", label: "Off" },
  { id: "copilot", label: "GitHub Copilot" },
  { id: "openAi", label: "OpenAI-Compatible" },
  { id: "local", label: "Local Model" },
];

const LOCAL_PRESETS: { id: LocalPreset; label: string }[] = [
  { id: "ollama", label: "Ollama" },
  { id: "foundryLocal", label: "Foundry Local" },
  { id: "other", label: "Other" },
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

const PROVIDER_HINT: Record<ProviderKind, string> = {
  off: "AI is off. Quayside sends nothing to any model, and no assists appear, until you choose a provider.",
  copilot: "Assists ask GitHub Copilot, signed in with your GitHub account. Requests count toward your Copilot plan.",
  openAi: "Assists ask the endpoint below with your key: OpenAI, Azure OpenAI, Microsoft Foundry, or anything that speaks the OpenAI API. Nothing goes to GitHub.",
  local: "Assists ask a model server running on this PC, so requests stay here. Nothing goes to GitHub.",
};

function Choice<T extends string>({ label, value, options, onChange }: { label: string; value: T; options: { id: T; label: string }[]; onChange: (v: T) => void }) {
  return (
    <RadioGroup className="segmented choice" aria-label={label} value={value} onChange={(v) => onChange(v as T)} orientation="horizontal">
      {options.map((o) => (
        <Radio key={o.id} value={o.id} className="segment">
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
        <Input className="input mono" placeholder="Model name" spellCheck={false} autoComplete="off" />
        <AriaButton className="btn btn-icon btn-quiet btn-sm combo-toggle" aria-label="Show models">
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
  const ai = useAi();
  const update = useAiUpdate();
  const { notify, runTask } = useActivity();
  const { confirm } = useUi();
  const { active } = useEngine();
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
  const voice = useVoice(provider !== "off" && settings?.dictation !== "off");
  const queryClient = useQueryClient();

  const fail = (title: string) => (e: unknown) => notify({ tone: "danger", title, description: (e as EngineErrorPayload).message }, "failure");
  const save = (patch: Partial<AiSettings>) => {
    if (!settings) return;
    void update(aiApi.save({ ...settings, ...patch })).catch(fail("Couldn't save the AI settings"));
  };
  const saveWith = (change: Promise<AiView>, title: string) => update(change).catch(fail(title));

  const section = { id: "ai", title: "AI", rows: [] as AiRow[], readiness: { state: "loading", line: "" } as AiReadiness };
  if (!view || !settings) return section;
  const rows = section.rows;
  const signedOut = provider === "copilot" && !!copilot.data && !copilot.data.signedIn;
  section.readiness =
    provider === "off"
      ? { state: "off", line: "Off" }
      : !view.runtime.installed
        ? { state: "setup", line: "Almost ready: download the Copilot runtime below." }
        : !view.ready
          ? { state: "setup", line: "Almost ready: finish the settings below." }
          : signedOut
            ? { state: "setup", line: "Almost ready: sign in to GitHub below." }
            : { state: "ready", line: view.ready };

  rows.push({
    id: "ai-provider",
    label: "Provider",
    hint: PROVIDER_HINT[provider],
    keywords: "ai artificial intelligence copilot openai azure foundry ollama local model llm assist explain provider ready status",
    preview: () =>
      section.readiness.state === "setup" && (
        <span className="setting-hint ai-status" data-tone="warn" role="status">
          {section.readiness.line}
        </span>
      ),
    render: () => (
      <Choice
        label="AI provider"
        value={provider}
        options={PROVIDERS}
        onChange={(next) => {
          save({ provider: next });
          if (provider === "off" && next !== "off" && !readString(ANNOUNCED)) {
            writeString(ANNOUNCED, "1");
            notify(
              {
                tone: "info",
                title: "AI is on",
                description: "Press Ctrl+J or select the sparkle by search to ask Quayside anything. Insights on the AI page list what needs attention, and Diagnose, Fix with AI and Optimize buttons appear next to what they can help with.",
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
  const size = runtime.downloadBytes ? formatBytes(runtime.downloadBytes) : "about 120 MB";
  rows.push({
    id: "ai-runtime",
    label: "Copilot runtime",
    tag: runtime.installed ? "Installed" : undefined,
    hint: runtime.installed
      ? `Every provider is reached through the GitHub Copilot SDK's runtime ${runtime.version}${runtime.source === "sdk" ? ", from the copy a development build left on this PC" : ""}. It starts when you ask for an explanation and stops after a few idle minutes.`
      : runtime.supported
        ? `Every provider is reached through the GitHub Copilot SDK's runtime: a one-time ${size} download from GitHub, checked against its published checksum and kept in Quayside's own folder.`
        : "The Copilot runtime isn't available for this system, so assists can't run here yet.",
    keywords: "runtime download copilot sdk install remove",
    render: () =>
      runtime.installed ? (
        runtime.source === "quayside" && (
          <Button
            size="sm"
            variant="quiet"
            icon={Trash2}
            onPress={async () => {
              const ok = await confirm({
                title: "Remove the Copilot runtime?",
                body: "Quayside deletes its copy of the runtime. Your AI settings stay; the next explanation asks to download it again.",
                confirmLabel: "Remove Runtime",
              });
              if (ok) void saveWith(aiApi.removeRuntime(), "Couldn't remove the runtime");
            }}
          >
            Remove
          </Button>
        )
      ) : (
        <Button
          size="sm"
          icon={Download}
          isDisabled={!runtime.supported}
          onPress={() =>
            runTask(active?.kind ?? "wslc", "Download the Copilot runtime", (jobId, onOutput) => update(aiApi.installRuntime(jobId, onOutput)).then(() => undefined), {
              title: "The Copilot runtime is ready",
              invalidate: [],
            })
          }
        >
          Download Runtime
        </Button>
      ),
  });

  if (provider === "copilot") {
    const status = copilot.data;
    const usingToken = settings.githubAuth === "token" && view.hasGithubToken;
    rows.push({
      id: "ai-github",
      label: "GitHub sign-in",
      hint: `Quayside uses your Copilot CLI sign-in, then GitHub CLI's. If neither is signed in, use a token with Copilot access; it's kept in ${credentialStore}.`,
      keywords: "github sign in login token copilot cli gh auth account",
      preview: () => (
        <span className="setting-hint ai-status" data-tone={status?.signedIn ? "ok" : copilot.error || status ? "warn" : undefined} aria-live="polite">
          {!runtimeReady
            ? "Download the runtime to check."
            : copilot.isFetching && !status
              ? "Checking…"
              : copilot.error
                ? (copilot.error as unknown as EngineErrorPayload).message
                : status?.signedIn
                  ? `Signed in as ${status.login ?? "your account"} through ${status.source ?? "GitHub"}.`
                  : `${status?.message ?? "Not signed in."} Run copilot login or gh auth login in a terminal, then Check Again, or use a token.`}
        </span>
      ),
      render: () => (
        <span className="ai-buttons">
          <Button size="sm" variant="quiet" icon={RefreshCw} isDisabled={!runtimeReady} isPending={copilot.isFetching} onPress={() => void copilot.refetch()}>
            Check Again
          </Button>
          {usingToken ? (
            <Button
              size="sm"
              variant="quiet"
              onPress={() => void saveWith(aiApi.forgetSecret("gitHubToken").then(() => aiApi.save({ ...settings, githubAuth: "automatic" })), "Couldn't forget the token")}
            >
              Forget Token
            </Button>
          ) : (
            <Button size="sm" icon={KeyRound} isDisabled={!view.credentialStore} onPress={() => setTokenOpen(true)}>
              Use a Token…
            </Button>
          )}
          <FormDialog
            isOpen={tokenOpen}
            onOpenChange={(open) => {
              setTokenOpen(open);
              if (!open) setToken("");
            }}
            title="Use a GitHub token"
            submitLabel="Save Token"
            onSubmit={async () => {
              if (!token.trim()) return false;
              const saved = await saveWith(aiApi.saveSecret("gitHubToken", token).then(() => aiApi.save({ ...settings, githubAuth: "token" })), "Couldn't save the token");
              setToken("");
              return saved !== undefined;
            }}
          >
            <TextField className="field" value={token} onChange={setToken} type="password" autoFocus aria-describedby={`${tokenId}-hint`}>
              <Label className="field-label">Token</Label>
              <Input className="input mono" spellCheck={false} autoComplete="off" />
              <span className="field-description" id={`${tokenId}-hint`}>
                A GitHub token for an account with Copilot. Quayside keeps it in {credentialStore} and uses it only to sign in to Copilot.
              </span>
            </TextField>
          </FormDialog>
        </span>
      ),
    });
    const models = copilotModels.data ?? [];
    const chosen = settings.copilotModel || "auto";
    const items = [{ id: "auto", name: "Auto" }, ...models.filter((m) => m.id !== "auto")];
    if (!items.some((m) => m.id === chosen)) items.push({ id: chosen, name: chosen });
    rows.push({
      id: "ai-copilot-model",
      label: "Model",
      hint: models.length ? "Auto lets Copilot choose. The list is what your Copilot plan offers." : "Auto lets Copilot choose. The full list appears once you're signed in.",
      keywords: "model copilot claude gpt auto",
      render: () => (
        <Select className="ai-field" aria-label="Copilot model" selectedKey={chosen} onSelectionChange={(k: Key | null) => k != null && save({ copilotModel: k === "auto" ? "" : String(k) })}>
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
    label: "Test connection",
    hint: "Asks the endpoint which models it has. No prompt is sent.",
    keywords: "test connection check endpoint models",
    preview: () =>
      test && (
        <span className="setting-hint ai-status" data-tone={test.ok ? "ok" : "warn"} role="status">
          {test.message}
        </span>
      ),
    render: () => (
      <Button size="sm" icon={PlugZap} onPress={() => void aiApi.test().then(setTest, fail("Couldn't test the connection"))}>
        Test Connection
      </Button>
    ),
  });

  if (provider === "openAi") {
    rows.push({
      id: "ai-endpoint",
      label: "Endpoint",
      hint: "An OpenAI-compatible address, such as https://api.openai.com/v1, or an Azure OpenAI or Microsoft Foundry resource (…/openai/v1).",
      keywords: "endpoint url address azure openai foundry base",
      render: () => <CommitField label="Endpoint" value={settings.endpoint} placeholder="https://api.openai.com/v1" onCommit={(endpoint) => save({ endpoint })} />,
    });
    rows.push({
      id: "ai-key",
      label: "API key",
      tag: view.hasProviderKey ? "Saved" : undefined,
      hint: view.credentialStore
        ? `Kept in ${credentialStore}, never in Quayside's settings or logs, and sent only to the endpoint above.`
        : "Quayside can't keep keys on this system yet.",
      keywords: "api key secret credential token azure openai",
      render: () =>
        view.hasProviderKey && !replacingKey ? (
          <span className="ai-buttons">
            <Button size="sm" variant="quiet" onPress={() => setReplacingKey(true)}>
              Replace…
            </Button>
            <Button size="sm" variant="quiet" onPress={() => void saveWith(aiApi.forgetSecret("providerKey"), "Couldn't forget the key")}>
              Forget
            </Button>
          </span>
        ) : (
          <form
            className="ai-key-form"
            onSubmit={(e) => {
              e.preventDefault();
              if (!keyDraft.trim()) return;
              void saveWith(aiApi.saveSecret("providerKey", keyDraft), "Couldn't save the key").then(() => {
                setKeyDraft("");
                setReplacingKey(false);
              });
            }}
          >
            <TextField className="ai-field" aria-label="API key" type="password" value={keyDraft} onChange={setKeyDraft} isDisabled={!view.credentialStore}>
              <Input className="input mono" placeholder="Paste the key" spellCheck={false} autoComplete="off" />
            </TextField>
            <Button size="sm" type="submit" isDisabled={!keyDraft.trim()}>
              Save Key
            </Button>
          </form>
        ),
    });
    rows.push({
      id: "ai-endpoint-model",
      label: "Model",
      hint: "The model, or for Azure OpenAI and Foundry the deployment name.",
      keywords: "model deployment gpt name",
      render: () => <ModelField label="Model" value={settings.endpointModel} suggestions={test?.models.length ? test.models : SUGGESTED.openAi} onCommit={(endpointModel) => save({ endpointModel })} />,
    });
    rows.push({
      id: "ai-wire-api",
      label: "API",
      hint: "Most servers speak Chat Completions. Some newer OpenAI and Foundry models need Responses.",
      keywords: "api chat completions responses wire",
      render: () => (
        <Choice<WireApi>
          label="API"
          value={settings.wireApi}
          options={[
            { id: "completions", label: "Chat Completions" },
            { id: "responses", label: "Responses" },
          ]}
          onChange={(wireApi) => save({ wireApi })}
        />
      ),
    });
    rows.push(testRow());
  }

  if (provider === "local") {
    const preset = settings.localPreset;
    rows.push({
      id: "ai-local-server",
      label: "Model server",
      hint: preset === "foundryLocal" ? "Foundry Local picks its own port; Quayside asks it which, when its CLI is installed." : "Choose what's serving the model on this PC.",
      keywords: "ollama foundry local server preset",
      render: () => (
        <Choice<LocalPreset>
          label="Model server"
          value={preset}
          options={LOCAL_PRESETS}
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
      label: "Address",
      hint: "Where the server answers OpenAI-style requests. Leave it empty to use the usual address.",
      keywords: "address endpoint url port localhost",
      render: () => <CommitField label="Address" value={settings.localEndpoint} placeholder={PRESET_ADDRESS[preset]} onCommit={(localEndpoint) => save({ localEndpoint })} />,
    });
    rows.push({
      id: "ai-local-model",
      label: "Model",
      hint: preset === "ollama" ? "A model you've pulled with ollama pull." : preset === "foundryLocal" ? "A downloaded model's id (not its alias), from foundry cache ls." : "A model the server has loaded.",
      keywords: "model llama phi qwen mistral",
      render: () => <ModelField label="Model" value={settings.localModel} suggestions={test?.models.length ? test.models : SUGGESTED[preset]} onCommit={(localModel) => save({ localModel })} />,
    });
    rows.push(testRow());
  }

  rows.push({
    id: "ai-preview",
    label: "Show each request before sending",
    hint: "Off by default: Diagnose and Explain start right away, and each answer has What was sent. On, the panel first shows the instructions and facts, secrets already hidden, and waits for Send.",
    keywords: "preview privacy confirm request redact secrets show before sending",
    render: () => <SwitchControl label="Show each request before sending" isSelected={settings.preview} onChange={(preview) => save({ preview })} />,
  });

  rows.push({
    id: "ai-background",
    label: "Diagnose new problems in the background",
    hint: `Looks into each new problem Insights finds with read-only tools, using ${provider === "copilot" ? "Copilot AI credits" : "this provider"}. It never changes anything.`,
    keywords: "background diagnose diagnosis insights problems automatic notify notification read only credits",
    render: () => (
      <SwitchControl label="Diagnose new problems in the background" isSelected={settings.backgroundDiagnosis} onChange={(backgroundDiagnosis) => save({ backgroundDiagnosis })} />
    ),
  });

  const dictation = settings.dictation ?? "auto";
  const systemName = isMac ? "macOS Speech" : platform === "windows" ? "Windows Speech" : null;
  const sys = voice.data?.system;
  const systemReady = !!sys?.available || (isMac && hasWebkitSpeech());
  const voiceModel = voice.data?.model;
  const dictationOptions: { id: Dictation; label: string }[] = [
    { id: "auto", label: "Auto" },
    ...(systemName ? [{ id: "system" as const, label: systemName }] : []),
    { id: "model", label: "On-Device Model" },
    { id: "off", label: "Off" },
  ];
  rows.push({
    id: "ai-dictation",
    label: "Dictation",
    hint: [
      "The mic in Ask Quayside turns what you say into text in the question field; nothing is asked until you press Ask.",
      dictation === "off"
        ? ""
        : dictation === "model" || (dictation === "auto" && !systemReady)
          ? "It uses the on-device model, so audio never leaves this computer."
          : isMac
            ? "It uses macOS speech recognition, which may send audio to Apple."
            : (sys?.note ?? ""),
      dictation !== "model" && systemName && !systemReady && sys?.note ? sys.note : "",
    ]
      .filter(Boolean)
      .join(" "),
    keywords: "dictation voice speech microphone mic talk speak transcribe whisper nemotron",
    render: () => <Choice label="Dictation" value={dictation} options={dictationOptions} onChange={(next) => save({ dictation: next })} />,
  });
  if (dictation !== "off" && voiceModel?.supported) {
    rows.push({
      id: "ai-dictation-model",
      label: "Speech model",
      tag: voiceModel.installed ? "Installed" : undefined,
      hint: voiceModel.installed
        ? `${voiceModel.name}, run by sherpa-onnx on this computer. It understands English and many other languages.`
        : `${voiceModel.name}, the kind of model the Copilot CLI and VS Code dictate with: a one-time ${voiceModel.downloadBytes ? formatBytes(voiceModel.downloadBytes) : "500 MB"} download from GitHub, checked against its published checksum. It runs on this computer, so audio never leaves it.`,
      keywords: "speech model download dictation voice nemotron sherpa onnx remove",
      render: () =>
        voiceModel.installed ? (
          <Button
            size="sm"
            variant="quiet"
            icon={Trash2}
            onPress={async () => {
              const ok = await confirm({ title: "Remove the speech model?", body: "Quayside deletes its copy. Dictation asks to download it again when it needs it.", confirmLabel: "Remove Model" });
              if (ok) void aiApi.removeVoiceModel().then((s) => queryClient.setQueryData(VOICE_KEY, s), fail("Couldn't remove the speech model"));
            }}
          >
            Remove
          </Button>
        ) : (
          <Button
            size="sm"
            icon={Download}
            onPress={() =>
              runTask(active?.kind ?? "wslc", "Download the speech model", (jobId, onOutput) => aiApi.installVoiceModel(jobId, onOutput).then((s) => void queryClient.setQueryData(VOICE_KEY, s)), {
                title: "Dictation is ready",
                invalidate: [],
              })
            }
          >
            Download Model
          </Button>
        ),
    });
  }
  return section;
}

/** Every place the assistant appears, for the AI page. */
const ASSIST_PLACES: { name: string; where: string; what: string }[] = [
  { name: "Ask Quayside", where: "Anywhere: the sparkle in the title bar, Ctrl+J, the AI page, or the command palette once you type", what: "Takes any question about what's on screen or the whole engine, looks into it with Quayside's tools, and keeps the conversation while you move around." },
  { name: "Optimize Dockerfile", where: "A build's page, and an image built by Quayside", what: "Finds where the size and build time go, proposes a smaller, better-cached Dockerfile and .dockerignore as diffs, rebuilds, and reports the size before and after." },
  { name: "Harden This App", where: "An app's page", what: "Adds health checks, restart policies, limits, pinned images and safer mounts to the compose file as diffs, then checks the app again." },
  { name: "Free Up Space", where: "The Storage page", what: "Lists what's safe to delete with the evidence for each, and removes it one item at a time once you approve." },
  { name: "Why Is It Slow?", where: "A running container's Stats tab", what: "Compares its CPU and memory with its limits, reads its logs, and recommends or makes the change." },
  { name: "Diagnose (failures)", where: "Failed pulls, builds and app actions in Activity, a failed build's page, and a failed call in Diagnostics' call log", what: "Finds out why it failed, from its error, the command and its output, and looks further when that isn't enough." },
  { name: "Diagnose (containers)", where: "A container that exited with an error, ran out of memory, keeps restarting or fails its health check: its page and its row's menu", what: "Reads its state, health checks, logs and stats to find the cause, and offers the fix." },
  { name: "Diagnose (apps)", where: "An app that's unhealthy, partly running, or whose init step failed: next to its status", what: "Works out which service is at fault and why, from its logs, files and checks." },
  { name: "Diagnose (traces)", where: "A network trace that ends in a warning or failure", what: "Why the request didn't get through, from each step's evidence, and what to change." },
  { name: "Fix with AI", where: "Problems and warnings in an app's Checks tab", what: "Changes the compose file once you approve the diff, then checks the problem is gone." },
  { name: "Explain (logs)", where: "Error and warning entries in container and app logs, once opened", what: "What the entry means, from its trace, fields and the lines around it." },
  { name: "Explain (vulnerabilities)", where: "Each finding in an image's Security tab", what: "What it means for this image, whether it's running, and the upgrade that fixes it." },
];

/** Every place an assist appears in Quayside, with what it explains. */
export function AssistPlaces() {
  return (
    <dl className="ai-places">
      {ASSIST_PLACES.map((p) => (
        <div key={p.name} className="ai-place">
          <dt>
            <Sparkles size={14} aria-hidden="true" /> {p.name}
          </dt>
          <dd>
            {p.what} <span className="subtle">{p.where}.</span>
          </dd>
        </div>
      ))}
    </dl>
  );
}
