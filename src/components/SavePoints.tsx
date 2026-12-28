import { useQuery, useQueryClient } from "@tanstack/react-query";
import { open } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import {
  ArchiveRestore,
  Ban,
  Bookmark,
  CalendarClock,
  Check,
  CircleArrowUp,
  CircleCheck,
  CircleX,
  Cloud,
  Copy,
  DatabaseBackup,
  Ellipsis,
  Folder,
  FolderOpen,
  History,
  Import,
  Info,
  KeyRound,
  Lock,
  Play,
  RefreshCcw,
  RotateCcw,
  ScanSearch,
  Sparkles,
  Trash,
  TriangleExclamationPoint,
} from "lucide-react";
import { useEffect, useMemo, useState, type ReactNode } from "react";
import { Button as AriaButton, Checkbox, Dialog, FieldError, Heading, Input, Label, Link, Modal, ModalOverlay, Radio, RadioGroup, Text, TextField } from "react-aria-components";
import { useSearchParams } from "react-router";
import { engineNames, supportOf, type EngineErrorPayload, type EngineKind, type VolumeUser } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind, useEngine } from "../lib/engine";
import { formatBytes, formatDateTime, formatRelative, pluralize } from "../lib/format";
import { credentialStore } from "../lib/platform";
import {
  destinationText,
  everyText,
  holdText,
  isAutomatic,
  runLamp,
  savePoints,
  transferText,
  triggerText,
  useBackupKeys,
  useBackups,
  useSavePoints,
  useSavePointSettings,
  useSchedules,
  type Backup,
  type BackupFrom,
  type Encrypt,
  type Every,
  type Hold,
  type ImportInto,
  type Inspected,
  type RestoreTarget,
  type SavePoint,
  type Schedule,
  type Transfer,
  type Trigger,
} from "../lib/savepoints";
import { useUi } from "../lib/ui";
import { Lamp } from "./status";
import { ActionMenu, Banner, Button, ButtonGroup, EmptyState, FormDialog, IconButton, Segmented, SkeletonRows } from "./ui";

const namePattern = /^[a-zA-Z0-9][a-zA-Z0-9_.-]*$/;
const seconds = (ms: number) => Math.round(ms / 1000);
/** "WSL Containers'", "Podman's". */
const owners = (name: string) => (name.endsWith("s") ? `${name}'` : `${name}'s`);

/** Progress lines for Activity: one per step, the latest replacing the one before. */
function progressLines(onOutput: (line: string) => void) {
  let last = "";
  return (p: Transfer) => {
    const line = transferText(p);
    if (line !== last) onOutput((last = line));
  };
}

function TriggerIcon({ trigger }: { trigger: Trigger }) {
  const Icon = {
    manual: Bookmark,
    applyChanges: RefreshCcw,
    imageUpdate: CircleArrowUp,
    agent: Sparkles,
    restore: RotateCcw,
    import: Import,
    found: ScanSearch,
  }[trigger.kind];
  return <Icon size={16} />;
}

function Choice({ value, title, children, why }: { value: string; title: string; children: ReactNode; why?: string }) {
  return (
    <Radio value={value} isDisabled={!!why} className="sp-choice">
      <span className="sp-choice-mark" aria-hidden="true" />
      <span className="sp-choice-body">
        <span className="sp-choice-name">{title}</span>
        <span>{children}</span>
        {why && (
          <span className="sp-choice-why">
            <Ban size={14} aria-hidden="true" />
            {why}
          </span>
        )}
      </span>
    </Radio>
  );
}

function Tick({ isSelected, onChange, children, hint, isDisabled }: { isSelected: boolean; onChange: (v: boolean) => void; children: ReactNode; hint?: string; isDisabled?: boolean }) {
  return (
    <Checkbox className="checkbox sp-tick" isSelected={isSelected} onChange={onChange} isDisabled={isDisabled}>
      {({ isSelected: on }) => (
        <>
          <span className="checkbox-box" aria-hidden="true">
            {on && <Check size={12} strokeWidth={3} />}
          </span>
          <span className="sp-tick-text">
            <span>{children}</span>
            {hint && <span className="subtle">{hint}</span>}
          </span>
        </>
      )}
    </Checkbox>
  );
}

function names(list: string[]): string {
  if (list.length <= 2) return list.join(" and ");
  return `${list.slice(0, -1).join(", ")} and ${list.at(-1)}`;
}

/** How to hold the containers using what's copied, with Pause turned off where the engine can't. */
function HoldChoice({ value, onChange, running, what }: { value: Hold; onChange: (h: Hold) => void; running: string[]; what: string }) {
  const { activeInfo } = useEngine();
  const pause = supportOf(activeInfo, "containers.pause");
  const noPause = pause?.support === "unsupported" ? pause.reason : undefined;
  if (running.length === 0) {
    return <p className="subtle sp-note">No container using {what} is running, so nothing stops while it's copied.</p>;
  }
  return (
    <RadioGroup className="sp-choices" aria-label="While it copies" value={value} onChange={(v) => onChange(v as Hold)}>
      <Choice value="stopped" title="Stop while copying">
        {names(running)} {running.length === 1 ? "stops" : "stop"}, and {running.length === 1 ? "starts" : "start"} again once the copy is done. The safest copy of a database.
      </Choice>
      <Choice value="paused" title="Pause while copying" why={noPause}>
        Processes freeze for the seconds the copy takes, and nothing restarts.
      </Choice>
      <Choice value="running" title="Keep running">
        Nothing waits, but a file written mid-copy may come out half old, half new.
      </Choice>
    </RadioGroup>
  );
}

// ───────────── Taking ─────────────

