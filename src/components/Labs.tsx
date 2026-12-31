import { openUrl } from "@tauri-apps/plugin-opener";
import { useQueryClient } from "@tanstack/react-query";
import { Activity, Ban, BookOpen, ChevronRight, Download, FlaskConical, HardDrive, PackagePlus, RadioTower, RotateCw, Send, ShieldAlert, Wrench, type LucideIcon } from "lucide-react";
import { lazy, Suspense, useEffect, useId, useRef, useState, type ComponentType, type LazyExoticComponent } from "react";
import { Button as AriaButton, Link, Switch } from "react-aria-components";
import { useSearchParams } from "react-router";
import { useActivity } from "../lib/activity";
import { DOCS_URL } from "../lib/docs";
import { featuresApi, FEATURES_KEY, type EffectKind, type Feature, type FeatureEffect, type FeatureId } from "../lib/features";
import { changeable, lockLabel } from "../lib/labsFeatures";
import type { EngineErrorPayload } from "../lib/api";
import { useT } from "../lib/i18n";
import { LockTag } from "./LockTag";
import { Button } from "./ui";

/**
 * What a flag in KEEPS_AFTER_OFF shows once it goes off: what it still keeps, with a way to delete
 * it. Each feature adds its own, loaded only when it shows.
 */
const KEPT: Partial<Record<FeatureId, LazyExoticComponent<ComponentType<{ onDone: () => void }>>>> = {
  "change-timeline": lazy(() => import("./TimelineKept").then((m) => ({ default: m.TimelineKept }))),
};

/** The icon for each kind of change, beside its few words. */
export const EFFECT_ICONS: Record<EffectKind, LucideIcon> = {
  listens: RadioTower,
  downloads: Download,
  installs: PackagePlus,
  admin: ShieldAlert,
  background: Activity,
  changes: Wrench,
  writes: HardDrive,
  sends: Send,
};

/** What turning a flag on changes, one line each. */
export function EffectList({ effects, id }: { effects: FeatureEffect[]; id?: string }) {
  return (
    <ul className="labs-effects" id={id}>
      {effects.map((e) => {
        const Icon = EFFECT_ICONS[e.kind];
        return (
          <li key={e.text} data-kind={e.kind}>
            <Icon size={14} aria-hidden="true" />
            <span>{e.text}</span>
          </li>
        );
      })}
    </ul>
  );
}

/** Asks before a flag goes on the first time: what it changes, then Cancel (focused) or Turn On. */
export function ConfirmCard({ feature, busy, onCancel, onConfirm }: { feature: Feature; busy: boolean; onCancel: () => void; onConfirm: () => void }) {
  const t = useT();
  const titleId = useId();
  return (
    <div
      className="labs-confirm"
      role="group"
      aria-labelledby={titleId}
      aria-describedby={`${titleId}-detail`}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          onCancel();
        }
      }}
    >
      <p className="labs-confirm-title" id={titleId}>
        {t("labs.confirm.title", "Turn on {{feature}}?", { feature: feature.title })}
      </p>
      <div id={`${titleId}-detail`} className="labs-confirm-detail">
        <p>{t("labs.confirm.lead", "Turning it on:")}</p>
        <EffectList effects={feature.effects} />
        <p className="labs-confirm-note">
          {feature.restart
            ? t("labs.confirm.noteRestart", "It takes effect when Quayside restarts. You can turn it off here at any time.")
            : t("labs.confirm.note", "You can turn it off here at any time.")}
        </p>
      </div>
      <div className="labs-confirm-actions">
        <Button size="sm" autoFocus isDisabled={busy} onPress={onCancel}>
          {t("labs.confirm.cancel", "Cancel")}
        </Button>
        <Button size="sm" variant="primary" isPending={busy} isDisabled={busy} onPress={onConfirm}>
          {t("labs.confirm.turnOn", "Turn On")}
        </Button>
      </div>
    </div>
  );
}

