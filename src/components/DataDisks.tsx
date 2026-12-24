import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { FieldError, Input, Label, TextField } from "react-aria-components";
import { ArrowUpFromLine, Database, HardDrive } from "lucide-react";
import { api, type DataDisk } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useEngine } from "../lib/engine";
import { useUi } from "../lib/ui";
import { Button, FormDialog } from "./ui";

const KEY = ["data-disks"];
const GIB = 2 ** 30;
const MAX_GIB = 64 * 1024;

/** Disk limits are whole GiB, so sizes here are in GiB (and TiB) too. */
export function gib(bytes: number): string {
  const g = bytes / GIB;
  if (g >= 1024) return `${(g / 1024).toFixed(1)} TiB`;
  return `${g >= 100 || Number.isInteger(g) ? Math.round(g) : g.toFixed(1)} GiB`;
}

/** What the row says about how full the disk is. */
export function diskUsage(disk: DataDisk): string {
  if (disk.usedBytes == null) return disk.limitBytes == null ? `Start ${disk.label} to see how full it is.` : `Can grow to ${gib(disk.limitBytes)}. Start ${disk.label} to see how full it is.`;
  const limit = disk.limitBytes == null ? "" : ` of ${gib(disk.limitBytes)}`;
  const free = disk.freeBytes == null ? "" : `, ${gib(disk.freeBytes)} free`;
  return `${gib(disk.usedBytes)} used${limit}${free}`;
}

/** The limit a GiB entry asks for, or why it can't be one. */
export function parseLimit(value: string, currentBytes: number): { bytes: number } | { error: string } {
  const gib = Number(value.trim());
  if (!value.trim() || !Number.isInteger(gib) || gib <= 0) return { error: "Enter a whole number of GiB." };
  if (gib * GIB <= currentBytes) return { error: `Enter more than ${Math.floor(currentBytes / GIB)} GiB. A limit only goes up.` };
  if (gib > MAX_GIB) return { error: "A data disk can't be larger than 64 TiB (65536 GiB)." };
  return { bytes: gib * GIB };
}

function RaiseDialog({ disk, onClose, onRaise }: { disk: DataDisk | null; onClose: () => void; onRaise: (disk: DataDisk, bytes: number) => void }) {
  const current = disk?.limitBytes ?? 0;
  const [value, setValue] = useState(() => String(Math.max(64, Math.ceil((current * 2) / GIB))));
  const [error, setError] = useState<string | null>(null);
  return (
    <FormDialog
      isOpen={disk !== null}
      onOpenChange={(open) => !open && onClose()}
      title={disk ? `Raise ${disk.label}'s Disk Limit` : "Raise the Disk Limit"}
      submitLabel="Raise Limit"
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
        The disk takes only the space its data needs on the drive; the limit is how large it can grow. {disk?.label} stops for a moment while it goes up. A limit
        can't be lowered later.
      </p>
      <TextField className="field" value={value} onChange={(v) => (setValue(v), setError(null))} isInvalid={!!error} autoFocus>
        <Label className="field-label">New limit in GiB</Label>
        <Input className="input" inputMode="numeric" />
        <FieldError className="field-error">{error}</FieldError>
      </TextField>
      {current > 0 && <p className="subtle">The limit is {gib(current)} now.</p>}
    </FormDialog>
  );
}

/**
 * The disks Docker Engine (in WSL) and Quayside's cluster keep their data on: how full each is,
 * moving the data onto a data disk of its own, and raising that disk's limit.
 */
export function DataDisks() {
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
    const images = disk.owner === "kubernetes" ? " The cluster pulls its images again after, so load any local images into it again." : "";
    const body = `${disk.label} stops while its data is copied to a new data disk in ${disk.distro}'s folder, and starts from it. The old copy is removed once everything is there.${images}`;
    if (!(await confirm({ title: `Move ${disk.label}'s data to its own disk?`, body, confirmLabel: "Move Data", tone: "primary" }))) return;
    runTask(
      engineFor(disk),
      `Move ${disk.label}'s data to its own disk`,
      async (jobId, onOutput) => {
        try {
          await api.dataDiskSeparate(disk.owner, jobId, onOutput);
        } finally {
          finish();
        }
      },
      { title: `${disk.label}'s data is on its own disk`, invalidate: [] },
    );
  };

  const raise = (disk: DataDisk, bytes: number) =>
    runTask(
      engineFor(disk),
      `Raise ${disk.label}'s disk limit to ${gib(bytes)}`,
      async (jobId, onOutput) => {
        try {
          await api.dataDiskRaise(disk.owner, bytes, jobId, onOutput);
        } finally {
          finish();
        }
      },
      { title: `${disk.label}'s disk can grow to ${gib(bytes)}`, invalidate: [] },
    );

  return (
    <section className="data-locations" aria-labelledby="data-disks-title">
      <h2 id="data-disks-title">Engine disks</h2>
      <ul className="storage-rows">
        {disks.data.map((disk) => (
          <li key={disk.owner} className="storage-row">
            <span className="fact-icon" aria-hidden="true">
              {disk.separate ? <Database size={16} /> : <HardDrive size={16} />}
            </span>
            <span className="storage-row-text">
              <span className="storage-row-title">{disk.label}</span>
              <span className="subtle">{disk.separate ? `Data disk of its own, used by ${disk.distro}` : `On ${disk.distro}'s system disk, with the distro itself`}</span>
              {disk.path && <span className="mono subtle data-location-path">{disk.path}</span>}
              {disk.support === "unsupported" && <span className="subtle">{disk.reason}</span>}
            </span>
            <span className="storage-row-size num">{diskUsage(disk)}</span>
            <span className="data-location-actions">
              {disk.separate ? (
                <Button size="sm" variant="quiet" icon={ArrowUpFromLine} isDisabled={disk.support !== "available"} onPress={() => setRaising(disk)}>
                  Raise Limit…
                </Button>
              ) : (
                <Button size="sm" variant="quiet" icon={Database} isDisabled={disk.support !== "available"} onPress={() => void separate(disk)}>
                  Move to Its Own Disk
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