function TakeDialog({ volume, users, isOpen, onClose }: { volume: string; users: VolumeUser[]; isOpen: boolean; onClose: () => void }) {
  const engine = useActiveKind();
  const { runTask } = useActivity();
  const running = users.filter((u) => u.running).map((u) => u.name);
  const [hold, setHold] = useState<Hold>("stopped");
  const [note, setNote] = useState("");
  useEffect(() => {
    if (isOpen) {
      setHold("stopped");
      setNote("");
    }
  }, [isOpen]);
  return (
    <FormDialog
      isOpen={isOpen}
      onOpenChange={(o) => !o && onClose()}
      title="Take a Save Point"
      submitLabel="Take Save Point"
      onSubmit={() => {
        runTask(engine, `Take a save point of ${volume}`, (id, onOutput) => savePoints.take(engine, volume, running.length ? hold : "running", note.trim() || null, id, onOutput).then(() => undefined), {
          title: `Took a save point of ${volume}`,
          action: { label: "View Save Points", href: `/volumes/${encodeURIComponent(volume)}?tab=savepoints` },
          invalidate: ["savepoints", "containers"],
        });
        return true;
      }}
    >
      <p className="muted sp-lead">
        Copies everything in <span className="mono">{volume}</span> into a save point on {owners(engineNames[engine])} disk, keeping owners, permissions and links.
      </p>
      <HoldChoice value={hold} onChange={setHold} running={running} what={volume} />
      <TextField className="field" value={note} onChange={setNote} name="savepoint-note" maxLength={200}>
        <Label className="field-label">Note</Label>
        <Input className="input" placeholder="Before the orders migration" autoComplete="off" />
        <Text slot="description" className="field-description">
          Optional. Shown with the save point, so you know which one to restore.
        </Text>
      </TextField>
    </FormDialog>
  );
}

// ───────────── Restoring ─────────────

