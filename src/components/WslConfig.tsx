import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Power } from "lucide-react";
import { useState } from "react";
import { Dialog, Heading, Modal, ModalOverlay } from "react-aria-components";
import { toEngineError } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { formatBytes } from "../lib/format";
import { BREAKDOWN_KEY, CONFIG_KEY, listText, onWindows, useWslConfig, wsl, type ConfigChange, type Reclaim, type WslConfig } from "../lib/wsldoctor";
import { Choice, NumberChoice } from "../settings/controls";
import type { SettingRow } from "../settings/types";
import { DiffView } from "./ai/DiffView";
import { Button, SkeletonRows, SwitchControl } from "./ui";

const GIB = 2 ** 30;

/** What `.wslconfig` asks for, as the rows show it. */
interface Draft {
  /** GB, or 0 for WSL's default. */
  memoryGb: number;
  /** null leaves it to WSL. */
  reclaim: Reclaim | null;
}

function fromConfig(c: WslConfig): Draft {
  return { memoryGb: c.memoryBytes ? Math.round(c.memoryBytes / GIB) : 0, reclaim: c.reclaimSet ? c.reclaim : null };
}

/** The change between what's saved and what the rows show; empty when they agree. */
export function changeOf(was: Draft, now: Draft): ConfigChange {
  const change: ConfigChange = {};
  if (was.memoryGb !== now.memoryGb) change.memoryBytes = now.memoryGb * GIB;
  if (was.reclaim !== now.reclaim) change.reclaim = now.reclaim ?? "default";
  return change;
}

/**
 * `.wslconfig`'s memory settings as Settings rows, for Settings > WSL memory and Storage's WSL
 * memory: WSL's memory limit, and whether and how it gives cached memory back. A change shows its
 * diff before it's written, and applies once WSL restarts, which the last row offers.
 */
