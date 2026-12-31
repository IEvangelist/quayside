import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Power } from "lucide-react";
import { useState } from "react";
import { Dialog, Heading, Modal, ModalOverlay } from "react-aria-components";
import { toEngineError } from "../lib/api";
import { useActivity, useStillShown } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { T, useT } from "../lib/i18n";
import { BREAKDOWN_KEY, CONFIG_KEY, changeOf, draftOf, listText, memoryText, onWindows, useWslConfig, wsl, type ConfigChange, type ConfigDraft, type Reclaim, type WslConfig } from "../lib/wsldoctor";
import { Choice, NumberChoice } from "../settings/controls";
import type { SettingRow } from "../settings/types";
import { DiffView } from "./ai/DiffView";
import { Button, DialogBody, SkeletonRows } from "./ui";
import { SwitchControl } from "./pageControls";

const GIB = 2 ** 30;

/**
 * `.wslconfig`'s memory settings as Settings rows, for Settings > WSL memory and Storage's WSL
 * memory: WSL's memory limit, and whether and how it gives cached memory back. A change shows its
 * diff before it's written, and applies once WSL restarts, which the last row offers.
 */
export function useWslConfigRows(): { rows: SettingRow[]; message: string | null; pending: boolean } {
  const t = useT();
  const config = useWslConfig();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const stillShown = useStillShown();
  const [draft, setDraft] = useState<ConfigDraft | null>(null);
  const [review, setReview] = useState<ConfigChange | null>(null);
  const [restart, setRestart] = useState(false);
  const c = config.data;
  if (!onWindows) return { rows: [], message: null, pending: false };
  if (config.isPending) return { rows: [], message: null, pending: true };
  if (!c)
    return {
      rows: [],
      message: config.error ? t("wslConfig.readFailed", "Couldn't read .wslconfig: {{error}}", { error: toEngineError(config.error).message }) : t("wslConfig.missing", "Couldn't read .wslconfig: it isn't there"),
      pending: false,
    };

  const saved = draftOf(c);
  const shown = draft ?? saved;
  const change = changeOf(saved, shown);
  const dirty = Object.keys(change).length > 0;
  const hostGb = c.hostMemoryBytes ? Math.floor(c.hostMemoryBytes / GIB) : 64;
  const presets = [{ value: 0, label: t("wslConfig.memory.wslDefault", "WSL's default") }, ...[4, 8, 16, 32].filter((g) => g < hostGb).map((g) => ({ value: g, label: memoryText(g * GIB) }))];
  const effective: Reclaim = shown.reclaim ?? "dropCache";
  const on = effective !== "disabled";
  const set = (next: Partial<ConfigDraft>) => setDraft({ ...shown, ...next });
  const locked = !!c.problem;

  const rows: SettingRow[] = [
    {
      id: "wsl-memory-limit",
      label: t("wslConfig.memory.label", "Memory for WSL"),
      hint: c.hostMemoryBytes
        ? t("wslConfig.memory.hintSize", "The most every WSL distro together can use. WSL's default is half this PC's memory, {{size}}.", { size: memoryText(c.hostMemoryBytes / 2) })
        : t("wslConfig.memory.hint", "The most every WSL distro together can use. WSL's default is half this PC's memory."),
      keywords: t("wslConfig.memory.keywords", "wsl wslconfig .wslconfig memory limit vmmem ram"),
      wide: true,
      render: () => <NumberChoice label={t("wslConfig.memory.upTo", "Up to")} value={shown.memoryGb} presets={presets} min={1} max={hostGb} unit="GB" onChange={(memoryGb) => set({ memoryGb })} />,
    },
    {
      id: "wsl-reclaim",
      label: t("wslConfig.reclaim.label", "Give memory back to Windows"),
      hint:
        shown.reclaim == null
          ? t("wslConfig.reclaim.hintDefault", "WSL hands back what its file cache holds once it's idle. .wslconfig doesn't say, so WSL does it all at once, its default.")
          : t("wslConfig.reclaim.hint", "WSL hands back what its file cache holds once it's idle."),
      keywords: t("wslConfig.reclaim.keywords", "wsl autoMemoryReclaim reclaim cache memory vmmem give back gradual dropcache"),
      render: () => (
        <SwitchControl
          label={t("wslConfig.reclaim.label", "Give memory back to Windows")}
          isSelected={on}
          isDisabled={locked}
          onChange={(v) => set({ reclaim: v ? (shown.reclaim === "disabled" || shown.reclaim == null ? "gradual" : shown.reclaim) : "disabled" })}
        />
      ),
    },
    ...(on
      ? [
          {
            id: "wsl-reclaim-how",
            label: t("wslConfig.reclaimHow.label", "How WSL gives it back"),
            hint: t("wslConfig.reclaimHow.hint", "Gradually keeps recently used files cached for longer."),
            keywords: t("wslConfig.reclaimHow.keywords", "wsl autoMemoryReclaim gradual dropcache"),
            render: () => (
              <Choice
                label={t("wslConfig.reclaimHow.choice", "How WSL gives memory back")}
                value={effective}
                options={[
                  { id: "gradual", label: t("wslConfig.reclaimHow.gradual", "Gradually") },
                  { id: "dropCache", label: t("wslConfig.reclaimHow.dropCache", "All at once when idle") },
                ]}
                onChange={(reclaim: Reclaim) => set({ reclaim })}
              />
            ),
          },
        ]
      : []),
    {
      id: "wsl-config-file",
      label: dirty ? t("wslConfig.file.unsaved", "Not saved yet") : ".wslconfig",
      hint: `${t("wslConfig.file.hint", "Saved in {{path}}. WSL reads it when it starts, so a change applies after WSL restarts, which stops every distro. WSL Containers has settings of its own and keeps running.", { path: c.path })}${c.problem ? ` ${c.problem}` : ""}`,
      keywords: t("wslConfig.file.keywords", "wsl wslconfig restart shutdown"),
      wide: true,
      render: () => (
        <span className="wsl-config-actions">
          {dirty ? (
            <>
              <Button size="sm" variant="quiet" onPress={() => setDraft(null)}>
                {t("wslConfig.file.undo", "Undo Changes")}
              </Button>
              <Button size="sm" variant="primary" isDisabled={locked} onPress={() => setReview(change)}>
                {t("wslConfig.file.review", "Review and Save…")}
              </Button>
            </>
          ) : (
            <Button size="sm" variant="quiet" icon={Power} onPress={() => setRestart(true)}>
              {t("wslConfig.file.restart", "Restart WSL…")}
            </Button>
          )}
          {review && (
            <ConfigReview
              change={review}
              onClose={() => setReview(null)}
              onSaved={(view) => {
                queryClient.setQueryData(CONFIG_KEY, view);
                void queryClient.invalidateQueries({ queryKey: BREAKDOWN_KEY });
                setDraft(null);
                setReview(null);
                notify(
                  {
                    tone: "ok",
                    title: t("wslConfig.saved.title", "Saved .wslconfig"),
                    description: t("wslConfig.saved.body", "It applies after WSL restarts."),
                    action: {
                      label: t("wslConfig.file.restart", "Restart WSL…"),
                      run: () => setRestart(true),
                      applies: stillShown,
                      gone: t("wslConfig.saved.restartGone", "Restart WSL… works only on the page you saved .wslconfig from. Open it again to restart WSL."),
                    },
                  },
                  "success",
                );
              }}
            />
          )}
          {restart && <RestartDialog onClose={() => setRestart(false)} />}
        </span>
      ),
    },
  ];
  return { rows, message: null, pending: false };
}

