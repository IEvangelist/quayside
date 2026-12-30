import { useQuery } from "@tanstack/react-query";
import { Ban, Bug, Wrench } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Dialog, DialogTrigger, Heading, Popover, Radio, RadioGroup } from "react-aria-components";
import { engineNames, type EngineKind } from "../lib/api";
import { debugApi, initialWay, STRATEGY_NAMES, TOOLBOXES, toolsOf, worksOnText, type DebugRequest, type DebugSession, type DebugStrategy, type DebugToolbox, type DebugWay } from "../lib/debugShell";
import { focusIsStill } from "../lib/focus";
import { formatBytes } from "../lib/format";
import { T, useT, type Translate } from "../lib/i18n";
import { Banner, Button, Segmented, SkeletonRows } from "./ui";

/** The engines that run Linux containers, which a debug shell's Linux tools can reach. */
const LINUX_ENGINES = (Object.keys(engineNames) as EngineKind[]).filter((k) => k !== "windows").length;

/** What a way does, in one sentence about this container. */
function wayText(t: Translate, way: DebugWay, name: string, toolbox: DebugToolbox, copyBytes: number | null, copyDir: string | null) {
  if (way.strategy === "toolbox")
    return t("debugShell.way.toolbox", "Runs {{toolbox}} beside {{name}}, sharing its processes and network. Leaves the container untouched; its files are at /target.", { toolbox: TOOLBOXES[toolbox].name, name });
  const size = copyBytes ? formatBytes(copyBytes) : t("debugShell.way.copySize", "about 1 MB");
  return t("debugShell.way.copy", "Copies BusyBox ({{size}}) into {{name}} at {{folder}} while the shell is open, and removes it after.", { size, name, folder: copyDir ?? "/.quayside-debug" });
}

/**
 * The choice between a toolbox beside the container and BusyBox copied into it, shown when an image
 * has no shell or someone asks for a debug shell. Reads the container's options once, on demand.
 */
export function DebugChooser({
  engine,
  containerId,
  containerName,
  noShell,
  isVisible,
  initial,
  onOpen,
  onUseShell,
}: {
  engine: EngineKind;
  containerId: string;
  containerName: string;
  noShell: boolean;
  isVisible: boolean;
  initial: DebugRequest | null;
  onOpen: (request: DebugRequest) => void;
  /** Back to the container's own shell, when it has one. */
  onUseShell?: () => void;
}) {
  const t = useT();
  const options = useQuery({
    queryKey: [engine, "debug-options", containerId],
    queryFn: () => debugApi.options(engine, containerId),
    staleTime: 30_000,
    retry: false,
  });
  const [picked, setPicked] = useState<DebugStrategy | null>(initial?.strategy ?? null);
  const [toolbox, setToolbox] = useState<DebugToolbox>(initial?.toolbox ?? "busybox");
  const way = initialWay(options.data, picked);
  const panel = useRef<HTMLElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const focused = useRef(false);
  /** Set while the panel shows and waits for the container's options: what had focus then. */
  const waited = useRef<{ from: Element | null } | null>(null);
  // The panel replaces the terminal that had focus: it scrolls into view whole, and focus moves to
  // the way that's chosen, or to the heading when no way works here. After a wait for the options,
  // someone who has moved focus meanwhile keeps their place.
  useEffect(() => {
    if (focused.current) return;
    if (!isVisible) {
      waited.current = null;
      return;
    }
    if (options.isPending) {
      waited.current = { from: document.activeElement };
      return;
    }
    focused.current = true;
    if (waited.current && !focusIsStill({ from: waited.current.from, within: [panel.current] })) return;
    const chosen = panel.current?.querySelector<HTMLInputElement>('input[type="radio"]:checked');
    panel.current?.scrollIntoView?.({ block: "nearest" });
    (chosen ?? heading.current)?.focus({ preventScroll: true });
  }, [isVisible, options.isPending, way]);

  return (
    <section className="debug-choose" aria-labelledby="debug-choose-title" ref={panel}>
      <div className="debug-choose-head">
        <span className="debug-choose-icon" aria-hidden="true">
          <Bug size={20} />
        </span>
        <div className="debug-choose-intro">
          <h2 id="debug-choose-title" className="debug-choose-title" ref={heading} tabIndex={-1}>
            {noShell ? t("debugShell.chooser.noShell.title", "This image has no shell") : t("debugShell.chooser.title", "Open a debug shell in {{name}}", { name: containerName })}
          </h2>
          <p>
            {noShell
              ? t("debugShell.chooser.noShell.intro", "Distroless and hardened images ship without one. A debug shell brings BusyBox's tools so you can look around inside.")
              : t("debugShell.chooser.intro", "A debug shell brings BusyBox's tools to a container that's missing them, without changing its image.")}
          </p>
        </div>
      </div>
      {options.isPending ? (
        <SkeletonRows rows={2} label={t("debugShell.chooser.checking", "Checking what works for this container")} />
      ) : options.isError ? (
        <Banner
          tone="danger"
          icon={Ban}
          title={t("debugShell.chooser.failed", "Couldn't check this container")}
          actions={
            <Button size="sm" onPress={() => void options.refetch()}>
              {t("debugShell.chooser.retry", "Try Again")}
            </Button>
          }
        >
          {options.error.message}
        </Banner>
      ) : (
        <>
          <RadioGroup className="debug-ways" aria-label={t("debugShell.ways.label", "How to open the debug shell")} value={way} onChange={(v) => setPicked(v as DebugStrategy)}>
            {options.data.ways.map((w) => (
              <Radio key={w.strategy} value={w.strategy} isDisabled={w.support !== "available"} className="debug-way">
                <span className="debug-way-mark" aria-hidden="true" />
                <span className="debug-way-body">
                  <span className="debug-way-name">
                    {STRATEGY_NAMES[w.strategy]}
                    {options.data.recommended === w.strategy && w.support === "available" && <span className="tag debug-way-tag">{t("debugShell.way.recommended", "Recommended")}</span>}
                  </span>
                  <span className="debug-way-what">{wayText(t, w, containerName, toolbox, options.data.copyBytes, options.data.copyDir)}</span>
                  <span className="debug-way-engines">{worksOnText(w.engines, engineNames, LINUX_ENGINES)}</span>
                  {w.support === "unsupported" && (
                    <span className="debug-way-why">
                      <Ban size={14} aria-hidden="true" />
                      {w.reason}
                    </span>
                  )}
                </span>
              </Radio>
            ))}
          </RadioGroup>
          {way === "toolbox" && (
            <div className="debug-toolbox">
              <span className="debug-toolbox-label" id="debug-toolbox-label">
                {t("debugShell.toolbox.label", "Toolbox image")}
              </span>
              <Segmented
                label={t("debugShell.toolbox.label", "Toolbox image")}
                value={toolbox}
                onChange={setToolbox}
                options={[
                  { id: "busybox", label: t("debugShell.toolbox.busybox", "BusyBox, {{size}}", { size: TOOLBOXES.busybox.size }) },
                  { id: "netshoot", label: t("debugShell.toolbox.netshoot", "netshoot, {{size}}", { size: TOOLBOXES.netshoot.size }) },
                ]}
              />
              <span className="debug-toolbox-hint">{t("debugShell.toolbox.hint", "{{summary}}. Pulled the first time, pinned by digest.", { summary: TOOLBOXES[toolbox].summary })}</span>
            </div>
          )}
          <div className="debug-choose-actions">
            <Button variant="primary" icon={Bug} isDisabled={!way} onPress={() => way && onOpen({ strategy: way, toolbox })}>
              {t("debugShell.open", "Open Debug Shell")}
            </Button>
            {onUseShell && (
              <Button variant="quiet" onPress={onUseShell}>
                {t("debugShell.useShell", "Use the Container's Shell")}
              </Button>
            )}
          </div>
        </>
      )}
    </section>
  );
}