export function useWslConfigRows(): { rows: SettingRow[]; message: string | null; pending: boolean } {
  const config = useWslConfig();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const [draft, setDraft] = useState<Draft | null>(null);
  const [review, setReview] = useState<ConfigChange | null>(null);
  const [restart, setRestart] = useState(false);
  const c = config.data;
  if (!onWindows) return { rows: [], message: null, pending: false };
  if (config.isPending) return { rows: [], message: null, pending: true };
  if (!c) return { rows: [], message: `Couldn't read .wslconfig: ${config.error ? toEngineError(config.error).message : "it isn't there"}`, pending: false };

  const saved = fromConfig(c);
  const shown = draft ?? saved;
  const change = changeOf(saved, shown);
  const dirty = Object.keys(change).length > 0;
  const hostGb = c.hostMemoryBytes ? Math.floor(c.hostMemoryBytes / GIB) : 64;
  const presets = [{ value: 0, label: "WSL's default" }, ...[4, 8, 16, 32].filter((g) => g < hostGb).map((g) => ({ value: g, label: `${g} GB` }))];
  const effective: Reclaim = shown.reclaim ?? "dropCache";
  const on = effective !== "disabled";
  const set = (next: Partial<Draft>) => setDraft({ ...shown, ...next });
  const locked = !!c.problem;

  const rows: SettingRow[] = [
    {
      id: "wsl-memory-limit",
      label: "Memory for WSL",
      hint: `The most every WSL distro together can use. WSL's default is half this PC's memory${c.hostMemoryBytes ? `, ${formatBytes(c.hostMemoryBytes / 2)}` : ""}.`,
      keywords: "wsl wslconfig .wslconfig memory limit vmmem ram",
      render: () => <NumberChoice label="Memory for WSL" value={shown.memoryGb} presets={presets} min={1} max={hostGb} unit="GB" onChange={(memoryGb) => set({ memoryGb })} />,
    },
    {
      id: "wsl-reclaim",
      label: "Give memory back to Windows",
      hint: `WSL hands back what its file cache holds once it's idle.${shown.reclaim == null ? " .wslconfig doesn't say, so WSL does it all at once, its default." : ""}`,
      keywords: "wsl autoMemoryReclaim reclaim cache memory vmmem give back gradual dropcache",
      render: () => (
        <SwitchControl
          label="Give memory back to Windows"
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
            label: "How WSL gives it back",
            hint: "Gradually keeps recently used files cached for longer.",
            keywords: "wsl autoMemoryReclaim gradual dropcache",
            render: () => (
              <Choice
                label="How WSL gives memory back"
                value={effective}
                options={[
                  { id: "gradual", label: "Gradually" },
                  { id: "dropCache", label: "All at once when idle" },
                ]}
                onChange={(reclaim: Reclaim) => set({ reclaim })}
              />
            ),
          },
        ]
      : []),
    {
      id: "wsl-config-file",
      label: dirty ? "Not saved yet" : ".wslconfig",
      hint: `Saved in ${c.path}. WSL reads it when it starts, so a change applies after WSL restarts, which stops every distro. WSL Containers has settings of its own and keeps running.${c.problem ? ` ${c.problem}` : ""}`,
      keywords: "wsl wslconfig restart shutdown",
      wide: true,
      render: () => (
        <span className="wsl-config-actions">
          {dirty ? (
            <>
              <Button size="sm" variant="quiet" onPress={() => setDraft(null)}>
                Undo Changes
              </Button>
              <Button size="sm" variant="primary" isDisabled={locked} onPress={() => setReview(change)}>
                Review and Save…
              </Button>
            </>
          ) : (
            <Button size="sm" variant="quiet" icon={Power} onPress={() => setRestart(true)}>
              Restart WSL…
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
                notify({ tone: "ok", title: "Saved .wslconfig", description: "It applies after WSL restarts.", action: { label: "Restart WSL…", run: () => setRestart(true) } }, "success");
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
  const { rows, message, pending } = useWslConfigRows();
  if (pending) return <SkeletonRows rows={2} label="Reading .wslconfig" />;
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
                Save .wslconfig?
              </Heading>
              <div className="dialog-body">
                {preview.isPending ? (
                  <SkeletonRows rows={3} label="Working out the change" />
                ) : preview.error ? (
                  <p className="field-error" role="alert">
                    {toEngineError(preview.error).message}
                  </p>
                ) : preview.data ? (
                  <>
                    <p className="muted">
                      {preview.data.creates ? "Quayside creates " : "Quayside changes only these lines of "}
                      <span className="mono" translate="no">
                        {preview.data.path}
                      </span>
                      {preview.data.creates ? " with them." : ", keeping every comment and setting it doesn't know."} It applies after WSL restarts.
                    </p>
                    <DiffView file={preview.data.path} diff={preview.data.diff} />
                  </>
                ) : null}
                {error && (
                  <p className="field-error" role="alert">
                    {error}
                  </p>
                )}
              </div>
              <div className="dialog-actions">
                <Button autoFocus onPress={close} isDisabled={save.isPending}>
                  Cancel
                </Button>
                <Button variant="primary" isDisabled={!preview.data || preview.data.unchanged} isPending={save.isPending} onPress={() => save.mutate()}>
                  Save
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
      "Restart WSL",
      async (jobId, onOutput) => {
        try {
          await wsl.restart(jobId, onOutput);
        } finally {
          void queryClient.invalidateQueries({ queryKey: BREAKDOWN_KEY });
        }
      },
      { title: "WSL restarted with .wslconfig's settings", invalidate: [] },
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
                Restart WSL?
              </Heading>
              <div className="dialog-body">
                {plan.isPending ? (
                  <SkeletonRows rows={2} label="Finding what's running" />
                ) : plan.error ? (
                  <p className="field-error" role="alert">
                    {toEngineError(plan.error).message}
                  </p>
                ) : stops.length === 0 ? (
                  <p>No WSL distro is running, so nothing stops. WSL reads .wslconfig the next time one starts.</p>
                ) : (
                  <>
                    <p>
                      WSL shuts down, so {listText(stops.map((s) => s.name))} {stops.length === 1 ? "stops" : "stop"}, with everything running in {stops.length === 1 ? "it" : "them"}.
                    </p>
                    {restarting.length > 0 && <p className="subtle">Quayside starts {listText(restarting)} again after, with the new settings.</p>}
                    {staying.length > 0 && (
                      <p className="subtle">
                        {listText(staying)} {staying.length === 1 ? "stays" : "stay"} stopped until you start {staying.length === 1 ? "it" : "them"}.
                      </p>
                    )}
                  </>
                )}
              </div>
              <div className="dialog-actions">
                <Button autoFocus onPress={close}>
                  Cancel
                </Button>
                <Button variant="danger" icon={Power} isDisabled={!plan.data} onPress={() => go(close)}>
                  Restart WSL
                </Button>
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
