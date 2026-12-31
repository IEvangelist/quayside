import { Activity, Ban, CircleCheck, CircleX, FlaskConical, Puzzle, RotateCw, ShieldEllipsis, Trash, TriangleExclamationPoint } from "lucide-react";
import { useMemo, useState } from "react";
import { Breadcrumb, Breadcrumbs, Link } from "react-aria-components";
import { useNavigate, useParams } from "react-router";
import { ExtensionFrame } from "../components/extensions/Frame";
import { extensionLamp, QuaysideIcon, useQuaysideActions } from "../components/extensions/Installed";
import { useReviewDialog } from "../components/extensions/Review";
import { Lamp } from "../components/status";
import { Banner, Button, EmptyState } from "../components/ui";
import { api } from "../lib/api";
import { formatDuration, useCalls, type Call } from "../lib/diagnostics";
import { formatTime } from "../lib/format";
import { useT, type Translate } from "../lib/i18n";
import { useTitleSubject } from "../lib/titles";
import { pageHref, useQuaysideExtensions, type QuaysideExtension } from "../lib/quaysideExtensions";
import { sourceText, stateOf } from "../lib/quaysideExtensionsHost";
import { DocsButton } from "../components/DocsButton";

/** One Quayside extension's page (docs/extension-api.md), in a frame on its own origin, with what's wrong with its folder and its calls to Quayside. */

/** How often the Calls panel reads the call log while it's open. */
const CALLS_MS = 2000;
const MAX_CALLS = 60;

function callLamp(c: Call, t: Translate) {
  if (c.outcome === "rejected") return { tone: "warn" as const, label: t("quaysideExtension.calls.refused", "Refused"), icon: Ban };
  if (c.outcome === "ok") return { tone: "ok" as const, label: t("quaysideExtension.calls.allowed", "Allowed"), icon: CircleCheck };
  return { tone: "danger" as const, label: t("quaysideExtension.calls.failed", "Failed"), icon: CircleX };
}

/** The extension's own calls, newest first, read from the call log while the panel is open. */
function CallsPanel({ ext }: { ext: QuaysideExtension }) {
  const t = useT();
  const { calls } = useCalls(api.diagnosticsCalls, false, CALLS_MS);
  const prefix = `${ext.manifest.id} · `;
  const mine = useMemo(() => calls.filter((c) => c.kind === "extension" && c.detail.startsWith(prefix)).slice(-MAX_CALLS).reverse(), [calls, prefix]);
  return (
    <section className="qext-calls" aria-labelledby="qext-calls-title">
      <h2 id="qext-calls-title" className="qext-calls-title">
        {t("quaysideExtension.calls.title", "Calls to Quayside")}
      </h2>
      {mine.length === 0 ? (
        <p className="subtle">{t("quaysideExtension.calls.empty", "No calls yet. Each call its page makes shows here, allowed or refused, with secrets masked.")}</p>
      ) : (
        <ol className="qext-call-list">
          {mine.map((c) => (
            <li key={c.id} className="qext-call">
              <span className="num subtle qext-call-time">{formatTime(c.at / 1000, true)}</span>
              <Lamp spec={callLamp(c, t)} />
              <span className="mono truncate qext-call-what" title={c.detail}>
                {c.detail.slice(prefix.length)}
              </span>
              <span className="num subtle">{formatDuration(c.durationMs)}</span>
              {c.error && <span className="qext-call-error">{c.error}</span>}
            </li>
          ))}
        </ol>
      )}
    </section>
  );
}

function ProblemsBanner({ ext }: { ext: QuaysideExtension }) {
  const t = useT();
  const n = ext.problems.length;
  return (
    <Banner
      tone="danger"
      icon={TriangleExclamationPoint}
      title={t("quaysideExtension.problems.title", { "=1": "{{file}} has a problem", other: "{{file}} has {{count}} problems" }, { count: n, file: "quayside-extension.json" })}
    >
      <p>{t("quaysideExtension.problems.body", "{{name}} runs as it was until they're fixed. Quayside reads the folder again each time it changes.", { name: ext.manifest.name })}</p>
      <ul className="qext-problems">
        {ext.problems.map((p, i) => (
          <li key={i}>
            {p.path && (
              <code className="mono" translate="no">
                {p.path}
              </code>
            )}{" "}
            {p.message}
          </li>
        ))}
      </ul>
    </Banner>
  );
}

