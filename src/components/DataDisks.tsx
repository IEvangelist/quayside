import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { FieldError, Input, Label, TextField } from "react-aria-components";
import { ArrowUpFromLine, Database, HardDrive } from "lucide-react";
import { api, type DataDisk } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { t, useT } from "../lib/i18n";
import { useUi } from "../lib/ui";
import { Button } from "./ui";
import { FormDialog } from "./pageControls";

const KEY = ["data-disks"];
const GIB = 2 ** 30;
const MAX_GIB = 64 * 1024;

/** Disk limits are whole GiB, so sizes here are in GiB (and TiB) too. */
export function gib(bytes: number): string {
  const g = bytes / GIB;
  if (g >= 1024) return t("dataDisks.size.tib", "{{size}} TiB", { size: (g / 1024).toFixed(1) });
  return t("dataDisks.size.gib", "{{size}} GiB", { size: String(g >= 100 || Number.isInteger(g) ? Math.round(g) : g.toFixed(1)) });
}

/** What the row says about how full the disk is. */
export function diskUsage(disk: DataDisk): string {
  if (disk.usedBytes == null)
    return disk.limitBytes == null
      ? t("dataDisks.usage.stopped", "Start {{name}} to see how full it is.", { name: disk.label })
      : t("dataDisks.usage.stoppedLimit", "Can grow to {{limit}}. Start {{name}} to see how full it is.", { limit: gib(disk.limitBytes), name: disk.label });
  const used = gib(disk.usedBytes);
  const free = disk.freeBytes == null ? null : gib(disk.freeBytes);
  if (disk.limitBytes == null) return free == null ? t("dataDisks.usage.used", "{{used}} used", { used }) : t("dataDisks.usage.usedFree", "{{used}} used, {{free}} free", { used, free });
  const limit = gib(disk.limitBytes);
  return free == null ? t("dataDisks.usage.usedOf", "{{used}} used of {{limit}}", { used, limit }) : t("dataDisks.usage.usedOfFree", "{{used}} used of {{limit}}, {{free}} free", { used, limit, free });
}

/** The limit a GiB entry asks for, or why it can't be one. */
export function parseLimit(value: string, currentBytes: number): { bytes: number } | { error: string } {
  const gib = Number(value.trim());
  if (!value.trim() || !Number.isInteger(gib) || gib <= 0) return { error: t("dataDisks.limit.whole", "Enter a whole number of GiB.") };
  // The digits as they're typed in the field, without a thousands separator.
  if (gib * GIB <= currentBytes) return { error: t("dataDisks.limit.higher", "Enter more than {{size}} GiB. A limit only goes up.", { size: String(Math.floor(currentBytes / GIB)) }) };
  if (gib > MAX_GIB) return { error: t("dataDisks.limit.max", "A data disk can't be larger than 64 TiB (65536 GiB).") };
  return { bytes: gib * GIB };
}

function RaiseDialog({ disk, onClose, onRaise }: { disk: DataDisk | null; onClose: () => void; onRaise: (disk: DataDisk, bytes: number) => void }) {
  const t = useT();
  const current = disk?.limitBytes ?? 0;
  const [value, setValue] = useState(() => String(Math.max(64, Math.ceil((current * 2) / GIB))));
  const [error, setError] = useState<string | null>(null);
  return (
    <FormDialog
      isOpen={disk !== null}
      onOpenChange={(open) => !open && onClose()}
      title={disk ? t("dataDisks.raise.title", "Raise {{name}}'s Disk Limit", { name: disk.label }) : t("dataDisks.raise.titleUnnamed", "Raise the Disk Limit")}
      submitLabel={t("dataDisks.raise.submit", "Raise Limit")}
      onSubmit={() => {
        const parsed = parseLimit(value, current);
        if ("error" in parsed) {
          setError(parsed.error);
          return false;
        }
        if (disk) onRaise(disk, parsed.bytes);
        return true;
      }}
    >
      <p className="field-description" style={{ margin: 0 }}>
        {t(
          "dataDisks.raise.body",
          "The disk takes only the space its data needs on the drive; the limit is how large it can grow. {{name}} stops for a moment while it goes up. A limit can't be lowered later.",
          { name: disk?.label ?? "" },
        )}
      </p>
      <TextField className="field" value={value} onChange={(v) => (setValue(v), setError(null))} isInvalid={!!error} autoFocus>
        <Label className="field-label">{t("dataDisks.raise.field", "New limit in GiB")}</Label>
        <Input className="input" inputMode="numeric" />
        <FieldError className="field-error">{error}</FieldError>
      </TextField>
      {current > 0 && <p className="subtle">{t("dataDisks.raise.current", "The limit is {{limit}} now.", { limit: gib(current) })}</p>}
    </FormDialog>
  );
}

