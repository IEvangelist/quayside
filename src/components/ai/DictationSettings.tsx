import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { AudioLines, Download, FolderOpen, Trash2, X } from "lucide-react";
import { useId } from "react";
import { aiApi, useAi, useAiUpdate, type Dictation } from "../../lib/ai";
import { useActivity } from "../../lib/activity";
import type { EngineErrorPayload } from "../../lib/api";
import { hasWebkitSpeech, pickEngine, useVoiceModel } from "../../lib/dictation";
import { formatBytes } from "../../lib/format";
import { isMac, platform } from "../../lib/platform";
import { Section } from "../Section";
import { Button, IconButton } from "../ui";
import { Choice } from "./AiSettings";

/**
 * The AI page's Dictation section: which recognizer the mic uses, and the on-device speech model
 * with what it takes on disk, its download's progress, and the way to remove it.
 */
export function DictationSection() {
  const ai = useAi();
  const update = useAiUpdate();
  const { notify } = useActivity();
  const { voice, model, downloading, progress, unpacking, download, remove, cancelDownload } = useVoiceModel();
  const titleId = useId();
  const settings = ai.data?.settings;
  const aiOn = !!settings && settings.provider !== "off";
  // With AI off the mic is gone, but a model already on disk still shows here so it can be removed.
  if (!settings || !voice.data || !model || (!aiOn && !model.installed && !downloading)) return null;

  const dictation = settings.dictation ?? "auto";
  const systemName = isMac ? "macOS Speech" : platform === "windows" ? "Windows Speech" : null;
  const sys = voice.data.system;
  const systemReady = sys.available || (isMac && hasWebkitSpeech());
  const options: { id: Dictation; label: string }[] = [
    { id: "auto", label: "Auto" },
    ...(systemName ? [{ id: "system" as const, label: systemName }] : []),
    { id: "model", label: "On-Device Model" },
    { id: "off", label: "Off" },
  ];
  const engine = aiOn ? pickEngine(dictation, voice.data, hasWebkitSpeech()).engine : null;
  const hint = [
    "The mic in Ask Quayside turns what you say into text in the question field; nothing is asked until you press Ask.",
    dictation === "off"
      ? ""
      : engine === "model"
        ? "It uses the on-device model below, so audio never leaves this computer."
        : isMac
          ? "It uses macOS speech recognition, which may send audio to Apple."
          : (sys.note ?? ""),
    dictation !== "model" && systemName && !systemReady && sys.note ? sys.note : "",
  ]
    .filter(Boolean)
    .join(" ");
  const save = (next: Dictation) =>
    void update(aiApi.save({ ...settings, dictation: next })).catch((e: EngineErrorPayload) =>
      notify({ tone: "danger", title: "Couldn't save the AI settings", description: e.message }, "failure"),
    );

  const size = model.installed
    ? `Installed${model.diskBytes ? ` · ${formatBytes(model.diskBytes)}` : ""}`
    : !model.supported
      ? "Not available for this system"
      : `Not installed${model.downloadBytes ? ` · ${formatBytes(model.downloadBytes)} download` : ""}`;
  const fraction = progress ? Math.min(1, progress.done / progress.of) : null;

  return (
    <Section className="ai-section" id="dictation" elementId="ai-dictation" titleId="ai-dictation-title" title="Dictation">
      <div className="voice">
        {aiOn && (
          <div className="settings-rows">
            <div className="setting">
              <span className="setting-text">
                <span className="setting-label">Dictation</span>
                <span className="setting-hint">{hint}</span>
              </span>
              <Choice label="Dictation" value={dictation} options={options} onChange={save} />
            </div>
          </div>
        )}
        <section className="voice-model" aria-labelledby={titleId} data-busy={downloading || undefined}>
          <AudioLines size={20} className="voice-model-icon" aria-hidden="true" />
          <div className="voice-model-text">
            <h3 className="voice-model-name" id={titleId}>
              {model.name}
              {engine === "model" && model.installed && <span className="setting-tag">In Use</span>}
            </h3>
            <p className="setting-hint">
              NVIDIA's speech model for English and many other languages, run by {model.runtime} on this computer. Audio never leaves it. Downloads come from GitHub and are checked against their
              published checksums.
            </p>
          </div>
          <div className="voice-model-state">
            {downloading ? (
              <>
                <div className="progress voice-model-progress">
                  <div
                    className="progress-track"
                    role="progressbar"
                    aria-label={`Downloading ${model.name}`}
                    aria-valuemin={0}
                    aria-valuemax={100}
                    aria-valuenow={fraction == null ? undefined : Math.round(fraction * 100)}
                  >
                    <div className="progress-fill" style={fraction == null ? undefined : { transform: `scaleX(${fraction})` }} />
                  </div>
                </div>
                <span className="voice-model-size num">{unpacking ? "Unpacking…" : progress ? `${progress.done} of ${progress.of} MB` : "Starting the download…"}</span>
                <Button size="sm" variant="quiet" icon={X} onPress={cancelDownload}>
                  Cancel
                </Button>
              </>
            ) : (
              <>
                <span className="voice-model-size num">{size}</span>
                {model.installed ? (
                  <>
                    {model.folder && (
                      <IconButton size="sm" icon={FolderOpen} label={`Show ${model.name} in its folder`} tooltip="Show in Folder" onPress={() => void revealItemInDir(model.folder!)} />
                    )}
                    <IconButton size="sm" icon={Trash2} label={`Remove ${model.name}`} tooltip="Remove" onPress={() => void remove()} />
                  </>
                ) : (
                  model.supported && (
                    <Button size="sm" icon={Download} onPress={() => void download(false)}>
                      Download
                    </Button>
                  )
                )}
              </>
            )}
          </div>
        </section>
      </div>
    </Section>
  );
}
