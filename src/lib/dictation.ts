import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useRef, useState } from "react";
import { useActivity, useJobs } from "./activity";
import { aiApi, useAi, type Dictation, type VoiceStatus } from "./ai";
import { api, type EngineErrorPayload } from "./api";
import { useEngine } from "./engine";
import { formatBytes } from "./format";
import { onLanguageChange, t } from "./i18n";
import { isMac } from "./platform";
import { useUi } from "./ui";

/**
 * Dictation for Ask Quayside (docs/ai.md): the mic turns speech into text in the
 * question field, without sending it. The engine is sniffed per computer: the system's recognizer
 * where there's one (Windows speech recognition; on macOS the web view's), else an on-device
 * model Quayside downloads on first use.
 */

export type DictationEngine = "windows" | "webkit" | "model";

export const VOICE_KEY = ["ai", "voice"] as const;

/** What this computer offers for dictation. */
export function useVoice(enabled = true) {
  return useQuery({ queryKey: VOICE_KEY, queryFn: aiApi.voiceStatus, staleTime: 5 * 60_000, enabled });
}

/** What the mic does here: which engine it uses, or that the model needs downloading first. */
export interface DictationPlan {
  engine: DictationEngine | null;
  needsModel: boolean;
}

/** Picks the engine for the chosen setting from what this computer has. */
export function pickEngine(choice: Dictation, status: VoiceStatus | undefined, webkit: boolean): DictationPlan {
  const none = { engine: null, needsModel: false };
  if (choice === "off" || !status) return none;
  const system: DictationEngine | null = status.system.available && status.system.kind === "windows" ? "windows" : webkit ? "webkit" : null;
  const model: DictationPlan = status.model.supported ? { engine: "model", needsModel: !status.model.installed } : none;
  if (choice === "system") return system ? { engine: system, needsModel: false } : none;
  if (choice === "model") return model;
  return system ? { engine: system, needsModel: false } : model;
}

interface WebkitRecognition {
  continuous: boolean;
  interimResults: boolean;
  lang: string;
  onresult: ((event: { resultIndex: number; results: ArrayLike<ArrayLike<{ transcript: string }> & { isFinal: boolean }> }) => void) | null;
  onerror: ((event: { error: string }) => void) | null;
  onend: (() => void) | null;
  start(): void;
  stop(): void;
  abort(): void;
}

/** The web view's recognizer, on macOS only: WebView2 has the API but no service behind it. */
function webkitRecognition(): (new () => WebkitRecognition) | null {
  if (!isMac) return null;
  const w = window as unknown as { webkitSpeechRecognition?: new () => WebkitRecognition; SpeechRecognition?: new () => WebkitRecognition };
  return w.SpeechRecognition ?? w.webkitSpeechRecognition ?? null;
}

/** Whether the web view has a speech recognizer Quayside can use (macOS only). */
export const hasWebkitSpeech = () => !!webkitRecognition();

const RATE = 16_000;
/** Dictation stops itself after two minutes, as the backend allows. */
const MAX_MS = 120_000;

/** Float samples at `from` Hz to 16 kHz 16-bit little-endian PCM. */
export function toPcm16(chunks: Float32Array[], from: number): Uint8Array {
  const total = chunks.reduce((n, c) => n + c.length, 0);
  const input = new Float32Array(total);
  let at = 0;
  for (const c of chunks) {
    input.set(c, at);
    at += c.length;
  }
  const ratio = from / RATE;
  const length = Math.floor(total / ratio);
  const out = new DataView(new ArrayBuffer(length * 2));
  for (let i = 0; i < length; i++) {
    const s = Math.max(-1, Math.min(1, input[Math.min(total - 1, Math.round(i * ratio))]));
    out.setInt16(i * 2, s < 0 ? s * 0x8000 : s * 0x7fff, true);
  }
  return new Uint8Array(out.buffer);
}

/** Records the microphone until stopped, handing `onChunk` 16 kHz PCM about four times a second. */
async function record(onChunk: (pcm: Uint8Array) => void) {
  const stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true } });
  let context: AudioContext;
  try {
    context = new AudioContext({ sampleRate: RATE });
  } catch {
    context = new AudioContext();
  }
  const source = context.createMediaStreamSource(stream);
  const processor = context.createScriptProcessor(4096, 1, 1);
  processor.onaudioprocess = (e) => onChunk(toPcm16([e.inputBuffer.getChannelData(0)], context.sampleRate));
  source.connect(processor);
  processor.connect(context.destination);
  return () => {
    processor.onaudioprocess = null;
    processor.disconnect();
    source.disconnect();
    stream.getTracks().forEach((t) => t.stop());
    void context.close();
  };
}

export type DictationState = "idle" | "listening" | "transcribing";

/** The Activity title of the speech model's download, in the window's language, so every place that shows it finds the same job. */
const voiceJobTitle = () => t("dictation.voiceModel.jobTitle", "Download the speech model");
export let VOICE_JOB_TITLE = voiceJobTitle();
/** The title in each language the window has shown, so a download started before a language change is still found. */
const voiceJobTitles = new Set([VOICE_JOB_TITLE]);
onLanguageChange(() => voiceJobTitles.add((VOICE_JOB_TITLE = voiceJobTitle())));

