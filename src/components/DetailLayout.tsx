import { Check, ChevronDown, Copy, ExternalLink, Globe, type LucideIcon } from "lucide-react";
import { Children, isValidElement, useId, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode, type RefObject } from "react";
import { registerMenu, useMenuScope } from "../lib/contextMenu";
import { Button as AriaButton } from "react-aria-components";
import type { PortBinding } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useT } from "../lib/i18n";
import { useTitleSubject } from "../lib/titles";
import { forwardedPort, portHost, portsAreRemote, useForwardedPorts } from "../lib/remoteEngines";
import { openPort, portUrl } from "./status";
import { IconButton } from "./ui";

/**
 * Title, one-line status and actions for a detail page. A text title also leads the window's title
 * (`subject` names the object when the title is markup or isn't its name; null leaves it out).
 */
export function DetailHeader({ title, status, actions, subject }: { title: ReactNode; status?: ReactNode; actions?: ReactNode; subject?: string | null }) {
  useTitleSubject(subject === undefined ? (typeof title === "string" ? title : null) : subject);
  return (
    <header className="detail-hero">
      <div className="detail-hero-text">
        <h1 translate="no">{title}</h1>
        {status && <div className="detail-meta">{status}</div>}
      </div>
      {actions && <div className="detail-actions">{actions}</div>}
    </header>
  );
}

/** Separates items in a `DetailHeader` status line. */
export function MetaItem({ children, title }: { children: ReactNode; title?: string }) {
  return (
    <span className="meta-item" title={title}>
      {children}
    </span>
  );
}

/** Smallest comfortable tile, in rem; wide tiles take two slots. */
const FACT_MIN_REM = 14;

/** How many slots each row should hold so rows come out even (3 + 2, not 4 + 1). */
export function balancedSlots(slots: number, fit: number) {
  if (slots <= 0 || fit <= 0) return 1;
  const rows = Math.ceil(slots / Math.max(1, fit));
  return Math.max(1, Math.ceil(slots / rows));
}

/**
 * `fold`: a detail page's facts, which fold into one line in a window under 760px tall (see
 * FactsFold), with `before` and `after`, more about the object that folds and opens with them.
 * Facts elsewhere, such as inside a tab, always show as tiles.
 */
