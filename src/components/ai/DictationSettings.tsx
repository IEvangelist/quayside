import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { AudioLines, Download, FolderOpen, Trash2, X } from "lucide-react";
import { useId } from "react";
import { aiApi, useAi, type Dictation } from "../../lib/ai";
import { useAiUpdate } from "../../lib/aiAssist";
import { useActivity } from "../../lib/activity";
import type { EngineErrorPayload } from "../../lib/api";
import { hasWebkitSpeech, pickEngine, useVoiceModel } from "../../lib/dictation";
import { formatBytes } from "../../lib/format";
import { useT } from "../../lib/i18n";
import { isMac, platform } from "../../lib/platform";
import { Section } from "../Section";
import { Button, IconButton } from "../ui";
import { Choice } from "./AiSettings";

/**
 * The AI page's Dictation section: which recognizer the mic uses, and the on-device speech model
 * with what it takes on disk, its download's progress, and the way to remove it.
 */
export function DictationSection() {
  const t = useT();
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
  const systemName = isMac ? t("dictationSettings.option.macos", "macOS Speech") : platform === "windows" ? t("dictationSettings.option.windows", "Windows Speech") : null;
  const sys = voice.data.system;
  const systemReady = sys.available || (isMac && hasWebkitSpeech());
  const options: { id: Dictation; label: string }[] = [
    { id: "auto", label: t("dictationSettings.option.auto", "Auto") },
    ...(systemName ? [{ id: "system" as const, label: systemName }] : []),
    { id: "model", label: t("dictationSettings.option.model", "On-Device Model") },
    { id: "off", label: t("dictationSettings.option.off", "Off") },
  ];
  const engine = aiOn ? pickEngine(dictation, voice.data, hasWebkitSpeech()).engine : null;
  const hint = [
    t("dictationSettings.dictation.hint", "The mic in Ask Quayside turns what you say into text in the question field; nothing is asked until you press Ask."),
    dictation === "off"
      ? ""
      : engine === "model"
        ? t("dictationSettings.dictation.hintModel", "It uses the on-device model below, so audio never leaves this computer.")
        : isMac
          ? t("dictationSettings.dictation.hintMac", "It uses macOS speech recognition, which may send audio to Apple.")
          : (sys.note ?? ""),
    dictation !== "model" && systemName && !systemReady && sys.note ? sys.note : "",
  ]
    .filter(Boolean)
    .join(" ");
  const save = (next: Dictation) =>
    void update(aiApi.save({ ...settings, dictation: next })).catch((e: EngineErrorPayload) =>
      notify({ tone: "danger", title: t("dictationSettings.saveFailed", "Couldn't save the AI settings"), description: e.message }, "failure"),
    );

  const size = model.installed
    ? model.diskBytes
      ? t("dictationSettings.model.installedSize", "Installed · {{size}}", { size: formatBytes(model.diskBytes) })
      : t("dictationSettings.model.installed", "Installed")
    : !model.supported
      ? t("dictationSettings.model.unsupported", "Not available for this system")
      : model.downloadBytes
        ? t("dictationSettings.model.notInstalledSize", "Not installed · {{size}} download", { size: formatBytes(model.downloadBytes) })
        : t("dictationSettings.model.notInstalled", "Not installed");
  const fraction = progress ? Math.min(1, progress.done / progress.of) : null;
  const title = t("dictationSettings.title", "Dictation");

  return (
    <Section className="ai-section" id="dictation" elementId="ai-dictation" titleId="ai-dictation-title" title={title}>
      <div className="voice">
        {aiOn && (
          <div className="settings-rows">
            <div className="setting">
              <span className="setting-text">
                <span className="setting-label">{title}</span>
                <span className="setting-hint">{hint}</span>
              </span>
              <Choice label={title} value={dictation} options={options} onChange={save} />
            </div>
          </div>
        )}
        <section className="voice-model" aria-labelledby={titleId} data-busy={downloading || undefined}>
          <AudioLines size={20} className="voice-model-icon" aria-hidden="true" />
          <div className="voice-model-text">
            <h3 className="voice-model-name" id={titleId}>
              {model.name}
              {engine === "model" && model.installed && <span className="setting-tag">{t("dictationSettings.model.inUse", "In Use")}</span>}
            </h3>
            <p className="setting-hint">
              {t(
                "dictationSettings.model.about",
                "NVIDIA's speech model for English and many other languages, run by {{runtime}} on this computer. Audio never leaves it. Downloads come from GitHub and are checked against their published checksums.",
                { runtime: model.runtime },
              )}
            </p>
          </div>
          <div className="voice-model-state">
            {downloading ? (
              <>
                <div className="progress voice-model-progress">
                  <div
                    className="progress-track"
                    role="progressbar"
                    aria-label={t("dictationSettings.download.label", "Downloading {{name}}", { name: model.name })}
                    aria-valuemin={0}
                    aria-valuemax={100}
                    aria-valuenow={fraction == null ? undefined : Math.round(fraction * 100)}
                  >
                    <div className="progress-fill" style={fraction == null ? undefined : { transform: `scaleX(${fraction})` }} />
                  </div>
                </div>
                <span className="voice-model-size num">
                  {unpacking
                    ? t("dictationSettings.download.unpacking", "Unpacking…")
                    : progress
                      ? t("dictationSettings.download.progress", "{{done}} of {{total}} MB", { done: progress.done, total: progress.of })
                      : t("dictationSettings.download.starting", "Starting the download…")}
                </span>
                <Button size="sm" variant="quiet" icon={X} onPress={cancelDownload}>
                  {t("dictationSettings.download.cancel", "Cancel")}
                </Button>
              </>
            ) : (
              <>
                <span className="voice-model-size num">{size}</span>
                {model.installed ? (
                  <>
                    {model.folder && (
                      <IconButton
                        size="sm"
                        icon={FolderOpen}
                        label={t("dictationSettings.model.show.label", "Show {{name}} in its folder", { name: model.name })}
                        tooltip={t("dictationSettings.model.show.tooltip", "Show in Folder")}
                        onPress={() => void revealItemInDir(model.folder!)}
                      />
                    )}
                    <IconButton
                      size="sm"
                      icon={Trash2}
                      label={t("dictationSettings.model.remove.label", "Remove {{name}}", { name: model.name })}
                      tooltip={t("dictationSettings.model.remove.tooltip", "Remove")}
                      onPress={() => void remove()}
                    />
                  </>
                ) : (
                  model.supported && (
                    <Button size="sm" icon={Download} onPress={() => void download(false)}>
                      {t("dictationSettings.model.download", "Download")}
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
