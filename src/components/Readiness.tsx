import { useQuery, useQueryClient } from "@tanstack/react-query";
import { CircleCheck, CircleHelp, CircleX, Info, PackageSearch, ScanSearch, ShieldCheck, TriangleExclamationPoint } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { BaseAdvicePanel } from "./DockerfileChecks";
import { useListPackages } from "./Packages";
import { useScanners, useSecurityActions } from "./Security";
import { Lamp, type LampSpec } from "./status";
import { Banner, Button, SkeletonRows } from "./ui";
import { CopyButton } from "./DetailLayout";
import { useActivity } from "../lib/activity";
import { craftApi, verdictText, type ReadinessAction, type ReadinessItem, type ReadinessStatus } from "../lib/craft";
import { useActiveKind } from "../lib/engine";
import { t, useT } from "../lib/i18n";
import { api } from "../lib/api";

export const STATUS: Record<ReadinessStatus, LampSpec> = {
  pass: { tone: "ok", get label() { return t("readiness.status.pass", "Passes"); }, icon: CircleCheck },
  warn: { tone: "warn", get label() { return t("readiness.status.warn", "Warning"); }, icon: TriangleExclamationPoint },
  fail: { tone: "danger", get label() { return t("readiness.status.fail", "Fix first"); }, icon: CircleX },
  info: { tone: "info", get label() { return t("readiness.status.info", "Note"); }, icon: Info },
  unknown: { tone: "idle", get label() { return t("readiness.status.unknown", "Not checked"); }, icon: CircleHelp },
};

function ItemRow({ item, onAction, busy }: { item: ReadinessItem; onAction: (a: ReadinessAction) => void; busy: (a: ReadinessAction) => boolean }) {
  const t = useT();
  const a = item.action;
  const label = !a
    ? null
    : a.kind === "readLayers"
      ? busy(a)
        ? t("readiness.action.readingLayers", "Reading Layers…")
        : t("readiness.action.readLayers", "Read Layers")
      : a.kind === "scan"
        ? t("readiness.action.scan", "Scan Now")
        : a.kind === "listPackages"
          ? t("readiness.action.listPackages", "List Packages")
          : t("readiness.action.openTab", { config: "Open Config", layers: "Open Layers", efficiency: "Open Efficiency", security: "Open Security", packages: "Open Packages", other: "Open {{tab}}" }, { select: a.tab, tab: a.tab });
  return (
    <li className="ready-item" data-status={item.status}>
      <Lamp spec={STATUS[item.status]} hideLabel />
      <div className="ready-item-text">
        <p className="ready-item-title">
          <span className="visually-hidden">{STATUS[item.status].label}: </span>
          {item.title}
        </p>
        <p className="ready-item-detail">{item.detail}</p>
        {item.fix && (
          <p className="ready-item-fix">
            <strong>{t("readiness.item.fix", "Fix:")} </strong>
            {item.fix}
          </p>
        )}
        {item.evidence.length > 0 && (
          <ul className="ready-evidence mono" translate="no">
            {item.evidence.map((e) => (
              <li key={e}>{e}</li>
            ))}
          </ul>
        )}
        {item.snippet && (
          <div className="df-snippet">
            <pre className="mono" translate="no">
              {item.snippet}
            </pre>
            <CopyButton value={item.snippet} label={t("readiness.item.copySnippet", "Copy the snippet")} />
          </div>
        )}
      </div>
      {a && label && (
        <Button size="sm" icon={a.kind === "scan" ? ShieldCheck : a.kind === "listPackages" ? PackageSearch : a.kind === "readLayers" ? ScanSearch : undefined} isPending={a.kind !== "readLayers" && busy(a)} isDisabled={busy(a)} onPress={() => onAction(a)}>
          {label}
        </Button>
      )}
    </li>
  );
}

/**
 * Whether an image is ready to publish: the verdict, then each check with its evidence and the
 * action that fixes or finds out. Reading layers, scanning and listing packages run as jobs.
 */