/** How far a download is, in MB, from its latest "Downloaded 120 of 485 MB" line (`progress_line` in `ai/voice/model.rs`). */
export function voiceProgress(output: readonly string[]): { done: number; of: number } | null {
  for (let i = output.length - 1; i >= 0; i--) {
    const m = /^Downloaded (\d+) of (\d+) MB$/.exec(output[i]);
    if (m && Number(m[2]) > 0) return { done: Number(m[1]), of: Number(m[2]) };
  }
  return null;
}

/** The on-device speech model: what's installed, a download in progress, and asking before downloading or removing it. */
export function useVoiceModel(enabled = true) {
  const voice = useVoice(enabled);
  const { runTask, cancel, notify } = useActivity();
  const { confirm } = useUi();
  const { active } = useEngine();
  const queryClient = useQueryClient();
  const model = voice.data?.model;
  const job = useJobs((jobs) => jobs.find((j) => j.kind === "task" && voiceJobTitles.has(j.title) && j.status === "running"));

  const download = useCallback(
    async (ask = true) => {
      if (job) return;
      if (ask) {
        const size = model?.downloadBytes ? formatBytes(model.downloadBytes) : t("dictation.voiceModel.sizeUnknown", "about 500 MB");
        const ok = await confirm({
          title:
            model?.name != null
              ? t("dictation.voiceModel.downloadTitleNamed", "Download {{name}} for dictation?", { name: model.name })
              : t("dictation.voiceModel.downloadTitle", "Download the speech model for dictation?"),
          body: t(
            "dictation.voiceModel.downloadBody",
            "A one-time {{size}} download from GitHub, checked against its published checksum. Dictation then runs on this computer: what you say never leaves it.",
            { size },
          ),
          confirmLabel: t("dictation.voiceModel.downloadAction", "Download Model"),
          tone: "primary",
        });
        if (!ok) return;
      }
      runTask(
        active?.kind ?? "wslc",
        VOICE_JOB_TITLE,
        (jobId, onOutput) =>
          aiApi.installVoiceModel(jobId, onOutput).then((status) => {
            queryClient.setQueryData(VOICE_KEY, status);
          }),
        { title: t("dictation.voiceModel.ready", "Dictation is ready"), invalidate: [] },
      );
    },
    [job, model, confirm, runTask, active, queryClient],
  );

  const remove = useCallback(async () => {
    const ok = await confirm({
      title: model?.name != null ? t("dictation.voiceModel.removeTitleNamed", "Remove {{name}}?", { name: model.name }) : t("dictation.voiceModel.removeTitle", "Remove the speech model?"),
      body: model?.diskBytes
        ? t(
            "dictation.voiceModel.removeBodyFreeing",
            "Quayside deletes its copy, freeing {{size}}. Dictation with the on-device model asks to download it again the next time you use it.",
            { size: formatBytes(model.diskBytes) },
          )
        : t("dictation.voiceModel.removeBody", "Quayside deletes its copy. Dictation with the on-device model asks to download it again the next time you use it."),
      confirmLabel: t("dictation.voiceModel.removeAction", "Remove Model"),
    });
    if (!ok) return;
    try {
      queryClient.setQueryData(VOICE_KEY, await aiApi.removeVoiceModel());
    } catch (e) {
      notify({ tone: "danger", title: t("dictation.voiceModel.removeFailed", "Couldn't remove the speech model"), description: (e as EngineErrorPayload).message }, "failure");
    }
  }, [model, confirm, queryClient, notify]);

  return {
    voice,
    model,
    downloading: !!job,
    progress: job ? voiceProgress(job.output) : null,
    /** The downloads are done and checked, and the files are being unpacked. */
    unpacking: !!job && /Unpacking/.test(job.output.at(-1) ?? ""),
    download,
    remove,
    cancelDownload: () => job && cancel(job.id),
  };
}

