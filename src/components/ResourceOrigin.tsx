import { Blocks, Boxes, ShipWheel, type LucideIcon } from "lucide-react";
import { Link } from "react-aria-components";
import { T, useT, type Translate } from "../lib/i18n";
import type { Origin } from "../lib/leftovers";

type Noun = "network" | "volume";

/** The origin as one line of plain text, for a tooltip or an accessible name. */
export function originText(origin: Origin, noun: Noun, t: Translate): string {
  switch (origin.kind) {
    case "builtin":
      return t("resources.networks.builtIn", "Built-in");
    case "cluster":
      return t("leftovers.origin.cluster", "Part of Quayside's Kubernetes cluster");
    case "app": {
      const line =
        noun === "network"
          ? t("leftovers.origin.appNetwork", "Network of the app {{app}}", { app: origin.app })
          : t("leftovers.origin.appVolume", "Volume of the app {{app}}", { app: origin.app });
      return origin.hasContainers ? line : `${line} · ${t("leftovers.origin.noContainers", "Its app has no containers")}`;
    }
    case "anonymous":
      return origin.container
        ? t("leftovers.origin.anonymousOf", "Anonymous, made by {{container}}", { container: origin.container.name })
        : t("leftovers.origin.anonymous", "Anonymous");
    default:
      return "";
  }
}

/** Where the origin leads: the app's page, the Kubernetes page, or the container that made a volume. */
export function originTarget(origin: Origin, t: Translate): { href: string; label: string; icon: LucideIcon } | null {
  switch (origin.kind) {
    case "app":
      return { href: `/apps/${encodeURIComponent(origin.app)}`, label: t("leftovers.open.app", "Open App"), icon: Blocks };
    case "cluster":
      return { href: "/kubernetes", label: t("leftovers.open.cluster", "Open Kubernetes"), icon: ShipWheel };
    case "anonymous":
      return origin.container ? { href: `/containers/${encodeURIComponent(origin.container.id)}`, label: t("leftovers.open.container", "Open Container"), icon: Boxes } : null;
    default:
      return null;
  }
}

/**
 * Where a network or volume came from. On a page's header line, the app, the cluster and the
 * container are links. Under a name in a list they're text: a second link under the name's own
 * would crowd its target, so the row's menu opens them (`originTarget`).
 */
export function OriginNote({ origin, noun, linked = true }: { origin: Origin; noun: Noun; linked?: boolean }) {
  const t = useT();
  const link = (href: string, text: string) =>
    linked ? (
      <Link className="link origin-link" href={href} translate="no">
        {text}
      </Link>
    ) : (
      <span translate="no">{text}</span>
    );
  switch (origin.kind) {
    case "builtin":
      return <>{t("resources.networks.builtIn", "Built-in")}</>;
    case "cluster":
      return linked ? (
        <Link className="link origin-link" href="/kubernetes">
          {t("leftovers.origin.cluster", "Part of Quayside's Kubernetes cluster")}
        </Link>
      ) : (
        <>{t("leftovers.origin.cluster", "Part of Quayside's Kubernetes cluster")}</>
      );
    case "app": {
      const app = link(`/apps/${encodeURIComponent(origin.app)}`, origin.app);
      return (
        <>
          {noun === "network" ? (
            <T id="leftovers.origin.appNetwork" message="Network of the app {{app}}" values={{ app }} />
          ) : (
            <T id="leftovers.origin.appVolume" message="Volume of the app {{app}}" values={{ app }} />
          )}
          {!origin.hasContainers && (
            <>
              {" · "}
              <span className="origin-orphan">{t("leftovers.origin.noContainers", "Its app has no containers")}</span>
            </>
          )}
        </>
      );
    }
    case "anonymous":
      return origin.container ? (
        <T
          id="leftovers.origin.anonymousOf"
          message="Anonymous, made by {{container}}"
          values={{ container: link(`/containers/${encodeURIComponent(origin.container.id)}`, origin.container.name) }}
        />
      ) : (
        <>{t("leftovers.origin.anonymous", "Anonymous")}</>
      );
    default:
      return null;
  }
}

/** The sentence a confirmation leads with before deleting a part of Quayside's cluster by hand. */
export function clusterWarning(noun: Noun, t: Translate): string {
  return noun === "network"
    ? t("leftovers.remove.clusterNetwork", "Quayside's Kubernetes cluster uses this network. Without it, the cluster can't start.")
    : t("leftovers.remove.clusterVolume", "Quayside's Kubernetes cluster uses this volume. Without it, the cluster can't start.");
}

/** The origin under a name in a list row: one line of text, cut with an ellipsis, whole on hover. */
export function OriginSub({ origin, noun }: { origin: Origin; noun: Noun }) {
  const t = useT();
  if (origin.kind === "none") return null;
  return (
    <span className="cell-sub truncate" title={originText(origin, noun, t)}>
      <OriginNote origin={origin} noun={noun} linked={false} />
    </span>
  );
}