export function RestoreDialog({ target, onClose }: { target: RestoreTarget | null; onClose: () => void }) {
  const engine = useActiveKind();
  const { runTask } = useActivity();
  const [keep, setKeep] = useState(true);
  useEffect(() => setKeep(true), [target]);
  const plan = useQuery({
    queryKey: [engine, "savepoints", "plan", target],
    queryFn: () => savePoints.restorePlan(engine, target!),
    enabled: !!target,
    staleTime: 0,
    retry: false,
  });
  const points = plan.data?.savePoints ?? [];
  const volumes = points.map((p) => p.volume);
  const first = points[0];
  const title = !first ? "Restore a save point?" : volumes.length === 1 ? `Restore ${volumes[0]}?` : `Restore ${pluralize(volumes.length, "volume")}?`;
  const restore = () => {
    if (!target || !first) return;
    const label = names(volumes);
    runTask(engine, `Restore ${label}`, (id, onOutput) => savePoints.restore(engine, target, keep, id, onOutput).then(() => undefined), {
      title: `Restored ${label}`,
      action: { label: "View Volume", href: `/volumes/${encodeURIComponent(volumes[0])}?tab=files` },
      invalidate: ["savepoints", "volumes", "containers", "files"],
    });
    onClose();
  };
  return (
    <ModalOverlay className="modal-overlay" isOpen={target !== null} onOpenChange={(o) => !o && onClose()} isDismissable>
      <Modal className="modal">
        <Dialog className="dialog" role="alertdialog">
          {({ close }) => (
            <>
              <Heading slot="title" className="dialog-title">
                {title}
              </Heading>
              <div className="dialog-body sp-restore">
                {plan.isPending ? (
                  <SkeletonRows rows={2} label="Checking what the restore replaces" />
                ) : plan.error ? (
                  <Banner tone="danger" icon={TriangleExclamationPoint} title="This save point can't be restored">
                    {(plan.error as unknown as EngineErrorPayload).message}
                  </Banner>
                ) : (
                  <>
                    <p>
                      Everything in {names(volumes.map((v) => v))} now is replaced with {volumes.length === 1 ? "the save point's" : "their save points'"}{" "}
                      {formatBytes(points.reduce((sum, p) => sum + (p.sizeBytes ?? 0), 0))}, taken {formatDateTime(seconds(first.createdMs))}
                      {first.trigger.kind !== "manual" && first.trigger.kind !== "found" ? ` (${triggerText(first.trigger).toLowerCase()})` : ""}.
                    </p>
                    {plan.data.missing.length > 0 && (
                      <p className="sp-restore-line">
                        <Info size={16} aria-hidden="true" />
                        {names(plan.data.missing)} {plan.data.missing.length === 1 ? "is" : "are"} gone, so Quayside makes {plan.data.missing.length === 1 ? "it" : "them"} again.
                      </p>
                    )}
                    {plan.data.stops.length > 0 && (
                      <p className="sp-restore-line">
                        <Info size={16} aria-hidden="true" />
                        {names(plan.data.stops)} {plan.data.stops.length === 1 ? "stops" : "stop"} while the data is copied, and {plan.data.stops.length === 1 ? "starts" : "start"} again after.
                      </p>
                    )}
                    <Tick isSelected={keep} onChange={setKeep} hint="So this restore can be undone. Takes room on the engine's disk.">
                      Keep a save point of what's there now
                    </Tick>
                  </>
                )}
              </div>
              <div className="dialog-actions">
                <Button autoFocus onPress={close}>
                  Cancel
                </Button>
                <Button variant="danger" icon={ArchiveRestore} isDisabled={!first} onPress={restore}>
                  Restore
                </Button>
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

// ───────────── The Save Points tab ─────────────

function SavePointRow({ point, mates, onRestore }: { point: SavePoint; mates: SavePoint[]; onRestore: (t: RestoreTarget) => void }) {
  const engine = useActiveKind();
  const { confirm } = useUi();
  const { notify } = useActivity();
  const queryClient = useQueryClient();
  const restoreTarget: RestoreTarget = mates.length > 0 && point.group ? { kind: "group", group: point.group } : { kind: "one", id: point.id };
  const remove = async () => {
    const ok = await confirm({
      title: `Delete this save point of ${point.volume}?`,
      body: `The copy taken ${formatDateTime(seconds(point.createdMs))}${point.sizeBytes ? ` (${formatBytes(point.sizeBytes)})` : ""} is deleted, and the room it took is freed. ${point.volume} itself stays as it is.`,
      confirmLabel: "Delete Save Point",
    });
    if (!ok) return;
    try {
      await savePoints.remove(engine, [point.id]);
      notify({ tone: "ok", title: "Deleted the save point" }, "success");
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't delete the save point", description: (e as EngineErrorPayload).message }, "failure");
    }
    void queryClient.invalidateQueries({ queryKey: [engine, "savepoints"] });
  };
  return (
    <li className="storage-row sp-row" data-automatic={isAutomatic(point.trigger) || undefined}>
      <span className="fact-icon" aria-hidden="true">
        <TriggerIcon trigger={point.trigger} />
      </span>
      <span className="storage-row-text">
        <span className="storage-row-title" title={formatDateTime(seconds(point.createdMs))}>
          {formatRelative(seconds(point.createdMs))}
          {point.restoredMs && <span className="tag">Restored {formatRelative(seconds(point.restoredMs))}</span>}
        </span>
        <span className="subtle">
          {triggerText(point.trigger)}
          {point.held.length > 0 && ` · ${holdText[point.hold]}`}
        </span>
        {point.note && <span className="sp-row-note">{point.note}</span>}
        {mates.length > 0 && (
          <span className="subtle">
            Taken with <span className="mono">{names(mates.map((m) => m.volume))}</span>, and restored together
          </span>
        )}
        {point.xattrFiles > 0 && (
          <span className="sp-row-warn">
            <TriangleExclamationPoint size={14} aria-hidden="true" />
            {pluralize(point.xattrFiles, "file")} had extended attributes the copy doesn't keep
          </span>
        )}
      </span>
      <span className="storage-row-size num">
        {point.sizeBytes != null ? formatBytes(point.sizeBytes) : "Not measured"}
        {point.tookMs > 0 && <span className="storage-row-reclaim">Copied in {(point.tookMs / 1000).toFixed(1)} s</span>}
      </span>
      <span className="sp-row-actions">
        <Button size="sm" icon={ArchiveRestore} onPress={() => onRestore(restoreTarget)}>
          Restore…
        </Button>
        <ActionMenu
          label={`Actions for the save point of ${point.volume} from ${formatDateTime(seconds(point.createdMs))}`}
          actions={[
            { id: "restore", label: "Restore…", icon: ArchiveRestore },
            { id: "copy", label: "Copy Name", icon: Copy },
            { id: "delete", label: "Delete…", icon: Trash, danger: true, separatorBefore: true },
          ]}
          onAction={async (id) => {
            if (id === "restore") onRestore(restoreTarget);
            if (id === "copy") {
              await navigator.clipboard.writeText(point.id);
              notify({ tone: "ok", title: "Copied the save point's name" }, "info");
            }
            if (id === "delete") await remove();
          }}
          trigger={
            <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={`More actions for the save point from ${formatDateTime(seconds(point.createdMs))}`}>
              <Ellipsis size={16} aria-hidden="true" />
            </AriaButton>
          }
        />
      </span>
    </li>
  );
}

/** A volume's save points: take one, restore one, delete one. */
export function SavePointsTab({ volume, users, taking, onTaking }: { volume: string; users: VolumeUser[]; taking: boolean; onTaking: (open: boolean) => void }) {
  const engine = useActiveKind();
  const all = useSavePoints(engine);
  const [params, setParams] = useSearchParams();
  const [target, setTarget] = useState<RestoreTarget | null>(null);
  // A toast's Restore… arrives as ?restore=<id> (or a group with &group=1).
  useEffect(() => {
    const id = params.get("restore");
    if (!id) return;
    setTarget(params.get("group") ? { kind: "group", group: id } : { kind: "one", id });
    setParams(
      (p) => {
        p.delete("restore");
        p.delete("group");
        return p;
      },
      { replace: true },
    );
  }, [params, setParams]);
  const mine = useMemo(() => (all.data?.savePoints ?? []).filter((p) => p.volume === volume), [all.data, volume]);
  const current = useSavePointSettings();
  const settings = current.data ?? all.data?.settings;
  const total = mine.reduce((sum, p) => sum + (p.sizeBytes ?? 0), 0);

  return (
    <div className="sp-tab">
      {all.isPending ? (
        <SkeletonRows rows={3} label="Loading save points" />
      ) : all.error ? (
        <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't list save points" actions={<Button size="sm" onPress={() => void all.refetch()}>Try Again</Button>}>
          {(all.error as unknown as EngineErrorPayload).message}
        </Banner>
      ) : mine.length === 0 ? (
        <EmptyState
          title="No save points yet"
          actions={
            <Button variant="primary" icon={Bookmark} onPress={() => onTaking(true)}>
              Take Save Point…
            </Button>
          }
        >
          A save point is a copy of {volume} kept on {owners(engineNames[engine])} disk, taken in seconds and restored in place.
          {settings?.automatic ? " Quayside takes one on its own before Apply Changes, an image update or an agent recreates a container that uses it." : ""}
        </EmptyState>
      ) : (
        <>
          <div className="sp-summary">
            <span className="num">
              {pluralize(mine.length, "save point")} · {formatBytes(total)}
            </span>
            <span className="subtle">All save points on {engineNames[engine]} take {formatBytes(all.data?.usedBytes ?? 0)}.</span>
          </div>
          <ul className="storage-rows sp-rows" aria-label={`Save points of ${volume}`}>
            {mine.map((p) => (
              <SavePointRow
                key={p.id}
                point={p}
                mates={p.group ? (all.data?.savePoints ?? []).filter((o) => o.group === p.group && o.id !== p.id) : []}
                onRestore={setTarget}
              />
            ))}
          </ul>
        </>
      )}
      {settings && (
        <p className="sp-foot">
          <Info size={14} aria-hidden="true" />
          <span>
            {settings.automatic
              ? `Automatic save points are on: Quayside keeps the newest ${settings.keep} for each volume, skips volumes over ${formatBytes(settings.maxVolumeBytes)} and stops at ${formatBytes(settings.maxTotalBytes)} in all.`
              : "Automatic save points are off, so only the ones you take are kept."}{" "}
            <Link className="link" href="/settings?section=save-points">
              Change in Settings
            </Link>
          </span>
        </p>
      )}
      <TakeDialog volume={volume} users={users} isOpen={taking} onClose={() => onTaking(false)} />
      <RestoreDialog target={target} onClose={() => setTarget(null)} />
    </div>
  );
}

// ───────────── Backing up ─────────────

function PathField({ label, value, onChange, error, description, placeholder, onChoose, chooseLabel }: {
  label: string;
  value: string;
  onChange: (v: string) => void;
  error: string | null;
  description: string;
  placeholder: string;
  onChoose: () => void;
  chooseLabel: string;
}) {
  return (
    <TextField className="field" value={value} onChange={onChange} isInvalid={!!error} name={label.toLowerCase().replace(/\s+/g, "-")}>
      <Label className="field-label">{label}</Label>
      <div className="sp-path">
        <Input className="input mono" placeholder={placeholder} spellCheck={false} autoComplete="off" />
        <Button icon={FolderOpen} onPress={onChoose}>
          {chooseLabel}
        </Button>
      </div>
      <Text slot="description" className="field-description">
        {description}
      </Text>
      <FieldError className="field-error">{error}</FieldError>
    </TextField>
  );
}

/** Encryption for a backup or schedule: a passphrase kept for this volume, or a new one. */
function EncryptFields({ volume, on, setOn, use, setUse, pass, setPass, again, setAgain, remember, setRemember, error, rememberForced }: {
  volume: string;
  on: boolean;
  setOn: (v: boolean) => void;
  use: "saved" | "new";
  setUse: (v: "saved" | "new") => void;
  pass: string;
  setPass: (v: string) => void;
  again: string;
  setAgain: (v: string) => void;
  remember: boolean;
  setRemember: (v: boolean) => void;
  error: string | null;
  rememberForced?: boolean;
}) {
  const keys = useBackupKeys();
  const saved = (keys.data ?? []).some((k) => k.volume === volume);
  return (
    <div className="sp-encrypt">
      <Tick isSelected={on} onChange={setOn} hint="With age, so the archive can't be read without the passphrase.">
        Encrypt with a passphrase
      </Tick>
      {on && (
        <div className="sp-encrypt-fields">
          {saved && (
            <RadioGroup className="sp-choices" aria-label="Which passphrase" value={use} onChange={(v) => setUse(v as "saved" | "new")}>
              <Choice value="saved" title={`The passphrase kept for ${volume}`}>
                From {credentialStore}.
              </Choice>
              <Choice value="new" title="A new passphrase">
                Backups made with the old one still need it.
              </Choice>
            </RadioGroup>
          )}
          {(!saved || use === "new") && (
            <>
              <div className="sp-pair">
                <TextField className="field" type="password" value={pass} onChange={setPass} isInvalid={!!error} name="backup-passphrase">
                  <Label className="field-label">Passphrase</Label>
                  <Input className="input" autoComplete="new-password" />
                  <FieldError className="field-error">{error}</FieldError>
                </TextField>
                <TextField className="field" type="password" value={again} onChange={setAgain} name="backup-passphrase-again">
                  <Label className="field-label">Again</Label>
                  <Input className="input" autoComplete="new-password" />
                </TextField>
              </div>
              {rememberForced ? (
                <p className="subtle sp-note">
                  <KeyRound size={14} aria-hidden="true" /> Kept in {credentialStore}, so the schedule can use it. Keep a copy somewhere safe too: without it, these backups can't be read.
                </p>
              ) : (
                <Tick isSelected={remember} onChange={setRemember} hint="Restores on this PC won't ask for it. Keep a copy somewhere safe too: without it, the backup can't be read.">
                  Keep it in {credentialStore}
                </Tick>
              )}
            </>
          )}
        </div>
      )}
    </div>
  );
}

function passphraseProblem(on: boolean, use: "saved" | "new", saved: boolean, pass: string, again: string): string | null {
  if (!on || (saved && use === "saved")) return null;
  if (pass.length < 8) return "Use at least 8 characters.";
  if (pass !== again) return "The passphrases don't match.";
  return null;
}

function useEncryptState() {
  const [on, setOn] = useState(false);
  const [use, setUse] = useState<"saved" | "new">("saved");
  const [pass, setPassValue] = useState("");
  const [again, setAgainValue] = useState("");
  const [remember, setRemember] = useState(true);
  // An invalid field blocks the form's submit, so typing clears the error it showed.
  const [error, setError] = useState<string | null>(null);
  const setPass = (v: string) => (setPassValue(v), setError(null));
  const setAgain = (v: string) => (setAgainValue(v), setError(null));
  const reset = () => (setOn(false), setUse("saved"), setPassValue(""), setAgainValue(""), setRemember(true), setError(null));
  return { on, setOn, use, setUse, pass, setPass, again, setAgain, remember, setRemember, error, setError, reset };
}

type Dest = "folder" | "registry";

function BackUpDialog({ volume, users, isOpen, onClose }: { volume: string; users: VolumeUser[]; isOpen: boolean; onClose: () => void }) {
  const engine = useActiveKind();
  const { runTask } = useActivity();
  const keys = useBackupKeys();
  const saved = (keys.data ?? []).some((k) => k.volume === volume);
  const running = users.filter((u) => u.running).map((u) => u.name);
  const [dest, setDest] = useState<Dest>("folder");
  const [folder, setFolder] = useState("");
  const [reference, setReference] = useState("");
  const [stop, setStop] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [check, setCheck] = useState<{ ok: boolean; text: string } | null>(null);
  const [checking, setChecking] = useState(false);
  const enc = useEncryptState();
  useEffect(() => {
    if (!isOpen) return;
    setDest("folder");
    setReference("");
    setStop(false);
    setError(null);
    setCheck(null);
    enc.reset();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isOpen]);
  const choose = async () => {
    const picked = await open({ directory: true, title: `Back up ${volume} to…` });
    if (typeof picked === "string") (setFolder(picked), setError(null));
  };
  const probe = async () => {
    setChecking(true);
    try {
      setCheck({ ok: true, text: await savePoints.probe(reference.trim(), volume) });
    } catch (e) {
      setCheck({ ok: false, text: (e as EngineErrorPayload).message });
    } finally {
      setChecking(false);
    }
  };
  return (
    <FormDialog
      isOpen={isOpen}
      onOpenChange={(o) => !o && onClose()}
      title="Back Up a Volume"
      submitLabel="Back Up"
      onSubmit={() => {
        const where = dest === "folder" ? folder.trim() : reference.trim();
        const problem = !where ? (dest === "folder" ? "Choose a folder to back up to." : "Enter a registry repository, like ghcr.io/you/backups.") : null;
        const pp = passphraseProblem(enc.on, enc.use, saved, enc.pass, enc.again);
        setError(problem);
        enc.setError(pp);
        if (problem || pp) return false;
        const encrypt: Encrypt | null = !enc.on ? null : saved && enc.use === "saved" ? { remember: true } : { passphrase: enc.pass, remember: enc.remember };
        const to = dest === "folder" ? ({ kind: "folder", folder: where } as const) : ({ kind: "registry", reference: where } as const);
        let file: string | null = null;
        runTask(
          engine,
          `Back up ${volume}`,
          (id, onOutput) =>
            savePoints.backup(engine, volume, to, encrypt, stop && running.length > 0, id, progressLines(onOutput)).then((b) => {
              file = b.destination.kind === "folder" ? b.destination.file : null;
            }),
          {
            title: dest === "folder" ? `Backed up ${volume}` : `Backed up ${volume} to ${where.split("/")[0]}`,
            action: dest === "folder" ? { label: "Show in Folder", run: () => file && void revealItemInDir(file) } : { label: "View Backups", href: `/volumes/${encodeURIComponent(volume)}?tab=backups` },
            invalidate: ["backups"],
          },
        );
        return true;
      }}
    >
      <p className="muted sp-lead">
        Writes everything in <span className="mono">{volume}</span> as a compressed archive, read by a short-lived helper so the volume never leaves {engineNames[engine]} half copied.
      </p>
      <Segmented<Dest>
        label="Back up to"
        value={dest}
        onChange={(d) => (setDest(d), setError(null))}
        options={[
          { id: "folder", label: "A folder" },
          { id: "registry", label: "A registry" },
        ]}
      />
      {dest === "folder" ? (
        <PathField
          label="Folder"
          value={folder}
          onChange={(v) => (setFolder(v), setError(null))}
          error={error}
          placeholder="D:\Backups"
          description="The archive (.tar.zst) and a manifest with its checksum go here."
          onChoose={() => void choose()}
          chooseLabel="Choose…"
        />
      ) : (
        <div className="sp-registry">
          <TextField className="field" value={reference} onChange={(v) => (setReference(v), setError(null), setCheck(null))} isInvalid={!!error} name="backup-reference">
            <Label className="field-label">Repository</Label>
            <Input className="input mono" placeholder="ghcr.io/you/backups" spellCheck={false} autoComplete="off" />
            <Text slot="description" className="field-description">
              Sent as an OCI artifact. Without a tag, Quayside tags it with the volume's name and the time. It signs in the way pulls do.
            </Text>
            <FieldError className="field-error">{error}</FieldError>
          </TextField>
          <div className="sp-check">
            <Button size="sm" isPending={checking} isDisabled={!reference.trim()} onPress={() => void probe()}>
              Check Access
            </Button>
            {check && (
              <span className="sp-check-result" role="status">
                <Lamp spec={check.ok ? { tone: "ok", label: "Can write", icon: CircleCheck } : { tone: "danger", label: "Can't write", icon: CircleX }} hideLabel />
                {check.text}
              </span>
            )}
          </div>
        </div>
      )}
      <EncryptFields volume={volume} {...enc} />
      {running.length > 0 && (
        <Tick isSelected={stop} onChange={setStop} hint="For a database, so the archive holds a consistent copy. They start again once it's read.">
          Stop {names(running)} while it's read
        </Tick>
      )}
    </FormDialog>
  );
}

// ───────────── Importing ─────────────

function useDebounced<T>(value: T, ms: number): T {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const t = window.setTimeout(() => setSettled(value), ms);
    return () => window.clearTimeout(t);
  }, [value, ms]);
  return settled;
}

function FoundPlate({ found }: { found: Inspected }) {
  const created = found.kind === "file" ? (found.manifest ? formatDateTime(seconds(found.manifest.createdMs)) : null) : found.created ? new Date(found.created).toLocaleString() : null;
  return (
    <div className="sp-found">
      <span className="fact-icon" aria-hidden="true">
        {found.kind === "file" ? <Folder size={16} /> : <Cloud size={16} />}
      </span>
      <span className="storage-row-text">
        <span className="storage-row-title">{found.volume ? <span className="mono">{found.volume}</span> : "A volume backup"}</span>
        <span className="subtle">
          {[
            created && `Taken ${created}`,
            formatBytes(found.bytes),
            found.kind === "file" && found.format === "tar" ? "A plain tar archive, as Export writes" : null,
            found.kind === "file" && found.manifest ? "Checksum in its manifest" : null,
          ]
            .filter(Boolean)
            .join(" · ")}
        </span>
        {found.encrypted && (
          <span className="subtle sp-lock">
            <Lock size={14} aria-hidden="true" />
            {found.keyKnown ? `Encrypted. Its passphrase is in ${credentialStore}.` : "Encrypted. Enter its passphrase to read it."}
          </span>
        )}
      </span>
    </div>
  );
}

export interface ImportStart {
  from: BackupFrom;
}

function ImportDialog({ volume, start, isOpen, onClose }: { volume: string | null; start: ImportStart | null; isOpen: boolean; onClose: () => void }) {
  const engine = useActiveKind();
  const { runTask } = useActivity();
  const [source, setSource] = useState<"file" | "registry">("file");
  const [path, setPath] = useState("");
  const [reference, setReference] = useState("");
  const [into, setInto] = useState<"new" | "replace">("new");
  const [name, setName] = useState("");
  const [keep, setKeep] = useState(true);
  const [pass, setPass] = useState("");
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!isOpen) return;
    const from = start?.from;
    setSource(from?.kind ?? "file");
    setPath(from?.kind === "file" ? from.path : "");
    setReference(from?.kind === "registry" ? from.reference : "");
    setInto(start && volume ? "replace" : "new");
    setName("");
    setKeep(true);
    setPass("");
    setError(null);
  }, [isOpen, start, volume]);
  const where = useDebounced(source === "file" ? path.trim() : reference.trim(), 400);
  const from: BackupFrom | null = !where ? null : source === "file" ? { kind: "file", path: where } : { kind: "registry", reference: where };
  const found = useQuery({ queryKey: ["backup-inspect", from], queryFn: () => savePoints.inspect(from!), enabled: isOpen && !!from, retry: false, staleTime: 30_000 });
  const suggested = found.data?.volume ? `${found.data.volume}-restored` : "";
  const choose = async () => {
    const picked = await open({ title: "Import a backup", filters: [{ name: "Volume backups", extensions: ["zst", "age", "tar", "json"] }] });
    if (typeof picked === "string") setPath(picked);
  };
  const needsPass = !!found.data?.encrypted && !found.data.keyKnown;
  return (
    <FormDialog
      isOpen={isOpen}
      onOpenChange={(o) => !o && onClose()}
      title="Import a Backup"
      submitLabel="Import"
      onSubmit={() => {
        const target = into === "replace" && volume ? volume : (name.trim() || suggested);
        const problem = !from
          ? source === "file"
            ? "Choose a backup file."
            : "Enter the backup's reference."
          : found.error
            ? (found.error as unknown as EngineErrorPayload).message
            : !found.data
              ? "Quayside is still reading the backup."
              : into === "new" && !namePattern.test(target)
                ? "Start the name with a letter or number, then use letters, numbers, _ . or -."
                : needsPass && pass.length === 0
                  ? "Enter the backup's passphrase."
                  : null;
        setError(problem);
        if (problem || !from) return false;
        const intoTarget: ImportInto = into === "replace" && volume ? { kind: "replace", volume, keep } : { kind: "new", name: target };
        runTask(engine, `Import into ${target}`, (id, onOutput) => savePoints.importBackup(engine, from, intoTarget, pass || null, id, progressLines(onOutput)).then(() => undefined), {
          title: `Imported the backup into ${target}`,
          action: { label: "View Volume", href: `/volumes/${encodeURIComponent(target)}` },
          invalidate: ["volumes", "savepoints", "files"],
        });
        return true;
      }}
    >
      <Segmented<"file" | "registry">
        label="Import from"
        value={source}
        onChange={(s) => (setSource(s), setError(null))}
        options={[
          { id: "file", label: "A file" },
          { id: "registry", label: "A registry" },
        ]}
      />
      {source === "file" ? (
        <PathField
          label="Backup file"
          value={path}
          onChange={(v) => (setPath(v), setError(null))}
          error={null}
          placeholder="D:\Backups\shop_pgdata-20261228-120000.tar.zst"
          description="A .tar.zst or .tar.zst.age from Back Up, its .json manifest, or a .tar from Export."
          onChoose={() => void choose()}
          chooseLabel="Choose…"
        />
      ) : (
        <TextField className="field" value={reference} onChange={(v) => (setReference(v), setError(null))} name="import-reference">
          <Label className="field-label">Reference</Label>
          <Input className="input mono" placeholder="ghcr.io/you/backups:shop_pgdata-20261228-120000" spellCheck={false} autoComplete="off" />
          <Text slot="description" className="field-description">
            A backup Quayside sent to a registry. Its digest is checked as it's read.
          </Text>
        </TextField>
      )}
      {from && (found.isPending ? (
        <SkeletonRows rows={1} label="Reading the backup" />
      ) : found.error ? (
        <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't read that backup">
          {(found.error as unknown as EngineErrorPayload).message}
        </Banner>
      ) : found.data ? (
        <FoundPlate found={found.data} />
      ) : null)}
      {needsPass && (
        <TextField className="field" type="password" value={pass} onChange={setPass} name="import-passphrase">
          <Label className="field-label">Passphrase</Label>
          <Input className="input" autoComplete="off" />
        </TextField>
      )}
      <RadioGroup className="sp-choices" aria-label="Import into" value={into} onChange={(v) => setInto(v as "new" | "replace")}>
        <Choice value="new" title="A new volume">
          <TextField className="field sp-inline-field" value={name} onChange={setName} aria-label="New volume's name" name="import-name" isDisabled={into !== "new"}>
            <Input className="input mono" placeholder={suggested || "restored-data"} spellCheck={false} autoComplete="off" />
          </TextField>
        </Choice>
        {volume && (
          <Choice value="replace" title={`Replace what's in ${volume}`}>
            The containers using it stop while the backup is read, and start again after.
          </Choice>
        )}
      </RadioGroup>
      {into === "replace" && volume && (
        <Tick isSelected={keep} onChange={setKeep} hint="So the import can be undone.">
          Keep a save point of what's there now
        </Tick>
      )}
      {error && (
        <p className="field-error" role="alert">
          {error}
        </p>
      )}
    </FormDialog>
  );
}