export function ImageReadiness({ reference, imageId, openTab }: { reference: string; imageId: string; openTab: (tab: string) => void }) {
  const t = useT();
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const key = ["readiness", engine, reference];
  const readiness = useQuery({ queryKey: key, queryFn: () => craftApi.readiness(engine, reference, false), retry: false, staleTime: 0 });
  const [reading, setReading] = useState<string | null>(null);
  const security = useSecurityActions();
  const scanners = useScanners();
  const packages = useListPackages(reference, imageId);
  const scanning = security.scanning(reference);

  // A scan or package list that finishes changes the verdict.
  const was = useRef({ scanning, listing: packages.busy });
  useEffect(() => {
    if ((was.current.scanning && !scanning) || (was.current.listing && !packages.busy)) void readiness.refetch();
    was.current = { scanning, listing: packages.busy };
  }, [scanning, packages.busy, readiness]);
  useEffect(() => () => void (reading && api.cancelJob(reading)), [reading]);

  const readLayers = async () => {
    const jobId = crypto.randomUUID();
    setReading(jobId);
    try {
      queryClient.setQueryData(key, await craftApi.readiness(engine, reference, true, jobId));
    } catch (e) {
      const err = e as { code?: string; message: string };
      if (err.code !== "cancelled") notify({ tone: "danger", title: t("readiness.readLayersFailed", "Couldn't read the image's layers"), description: err.message }, "failure");
    } finally {
      setReading(null);
    }
  };
  const onAction = (a: ReadinessAction) => {
    if (a.kind === "readLayers") void readLayers();
    else if (a.kind === "scan") (scanners.data?.length ? security.scan(reference, imageId) : openTab("security"));
    else if (a.kind === "listPackages") packages.generate();
    else openTab(a.tab);
  };
  const busy = (a: ReadinessAction) => (a.kind === "readLayers" ? !!reading : a.kind === "scan" ? scanning : a.kind === "listPackages" ? packages.busy : false);

  if (readiness.isPending) return <SkeletonRows rows={6} label={t("readiness.checking", "Checking whether the image is ready to publish")} />;
  if (readiness.error) {
    return (
      <Banner tone="danger" icon={TriangleExclamationPoint} title={t("readiness.checkFailed", "Couldn't check this image")} actions={<Button onPress={() => void readiness.refetch()}>{t("readiness.retry", "Try Again")}</Button>}>
        {readiness.error.message}
      </Banner>
    );
  }
  const r = readiness.data;
  return (
    <div className="ready">
      <div className="ready-verdict" data-ready={r.ready || undefined} role="status">
        {r.ready ? <CircleCheck size={22} aria-hidden="true" /> : <CircleX size={22} aria-hidden="true" />}
        <div>
          <p className="ready-verdict-title">{verdictText(r)}</p>
          <p className="subtle">{t("readiness.verdict.note", "Quayside's own checks of its configuration, history, files, scan and SBOM. Nothing leaves this computer.")}</p>
        </div>
        {!r.layersRead && (
          // Not isPending: the button goes away once the layers are read, before a pending button could announce it's done.
          <Button icon={ScanSearch} isDisabled={!!reading} onPress={() => void readLayers()}>
            {reading ? t("readiness.action.readingLayers", "Reading Layers…") : t("readiness.action.readLayers", "Read Layers")}
          </Button>
        )}
      </div>
      <div className="ready-groups">
        {r.groups.map((g) => (
          <section key={g.id} className="ready-group" aria-labelledby={`ready-${g.id}`}>
            <h3 id={`ready-${g.id}`} className="ready-group-title">
              {g.title}
            </h3>
            <ul className="ready-list">
              {g.items.map((i) => (
                <ItemRow key={i.id} item={i} onAction={onAction} busy={busy} />
              ))}
            </ul>
          </section>
        ))}
        {r.base && (
          <section className="ready-group" aria-labelledby="ready-base">
            <h3 id="ready-base" className="ready-group-title">
              {t("readiness.base", "Base image")}
            </h3>
            <BaseAdvicePanel image={r.base} />
          </section>
        )}
      </div>
    </div>
  );
}
