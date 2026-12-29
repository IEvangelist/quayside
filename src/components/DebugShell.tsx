import { useQuery } from "@tanstack/react-query";
import { Ban, Bug, Wrench } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Dialog, DialogTrigger, Heading, Popover, Radio, RadioGroup } from "react-aria-components";
import { engineNames, type EngineKind } from "../lib/api";
import { debugApi, enginesText, initialWay, STRATEGY_NAMES, TOOLBOXES, toolsOf, type DebugRequest, type DebugSession, type DebugStrategy, type DebugToolbox, type DebugWay } from "../lib/debugShell";
import { formatBytes } from "../lib/format";
import { Banner, Button, Segmented, SkeletonRows } from "./ui";

/** The engines that run Linux containers, which a debug shell's Linux tools can reach. */
const LINUX_ENGINES = (Object.keys(engineNames) as EngineKind[]).filter((k) => k !== "windows").length;

/** What a way does, in one sentence about this container. */
function wayText(way: DebugWay, name: string, toolbox: DebugToolbox, copyBytes: number | null, copyDir: string | null) {
  if (way.strategy === "toolbox") return `Runs ${TOOLBOXES[toolbox].name} beside ${name}, sharing its processes and network. Leaves the container untouched; its files are at /target.`;
  const size = copyBytes ? formatBytes(copyBytes) : "about 1 MB";
  return `Copies BusyBox (${size}) into ${name} at ${copyDir ?? "/.quayside-debug"} while the shell is open, and removes it after.`;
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
  // The panel replaces the terminal that had focus: it scrolls into view whole, and focus moves to
  // the way that's chosen, or to the heading when no way works here.
  useEffect(() => {
    if (!isVisible || focused.current || options.isPending) return;
    focused.current = true;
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
            {noShell ? "This image has no shell" : `Open a debug shell in ${containerName}`}
          </h2>
          <p>
            {noShell
              ? "Distroless and hardened images ship without one. A debug shell brings BusyBox's tools so you can look around inside."
              : "A debug shell brings BusyBox's tools to a container that's missing them, without changing its image."}
          </p>
        </div>
      </div>
      {options.isPending ? (
        <SkeletonRows rows={2} label="Checking what works for this container" />
      ) : options.isError ? (
        <Banner tone="danger" icon={Ban} title="Couldn't check this container" actions={<Button size="sm" onPress={() => void options.refetch()}>Try Again</Button>}>
          {options.error.message}
        </Banner>
      ) : (
        <>
          <RadioGroup className="debug-ways" aria-label="How to open the debug shell" value={way} onChange={(v) => setPicked(v as DebugStrategy)}>
            {options.data.ways.map((w) => (
              <Radio key={w.strategy} value={w.strategy} isDisabled={w.support !== "available"} className="debug-way">
                <span className="debug-way-mark" aria-hidden="true" />
                <span className="debug-way-body">
                  <span className="debug-way-name">
                    {STRATEGY_NAMES[w.strategy]}
                    {options.data.recommended === w.strategy && w.support === "available" && <span className="tag debug-way-tag">Recommended</span>}
                  </span>
                  <span className="debug-way-what">{wayText(w, containerName, toolbox, options.data.copyBytes, options.data.copyDir)}</span>
                  <span className="debug-way-engines">Works on {enginesText(w.engines, engineNames, LINUX_ENGINES)}.</span>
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
                Toolbox image
              </span>
              <Segmented
                label="Toolbox image"
                value={toolbox}
                onChange={setToolbox}
                options={[
                  { id: "busybox", label: `BusyBox, ${TOOLBOXES.busybox.size}` },
                  { id: "netshoot", label: `netshoot, ${TOOLBOXES.netshoot.size}` },
                ]}
              />
              <span className="debug-toolbox-hint">{TOOLBOXES[toolbox].summary}. Pulled the first time, pinned by digest.</span>
            </div>
          )}
          <div className="debug-choose-actions">
            <Button variant="primary" icon={Bug} isDisabled={!way} onPress={() => way && onOpen({ strategy: way, toolbox })}>
              Open Debug Shell
            </Button>
            {onUseShell && (
              <Button variant="quiet" onPress={onUseShell}>
                Use the Container's Shell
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
  return <span className="debug-chip stencil">Debug</span>;
}

/** Where things are in an open debug shell, for its toolbar. */
export function DebugWhere({ session }: { session: DebugSession }) {
  return session.strategy === "toolbox" ? (
    <span className="debug-where">
      The container's files are at <code translate="no">{session.filesAt === "/" ? "/" : session.filesAt}</code>
    </span>
  ) : (
    <span className="debug-where">
      BusyBox is in <code translate="no">{session.toolsAt}</code> until you close this shell
    </span>
  );
}

/** What the debug shell's tools are, grouped, in a popover from the toolbar. */
export function DebugTools({ session }: { session: DebugSession }) {
  const groups = toolsOf(session);
  return (
    <DialogTrigger>
      <Button size="sm" variant="quiet" icon={Wrench}>
        Tools
      </Button>
      <Popover className="popover debug-tools-popover" placement="bottom end" offset={4}>
        <Dialog className="debug-tools" aria-label={`Tools in ${session.tools}`}>
          <Heading slot="title" className="debug-tools-title">
            {session.tools}
          </Heading>
          <p>
            {session.strategy === "toolbox"
              ? "The container's processes show in ps, and the network is its own."
              : "They're on PATH after the container's own programs."}
          </p>
          <dl className="debug-tools-groups">
            {groups.map((g) => (
              <div key={g.name} className="debug-tools-group">
                <dt>{g.name}</dt>
                <dd>
                  {g.tools.map((t) => (
                    <code key={t} translate="no">
                      {t}
                    </code>
                  ))}
                </dd>
              </div>
            ))}
          </dl>
          <p className="debug-tools-more">
            {session.toolbox === "netshoot" ? (
              <>
                And more: type <code translate="no">ls /usr/bin</code>.
              </>
            ) : (
              <>
                About 400 in all: type <code translate="no">busybox --list</code>.
              </>
            )}
          </p>
        </Dialog>
      </Popover>
    </DialogTrigger>
  );
}
