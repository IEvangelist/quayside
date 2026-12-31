import { useQuery } from "@tanstack/react-query";
import { ArrowUp, ChevronDown, Download, LoaderCircle, Mic, Square } from "lucide-react";
import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent, type ReactNode } from "react";
import { Button as AriaButton, ListBox, ListBoxItem, Popover, Select, SelectValue, TextArea, TextField, type Key } from "react-aria-components";
import { useActivity } from "../../lib/activity";
import { aiApi, useAi, type AiSettings, type ProviderKind } from "../../lib/ai";
import { useAiUpdate } from "../../lib/aiAssist";
import type { EngineErrorPayload } from "../../lib/api";
import { useDictation } from "../../lib/dictation";
import { useT } from "../../lib/i18n";
import { IconButton } from "../ui";

/** Which setting holds the model for each provider. */
const MODEL_FIELD: Record<Exclude<ProviderKind, "off">, "copilotModel" | "endpointModel" | "localModel"> = {
  copilot: "copilotModel",
  openAi: "endpointModel",
  local: "localModel",
};

/**
 * The model Ask Quayside uses, switchable beside the question: the same setting as the AI page.
 * The list loads when it's opened, so a closed picker sends nothing to the provider.
 */
function ModelPicker() {
  const t = useT();
  const ai = useAi();
  const update = useAiUpdate();
  const { notify } = useActivity();
  const [opened, setOpened] = useState(false);
  const settings = ai.data?.settings;
  const provider = settings?.provider ?? "off";
  const ready = provider !== "off" && (provider !== "copilot" || !!ai.data?.runtime.installed);
  const models = useQuery({
    queryKey: ["ai", "models", "picker", provider, settings?.endpoint, settings?.localEndpoint],
    queryFn: aiApi.models,
    enabled: ready && opened,
    staleTime: 10 * 60_000,
    retry: false,
  });
  if (!settings || provider === "off") return null;
  const field = MODEL_FIELD[provider];
  const copilot = provider === "copilot";
  const current = settings[field] || (copilot ? "auto" : "");
  const listed = (models.data ?? []).filter((m) => m.id && (!copilot || m.id !== "auto"));
  const items = [...(copilot ? [{ id: "auto", name: t("composer.model.auto", "Auto") }] : []), ...listed];
  if (current && !items.some((m) => m.id === current)) items.unshift({ id: current, name: current });
  const save = (key: Key | null) => {
    if (key == null) return;
    const value = copilot && key === "auto" ? "" : String(key);
    if (value === settings[field]) return;
    const next: AiSettings = { ...settings, [field]: value };
    void update(aiApi.save(next)).catch((e: EngineErrorPayload) => notify({ tone: "danger", title: t("composer.model.failed", "Couldn't change the model"), description: e.message }, "failure"));
  };
  return (
    <Select
      className="ask-model"
      aria-label={t("composer.model.label", "Model")}
      selectedKey={current || null}
      onSelectionChange={save}
      onOpenChange={(open) => open && setOpened(true)}
      placeholder={t("composer.model.placeholder", "Choose a model")}
    >
      <AriaButton className="btn btn-sm btn-quiet ask-model-trigger">
        <SelectValue className="truncate" />
        <ChevronDown size={12} aria-hidden="true" />
      </AriaButton>
      <Popover className="popover" placement="top start">
        <ListBox
          className="menu"
          items={items}
          renderEmptyState={() => (
            <p className="menu-empty">
              {models.isFetching
                ? t("composer.model.loading", "Loading models…")
                : models.isError
                  ? t("composer.model.error", "Couldn't list the models.")
                  : t("composer.model.empty", "No models listed.")}
            </p>
          )}
        >
          {(m) => (
            <ListBoxItem id={m.id} className="menu-item" textValue={m.name}>
              <span className="menu-item-label">{m.name}</span>
            </ListBoxItem>
          )}
        </ListBox>
      </Popover>
    </Select>
  );
}

/** Adds spoken text after what's in the field, with one space between. */
export function joinSpoken(draft: string, text: string): string {
  return draft.trim() ? `${draft.replace(/\s+$/, "")} ${text}` : text;
}

/**
 * How loud the microphone is right now, as a few bars that rise and fall while you speak. It
 * opens its own stream just to measure the level (Windows and macOS speech recognition take the
 * microphone natively, out of the page's reach), keeps nothing, and stops with the dictation.
 */
function MicLevel() {
  const ref = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    const media = navigator.mediaDevices;
    if (!media?.getUserMedia) return;
    let closed = false;
    let frame = 0;
    let release = () => {};
    void media
      .getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true } })
      .then((stream) => {
        if (closed) return stream.getTracks().forEach((t) => t.stop());
        const context = new AudioContext();
        const analyser = context.createAnalyser();
        analyser.fftSize = 512;
        context.createMediaStreamSource(stream).connect(analyser);
        const samples = new Float32Array(analyser.fftSize);
        let level = 0;
        const tick = () => {
          analyser.getFloatTimeDomainData(samples);
          let sum = 0;
          for (const s of samples) sum += s * s;
          // Speech sits around 0.02 to 0.2 RMS; stretch it so a normal voice fills the bars.
          const now = Math.min(1, Math.sqrt(sum / samples.length) * 6);
          level = now > level ? now : level * 0.85 + now * 0.15;
          ref.current?.style.setProperty("--level", level.toFixed(3));
          frame = requestAnimationFrame(tick);
        };
        tick();
        release = () => {
          cancelAnimationFrame(frame);
          stream.getTracks().forEach((t) => t.stop());
          void context.close();
        };
      })
      .catch(() => undefined);
    return () => {
      closed = true;
      release();
    };
  }, []);
  return (
    <span ref={ref} className="mic-level" aria-hidden="true">
      <i />
      <i />
      <i />
      <i />
      <i />
    </span>
  );
}