/**
 * The disks Docker Engine (in WSL) and Quayside's cluster keep their data on: how full each is,
 * moving the data onto a data disk of its own, and raising that disk's limit.
 */
export function DataDisks() {
  const t = useT();
  const disks = useQuery({ queryKey: KEY, queryFn: api.dataDisks, staleTime: 60_000 });
  const queryClient = useQueryClient();
  const { activeInfo, refresh } = useEngine();
  const { runTask } = useActivity();
  const { confirm } = useUi();
  const [raising, setRaising] = useState<DataDisk | null>(null);

  if (!disks.data?.length) return null;

  const engineFor = (disk: DataDisk) => (disk.owner === "docker" ? "docker" : (activeInfo?.kind ?? "docker"));
  const finish = () => {
    void queryClient.invalidateQueries({ queryKey: KEY });
    void queryClient.invalidateQueries({ queryKey: ["storage-locations"] });
    void refresh();
  };

  const separate = async (disk: DataDisk) => {
    const values = { name: disk.label, distro: disk.distro };
    const body =
      disk.owner === "kubernetes"
        ? t(
            "dataDisks.move.bodyCluster",
            "{{name}} stops while its data is copied to a new data disk in {{distro}}'s folder, and starts from it. The old copy is removed once everything is there. The cluster pulls its images again after, so load any local images into it again.",
            values,
          )
        : t("dataDisks.move.body", "{{name}} stops while its data is copied to a new data disk in {{distro}}'s folder, and starts from it. The old copy is removed once everything is there.", values);
    if (!(await confirm({ title: t("dataDisks.move.confirm", "Move {{name}}'s data to its own disk?", { name: disk.label }), body, confirmLabel: t("dataDisks.move.confirmAction", "Move Data"), tone: "primary" }))) return;
    runTask(
      engineFor(disk),
      t("dataDisks.move.task", "Move {{name}}'s data to its own disk", { name: disk.label }),
      async (jobId, onOutput) => {
        try {
          await api.dataDiskSeparate(disk.owner, jobId, onOutput);
        } finally {
          finish();
        }
      },
      { title: t("dataDisks.move.done", "{{name}}'s data is on its own disk", { name: disk.label }), invalidate: [] },
    );
  };

  const raise = (disk: DataDisk, bytes: number) =>
    runTask(
      engineFor(disk),
      t("dataDisks.raise.task", "Raise {{name}}'s disk limit to {{limit}}", { name: disk.label, limit: gib(bytes) }),
      async (jobId, onOutput) => {
        try {
          await api.dataDiskRaise(disk.owner, bytes, jobId, onOutput);
        } finally {
          finish();
        }
      },
      { title: t("dataDisks.raise.done", "{{name}}'s disk can grow to {{limit}}", { name: disk.label, limit: gib(bytes) }), invalidate: [] },
    );

  return (
    <section className="data-locations" aria-labelledby="data-disks-title">
      <h2 id="data-disks-title">{t("dataDisks.title", "Engine disks")}</h2>
      <ul className="storage-rows">
        {disks.data.map((disk) => (
          <li key={disk.owner} className="storage-row">
            <span className="fact-icon" aria-hidden="true">
              {disk.separate ? <Database size={16} /> : <HardDrive size={16} />}
            </span>
            <span className="storage-row-text">
              <span className="storage-row-title">{disk.label}</span>
              <span className="subtle">
                {disk.separate
                  ? t("dataDisks.row.separate", "Data disk of its own, used by {{distro}}", { distro: disk.distro })
                  : t("dataDisks.row.shared", "On {{distro}}'s system disk, with the distro itself", { distro: disk.distro })}
              </span>
              {disk.path && <span className="mono subtle data-location-path">{disk.path}</span>}
              {disk.support === "unsupported" && <span className="subtle">{disk.reason}</span>}
            </span>
            <span className="storage-row-size num">{diskUsage(disk)}</span>
            <span className="data-location-actions">
              {disk.separate ? (
                <Button size="sm" variant="quiet" icon={ArrowUpFromLine} isDisabled={disk.support !== "available"} onPress={() => setRaising(disk)}>
                  {t("dataDisks.raise.open", "Raise Limit…")}
                </Button>
              ) : (
                <Button size="sm" variant="quiet" icon={Database} isDisabled={disk.support !== "available"} onPress={() => void separate(disk)}>
                  {t("dataDisks.move.open", "Move to Its Own Disk")}
                </Button>
              )}
            </span>
          </li>
        ))}
      </ul>
      {raising && <RaiseDialog key={raising.owner} disk={raising} onClose={() => setRaising(null)} onRaise={raise} />}
    </section>
  );
}