export function Facts({ label, children, fold = false, before, after }: { label: string; children: ReactNode; fold?: boolean; before?: ReactNode; after?: ReactNode }) {
  const ref = useRef<HTMLDListElement>(null);
  const id = useId();
  const [fit, setFit] = useState(0);
  const slots = Children.toArray(children)
    .filter(isValidElement)
    .reduce((n, child) => n + ((child.props as { wide?: boolean }).wide ? 2 : 1), 0);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const measure = () => {
      const rem = parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
      const gap = parseFloat(getComputedStyle(el).columnGap) || 0;
      setFit(Math.max(1, Math.floor((el.clientWidth + gap) / (FACT_MIN_REM * rem + gap))));
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const perRow = balancedSlots(slots, fit || slots);
  const tiles = (
    <dl ref={ref} id={fold ? id : undefined} className="facts" aria-label={label} style={{ "--fact-cols": perRow } as CSSProperties}>
      {children}
    </dl>
  );
  return fold ? (
    <FactsFold label={label} tiles={ref} tilesId={id} before={before} after={after}>
      {tiles}
    </FactsFold>
  ) : (
    <>
      {before}
      {tiles}
      {after}
    </>
  );
}

export interface FactText {
  label: string;
  value: string;
  /** The value is an identifier, reference or command, shown in the code face. */
  code: boolean;
}

/** What the tile's own buttons, words for screen readers only and loading placeholders add: nothing. */
const UNDRAWN = ".fact-action, .visually-hidden, .skeleton, svg, script, style";

/** An element's text as it reads on screen: elements side by side get a space, list items a comma. */
function drawnText(root: Element) {
  let text = "";
  const walk = (el: Element) => {
    let afterElement = false;
    for (const node of el.childNodes) {
      if (node.nodeType === Node.TEXT_NODE) {
        text += node.textContent ?? "";
        afterElement = false;
      } else if (node instanceof Element && !node.matches(UNDRAWN)) {
        if (afterElement) text += node.matches("li") ? ", " : " ";
        walk(node);
        afterElement = true;
      }
    }
  };
  walk(root);
  return text.replace(/\s+/g, " ").trim();
}

/** Each tile's label and value as text, in order, skipping tiles still loading. */
export function readFacts(tiles: Element): FactText[] {
  const facts: FactText[] = [];
  for (const tile of tiles.children) {
    if (!tile.classList.contains("fact")) continue;
    const label = tile.querySelector(":scope > dt")?.textContent?.replace(/\s+/g, " ").trim() ?? "";
    const value = tile.querySelector(":scope > dd");
    const text = value ? drawnText(value) : "";
    if (label && text) facts.push({ label, value: text, code: !!value?.querySelector("code, .mono") });
  }
  return facts;
}

const sameFacts = (a: FactText[], b: FactText[]) => a.length === b.length && a.every((f, i) => f.label === b[i].label && f.value === b[i].value && f.code === b[i].code);

/**
 * The tiles folded into one line of labels and values, which opens them on demand. CSS shows the
 * line only below 760px of window height (`.facts-fold` in app.css); taller, the tiles show as
 * always. The line reads the tiles, so it says what they say without each page writing it twice.
 */
function FactsFold({ label, tiles, tilesId, before, after, children }: { label: string; tiles: RefObject<HTMLDListElement | null>; tilesId: string; before?: ReactNode; after?: ReactNode; children: ReactNode }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const [facts, setFacts] = useState<FactText[]>([]);

  useLayoutEffect(() => {
    const el = tiles.current;
    if (!el) return;
    const read = () => setFacts((was) => {
      const now = readFacts(el);
      return sameFacts(was, now) ? was : now;
    });
    read();
    const observer = new MutationObserver(read);
    observer.observe(el, { subtree: true, childList: true, characterData: true });
    return () => observer.disconnect();
  }, [tiles]);

  const toggle = () => setOpen((was) => !was);
  return (
    <div className="facts-fold" data-open={open || undefined}>
      {/* The chevron is the control; the rest of the line is a larger mouse target for it. */}
      <div className="facts-line" onClick={(e) => !(e.target as Element).closest("button") && toggle()}>
        <dl className="facts-line-items" aria-label={label} aria-hidden={open || undefined}>
          {facts.map((fact, i) => (
            <div key={`${i}-${fact.label}`} className="facts-line-item">
              <dt>{fact.label}</dt>
              <dd className={fact.code ? "mono" : undefined}>{fact.value}</dd>
            </div>
          ))}
        </dl>
        <IconButton
          size="sm"
          icon={ChevronDown}
          label={open ? t("detailLayout.facts.hide", "Hide Details") : t("detailLayout.facts.show", "Show Details")}
          tooltip={open ? t("detailLayout.facts.hideTooltip", "Hide details") : t("detailLayout.facts.showTooltip", "Show every detail")}
          aria-expanded={open}
          aria-controls={tilesId}
          onPress={toggle}
        />
      </div>
      {before != null && <div className="facts-more">{before}</div>}
      {children}
      {after != null && <div className="facts-more">{after}</div>}
    </div>
  );
}

export function Fact({ icon: Icon, label, children, wide = false, action }: { icon: LucideIcon; label: string; children: ReactNode; wide?: boolean; action?: ReactNode }) {
  return (
    <div className="fact" data-wide={wide || undefined} data-action={action ? true : undefined}>
      <dt>
        <span className="fact-icon" aria-hidden="true">
          <Icon size={16} />
        </span>
        {label}
      </dt>
      <dd>
        {children}
        {action && <span className="fact-action">{action}</span>}
      </dd>
    </div>
  );
}

export function CopyButton({
  value,
  label,
  copied: toast,
}: {
  value: string;
  label: string;
  /**
   * The toast once it's copied, as a whole sentence ("Copied the image ID"). Without it, an English
   * label's "Copy" turns into "Copied", and a label in another language gets "Copied to the clipboard".
   */
  copied?: string;
}) {
  const t = useT();
  const { notify } = useActivity();
  const [copied, setCopied] = useState(false);
  const anchor = useRef<HTMLSpanElement>(null);
  const copy = async () => {
    await navigator.clipboard.writeText(value);
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1400);
    // i18n-ignore: rewrites an English label's first word; a label in any other language gets the message below.
    const named = /^Copy\b/.test(label) ? label.replace(/^Copy/, "Copied") : null;
    notify({ tone: "ok", title: toast ?? named ?? t("detailLayout.copy.toast", "Copied to the clipboard") }, "info");
  };
  // Right-clicking the row or tile this button belongs to offers the same copy, unless the row
  // already has its own actions menu.
  useLayoutEffect(() => {
    const host = anchor.current?.closest("tr, .fact, [data-copy-scope]");
    if (host && !host.querySelector("[data-action-menu]")) registerMenu(host, { label, actions: [{ id: "copy", label, icon: Copy }], onAction: () => void copy() });
  });
  return (
    <span ref={anchor} className="action-menu-anchor">
      <IconButton size="sm" icon={copied ? Check : Copy} label={label} onPress={copy} />
    </span>
  );
}