export function QuaysideExtensionPage() {
  const t = useT();
  const { id = "", page } = useParams();
  const navigate = useNavigate();
  const quayside = useQuaysideExtensions();
  const ext = quayside.data?.find((e) => e.manifest.id === id);
  const [reviewDialog, ask] = useReviewDialog();
  const actions = useQuaysideActions(ask);
  const [showCalls, setShowCalls] = useState(false);
  const pages = ext?.manifest.contributes.pages ?? [];
  const current = pages.find((p) => p.id === page) ?? (page ? undefined : pages[0]);
  const title = current && current.title !== ext?.manifest.name ? `${ext?.manifest.name}: ${current.title}` : (ext?.manifest.name ?? t("quaysideExtension.title", "Extension"));
  useTitleSubject(ext ? title : null);

  let body;
  if (!quayside.on) {
    body = (
      <EmptyState
        title={t("quaysideExtension.off.title", "Quayside extensions are off")}
        art={<FlaskConical size={40} aria-hidden="true" />}
        actions={
          <Button variant="primary" onPress={() => navigate("/settings?section=labs")}>
            {t("quaysideExtension.off.openLabs", "Open Labs")}
          </Button>
        }
      >
        {t("quaysideExtension.off.body", "Turn them on in Settings > Labs to run extensions built for Quayside.")}
      </EmptyState>
    );
  } else if (quayside.data && !ext) {
    body = (
      <EmptyState
        title={t("quaysideExtension.missing.title", "That extension isn't installed")}
        art={<Puzzle size={40} aria-hidden="true" />}
        actions={
          <Button variant="primary" onPress={() => navigate("/extensions")}>
            {t("quaysideExtension.missing.goToExtensions", "Go to Extensions")}
          </Button>
        }
      >
        {t("quaysideExtension.missing.body", "Install it from a folder or an image in Extensions.")}
      </EmptyState>
    );
  } else if (ext && !ext.enabled) {
    body = (
      <EmptyState
        title={t("quaysideExtension.disabled.title", "{{name}} is turned off", { name: ext.manifest.name })}
        art={<QuaysideIcon ext={ext} size={40} />}
        actions={
          <Button variant="primary" onPress={() => void actions.setEnabled(ext, true)}>
            {t("quaysideExtension.disabled.turnOn", "Turn On")}
          </Button>
        }
      >
        {t("quaysideExtension.disabled.body", "Its pages, tabs, commands and tools come back when you turn it on.")}
      </EmptyState>
    );
  } else if (ext && page && !current) {
    body = (
      <EmptyState title={t("quaysideExtension.noPage.title", "{{name}} has no page named {{page}}", { name: ext.manifest.name, page })}>
        {t("quaysideExtension.noPage.body", "Its pages are in the sidebar.")}
      </EmptyState>
    );
  } else if (ext) {
    body = <ExtensionFrame key={`${ext.manifest.id}:${current?.id ?? ""}`} ext={ext} page={current?.id ?? null} context={{ kind: "page", page: current?.id ?? null }} title={title} />;
  }

  return (
    <div className="page extension-view qext-view">
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/extensions">{t("quaysideExtension.crumbs.extensions", "Extensions")}</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">{ext?.manifest.name ?? id}</Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>
      <header className="page-header">
        <div className="page-title">
          {ext && <QuaysideIcon ext={ext} size={22} />}
          <h1 className="page-heading">{title}</h1>
          {ext && (
            <span className="page-meta">
              {ext.manifest.version} · {ext.manifest.publisher}
            </span>
          )}
          {ext?.source.kind === "folder" && (
            <span
              className="labs-chip stencil qext-chip"
              data-tone="dev"
              title={t("quaysideExtension.dev.title", "Dev mode: served from {{source}}, and loaded again when its files change", { source: sourceText(ext.source) })}
            >
              {t("quaysideExtension.dev.label", "Dev")}
            </span>
          )}
          {ext && <Lamp spec={extensionLamp(ext)} />}
        </div>
        {ext && (
          <div className="header-actions">
            <DocsButton />
            {ext.source.kind === "folder" && (
              <Button size="sm" icon={RotateCw} onPress={() => void actions.reload(ext)}>
                {t("quaysideExtension.reload", "Reload")}
              </Button>
            )}
            {ext.enabled && (
              <Button size="sm" icon={Activity} aria-pressed={showCalls} onPress={() => setShowCalls((s) => !s)}>
                {showCalls ? t("quaysideExtension.calls.hide", "Hide Calls") : t("quaysideExtension.calls.show", "Show Calls")}
              </Button>
            )}
            {ext.enabled && (
              <Button size="sm" onPress={() => void actions.setEnabled(ext, false)}>
                {t("quaysideExtension.turnOff", "Turn Off")}
              </Button>
            )}
            <Button size="sm" variant="quiet" icon={Trash} onPress={() => void actions.remove(ext).then((gone) => gone && navigate("/extensions"))}>
              {t("quaysideExtension.remove", "Remove")}
            </Button>
          </div>
        )}
      </header>
      {ext && ext.problems.length > 0 && <ProblemsBanner ext={ext} />}
      {ext && stateOf(ext) === "review" && (
        <Banner
          tone="warn"
          icon={ShieldEllipsis}
          title={t("quaysideExtension.review.title", "{{name}} {{version}} asks for more than you allowed", { name: ext.manifest.name, version: ext.pending?.version ?? "" })}
          actions={
            <Button size="sm" variant="primary" onPress={() => void actions.reviewUpdate(ext)}>
              {t("quaysideExtension.review.button", "Review Update")}
            </Button>
          }
        >
          {t(
            "quaysideExtension.review.body",
            {
              "=1": "Its folder changed and asks for a permission it doesn't have. It runs as it was until you review them.",
              other: "Its folder changed and asks for {{count}} permissions it doesn't have. It runs as it was until you review them.",
            },
            { count: ext.more.length },
          )}
        </Banner>
      )}
      {ext?.enabled && pages.length > 1 && (
        <nav className="qext-pages" aria-label={t("quaysideExtension.pages.label", "{{name}}'s pages", { name: ext.manifest.name })}>
          {pages.map((p) => (
            <Link key={p.id} href={pageHref(ext.manifest.id, p.id)} className="qext-page-link" aria-current={p.id === current?.id ? "page" : undefined}>
              {p.title}
            </Link>
          ))}
        </nav>
      )}
      <div className="qext-body" data-calls={showCalls || undefined}>
        {body}
        {ext?.enabled && showCalls && <CallsPanel ext={ext} />}
      </div>
      {reviewDialog}
    </div>
  );
}