/** One flag in Labs: its name and PREVIEW, what it does, what turning it on changes, and its switch. */
export function LabsFlag({ feature: f }: { feature: Feature }) {
  const t = useT();
  const client = useQueryClient();
  const { notify } = useActivity();
  const [params, setParams] = useSearchParams();
  const [open, setOpen] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const Kept = KEPT[f.id];
  const [kept, setKept] = useState(false);
  const toggle = useRef<HTMLLabelElement>(null);
  const nameId = useId();
  const summaryId = `${nameId}-summary`;
  const changesId = `${nameId}-changes`;
  const canChange = changeable(f);

  // The palette's Turn On sends a flag that hasn't been turned on before here, to show what it changes.
  const asked = params.get("confirm") === f.id;
  useEffect(() => {
    if (!asked) return;
    if (canChange && !f.on) setConfirming(true);
    setParams(
      (p) => {
        p.delete("confirm");
        return p;
      },
      { replace: true },
    );
  }, [asked, canChange, f.on, setParams]);

  // The palette's Turn Off sends a flag that keeps what it recorded here, to offer deleting it.
  const askedKept = params.get("kept") === f.id;
  useEffect(() => {
    if (!askedKept) return;
    if (!f.on && Kept) setKept(true);
    setParams(
      (p) => {
        p.delete("kept");
        return p;
      },
      { replace: true },
    );
  }, [askedKept, f.on, Kept, setParams]);

  const set = async (on: boolean) => {
    setBusy(true);
    try {
      client.setQueryData(FEATURES_KEY, await featuresApi.set(f.id, on));
      setConfirming(false);
      setKept(!on && !!Kept);
    } catch (e) {
      const title = on ? t("labs.flag.onFailed", "Couldn't turn on {{feature}}", { feature: f.title }) : t("labs.flag.offFailed", "Couldn't turn off {{feature}}", { feature: f.title });
      notify({ tone: "danger", title, description: (e as EngineErrorPayload).message }, "failure");
    } finally {
      setBusy(false);
      // The switch is disabled while it saves, which drops focus; give it back unless a card took it.
      requestAnimationFrame(() => {
        if (document.activeElement === document.body) toggle.current?.querySelector("input")?.focus();
      });
    }
  };
  const closeCard = () => {
    setConfirming(false);
    setKept(false);
    // Back to the switch the card came from.
    requestAnimationFrame(() => toggle.current?.querySelector("input")?.focus());
  };

  const pending = f.restart && f.on !== f.active;
  return (
    <div className="labs-flag" id={`labs-flag-${f.id}`} data-on={f.on || undefined} data-locked={f.lock ? "" : undefined} data-unavailable={f.available ? undefined : ""}>
      <div className="labs-flag-head">
        <div className="labs-flag-text">
          <h3 className="labs-flag-name">
            <span id={nameId}>{f.title}</span>
            <span className="labs-chip stencil">{t("labs.flag.preview", "Preview")}</span>
            {f.lock && <LockTag label={lockLabel(f.lock)} source={f.lock.by === "policy" ? f.lock.source : `QUAYSIDE_FEATURES=${f.lock.value}`} />}
          </h3>
          <p className="labs-flag-summary" id={summaryId}>
            {f.summary}
          </p>
          {!f.available && f.reason && (
            <p className="labs-flag-reason">
              <Ban size={14} aria-hidden="true" />
              {f.reason}
            </p>
          )}
          {pending && (
            <p className="labs-flag-pending" role="status">
              <RotateCw size={14} aria-hidden="true" />
              {f.on ? t("labs.flag.pendingOn", "Restart Quayside to finish turning it on.") : t("labs.flag.pendingOff", "Restart Quayside to finish turning it off.")}
            </p>
          )}
        </div>
        <Switch
          ref={toggle}
          className="switch labs-switch"
          aria-labelledby={nameId}
          aria-describedby={summaryId}
          isSelected={f.on}
          isDisabled={!canChange || busy}
          onChange={(on) => {
            if (on && !f.confirmed) setConfirming(true);
            else void set(on);
          }}
        >
          <span className="switch-track" aria-hidden="true">
            <span className="switch-thumb" />
          </span>
        </Switch>
      </div>
      <div className="labs-flag-more">
        <AriaButton className="labs-disclosure" aria-expanded={open} aria-controls={open ? changesId : undefined} onPress={() => setOpen((o) => !o)}>
          <ChevronRight size={14} className="labs-disclosure-chevron" aria-hidden="true" />
          {t("labs.flag.whatChanges", "What changes")}
        </AriaButton>
        <Link className="link labs-docs" aria-label={t("labs.flag.docsFor", "Docs for {{feature}}", { feature: f.title })} onPress={() => void openUrl(`${DOCS_URL}${f.docs}`)}>
          <BookOpen size={14} aria-hidden="true" />
          {t("labs.flag.docs", "Docs")}
        </Link>
      </div>
      {open && <EffectList id={changesId} effects={f.effects} />}
      {confirming && <ConfirmCard feature={f} busy={busy} onCancel={closeCard} onConfirm={() => void set(true).then(closeCard)} />}
      {kept && Kept && !f.on && (
        <Suspense fallback={null}>
          <Kept onDone={closeCard} />
        </Suspense>
      )}
    </div>
  );
}

/** Labs with nothing in it yet: what it's for, and where to read more. */
export function LabsEmpty({ hidden }: { hidden: number }) {
  const t = useT();
  return (
    <div className="labs-empty">
      <span className="labs-empty-art" aria-hidden="true">
        <FlaskConical size={22} />
      </span>
      <div className="labs-empty-text">
        <p className="labs-empty-title">{t("labs.empty.title", "No features in Labs right now")}</p>
        <p>
          {t(
            "labs.empty.body",
            "Features that change your system, need administrator rights, open a listener or run in the background arrive here first, off until you turn them on. Each one says what it changes before it does.",
          )}
        </p>
        {hidden > 0 && (
          <p className="labs-empty-hidden">
            {t("labs.empty.hidden", { one: "Your organization hides {{count}} feature here.", other: "Your organization hides {{count}} features here." }, { count: hidden })}
          </p>
        )}
        <Link className="link" onPress={() => void openUrl(`${DOCS_URL}labs`)}>
          {t("labs.empty.learn", "Learn about Labs")}
        </Link>
      </div>
    </div>
  );
}