function LiveEndpoint({ url, children }: { url: string; children: ReactNode }) {
  const t = useT();
  const { notify } = useActivity();
  const scope = useMenuScope({
    label: url,
    actions: [
      { id: "open", label: t("detailLayout.endpoint.open", "Open in Browser"), icon: ExternalLink },
      { id: "copy", label: t("detailLayout.endpoint.copy", "Copy Address"), icon: Copy, separatorBefore: true },
    ],
    onAction: (id) => {
      if (id === "open") openPort(url);
      else void navigator.clipboard.writeText(url).then(() => notify({ tone: "ok", title: t("detailLayout.endpoint.copied", "Copied address") }, "info"));
    },
  });
  return (
    <li ref={scope}>
      <AriaButton className="endpoint" data-state="live" onPress={() => openPort(url)}>
        {children}
        <span className="visually-hidden">{t("detailLayout.endpoint.openHint", ", open in your browser")}</span>
        <ExternalLink size={14} className="endpoint-go" aria-hidden="true" />
      </AriaButton>
    </li>
  );
}

function hostLabel(p: PortBinding) {
  const local = forwardedPort(p.hostIp, p.hostPort);
  if (local != null) return `localhost:${local}`;
  const ip = p.hostIp;
  const host = portsAreRemote() ? (portHost(ip) ?? ip) : !ip || ip === "0.0.0.0" || ip === "::" || ip === "127.0.0.1" ? "localhost" : ip.includes(":") ? `[${ip}]` : ip;
  return `${host}:${p.hostPort}`;
}

/**
 * Published ports as single-line endpoint pills. Running TCP ports open in the browser; anything
 * else explains why it can't.
 */
export function Endpoints({ ports, running }: { ports: PortBinding[]; running: boolean }) {
  useForwardedPorts();
  const t = useT();
  if (ports.length === 0) return <span className="subtle">{t("detailLayout.endpoints.none", "No ports published")}</span>;
  const unique = ports.filter((p, i) => ports.findIndex((q) => q.hostPort === p.hostPort && q.containerPort === p.containerPort && q.protocol === p.protocol) === i);
  return (
    <ul className="endpoints">
      {unique.map((p) => {
        const key = `${p.hostIp}-${p.hostPort}-${p.containerPort}-${p.protocol}`;
        const target = `${p.containerPort}/${p.protocol}`;
        const url = portUrl(p);
        if (p.hostPort == null) {
          return (
            <li key={key} className="endpoint" data-state="unpublished" title={t("detailLayout.endpoints.exposed", "Exposed by the image but not published to this computer")}>
              <span className="endpoint-host mono">{target}</span>
              <span className="endpoint-target">{t("detailLayout.endpoints.notPublished", "not published")}</span>
            </li>
          );
        }
        const body = (
          <>
            <Globe size={14} className="endpoint-icon" aria-hidden="true" />
            <span className="endpoint-host mono">{hostLabel(p)}</span>
            <span className="endpoint-target mono">
              <span aria-hidden="true">→ </span>
              <span className="visually-hidden"> {t("detailLayout.endpoints.toPort", "to container port")} </span>
              {target}
            </span>
          </>
        );
        if (!url || !running) {
          const elsewhere = portsAreRemote() && portHost(p.hostIp) == null;
          return (
            <li
              key={key}
              className="endpoint"
              data-state="idle"
              title={
                elsewhere
                  ? t("detailLayout.endpoints.remoteLoopback", "Published on the remote host's loopback, so only that computer reaches it")
                  : running
                    ? t("detailLayout.endpoints.notWeb", "{{protocol}} port, not a web address", { protocol: p.protocol.toUpperCase() })
                    : t("detailLayout.endpoints.stopped", "Start the container to open this port")
              }
            >
              {body}
            </li>
          );
        }
        return (
          <LiveEndpoint key={key} url={url}>
            {body}
          </LiveEndpoint>
        );
      })}
    </ul>
  );
}
