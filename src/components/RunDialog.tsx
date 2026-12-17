import { useQueryClient } from "@tanstack/react-query";
import { Check, Plus, TriangleExclamationPoint, X } from "lucide-react";
import { useEffect, useId, useMemo, useState } from "react";
import { Checkbox, Dialog, Heading, Input, Label, Modal, ModalOverlay, Text, TextField } from "react-aria-components";
import { api, type EngineErrorPayload, type RunSpec } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { useContainers, useInspect, useVolumes } from "../lib/queries";
import { Banner, Button, IconButton, PlayIcon, Segmented } from "./ui";

type PortRow = { id: number; host: string; container: string; protocol: "tcp" | "udp" };
type EnvRow = { id: number; key: string; value: string };
type VolumeRow = { id: number; source: string; target: string; readOnly: boolean };
type Restart = NonNullable<RunSpec["restart"]>;

let nextId = 1;
const newId = () => nextId++;

interface ImageConfig {
  Config?: { ExposedPorts?: Record<string, unknown> | null; Cmd?: string[] | null; Entrypoint?: string[] | null };
}

const portNumber = (value: string) => {
  const n = Number(value);
  return value.trim() !== "" && Number.isInteger(n) && n >= 1 && n <= 65535 ? n : null;
};

/**
 * Runs an image as a new container with published ports, environment variables, volumes, a
 * command override and a restart policy. Ports the image exposes are pre-filled.
 */