/** The DEBUG stencil chip a debug shell's toolbar carries, so it's never taken for the container's own. */
export function DebugChip() {
  const t = useT();
  return <span className="debug-chip stencil">{t("debugShell.chip", "Debug")}</span>;
}

/** Where things are in an open debug shell, for its toolbar. */
export function DebugWhere({ session }: { session: DebugSession }) {
  return session.strategy === "toolbox" ? (
    <span className="debug-where">
      <T id="debugShell.where.files" message="The container's files are at {{path}}" values={{ path: <code translate="no">{session.filesAt === "/" ? "/" : session.filesAt}</code> }} />
    </span>
  ) : (
    <span className="debug-where">
      <T id="debugShell.where.tools" message="BusyBox is in {{path}} until you close this shell" values={{ path: <code translate="no">{session.toolsAt}</code> }} />
    </span>
  );
}

/** What the debug shell's tools are, grouped, in a popover from the toolbar. */
export function DebugTools({ session }: { session: DebugSession }) {
  const t = useT();
  const groups = toolsOf(session);
  return (
    <DialogTrigger>
      <Button size="sm" variant="quiet" icon={Wrench}>
        {t("debugShell.tools.button", "Tools")}
      </Button>
      <Popover className="popover debug-tools-popover" placement="bottom end" offset={4}>
        <Dialog className="debug-tools" aria-label={t("debugShell.tools.label", "Tools in {{tools}}", { tools: session.tools })}>
          <Heading slot="title" className="debug-tools-title">
            {session.tools}
          </Heading>
          <p>
            {session.strategy === "toolbox"
              ? t("debugShell.tools.toolbox", "The container's processes show in ps, and the network is its own.")
              : t("debugShell.tools.copy", "They're on PATH after the container's own programs.")}
          </p>
          <dl className="debug-tools-groups">
            {groups.map((g) => (
              <div key={g.name} className="debug-tools-group">
                <dt>{g.name}</dt>
                <dd>
                  {g.tools.map((tool) => (
                    <code key={tool} translate="no">
                      {tool}
                    </code>
                  ))}
                </dd>
              </div>
            ))}
          </dl>
          <p className="debug-tools-more">
            {session.toolbox === "netshoot" ? (
              <T
                id="debugShell.tools.more.netshoot"
                message="And more: type {{command}}."
                values={{
                  // i18n-ignore: a command, typed as it is.
                  command: <code translate="no">ls /usr/bin</code>,
                }}
              />
            ) : (
              <T
                id="debugShell.tools.more.busybox"
                message="About 400 in all: type {{command}}."
                values={{
                  // i18n-ignore: a command, typed as it is.
                  command: <code translate="no">busybox --list</code>,
                }}
              />
            )}
          </p>
        </Dialog>
      </Popover>
    </DialogTrigger>
  );
}