/** The rows with Settings' own markup, for a page that isn't Settings. */
export function WslConfigRows() {
  const t = useT();
  const { rows, message, pending } = useWslConfigRows();
  if (pending) return <SkeletonRows rows={2} label={t("wslConfig.loading", "Reading .wslconfig")} />;
  if (message) return <p className="subtle">{message}</p>;
  return (
    <div className="settings-rows wsl-config">
      {rows.map((row) => (
        <div key={row.id} className={row.wide ? "setting setting-wide" : "setting"}>
          <span className="setting-text">
            <span className="setting-label">
              <span>{row.label}</span>
            </span>
            {row.hint && <span className="setting-hint">{row.hint}</span>}
          </span>
          {row.render()}
        </div>
      ))}
    </div>
  );
}

/** The change as a diff of `.wslconfig`, then Save. */
function ConfigReview({ change, onClose, onSaved }: { change: ConfigChange; onClose: () => void; onSaved: (view: WslConfig) => void }) {
  const t = useT();
  const preview = useQuery({ queryKey: ["wsl-config-preview", change], queryFn: () => wsl.configPreview(change), staleTime: 0, gcTime: 0, retry: false });
  const [error, setError] = useState<string | null>(null);
  const save = useMutation({
    mutationFn: () => wsl.configSave(change, preview.data!.fingerprint),
    onSuccess: onSaved,
    onError: (e) => setError(toEngineError(e).message),
  });
  return (
    <ModalOverlay className="modal-overlay" isOpen onOpenChange={(open) => !open && !save.isPending && onClose()} isDismissable={!save.isPending}>
      <Modal className="modal modal-wide">
        <Dialog className="dialog wsl-config-review">
          {({ close }) => (
            <>
              <Heading slot="title" className="dialog-title">
                {t("wslConfig.review.title", "Save .wslconfig?")}
              </Heading>
              <DialogBody>
                {preview.isPending ? (
                  <SkeletonRows rows={3} label={t("wslConfig.review.loading", "Working out the change")} />
                ) : preview.error ? (
                  <p className="field-error" role="alert">
                    {toEngineError(preview.error).message}
                  </p>
                ) : preview.data ? (
                  <>
                    <p className="muted">
                      <T
                        id="wslConfig.review.lede"
                        message={{
                          creates: "Quayside creates {{path}} with them. It applies after WSL restarts.",
                          other: "Quayside changes only these lines of {{path}}, keeping every comment and setting it doesn't know. It applies after WSL restarts.",
                        }}
                        values={{
                          select: preview.data.creates ? "creates" : "other",
                          path: (
                            <span className="mono" translate="no">
                              {preview.data.path}
                            </span>
                          ),
                        }}
                      />
                    </p>
                    <DiffView file={preview.data.path} diff={preview.data.diff} />
                  </>
                ) : null}
                {error && (
                  <p className="field-error" role="alert">
                    {error}
                  </p>
                )}
              </DialogBody>
              <div className="dialog-actions">
                <Button autoFocus onPress={close} isDisabled={save.isPending}>
                  {t("wslConfig.cancel", "Cancel")}
                </Button>
                <Button variant="primary" isDisabled={!preview.data || preview.data.unchanged} isPending={save.isPending} onPress={() => save.mutate()}>
                  {t("wslConfig.review.save", "Save")}
                </Button>
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

/** Restart WSL: every distro that stops, said first; Quayside starts its own engines again. */
export function RestartDialog({ onClose }: { onClose: () => void }) {
  const t = useT();
  const plan = useQuery({ queryKey: ["wsl-restart-plan"], queryFn: wsl.restartPlan, staleTime: 0, gcTime: 0, retry: false });
  const queryClient = useQueryClient();
  const { active } = useEngine();
  const { runTask } = useActivity();
  const stops = plan.data?.stops ?? [];
  const restarting = stops.filter((s) => s.restarts).map((s) => s.name);
  const staying = stops.filter((s) => !s.restarts).map((s) => s.name);
  const go = (close: () => void) => {
    runTask(
      active?.kind ?? "docker",
      t("wslConfig.restart.action", "Restart WSL"),
      async (jobId, onOutput) => {
        try {
          await wsl.restart(jobId, onOutput);
        } finally {
          void queryClient.invalidateQueries({ queryKey: BREAKDOWN_KEY });
        }
      },
      { title: t("wslConfig.restart.done", "WSL restarted with .wslconfig's settings"), invalidate: [] },
    );
    close();
  };
  return (
    <ModalOverlay className="modal-overlay" isOpen onOpenChange={(open) => !open && onClose()} isDismissable>
      <Modal className="modal">
        <Dialog className="dialog wsl-restart" role="alertdialog">
          {({ close }) => (
            <>
              <Heading slot="title" className="dialog-title">
                {t("wslConfig.restart.title", "Restart WSL?")}
              </Heading>
              <DialogBody>
                {plan.isPending ? (
                  <SkeletonRows rows={2} label={t("wslConfig.restart.loading", "Finding what's running")} />
                ) : plan.error ? (
                  <p className="field-error" role="alert">
                    {toEngineError(plan.error).message}
                  </p>
                ) : stops.length === 0 ? (
                  <p>{t("wslConfig.restart.none", "No WSL distro is running, so nothing stops. WSL reads .wslconfig the next time one starts.")}</p>
                ) : (
                  <>
                    <p>
                      {t(
                        "wslConfig.restart.stops",
                        { one: "WSL shuts down, so {{names}} stops, with everything running in it.", other: "WSL shuts down, so {{names}} stop, with everything running in them." },
                        { count: stops.length, names: listText(stops.map((s) => s.name)) },
                      )}
                    </p>
                    {restarting.length > 0 && <p className="subtle">{t("wslConfig.restart.restarts", "Quayside starts {{names}} again after, with the new settings.", { names: listText(restarting) })}</p>}
                    {staying.length > 0 && (
                      <p className="subtle">
                        {t("wslConfig.restart.stays", { one: "{{names}} stays stopped until you start it.", other: "{{names}} stay stopped until you start them." }, { count: staying.length, names: listText(staying) })}
                      </p>
                    )}
                  </>
                )}
              </DialogBody>
              <div className="dialog-actions">
                <Button autoFocus onPress={close}>
                  {t("wslConfig.cancel", "Cancel")}
                </Button>
                <Button variant="danger" icon={Power} isDisabled={!plan.data} onPress={() => go(close)}>
                  {t("wslConfig.restart.action", "Restart WSL")}
                </Button>
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
