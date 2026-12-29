import { CircleCheck, CircleSlash, Copy, TriangleExclamationPoint } from "lucide-react";
import { Dialog, DialogTrigger, Heading, Popover } from "react-aria-components";
import type { DockerApiStatus, DockerEndpoint } from "../lib/api";
import { clientHosts, defaultPipeFor, type ClientGroup, type DefaultPipe } from "../lib/dockerClients";
import { useT } from "../lib/i18n";
import { CopyButton } from "./DetailLayout";
import { Lamp, type LampSpec } from "./status";
import { Button } from "./ui";

type Endpoint = Pick<DockerEndpoint, "address" | "dockerHost">;

/** What Testcontainers for Node.js does with a pipe it can't take from DOCKER_HOST. */
function NodeNote({ pipe }: { pipe: DefaultPipe }) {
  const t = useT();
  const lamp: LampSpec =
    pipe === "self" || pipe === "served"
      ? { tone: "ok", label: t("dockerClients.node.lamp.default", "Uses the default pipe"), icon: CircleCheck, filled: false }
      : pipe === "taken"
        ? { tone: "warn", label: t("dockerClients.node.lamp.taken", "Reaches another program"), icon: TriangleExclamationPoint }
        : { tone: "idle", label: t("dockerClients.node.lamp.off", "Can't reach Quayside"), icon: CircleSlash };
  const text = {
    self: t("dockerClients.node.self", "Finds this pipe by itself. Leave DOCKER_HOST unset."),
    served: t("dockerClients.node.served", "Reads no pipe from DOCKER_HOST. Leave it unset and it uses Windows' default pipe, which Quayside serves now."),
    taken: t("dockerClients.node.taken", "Reads no pipe from DOCKER_HOST, so it uses Windows' default pipe, which another program holds now."),
    off: t("dockerClients.node.off", "Reads no pipe from DOCKER_HOST, and Quayside isn't serving Windows' default pipe, so it can't reach Quayside from Windows."),
  }[pipe];
  return (
    <span className="client-host-note">
      <Lamp spec={lamp} />
      <span>{text}</span>
    </span>
  );
}

/**
 * Each Docker client's `DOCKER_HOST` for a pipe, with a copy button: the docker CLI, Go, Java and
 * Python read four slashes, .NET two, and Testcontainers for Node.js none. Null for a socket, which
 * every client reads the same way.
 */
export function ClientHostList({ endpoint, status }: { endpoint: Endpoint; status: Pick<DockerApiStatus, "endpoints"> | undefined }) {
  const t = useT();
  const hosts = clientHosts(endpoint);
  if (!hosts) return null;
  const names: Record<ClientGroup, string> = {
    four: t("dockerClients.group.four", "docker CLI, Go, Java and Python"),
    dotnet: t("dockerClients.group.dotnet", ".NET"),
    node: t("dockerClients.group.node", "Node.js"),
  };
  const copy: Record<ClientGroup, string> = {
    four: t("dockerClients.copy.four", "Copy DOCKER_HOST for the docker CLI, Go, Java and Python"),
    dotnet: t("dockerClients.copy.dotnet", "Copy DOCKER_HOST for .NET"),
    node: "",
  };
  return (
    <dl className="client-hosts">
      {hosts.map(({ group, host }) => (
        <div key={group} className="client-host" data-group={group}>
          <dt>{names[group]}</dt>
          <dd data-copy-scope={host ? "" : undefined}>
            {host ? (
              <>
                <code className="mono" translate="no">
                  {host}
                </code>
                <CopyButton value={host} label={copy[group]} />
              </>
            ) : (
              <NodeNote pipe={defaultPipeFor(endpoint, status)} />
            )}
          </dd>
        </div>
      ))}
    </dl>
  );
}

/** Copy for…: a pipe's `DOCKER_HOST` in the form each client reads, in a popover. */
export function CopyFor({ endpoint, status, pipe }: { endpoint: Endpoint; status: Pick<DockerApiStatus, "endpoints"> | undefined; pipe: string }) {
  const t = useT();
  return (
    <DialogTrigger>
      <Button size="sm" variant="quiet" icon={Copy} aria-label={t("dockerClients.copyFor.label", "Copy for… {{pipe}}", { pipe })}>
        {t("dockerClients.copyFor.button", "Copy for…")}
      </Button>
      <Popover className="popover client-hosts-popover" placement="bottom start" offset={4}>
        <Dialog className="client-hosts-dialog">
          <Heading slot="title" className="client-hosts-title">
            {t("dockerClients.copyFor.heading", "DOCKER_HOST for each client")}
          </Heading>
          <p className="client-hosts-address mono" translate="no">
            {endpoint.address}
          </p>
          <ClientHostList endpoint={endpoint} status={status} />
          <p className="client-hosts-source">{t("dockerClients.copyFor.source", "From running each client against Quayside's pipe.")}</p>
        </Dialog>
      </Popover>
    </DialogTrigger>
  );
}