/** Starts and stops dictation; shows what it's doing. */
function DictateButton({ dictation }: { dictation: ReturnType<typeof useDictation> }) {
  const t = useT();
  if (!dictation.available) return null;
  if (dictation.state === "transcribing")
    return (
      <IconButton
        size="sm"
        icon={LoaderCircle}
        label={t("composer.dictate.transcribing.label", "Transcribing")}
        tooltip={t("composer.dictate.transcribing.tooltip", "Turning what you said into text…")}
        isDisabled
      />
    );
  if (dictation.state === "listening")
    return (
      <IconButton
        size="sm"
        variant="primary"
        icon={Square}
        label={t("composer.dictate.stop.label", "Stop dictation")}
        tooltip={t("composer.dictate.stop.tooltip", "Stop (Esc discards)")}
        onPress={() => dictation.stop(true)}
      />
    );
  if (dictation.needsModel && dictation.downloading)
    return (
      <IconButton
        size="sm"
        icon={Download}
        label={t("composer.dictate.downloading.label", "Downloading the speech model")}
        tooltip={t("composer.dictate.downloading.tooltip", "Downloading the speech model (see Activity)")}
        isDisabled
      />
    );
  const dictate = t("composer.dictate.label", "Dictate");
  return (
    <IconButton
      size="sm"
      icon={Mic}
      label={dictate}
      tooltip={dictation.needsModel ? t("composer.dictate.tooltipDownload", "Dictate (downloads the speech model first)") : dictate}
      onPress={() => void dictation.start()}
    />
  );
}

/**
 * Ask Quayside's question field, pinned to the bottom of the dock: the question, the model it
 * goes to, dictation, and Ask. Enter asks; Shift+Enter starts a new line.
 */
export function Composer({
  label,
  placeholder,
  hint,
  inputId,
  submitLabel,
  canSubmit = true,
  onSubmit,
}: {
  label: string;
  placeholder: string;
  hint?: ReactNode;
  inputId?: string;
  /** The send button's name for screen readers and its tooltip; Send by default. */
  submitLabel?: string;
  /** False while an answer is running: typing still works, asking waits. */
  canSubmit?: boolean;
  /** Returns false when the question couldn't be asked, so the field keeps it. */
  onSubmit: (question: string) => boolean | void;
}) {
  const t = useT();
  const send = submitLabel ?? t("composer.send.label", "Send");
  const [draft, setDraft] = useState("");
  const dictation = useDictation((text) => setDraft((d) => joinSpoken(d, text)));
  const listening = dictation.state !== "idle";
  const ready = canSubmit && !!draft.trim() && !listening;
  // While dictating, what's being said shows in the field as it's recognized; the field is read-only until it stops.
  const shown = dictation.partial ? joinSpoken(draft, dictation.partial) : draft;
  const inputRef = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    const input = inputRef.current;
    if (input && listening) input.scrollTop = input.scrollHeight;
  }, [shown, listening]);

  const submit = (event?: FormEvent) => {
    event?.preventDefault();
    if (!ready) return;
    if (onSubmit(draft) !== false) setDraft("");
  };
  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
      event.preventDefault();
      submit();
    } else if (event.key === "Escape" && dictation.state === "listening") {
      event.preventDefault();
      dictation.stop(false);
    }
  };

  return (
    <form className="ask-composer" onSubmit={submit}>
      {hint && <p className="assist-follow-hint">{hint}</p>}
      <TextField className="ask-composer-field" aria-label={label} value={shown} onChange={setDraft} maxLength={4000} isReadOnly={listening}>
        <TextArea ref={inputRef} id={inputId} className="input ask-composer-input" placeholder={placeholder} rows={2} autoComplete="off" onKeyDown={onKeyDown} />
      </TextField>
      {dictation.state === "listening" && (
        <p className="ask-composer-listening" role="status">
          {dictation.loading
            ? t("composer.listening.loadingModel", "Loading the speech model… Keep talking; your words appear when it's ready.")
            : t("composer.listening.status", "Listening…")}
        </p>
      )}
      <div className="ask-composer-row">
        <ModelPicker />
        <span className="ask-composer-actions">
          {dictation.state === "listening" && <MicLevel />}
          <DictateButton dictation={dictation} />
          <IconButton
            size="sm"
            type="submit"
            variant="primary"
            icon={ArrowUp}
            label={send}
            tooltip={t("composer.send.tooltip", "{{label}} (Enter)", { label: send })}
            isDisabled={!ready}
          />
        </span>
      </div>
    </form>
  );
}