/** The mic in a question field: `onText` gets each finished piece of what was said. */
export function useDictation(onText: (text: string) => void) {
  const ai = useAi();
  const on = !!ai.data && ai.data.settings.provider !== "off";
  const choice = ai.data?.settings.dictation ?? "auto";
  const { voice, download: downloadModel, downloading } = useVoiceModel(on && choice !== "off");
  const plan = on ? pickEngine(choice, voice.data, !!webkitRecognition()) : { engine: null, needsModel: false };
  const [state, setState] = useState<DictationState>("idle");
  const [partial, setPartial] = useState("");
  /** The on-device model is still loading; what's said meanwhile is kept and shows once it's ready. */
  const [loading, setLoading] = useState(false);
  const stopRef = useRef<((keep: boolean) => void) | null>(null);
  const textRef = useRef(onText);
  textRef.current = onText;
  const { notify } = useActivity();

  const fail = useCallback(
    (e: unknown) => {
      const error = e as EngineErrorPayload | DOMException;
      const message =
        error instanceof DOMException && (error.name === "NotAllowedError" || error.name === "SecurityError")
          ? t("dictation.mic.notAllowed", "Quayside wasn't allowed to use the microphone. Allow it in your system's privacy settings and try again.")
          : error instanceof DOMException && error.name === "NotFoundError"
            ? t("dictation.mic.notFound", "No microphone was found.")
            : (error as { message?: string }).message || String(e);
      notify({ tone: "danger", title: t("dictation.mic.failed", "Dictation didn't work"), description: message }, "failure");
    },
    [notify],
  );

  const finish = useCallback(() => {
    stopRef.current = null;
    setPartial("");
    setLoading(false);
    setState("idle");
  }, []);

  const start = useCallback(async () => {
    if (state !== "idle") return;
    if (plan.needsModel) return void (downloading ? undefined : downloadModel());
    const engine = plan.engine;
    if (!engine) return;
    const timer = window.setTimeout(() => stopRef.current?.(true), MAX_MS);
    const cleanup = () => window.clearTimeout(timer);
    setState("listening");

    if (engine === "windows") {
      const jobId = crypto.randomUUID();
      let keep = true;
      stopRef.current = (k) => {
        keep = k;
        void api.cancelJob(jobId);
      };
      aiApi
        .listen(jobId, (event) => {
          if (event.kind === "partial") setPartial(event.text);
          else if (event.kind === "final") {
            setPartial("");
            if (keep && event.text.trim()) textRef.current(event.text.trim());
          }
        })
        .catch((e: EngineErrorPayload) => e.code !== "cancelled" && fail(e))
        .finally(() => {
          cleanup();
          finish();
        });
      return;
    }

    if (engine === "webkit") {
      const Recognition = webkitRecognition();
      if (!Recognition) return finish();
      const recognition = new Recognition();
      recognition.continuous = true;
      recognition.interimResults = true;
      recognition.lang = navigator.language;
      let keep = true;
      recognition.onresult = (event) => {
        let interim = "";
        for (let i = event.resultIndex; i < event.results.length; i++) {
          const result = event.results[i];
          if (result.isFinal) {
            if (keep && result[0].transcript.trim()) textRef.current(result[0].transcript.trim());
          } else interim += result[0].transcript;
        }
        setPartial(interim);
      };
      recognition.onerror = (event) => {
        if (event.error !== "aborted" && event.error !== "no-speech") {
          fail({
            message:
              event.error === "not-allowed"
                ? t("dictation.mic.speechNotAllowed", "Quayside wasn't allowed to use speech recognition. Allow it in System Settings › Privacy & Security.")
                : t("dictation.mic.speechStopped", "Speech recognition stopped: {{error}}.", { error: event.error }),
          });
        }
      };
      recognition.onend = () => {
        cleanup();
        finish();
      };
      stopRef.current = (k) => {
        keep = k;
        if (k) recognition.stop();
        else recognition.abort();
      };
      recognition.start();
      return;
    }

    // The on-device model: audio streams to it while it's recorded, and words come back as they're recognized.
    const jobId = crypto.randomUUID();
    let keep = true;
    let started = false;
    let stopped = false;
    const waiting: Uint8Array[] = [];
    let sending = Promise.resolve();
    const send = (pcm: Uint8Array) => {
      sending = sending.then(() => aiApi.feedVoice(jobId, pcm)).catch(() => undefined);
    };
    // Ask for the job to end once the audio already sent has arrived, so nothing said is lost.
    const end = () => void sending.then(() => api.cancelJob(jobId));
    setLoading(true);
    aiApi
      .streamVoice(jobId, (event) => {
        if (event.kind === "started") {
          started = true;
          waiting.splice(0).forEach(send);
          if (stopped) end();
        } else if (event.kind === "ready") setLoading(false);
        else if (event.kind === "partial") setPartial(event.text);
        else {
          setPartial("");
          if (keep && event.text.trim()) textRef.current(event.text.trim());
        }
      })
      .catch((e: EngineErrorPayload) => e.code !== "cancelled" && fail(e))
      .finally(() => {
        cleanup();
        release?.();
        finish();
      });
    let release: (() => void) | undefined;
    stopRef.current = (k) => {
      keep = k;
      stopped = true;
      release?.();
      release = undefined;
      if (k) setState("transcribing");
      else setPartial("");
      if (started) end();
    };
    try {
      release = await record((pcm) => (started ? send(pcm) : waiting.push(pcm)));
      if (stopped) {
        release();
        release = undefined;
      }
    } catch (e) {
      stopRef.current?.(false);
      fail(e);
    }
  }, [state, plan.needsModel, plan.engine, downloading, downloadModel, fail, finish]);

  /** Stops listening; `keep` false throws away what was said. */
  const stop = useCallback((keep = true) => stopRef.current?.(keep), []);

  // Leaving the field (closing the dock, a new conversation) stops listening and keeps nothing.
  useEffect(() => () => stopRef.current?.(false), []);

  return { available: !!plan.engine, needsModel: plan.needsModel, downloading, engine: plan.engine, state, partial, loading, start, stop };
}