// ───────────── Schedules ─────────────

const EVERY: { id: Every; label: string }[] = [
  { id: "hour", label: "Hourly" },
  { id: "day", label: "Daily" },
  { id: "week", label: "Weekly" },
];
const KEEP = ["3", "7", "14", "30"] as const;

function ScheduleDialog({ volume, users, editing, isOpen, onClose }: { volume: string; users: VolumeUser[]; editing: Schedule | null; isOpen: boolean; onClose: () => void }) {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const keys = useBackupKeys();
  const saved = (keys.data ?? []).some((k) => k.volume === volume);
  const running = users.filter((u) => u.running).map((u) => u.name);
  const [every, setEvery] = useState<Every>("day");
  const [folder, setFolder] = useState("");
  const [keep, setKeep] = useState<(typeof KEEP)[number]>("7");
  const [stop, setStop] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  const enc = useEncryptState();
  useEffect(() => {
    if (!isOpen) return;
    setEvery(editing?.every ?? "day");
    setFolder(editing?.folder ?? "");
    setKeep((KEEP as readonly string[]).includes(String(editing?.keep)) ? (String(editing?.keep) as (typeof KEEP)[number]) : "7");
    setStop(editing?.stop ?? false);
    setError(null);
    enc.reset();
    enc.setOn(!!editing?.key);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isOpen, editing]);
  const choose = async () => {
    const picked = await open({ directory: true, title: `Back up ${volume} to…` });
    if (typeof picked === "string") (setFolder(picked), setError(null));
  };
  return (
    <FormDialog
      isOpen={isOpen}
      onOpenChange={(o) => !o && onClose()}
      title={editing ? "Change the Schedule" : "Back Up on a Schedule"}
      submitLabel={editing ? "Save Schedule" : "Start Schedule"}
      isPending={pending}
      onSubmit={async () => {
        const problem = folder.trim() ? null : "Choose a folder to back up to.";
        const usesSaved = saved && enc.use === "saved";
        const pp = passphraseProblem(enc.on, enc.use, saved, enc.pass, enc.again);
        setError(problem);
        enc.setError(pp);
        if (problem || pp) return false;
        setPending(true);
        try {
          const key = usesSaved ? (keys.data ?? []).filter((k) => k.volume === volume).sort((a, b) => b.createdMs - a.createdMs)[0]?.id : undefined;
          await savePoints.saveSchedule({
            id: editing?.id,
            engine,
            volume,
            folder: folder.trim(),
            every,
            keep: Number(keep),
            encrypt: enc.on,
            passphrase: enc.on && !usesSaved ? enc.pass : undefined,
            key: enc.on ? (usesSaved ? key : undefined) ?? editing?.key : undefined,
            stop: stop && running.length > 0,
            enabled: true,
          });
          void queryClient.invalidateQueries({ queryKey: ["backup-schedules"] });
          void queryClient.invalidateQueries({ queryKey: ["backup-keys"] });
          notify({ tone: "ok", title: editing ? `Changed the schedule for ${volume}` : `Backing up ${volume} ${everyText[every].toLowerCase()}`, description: editing ? undefined : "The first backup starts now." }, "success");
          return true;
        } catch (e) {
          setError((e as EngineErrorPayload).message);
          return false;
        } finally {
          setPending(false);
        }
      }}
    >
      <p className="muted sp-lead">
        Quayside backs <span className="mono">{volume}</span> up while it's running, removes the oldest of its own backups past the number to keep, and tells you when one fails. Nothing touches {engineNames[engine]} between runs.
      </p>
      <div className="sp-pair">
        <div className="field">
          <span className="field-label" id="sp-every">
            How often
          </span>
          <Segmented<Every> label="How often" value={every} onChange={setEvery} options={EVERY} />
        </div>
        <div className="field">
          <span className="field-label" id="sp-keep">
            Backups to keep
          </span>
          <Segmented<(typeof KEEP)[number]> label="Backups to keep" value={keep} onChange={setKeep} options={KEEP.map((k) => ({ id: k, label: k }))} />
        </div>
      </div>
      <PathField
        label="Folder"
        value={folder}
        onChange={(v) => (setFolder(v), setError(null))}
        error={error}
        placeholder="D:\Backups"
        description="A missing folder (an unplugged drive) skips that run and says so."
        onChoose={() => void choose()}
        chooseLabel="Choose…"
      />
      <EncryptFields volume={volume} {...enc} rememberForced />
      {running.length > 0 && (
        <Tick isSelected={stop} onChange={setStop} hint="They start again once it's read.">
          Stop {names(running)} while it's read
        </Tick>
      )}
    </FormDialog>
  );
}