export function RunDialog({ image, onClose }: { image: string | null; onClose: () => void }) {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const inspect = useInspect("image", image ?? undefined);
  const containers = useContainers();
  const volumes = useVolumes();
  const volumeListId = useId();

  const [name, setName] = useState("");
  const [ports, setPorts] = useState<PortRow[]>([]);
  const [env, setEnv] = useState<EnvRow[]>([]);
  const [mounts, setMounts] = useState<VolumeRow[]>([]);
  const [command, setCommand] = useState("");
  const [restart, setRestart] = useState<Restart>("no");
  const [submitted, setSubmitted] = useState(false);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<EngineErrorPayload | null>(null);

  const config = (inspect.data as ImageConfig | undefined)?.Config;

  // Reset for each image and pre-fill the ports it declares with EXPOSE.
  useEffect(() => {
    if (!image) return;
    setName("");
    setEnv([]);
    setMounts([]);
    setCommand("");
    setRestart("no");
    setSubmitted(false);
    setError(null);
    setPorts([]);
  }, [image]);

  useEffect(() => {
    const exposed = Object.keys(config?.ExposedPorts ?? {});
    if (!image || exposed.length === 0) return;
    setPorts((current) =>
      current.length > 0
        ? current
        : exposed.map((key) => {
            const [port, protocol] = key.split("/");
            return { id: newId(), host: port, container: port, protocol: protocol === "udp" ? "udp" : "tcp" };
          }),
    );
  }, [config, image]);

  const takenPorts = useMemo(() => {
    const map = new Map<string, string>();
    for (const c of containers.data ?? []) {
      if (c.state !== "running") continue;
      for (const p of c.ports) if (p.hostPort != null) map.set(`${p.hostPort}/${p.protocol}`, c.name);
    }
    return map;
  }, [containers.data]);

  const portProblem = (row: PortRow): string | null => {
    if (portNumber(row.container) == null) return "Enter a container port from 1 to 65535.";
    if (row.host.trim() !== "" && portNumber(row.host) == null) return "Enter a host port from 1 to 65535, or leave it empty for a random one.";
    const host = portNumber(row.host);
    if (host != null) {
      const owner = takenPorts.get(`${host}/${row.protocol}`);
      if (owner) return `Port ${host} is already published by ${owner}.`;
      if (ports.some((p) => p.id !== row.id && portNumber(p.host) === host && p.protocol === row.protocol)) return `Port ${host} is used twice.`;
    }
    return null;
  };
  const envProblem = (row: EnvRow) => (/^[A-Za-z_][A-Za-z0-9_]*$/.test(row.key.trim()) ? null : "Use letters, numbers and _, not starting with a number.");
  const mountProblem = (row: VolumeRow) =>
    !row.source.trim() ? "Choose a volume or a folder on this PC." : !row.target.trim().startsWith("/") ? "Use an absolute path inside the container, like /data." : null;

  const problems = [...ports.map(portProblem), ...env.map(envProblem), ...mounts.map(mountProblem)].filter(Boolean);
  const defaultCommand = [...(config?.Entrypoint ?? []), ...(config?.Cmd ?? [])].join(" ");

  const submit = async () => {
    setSubmitted(true);
    if (!image || problems.length > 0) return;
    setPending(true);
    setError(null);
    const spec: RunSpec = {
      image,
      name: name.trim() || undefined,
      ports: ports.map((p) => ({ hostPort: portNumber(p.host), containerPort: portNumber(p.container)!, protocol: p.protocol })),
      env: env.map((e) => ({ key: e.key.trim(), value: e.value })),
      volumes: mounts.map((m) => ({ source: m.source.trim(), target: m.target.trim(), readOnly: m.readOnly })),
      command: command.trim() || undefined,
      restart,
    };
    try {
      const id = await api.runContainer(engine, spec);
      void queryClient.invalidateQueries({ queryKey: [engine, "containers"] });
      notify(
        { tone: "ok", title: `Started ${spec.name ?? image}`, action: id ? { label: "View Container", href: `/containers/${encodeURIComponent(id)}` } : undefined },
        "success",
      );
      onClose();
    } catch (e) {
      setError(e as EngineErrorPayload);
    } finally {
      setPending(false);
    }
  };

  return (
    <ModalOverlay className="modal-overlay" isOpen={image !== null} onOpenChange={(open) => !open && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog">
          <form
            className="run-form"
            onSubmit={(event) => {
              event.preventDefault();
              void submit();
            }}
          >
            <div>
              <Heading slot="title" className="dialog-title">
                Run a Container
              </Heading>
              <p className="muted mono" translate="no">
                {image}
              </p>
            </div>

            {error && (
              <Banner tone="danger" icon={TriangleExclamationPoint} title="The container didn't start">
                {error.message}
              </Banner>
            )}

            <TextField className="field" value={name} onChange={setName} name="container-name">
              <Label className="field-label">Name</Label>
              <Input className="input mono" placeholder="Leave empty for a generated name…" spellCheck={false} autoComplete="off" />
            </TextField>

            <fieldset className="run-section">
              <legend className="field-label">Ports</legend>
              <Text className="field-description">
                Publish container ports to Windows. Leave the host port empty to pick a free one.
              </Text>
              {ports.map((row) => {
                const problem = submitted || row.host || row.container ? portProblem(row) : null;
                const update = (patch: Partial<PortRow>) => setPorts((list) => list.map((p) => (p.id === row.id ? { ...p, ...patch } : p)));
                return (
                  <div key={row.id} className="run-row-wrap">
                    <div className="run-row run-row-port">
                      <Input
                        className="input mono"
                        aria-label="Host port"
                        inputMode="numeric"
                        placeholder="Host…"
                        value={row.host}
                        onChange={(e) => update({ host: e.target.value })}
                        aria-invalid={!!problem || undefined}
                      />
                      <span className="subtle" aria-hidden="true">
                        →
                      </span>
                      <Input
                        className="input mono"
                        aria-label="Container port"
                        inputMode="numeric"
                        placeholder="Container…"
                        value={row.container}
                        onChange={(e) => update({ container: e.target.value })}
                      />
                      <Segmented
                        label="Protocol"
                        value={row.protocol}
                        onChange={(protocol) => update({ protocol })}
                        options={[
                          { id: "tcp", label: "TCP" },
                          { id: "udp", label: "UDP" },
                        ]}
                      />
                      <IconButton size="sm" label="Remove port" icon={X} onPress={() => setPorts((list) => list.filter((p) => p.id !== row.id))} />
                    </div>
                    {problem && (
                      <p className="field-error" role="alert">
                        {problem}
                      </p>
                    )}
                  </div>
                );
              })}
              <Button size="sm" variant="quiet" icon={Plus} onPress={() => setPorts((list) => [...list, { id: newId(), host: "", container: "", protocol: "tcp" }])}>
                Add Port
              </Button>
            </fieldset>

            <fieldset className="run-section">
              <legend className="field-label">Environment variables</legend>
              {env.map((row) => {
                const problem = submitted || row.key ? envProblem(row) : null;
                const update = (patch: Partial<EnvRow>) => setEnv((list) => list.map((e) => (e.id === row.id ? { ...e, ...patch } : e)));
                return (
                  <div key={row.id} className="run-row-wrap">
                    <div className="run-row run-row-env">
                      <Input className="input mono" aria-label="Variable name" placeholder="NAME…" value={row.key} onChange={(e) => update({ key: e.target.value })} spellCheck={false} />
                      <span className="subtle" aria-hidden="true">
                        =
                      </span>
                      <Input className="input mono" aria-label="Value" placeholder="value…" value={row.value} onChange={(e) => update({ value: e.target.value })} spellCheck={false} autoComplete="off" />
                      <IconButton size="sm" label="Remove variable" icon={X} onPress={() => setEnv((list) => list.filter((e) => e.id !== row.id))} />
                    </div>
                    {problem && <p className="field-error">{problem}</p>}
                  </div>
                );
              })}
              <Button size="sm" variant="quiet" icon={Plus} onPress={() => setEnv((list) => [...list, { id: newId(), key: "", value: "" }])}>
                Add Variable
              </Button>
            </fieldset>

            <fieldset className="run-section">
              <legend className="field-label">Volumes</legend>
              <Text className="field-description">Mount a named volume, or a Windows folder like C:\projects\app.</Text>
              <datalist id={volumeListId}>
                {(volumes.data ?? []).map((v) => (
                  <option key={v.name} value={v.name} />
                ))}
              </datalist>
              {mounts.map((row) => {
                const problem = submitted || row.source || row.target ? mountProblem(row) : null;
                const update = (patch: Partial<VolumeRow>) => setMounts((list) => list.map((m) => (m.id === row.id ? { ...m, ...patch } : m)));
                return (
                  <div key={row.id} className="run-row-wrap">
                    <div className="run-row run-row-volume">
                      <Input className="input mono" aria-label="Volume or folder" placeholder="Volume or folder…" list={volumeListId} value={row.source} onChange={(e) => update({ source: e.target.value })} spellCheck={false} />
                      <span className="subtle" aria-hidden="true">
                        →
                      </span>
                      <Input className="input mono" aria-label="Path in container" placeholder="/data…" value={row.target} onChange={(e) => update({ target: e.target.value })} spellCheck={false} />
                      <Checkbox className="checkbox" isSelected={row.readOnly} onChange={(readOnly) => update({ readOnly })}>
                        {({ isSelected }) => (
                          <>
                            <span className="checkbox-box" aria-hidden="true">
                              {isSelected && <Check size={12} strokeWidth={3} />}
                            </span>
                            Read-only
                          </>
                        )}
                      </Checkbox>
                      <IconButton size="sm" label="Remove volume" icon={X} onPress={() => setMounts((list) => list.filter((m) => m.id !== row.id))} />
                    </div>
                    {problem && <p className="field-error">{problem}</p>}
                  </div>
                );
              })}
              <Button size="sm" variant="quiet" icon={Plus} onPress={() => setMounts((list) => [...list, { id: newId(), source: "", target: "", readOnly: false }])}>
                Add Volume
              </Button>
            </fieldset>

            <TextField className="field" value={command} onChange={setCommand} name="command">
              <Label className="field-label">Command</Label>
              <Input className="input mono" placeholder={config?.Cmd?.length ? `${config.Cmd.join(" ")}…` : "Arguments after the image…"} spellCheck={false} autoComplete="off" />
              <Text slot="description" className="field-description">
                {defaultCommand ? (
                  <>
                    Leave empty to use the image's default: <span className="mono">{defaultCommand}</span>
                  </>
                ) : (
                  "Leave empty to use the image's default command."
                )}
              </Text>
            </TextField>

            <div className="field">
              <span className="field-label" id="restart-label">
                Restart
              </span>
              <Segmented<Restart>
                label="Restart policy"
                value={restart}
                onChange={setRestart}
                options={[
                  { id: "no", label: "Never" },
                  { id: "on-failure", label: "On Failure" },
                  { id: "unless-stopped", label: "Unless Stopped" },
                  { id: "always", label: "Always" },
                ]}
              />
            </div>

            <div className="dialog-actions">
              <Button onPress={onClose}>Cancel</Button>
              <Button type="submit" variant="primary" icon={PlayIcon} isPending={pending}>
                Run Container
              </Button>
            </div>
          </form>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