function ScheduleRow({ schedule, onEdit }: { schedule: Schedule; onEdit: () => void }) {
  const { confirm } = useUi();
  const { notify } = useActivity();
  const queryClient = useQueryClient();
  const [running, setRunning] = useState(false);
  const refresh = () => void queryClient.invalidateQueries({ queryKey: ["backup-schedules"] });
  const toggle = async () => {
    try {
      await savePoints.saveSchedule({ ...schedule, encrypt: !!schedule.key, enabled: !schedule.enabled });
      refresh();
    } catch (e) {
      notify({ tone: "danger", title: "Couldn't change the schedule", description: (e as EngineErrorPayload).message }, "failure");
    }
  };
  const remove = async () => {
    const ok = await confirm({
      title: `Stop backing up ${schedule.volume}?`,
      body: `The schedule is removed. Backups it already made stay in ${schedule.folder}.`,
      confirmLabel: "Remove Schedule",
    });
    if (!ok) return;
    await savePoints.removeSchedule(schedule.id).catch((e: EngineErrorPayload) => notify({ tone: "danger", title: "Couldn't remove the schedule", description: e.message }, "failure"));
    refresh();
  };
  const runNow = async () => {
    setRunning(true);
    try {
      const run = await savePoints.runSchedule(schedule.id);
      if (run.status === "done") notify({ tone: "ok", title: `Backed up ${schedule.volume}`, description: run.message }, "success");
    } catch (e) {
      notify({ tone: "danger", title: `Couldn't back up ${schedule.volume}`, description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setRunning(false);
      refresh();
    }
  };
  return (
    <li className="storage-row sp-row">
      <span className="fact-icon" aria-hidden="true">
        <CalendarClock size={16} />
      </span>
      <span className="storage-row-text">
        <span className="storage-row-title">
          {everyText[schedule.every]} to <span className="mono">{schedule.folder}</span>
        </span>
        <span className="subtle">
          {[`Keeps ${schedule.keep}`, schedule.key && "Encrypted", schedule.stop && "Stops its containers while it reads", schedule.enabled && (schedule.nextMs <= Date.now() ? "Due now" : `Next ${formatRelative(seconds(schedule.nextMs))}`)]
            .filter(Boolean)
            .join(" · ")}
        </span>
        <span className="sp-run">
          <Lamp spec={runLamp(schedule)} />
          {schedule.last && (
            <span className="subtle" title={formatDateTime(seconds(schedule.last.atMs))}>
              {formatRelative(seconds(schedule.last.atMs))}: {schedule.last.message}
            </span>
          )}
        </span>
      </span>
      <span className="sp-row-actions">
        <Button size="sm" icon={Play} isPending={running} isDisabled={!schedule.enabled} onPress={() => void runNow()}>
          Run Now
        </Button>
        <ActionMenu
          label={`Actions for the schedule backing up ${schedule.volume}`}
          actions={[
            { id: "edit", label: "Change…", icon: CalendarClock },
            { id: "toggle", label: schedule.enabled ? "Turn Off" : "Turn On", icon: schedule.enabled ? Ban : Play },
            { id: "remove", label: "Remove…", icon: Trash, danger: true, separatorBefore: true },
          ]}
          onAction={(id) => void (id === "edit" ? onEdit() : id === "toggle" ? toggle() : remove())}
          trigger={
            <AriaButton className="btn btn-icon btn-quiet btn-sm" aria-label={`More actions for the schedule backing up ${schedule.volume}`}>
              <Ellipsis size={16} aria-hidden="true" />
            </AriaButton>
          }
        />
      </span>
    </li>
  );
}

function BackupRow({ backup, onRestore }: { backup: Backup; onRestore: (from: BackupFrom) => void }) {
  const { notify } = useActivity();
  const d = backup.destination;
  const from: BackupFrom = d.kind === "folder" ? { kind: "file", path: d.file } : { kind: "registry", reference: d.reference };
  return (
    <li className="storage-row sp-row">
      <span className="fact-icon" aria-hidden="true">
        {d.kind === "folder" ? <Folder size={16} /> : <Cloud size={16} />}
      </span>
      <span className="storage-row-text">
        <span className="storage-row-title" title={formatDateTime(seconds(backup.createdMs))}>
          {formatRelative(seconds(backup.createdMs))}
          {backup.schedule && <span className="tag">Scheduled</span>}
        </span>
        <span className="subtle mono truncate" title={d.kind === "folder" ? d.file : d.reference}>
          {d.kind === "folder" ? d.file : d.reference}
        </span>
        {backup.encrypted && (
          <span className="subtle sp-lock">
            <Lock size={14} aria-hidden="true" />
            Encrypted
          </span>
        )}
      </span>
      <span className="storage-row-size num">
        {formatBytes(backup.bytes)}
        <span className="storage-row-reclaim">{formatBytes(backup.tarBytes)} before compression</span>
      </span>
      <span className="sp-row-actions">
        <Button size="sm" icon={ArchiveRestore} onPress={() => onRestore(from)}>
          Restore…
        </Button>
        {d.kind === "folder" ? (
          <IconButton size="sm" icon={FolderOpen} label={`Show ${destinationText(d)} in its folder`} tooltip="Show in Folder" onPress={() => void revealItemInDir(d.file)} />
        ) : (
          <IconButton
            size="sm"
            icon={Copy}
            label={`Copy ${d.reference}`}
            tooltip="Copy Reference"
            onPress={async () => {
              await navigator.clipboard.writeText(d.reference);
              notify({ tone: "ok", title: "Copied the reference" }, "info");
            }}
          />
        )}
      </span>
    </li>
  );
}

/** A volume's backups: back up now, on a schedule, and import one back. */
export function BackupsTab({ volume, users }: { volume: string; users: VolumeUser[] }) {
  const engine = useActiveKind();
  const backups = useBackups(engine, volume);
  const schedules = useSchedules();
  const [backingUp, setBackingUp] = useState(false);
  const [importing, setImporting] = useState<ImportStart | null | false>(false);
  const [scheduling, setScheduling] = useState<Schedule | null | false>(false);
  const schedule = (schedules.data ?? []).find((s) => s.engine === engine && s.volume === volume);
  // The Volumes list's row menu opens Back Up here with ?do=backup.
  const [params, setParams] = useSearchParams();
  const doing = params.get("do");
  useEffect(() => {
    if (doing !== "backup") return;
    setBackingUp(true);
    setParams((p) => (p.delete("do"), p), { replace: true });
  }, [doing, setParams]);

  return (
    <div className="sp-tab">
      <div className="sp-toolbar">
        <p className="muted">
          Backups leave {engineNames[engine]}: a compressed archive in a folder, or an artifact in a registry, optionally encrypted.
        </p>
        <ButtonGroup label="Backups">
          <Button icon={Import} onPress={() => setImporting(null)}>
            Import Backup…
          </Button>
          <Button variant="primary" icon={DatabaseBackup} onPress={() => setBackingUp(true)}>
            Back Up…
          </Button>
        </ButtonGroup>
      </div>

      <section className="sp-section" aria-labelledby="sp-schedule-title">
        <h3 id="sp-schedule-title" className="sp-section-title">
          Schedule
        </h3>
        <ul className="storage-rows sp-rows">
          {schedule ? (
            <ScheduleRow schedule={schedule} onEdit={() => setScheduling(schedule)} />
          ) : (
            <li className="storage-row sp-row">
              <span className="fact-icon" aria-hidden="true">
                <History size={16} />
              </span>
              <span className="storage-row-text">
                <span className="storage-row-title">Not backed up on a schedule</span>
                <span className="subtle">Hourly, daily or weekly to a folder, keeping the newest few. Nothing runs until you set one up.</span>
              </span>
              <span className="sp-row-actions">
                <Button size="sm" icon={CalendarClock} onPress={() => setScheduling(null)}>
                  Set Up Schedule…
                </Button>
              </span>
            </li>
          )}
        </ul>
      </section>

      <section className="sp-section" aria-labelledby="sp-history-title">
        <h3 id="sp-history-title" className="sp-section-title">
          Recent backups
        </h3>
        {backups.isPending ? (
          <SkeletonRows rows={2} label="Loading backups" />
        ) : backups.error ? (
          <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't list backups">
            {(backups.error as unknown as EngineErrorPayload).message}
          </Banner>
        ) : (backups.data ?? []).length === 0 ? (
          <p className="subtle sp-note">No backups of {volume} yet. Back Up… writes one now; they're listed here with where each went.</p>
        ) : (
          <ul className="storage-rows sp-rows" aria-label={`Backups of ${volume}`}>
            {(backups.data ?? []).slice(0, 20).map((b) => (
              <BackupRow key={b.id} backup={b} onRestore={(from) => setImporting({ from })} />
            ))}
          </ul>
        )}
      </section>

      <BackUpDialog volume={volume} users={users} isOpen={backingUp} onClose={() => setBackingUp(false)} />
      <ImportDialog volume={volume} start={importing || null} isOpen={importing !== false} onClose={() => setImporting(false)} />
      <ScheduleDialog volume={volume} users={users} editing={scheduling || null} isOpen={scheduling !== false} onClose={() => setScheduling(false)} />
    </div>
  );
}

// ───────────── An app's save point ─────────────

/** Every volume an app's containers mount, saved together, with the app held as chosen. */
export function AppSavePointDialog({ app, volumes, running, isOpen, onClose }: { app: string; volumes: string[]; running: string[]; isOpen: boolean; onClose: () => void }) {
  const engine = useActiveKind();
  const { runTask } = useActivity();
  const [hold, setHold] = useState<Hold>("stopped");
  useEffect(() => {
    if (isOpen) setHold("stopped");
  }, [isOpen]);
  return (
    <FormDialog
      isOpen={isOpen}
      onOpenChange={(o) => !o && onClose()}
      title="Take a Save Point of an App"
      submitLabel="Take Save Point"
      onSubmit={() => {
        runTask(engine, `Take a save point of ${app}`, (id, onOutput) => savePoints.takeApp(engine, app, running.length ? hold : "running", id, onOutput).then(() => undefined), {
          title: `Took a save point of ${app}`,
          action: volumes[0] ? { label: "View Save Points", href: `/volumes/${encodeURIComponent(volumes[0])}?tab=savepoints` } : undefined,
          invalidate: ["savepoints", "containers", "apps"],
        });
        return true;
      }}
    >
      <p className="muted sp-lead">
        Copies {volumes.length ? <span className="mono">{names(volumes)}</span> : "every named volume its containers mount"} together, so {app} can go back to this moment in one restore.
      </p>
      <HoldChoice value={hold} onChange={setHold} running={running} what={app} />
    </FormDialog>
  );
}

/** The engine's name for an engine kind, for places outside the volume pages. */
export const engineName = (kind: EngineKind) => engineNames[kind];
