/**
 * Network Doctor (docs/specs/w2-network-doctor.md): Diagnostics > Network Doctor and Trace a
 * Request's Through the Host mode. A run streams its steps in the waves the backend runs them in,
 * with the sentences the backend writes, and each scenario is one of the networks the doctor was
 * built for. Trust adds the certificate, so running again in the interception scenario finds it
 * trusted.
 */
import type { EngineErrorPayload, EngineKind } from "../../../src/lib/api";
import type { DoctorContext, DoctorFix, DoctorReport, DoctorRequest, DoctorStep, DoctorVerdict, Hop, HopView } from "../../../src/lib/doctor";
import type { StepStatus } from "../../../src/lib/netdiag";
import { job, sender, type Handler } from "../plumbing";
import { NOW, hex } from "../util";
import { containerList, engines, onLinux, onMac, scenario } from "../world";

const ID = "w2-network-doctor";

export const scenarios = {
  [`${ID}-interception`]: "Your network re-signs HTTPS with Contoso TLS Inspection Root: this PC trusts it, containers don't, and Trust fixes that",
  [`${ID}-vpn-overlap`]: "Cisco AnyConnect routes 172.16.0.0/12 through the VPN, over the shop app's networks and the default bridge",
  [`${ID}-dns-mismatch`]: "This PC resolves *.contoso.com through the VPN's DNS; where the engine runs, those names don't resolve",
  [`${ID}-proxy`]: "The network only lets connections out through proxy.contoso.com:8080, and new containers connect directly",
  [`${ID}-mtu`]: "A VPN carries packets of 1400 bytes at most, so large TLS handshakes from containers stall",
  [`${ID}-helper`]: "The engine doesn't have the helper image yet, so the first run pulls it",
  [`${ID}-error`]: "The engine stops answering as the run starts",
};

const is = (name: string) => scenario === `${ID}-${name}`;

const DEFAULT_TARGET = "registry-1.docker.io";
const PROXY = "proxy.contoso.com:8080";
const ROOT = "Contoso TLS Inspection Root";
const ROOT_FINGERPRINT = hex("doctor:contoso-root");
const BUSYBOX = "busybox:1.37";

// Starting from an existing container joins its network namespace, which Apple's containers don't share.
for (const e of engines) {
  e.capabilities.push(
    e.kind === "apple"
      ? { feature: "network.doctor.source", support: "unsupported", reason: "Each of Apple's containers runs in a VM of its own, so Network Doctor starts a new container instead." }
      : { feature: "network.doctor.source", support: "available" },
  );
}

let pulled = !is("helper");
let trusted = false;

const windows = !onMac && !onLinux;
const here = onMac ? "this Mac" : onLinux ? "this computer" : "this PC";
const capital = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);
const possessive = (name: string) => (name.endsWith("s") ? `${name}'` : `${name}'s`);
const authority = (host: string, port: number) => (host.includes(":") ? `[${host}]:${port}` : `${host}:${port}`);

/** A few made-up public addresses for a host, the same each time. */
function addresses(host: string): string[] {
  if (host === DEFAULT_TARGET) return ["98.85.153.80", "18.214.95.29", "54.236.113.205", "44.208.254.194"];
  if (/^[\d.]+$/.test(host) || host.includes(":")) return [host];
  const h = hex(`doctor:${host}`, 8);
  const n = (i: number) => parseInt(h.slice(i * 2, i * 2 + 2), 16);
  return [`104.${16 + (n(0) % 16)}.${n(1)}.${n(2) % 250}`, `172.${64 + (n(3) % 4)}.${n(1)}.${n(0) % 250}`];
}
const short = (list: string[]) => (list.length <= 2 ? list.join(" and ") : `${list.slice(0, 2).join(", ")} and ${list.length - 2} more`);

interface Target {
  shown: string;
  host: string;
  port: number;
  tls: boolean;
  url: string;
}

function target(input: string | null): Target {
  const shown = (input ?? "").trim() || DEFAULT_TARGET;
  const url = /^https?:\/\//i.test(shown);
  const authorityPart = shown.replace(/^https?:\/\//i, "").split(/[/?#]/)[0];
  const [host, port] = authorityPart.split(":");
  const tls = url ? /^https:/i.test(shown) : port !== "80";
  const p = port ? Number(port) : tls ? 443 : 80;
  const base = `${tls ? "https" : "http"}://${host}${p === (tls ? 443 : 80) ? "" : `:${p}`}/`;
  return { shown, host: host.toLowerCase(), port: p, tls, url: url ? shown : base };
}

const fail = (message: string): Promise<never> => Promise.reject({ code: "invalidInput", message, detail: null } satisfies EngineErrorPayload);

// ───────────── One run ─────────────

/** When each step starts and finishes, in waves of about 350 ms: independent steps run side by side. */
const WAVES: Record<string, [number, number]> = {
  probe: [0, 2],
  containerProxy: [0, 1],
  containerDns: [2, 3],
  containerTcp: [2, 3],
  containerTls: [3, 4],
  containerMtu: [2, 4],
  engineDns: [1, 3],
  engineProxy: [0, 2],
  hostDns: [0, 1],
  hostTcp: [0, 1],
  hostTls: [0, 2],
  wsl: [0, 2],
  routes: [1, 3],
  ports: [0, 1],
  proxy: [4, 5],
  target: [0, 4],
};
const LAST_WAVE = 5;

type Step = Omit<DoctorStep, "status"> & { status: StepStatus };

function step(id: string, hop: Hop, title: string, status: StepStatus, summary: string, explanation: string | null, evidence: { command: string; output: string }[], elapsedMs: number | null): Step {
  return { id, hop, title, status, summary, explanation, evidence, elapsedMs };
}

interface Built {
  report: DoctorReport;
}

function build(engine: EngineKind, request: DoctorRequest): Built {
  const info = engines.find((e) => e.kind === engine);
  const name = info?.displayName ?? engine;
  const cli = engine === "wslc" ? "wslc" : engine === "apple" ? "container" : engine;
  const t = target(request.target);
  const found = request.source ? containerList().find((c) => c.id === request.source || c.name === request.source) : undefined;
  const source = found?.name ?? null;
  const src = source ?? "a new container";
  const Src = source ?? "A new container";
  const vm = engine !== "apple" && !(engine === "podman" && onLinux);
  const wslVm = windows && engine !== "apple";
  const helper = `quayside-helper-doctor-${hex(`doctor:${t.host}:${source}`, 6)}`;
  const run = (command: string) => (source ? `${cli} run --rm --network container:${source} ${BUSYBOX} ${command}` : `${cli} run --rm ${BUSYBOX} ${command}`);

  const internal = t.host.endsWith(".contoso.com");
  const mismatch = is("dns-mismatch") && internal;
  const intercepted = is("interception");
  const proxied = is("proxy");
  const overlap = is("vpn-overlap");
  const smallPath = is("mtu");
  const ips = internal ? ["10.40.12.7"] : addresses(t.host);
  const pingable = t.host !== DEFAULT_TARGET && !internal;
  const resolver = windows ? (engine === "wslc" ? "192.168.1.1" : "10.255.255.254") : onMac ? "192.168.64.1" : "192.168.1.1";
  const vpnDns = "10.40.0.53";
  const proxy = proxied ? PROXY : null;

  // The certificate chains each side sees.
  const publicRoot = t.host === DEFAULT_TARGET ? "Amazon Root CA 1" : "ISRG Root X1";
  const publicMid = t.host === DEFAULT_TARGET ? "Amazon RSA 2048 M02" : "R12";
  const chain = (top: string, mid: string) =>
    [`0 ${t.host}\n  issued by ${mid}\n  SHA-256 ${hex(`leaf:${t.host}:${mid}`)}`, `1 ${mid}\n  issued by ${top}\n  SHA-256 ${hex(`mid:${mid}`)}`].join("\n") + "\nTLS 1.3, 5,412 bytes back";
  const interceptMid = "Contoso TLS Inspection CA 2";

  const steps: Step[] = [];
  const add = (s: Step) => steps.push(s);

  // ── The container ──
  add(
    step(
      "probe",
      "container",
      source ? `Start a probe in ${possessive(source)} network` : "Start a probe in a new container",
      "pass",
      source ? `Started BusyBox 1.37 in ${possessive(source)} network` : `Started BusyBox 1.37 in a new container on ${possessive(name)} default network`,
      source
        ? `The probe shares ${possessive(source)} network namespace, so it sees what ${source} sees: the same addresses, DNS server and routes. It's removed when the run ends.`
        : "A new container gets what any container you run gets: the default network, its DNS server and routes. It's removed when the run ends.",
      [
        ...(request.allowPull ? [{ command: `${cli} pull ${BUSYBOX}`, output: "Pulled, pinned by its digest." }] : []),
        {
          command: `${cli} run --detach --name ${helper} --label dev.quayside.helper=netdiag${source ? ` --network container:${source}` : ""} ${BUSYBOX} sleep 120`,
          output: hex(`doctor:probe:${helper}`, 12),
        },
      ],
      request.allowPull ? 3180 : 640,
    ),
  );
  add(
    step(
      "containerProxy",
      "container",
      source ? `Read ${possessive(source)} proxy variables` : "Read the proxy variables new containers get",
      "pass",
      `${Src} has no proxy variables`,
      proxied
        ? `Quayside goes through ${PROXY} for ${t.host}, but ${source ? "the container" : "a new container"} connects directly. The next steps show whether that gets through.`
        : "Neither Quayside nor the container uses a proxy for it.",
      source ? [{ command: `${cli} inspect --format "{{json .Config.Env}}" ${source}`, output: "(no HTTP_PROXY, HTTPS_PROXY, ALL_PROXY or NO_PROXY)" }] : [],
      null,
    ),
  );
  const lookup = (server: string, answers: string[] | null) =>
    `Server:\t\t${server}\nAddress:\t${server}:53\n\n${answers ? `Non-authoritative answer:\nName:\t${t.host}\n${answers.map((a) => `Address: ${a}`).join("\n")}` : `** server can't find ${t.host}: NXDOMAIN`}`;
  add(
    mismatch
      ? step("containerDns", "container", `Look up ${t.host} from ${src}`, "fail", `${t.host} doesn't resolve from ${src}`, `${capital(src)} asked ${resolver}. The name doesn't exist.`, [{ command: run(`nslookup ${t.host}.`), output: lookup(resolver, null) }], 18)
      : step("containerDns", "container", `Look up ${t.host} from ${src}`, "pass", `${t.host} resolves to ${short(ips)}`, `Answered by ${resolver}.`, [{ command: run(`nslookup ${t.host}.`), output: lookup(resolver, ips) }], 14),
  );
  const directBlocked = proxied || mismatch;
  add(
    directBlocked
      ? step(
          "containerTcp",
          "container",
          `Connect to ${authority(t.host, t.port)} from ${src}`,
          "fail",
          mismatch ? `Couldn't connect to ${authority(t.host, t.port)}` : `No answer from ${authority(t.host, t.port)}`,
          mismatch ? `nc: bad address '${t.host}'` : "Packets went out and nothing came back: a firewall, a VPN or a missing route is dropping them.",
          [{ command: run(`nc -z -w 3 ${t.host} ${t.port}`), output: mismatch ? `nc: bad address '${t.host}'` : "nc: timed out" }],
          mismatch ? 10 : 3010,
        )
      : step("containerTcp", "container", `Connect to ${authority(t.host, t.port)} from ${src}`, "pass", `Connected to ${authority(t.host, t.port)} in 38 ms`, null, [{ command: run(`nc -z -w 3 ${t.host} ${t.port}`), output: "open" }], 38),
  );
  if (t.tls) {
    const pipe = `${cli} exec -i ${helper} nc ${t.host} ${t.port}`;
    add(
      directBlocked
        ? step("containerTls", "container", `Check TLS from ${src}`, "skipped", "Needs a connection.", null, [], null)
        : smallPath
          ? step(
              "containerTls",
              "container",
              `Check TLS from ${src}`,
              "fail",
              "The TLS handshake stalled",
              "The connection opened, then the certificates never arrived. Packets that are too large for the path going missing look exactly like this: a VPN or tunnel with a smaller MTU often causes it.",
              [{ command: pipe, output: "Sent the ClientHello, 517 bytes. Nothing came back within 5 seconds." }],
              5002,
            )
          : intercepted
            ? step(
                "containerTls",
                "container",
                `Check TLS from ${src}`,
                "warn",
                `TLS 1.3, signed by ${ROOT}, which isn't a public authority`,
                `Something between ${src} and ${t.host} reads HTTPS and signs it again with its own authority, as company firewalls do.${trusted ? ` ${capital(src)} trusts it.` : ` Nothing on ${src} trusts it, so Quayside's connections to ${t.host} fail.`}`,
                [{ command: pipe, output: chain(ROOT, interceptMid) }],
                212,
              )
            : step("containerTls", "container", `Check TLS from ${src}`, "pass", `TLS 1.3, signed by ${publicRoot}`, `${publicRoot} is a public authority, as browsers trust.`, [{ command: pipe, output: chain(publicRoot, publicMid) }], 188),
    );
  }
  const mtuEvidence = (path: number) =>
    [`eth0 MTU 1500`, ...[1472, 1464, 1452, 1432, 1392, 1372].map((s) => `${s} bytes (${s + 28} with headers): ${s + 28 <= path ? "answered" : "no answer"}`)].join("\n");
  add(
    smallPath
      ? step(
          "containerMtu",
          "container",
          `Measure the path MTU from ${src}`,
          "fail",
          `Packets over 1400 bytes go missing on the way to ${t.host}`,
          `${possessive(capital(src))} network sends packets up to 1500 bytes, 1500 at most, and the path carries only 1400. A VPN or tunnel with a smaller MTU does this, and handshakes stall when their large packets vanish.`,
          [{ command: run(`ping -c 1 -W 2 -s 1472 ${t.host}`), output: mtuEvidence(1400) }],
          2140,
        )
      : directBlocked || !pingable
        ? step(
            "containerMtu",
            "container",
            `Measure the path MTU from ${src}`,
            directBlocked ? "skipped" : "pass",
            directBlocked ? `${t.host} doesn't answer ping, so Quayside can't measure the path MTU to it` : `${t.host} doesn't answer ping, but full-size packets got through`,
            directBlocked
              ? "It doesn't answer ping. To measure it yourself, ping a host that answers with do-not-fragment set, from a container: ping -M do -s 1472 <host>, lowering the size until it answers."
              : `It doesn't answer ping. The TLS handshake brought back 5412 bytes, more than one packet holds, so large packets reach ${src}.`,
            [{ command: run(`ping -c 1 -W 2 -s 1472 ${t.host}`), output: "eth0 MTU 1500\n1 packets transmitted, 0 packets received, 100% packet loss" }],
            2060,
          )
        : step(
            "containerMtu",
            "container",
            `Measure the path MTU from ${src}`,
            "pass",
            `Packets of 1500 bytes reach ${t.host}`,
            `${possessive(capital(src))} network sends packets up to 1500 bytes, and the whole size gets through.`,
            [{ command: run(`ping -c 1 -W 2 -s 1472 ${t.host}`), output: mtuEvidence(1500) }],
            96,
          ),
  );

  // ── Where the engine runs ──
  if (vm) {
    const command = engine === "wslc" ? `wslc system session run nslookup ${t.host}.` : `${cli} run --rm --network host ${BUSYBOX} nslookup ${t.host}.`;
    const vmResolver = engine === "wslc" ? "192.168.1.1" : resolver;
    const notes = engine === "wslc" ? ` WSL mirrors ${possessive(here)} network there.` : windows ? " Names go through WSL's DNS tunnel to Windows." : "";
    add(
      mismatch
        ? step("engineDns", "engine", `Look up ${t.host} where ${name} runs`, "fail", `${t.host} doesn't resolve from where ${name} runs`, `Where ${name} runs asked ${vmResolver}. The name doesn't exist.${notes}`, [{ command, output: `nameserver ${vmResolver}\n\n${lookup(vmResolver, null)}` }], 640)
        : step("engineDns", "engine", `Look up ${t.host} where ${name} runs`, "pass", `${t.host} resolves to ${short(ips)}`, `Answered by ${vmResolver}.${notes}`, [{ command, output: `nameserver ${vmResolver}\n\n${lookup(vmResolver, ips)}` }], 610),
    );
  }
  const engineRow =
    engine === "wslc"
      ? { status: "pass" as StepStatus, summary: "WSL Containers has no proxy or certificate setting yet: WSL starts its engine without them, so pulls connect directly.", explanation: null as string | null }
      : proxied && engine === "docker" && windows
        ? { status: "warn" as StepStatus, summary: `Docker Engine pulls directly; Quayside uses ${PROXY}.`, explanation: `Quayside goes through ${PROXY}; Apply gives ${name} the same proxy for its pulls.` }
        : { status: "pass" as StepStatus, summary: "Pulls connect directly. Quayside has no proxy or certificates to add.", explanation: null };
  add(step("engineProxy", "engine", `Read ${possessive(name)} proxy for pulls`, engineRow.status, engineRow.summary, engineRow.explanation, [{ command: "Settings > Network > Engines", output: `${name}: ${proxied ? PROXY : "no proxy"}` }], 1210));

  // ── This computer ──
  const dnsCommand = windows ? `Resolve-DnsName ${t.host}` : onMac ? `dscacheutil -q host -a name ${t.host}` : `getent ahosts ${t.host}`;
  add(step("hostDns", "host", `Look up ${t.host} on ${here}`, "pass", `${t.host} resolves to ${short(ips)}`, `Answered by ${possessive(here)} DNS settings.`, [{ command: dnsCommand, output: ips.join("\n") }], 22));
  const tcpCommand = windows ? `Test-NetConnection ${t.host} -Port ${t.port}` : `nc -z -w 4 ${t.host} ${t.port}`;
  add(
    proxied
      ? step("hostTcp", "host", `Connect to ${authority(t.host, t.port)} from ${here}`, "warn", `No direct connection to ${authority(t.host, t.port)}`, `${capital(here)} can't connect directly, which is usual on a network that sends everything through its proxy.`, [{ command: tcpCommand, output: "No answer within 4 seconds" }], 4002)
      : step("hostTcp", "host", `Connect to ${authority(t.host, t.port)} from ${here}`, "pass", `Connected to ${authority(t.host, t.port)} in 24 ms`, null, [{ command: tcpCommand, output: "Connected in 24 ms" }], 24),
  );
  if (t.tls) {
    const command = `openssl s_client -connect ${authority(t.host, t.port)} -servername ${t.host}${proxied ? ` -proxy ${PROXY}` : ""}`;
    add(
      intercepted
        ? step("hostTls", "host", `Check TLS from ${here}`, "warn", `TLS 1.3, signed by ${ROOT}, which isn't a public authority`, `Something between ${here} and ${t.host} reads HTTPS and signs it again with its own authority, as company firewalls do. ${capital(here)} trusts it.`, [{ command, output: chain(ROOT, interceptMid) }], 164)
        : step("hostTls", "host", `Check TLS from ${here}`, "pass", `TLS 1.3, signed by ${publicRoot}`, `${publicRoot} is a public authority, as browsers trust.`, [{ command, output: chain(publicRoot, publicMid) }], 141),
    );
  }
  if (windows) {
    add(
      step(
        "wsl",
        "host",
        "Read WSL's network settings and firewall",
        "pass",
        `${engine === "wslc" ? "Mirrored networking" : "NAT networking"}, DNS tunneling ${mismatch ? "off" : "left at WSL's default"}, Hyper-V firewall: inbound block, outbound allow`,
        mismatch ? "Read from C:\\Users\\you\\.wslconfig." : "No .wslconfig, so WSL uses its defaults.",
        [
          { command: "Get-Content $env:USERPROFILE\\.wslconfig", output: mismatch ? "[wsl2]\ndnsTunneling=false" : "(no .wslconfig: WSL uses NAT networking, DNS tunneling and its firewall by default)" },
          {
            command: "Get-NetFirewallHyperVVMSetting -PolicyStore ActiveStore -Name '{40E0AC32-46A5-438A-A0B2-2B479E8F2E90}'",
            output: "Enabled               : True\nDefaultInboundAction  : Block\nDefaultOutboundAction : Allow\nLoopbackEnabled       : True\nRules for WSL         : 4",
          },
        ],
        1830,
      ),
    );
  }
  const routeCommand = windows ? "route print" : onMac ? "netstat -rn" : "ip route show table all";
  add(
    overlap
      ? step(
          "routes",
          "host",
          "Check routes against container subnets",
          "warn",
          "Cisco AnyConnect's route 172.16.0.0/12 goes through Ethernet 4, overlapping shop_backend (172.21.0.0/16)",
          "Traffic for those addresses goes to the containers instead of Cisco AnyConnect, or the other way round. 3 overlaps in all.",
          [
            {
              command: routeCommand,
              output: [
                "172.16.0.0/12 via Ethernet 4 (Cisco AnyConnect) overlaps shop_backend 172.21.0.0/16",
                "172.16.0.0/12 via Ethernet 4 (Cisco AnyConnect) overlaps shop_frontend 172.20.0.0/16",
                "172.16.0.0/12 via Ethernet 4 (Cisco AnyConnect) overlaps bridge 172.17.0.0/16",
                "Free: 10.100.0.0/16",
              ].join("\n"),
            },
          ],
          410,
        )
      : step(
          "routes",
          "host",
          "Check routes against container subnets",
          "pass",
          "No route overlaps a container subnet",
          "Checked 3 routes against the engine's networks.",
          [
            {
              command: routeCommand,
              output: (windows ? ["172.19.0.0/20 via vEthernet (WSL (Hyper-V firewall))", "192.168.1.0/24 via Wi-Fi"] : onMac ? ["192.168.1.0/24 via en0", "192.168.64.0/24 via bridge100"] : ["192.168.1.0/24 via wlp2s0", "10.10.0.0/24 via enp3s0"])
                .concat("Container subnets: bridge 172.17.0.0/16, shop_frontend 172.20.0.0/16, shop_backend 172.21.0.0/16")
                .join("\n"),
            },
          ],
          380,
        ),
  );
  if (windows) {
    add(
      step("ports", "host", "Check published ports against reserved ranges", "pass", "No published port is in a reserved range", null, [{ command: "netsh int ipv4 show excludedportrange protocol=tcp", output: "Reserved by Windows NAT: 50000-50059, 50160-50259" }], 140),
    );
  }

  // ── The proxy and the target ──
  add(
    proxied
      ? step("proxy", "proxy", `Reach the proxy at ${PROXY}`, "pass", `${capital(here)} and ${src} both reach ${PROXY}`, "From Quayside's network settings (Manual).", [], null)
      : step("proxy", "proxy", "Find the proxy", "skipped", `No proxy: ${here} connects to ${t.host} directly`, null, [], null),
  );
  const answer = t.host === DEFAULT_TARGET ? 401 : internal ? 200 : 200;
  const containerAnswer = directBlocked || smallPath ? "" : `, and ${answer} to ${src}`;
  const curl = windows ? `curl.exe -sS -o NUL -w "%{http_code}"${proxied ? ` --proxy http://${PROXY}` : ""} ${t.url}` : `curl -sS -o /dev/null -w '%{http_code}'${proxied ? ` --proxy http://${PROXY}` : ""} ${t.url}`;
  add(
    step(
      "target",
      "target",
      `Request ${t.url}`,
      "pass",
      `${t.host} answered ${answer} to Quayside${containerAnswer}`,
      "Any answer, even a refusal like 401 or 404, shows the server is reachable and its certificate checks out.",
      [{ command: curl, output: `${answer} in ${proxied ? 412 : 286} ms` }],
      proxied ? 412 : 286,
    ),
  );

  const verdict = conclude({ engine, name, t, src, Src, source, proxy, wslVm, intercepted, mismatch, overlap, smallPath, proxied, vpnDns, publicRoot });
  const hopsOf = (all: Step[]): HopView[] =>
    (
      [
        ["container", source ?? "New container"],
        ["engine", name],
        ["host", capital(here)],
        ["proxy", proxy ?? "No proxy"],
        ["target", t.host],
      ] as [Hop, string][]
    ).map(([hop, label]) => ({ hop, label, status: hopStatus(all, hop) }));

  return {
    report: {
      engine,
      source,
      sourceLabel: src,
      target: t.shown,
      host: t.host,
      port: t.port,
      tls: t.tls,
      url: t.url,
      helperImage: BUSYBOX,
      proxy,
      hops: hopsOf(steps),
      startedMs: NOW,
      elapsedMs: proxied || smallPath ? 7840 : 6120,
      steps,
      verdict,
    },
  };
}

/** A hop's lamp: waiting until something starts, running until all its steps finish, then its worst. */
function hopStatus(steps: Step[], hop: Hop): StepStatus {
  const mine = steps.filter((s) => s.hop === hop);
  if (!mine.length || mine.every((s) => s.status === "pending")) return "pending";
  if (mine.some((s) => s.status === "pending" || s.status === "running")) return "running";
  const order: StepStatus[] = ["fail", "warn", "pass", "skipped"];
  return order.find((o) => mine.some((s) => s.status === o)) ?? "pass";
}

const fix = (kind: DoctorFix["kind"], title: string, detail: string, more: Partial<DoctorFix> = {}): DoctorFix => ({
  kind,
  title,
  detail,
  snippet: null,
  engine: null,
  certificate: null,
  network: null,
  subnet: null,
  avoid: [],
  href: null,
  ...more,
});

/** The verdict, with the fixes the backend gives each of these networks. */
function conclude(c: {
  engine: EngineKind;
  name: string;
  t: Target;
  src: string;
  Src: string;
  source: string | null;
  proxy: string | null;
  wslVm: boolean;
  intercepted: boolean;
  mismatch: boolean;
  overlap: boolean;
  smallPath: boolean;
  proxied: boolean;
  vpnDns: string;
  publicRoot: string;
}): DoctorVerdict {
  const { engine, name, t, src, Src } = c;
  if (c.intercepted) {
    if (trusted) {
      return {
        status: "warn",
        summary: `Your network signs HTTPS for ${t.host} as ${ROOT}, which isn't a public authority.`,
        hop: "container",
        fixes: c.source ? [fix("manual", `Recreate ${c.source}`, `Quayside trusts ${ROOT} and new containers get it, but ${c.source} was made before that. Recreated, it gets the certificate bundle.`)] : [],
      };
    }
    const both = `Adds ${ROOT} to Quayside's certificates and turns on Trust added certificates in new containers.`;
    const detail =
      engine === "wslc"
        ? `${both} Quayside can't add certificates to ${name} itself.`
        : engine === "apple"
          ? `${both} Add it to ${name} in System Settings > Network, and Keychain Access for certificates.`
          : `Adds ${ROOT} to Quayside's certificates, applies it to ${name}, and turns on Trust added certificates in new containers.`;
    return {
      status: "fail",
      summary: `Your network signs HTTPS for ${t.host} as ${ROOT}, which isn't a public authority.`,
      hop: "container",
      fixes: [
        fix("trustCertificate", `Trust ${ROOT} in engines and containers`, detail, {
          engine,
          href: "/settings?section=network",
          certificate: { fingerprint: ROOT_FINGERPRINT, subject: ROOT, issuer: ROOT, notBeforeMs: NOW - 400 * 86_400_000, notAfterMs: NOW + 3_250 * 86_400_000, selfSigned: true },
        }),
      ],
    };
  }
  if (c.proxied) {
    const fixes = [
      fix("passProxy", "Pass the proxy to new containers", `New containers get HTTP_PROXY, HTTPS_PROXY and NO_PROXY for ${PROXY}.${c.source ? ` Recreate ${c.source} to give it them.` : ""}`, { href: "/settings?section=network" }),
    ];
    if (engine === "docker" && windows) fixes.push(fix("applyProxy", `Apply the proxy to ${name}`, `${name} pulls through Quayside's proxy and trusts its added certificates once applied.`, { engine, href: "/settings?section=network" }));
    return { status: "fail", summary: `${Src} connects to ${t.host} directly and got no answer, but this network needs the proxy at ${PROXY}.`, hop: "container", fixes };
  }
  if (c.mismatch) {
    const dns =
      engine === "wslc"
        ? fix("setDns", "Give containers DNS servers that answer", `WSL Containers has no setting for every container's DNS servers, so give them when a container starts (${c.vpnDns}).`, { engine, snippet: `wslc run --dns ${c.vpnDns} <image>` })
        : c.wslVm
          ? fix("setDns", "Turn on WSL's DNS tunneling", "With DNS tunneling, WSL asks Windows to look names up, so the VPN's DNS servers answer containers too. WSL reads it when it restarts, which stops every distro.", {
              engine,
              snippet: "# %USERPROFILE%\\.wslconfig\n[wsl2]\ndnsTunneling=true\n\n# then, in PowerShell\nwsl --shutdown",
            })
          : fix("setDns", `Give ${name} DNS servers that answer`, `New containers ask these instead (${c.vpnDns}).`, {
              engine,
              snippet: `# /etc/docker/daemon.json (Docker Desktop: Settings > Docker Engine), then restart Docker\n{\n  "dns": ["${c.vpnDns}"]\n}`,
            });
    return { status: "fail", summary: `${capital(here)} resolves ${t.host}, but where ${name} runs it doesn't, so containers can't either.`, hop: "engine", fixes: [dns] };
  }
  if (c.smallPath) {
    const cli = engine === "wslc" ? "wslc" : engine;
    return {
      status: "fail",
      summary: `Packets over 1400 bytes don't get from ${src} to ${t.host}, but its network sends 1500.`,
      hop: "engine",
      fixes: [
        fix("manual", "Lower the MTU to 1400", "Containers then send packets the path can carry, 1400 bytes or less.", {
          snippet: `# A network whose containers send smaller packets\n${cli} network create --opt com.docker.network.driver.mtu=1400 small-mtu\n\n# compose.yaml\nnetworks:\n  default:\n    driver_opts:\n      com.docker.network.driver.mtu: 1400${windows ? "\n\n# Or WSL's own interface, from inside its distro (until WSL restarts)\nsudo ip link set dev eth0 mtu 1400" : ""}`,
        }),
      ],
    };
  }
  if (c.overlap) {
    const avoid = ["172.16.0.0/12"];
    const fixes = [
      fix("changeSubnet", "Move shop_backend to a free subnet", "Create shop_backend again on a free subnet and move its containers to it. Suggest a Free Subnet picks 10.100.0.0/16, clear of 172.16.0.0/12.", {
        engine,
        network: "shop_backend",
        subnet: "10.100.0.0/16",
        avoid,
        href: "/networks?create=1",
      }),
      fix("changeSubnet", "Run containers on a network of your own", `bridge is ${possessive(name)} default network, so containers that don't name one use it. Suggest a Free Subnet picks 10.100.0.0/16, clear of 172.16.0.0/12.`, {
        engine,
        subnet: "10.100.0.0/16",
        avoid,
        href: "/networks?create=1",
      }),
    ];
    return { status: "warn", summary: "Cisco AnyConnect sends 172.16.0.0/12 through Ethernet 4, which overlaps shop_backend (172.21.0.0/16) and 2 more subnets.", hop: "host", fixes };
  }
  return { status: "pass", summary: `${Src} reaches ${t.host}.${t.tls ? ` Its certificate comes from ${c.publicRoot}.` : ""}`, hop: null, fixes: [] };
}

/** The report as it stands after `wave`: earlier steps finished, current ones running, the rest waiting. */
function at(final: DoctorReport, wave: number): DoctorReport {
  const steps = final.steps.map((s) => {
    const [starts, ends] = WAVES[s.id] ?? [0, LAST_WAVE];
    if (ends <= wave) return s;
    return { ...s, status: (starts <= wave ? "running" : "pending") as StepStatus, summary: "", explanation: null, evidence: [], elapsedMs: null };
  });
  return { ...final, steps, hops: final.hops.map((h) => ({ ...h, status: hopStatus(steps, h.hop) })), elapsedMs: null, verdict: null };
}

export const handlers: Record<string, Handler> = {
  netdiag_doctor_context: (): DoctorContext => ({ helperImage: BUSYBOX, helperInstalled: pulled, defaultTarget: DEFAULT_TARGET }),
  netdiag_doctor: (a) => {
    const request = a.request as DoctorRequest;
    const t = target(request.target);
    if (/^(localhost|127\.|::1$)/.test(t.host)) return fail("Network Doctor checks the way out of this computer. For something on this computer, trace a request to it from a container instead.");
    if (!pulled && !request.allowPull) return fail("Quayside needs to pull BusyBox 1.37 (about 2 MB) to run the doctor.");
    const send = sender<DoctorReport>(a.onProgress);
    return job<DoctorReport>(a.jobId, (resolve, reject) => {
      if (is("error")) {
        const timer = window.setTimeout(() => reject({ code: "notReady", message: "WSL Containers stopped answering. Start it again from Settings > Engines, then run Network Doctor again.", detail: null }), 500);
        return () => window.clearTimeout(timer);
      }
      const { report } = build(a.engine as EngineKind, request);
      if (request.allowPull) pulled = true;
      let wave = 0;
      send(at(report, wave));
      const timer = window.setInterval(() => {
        wave += 1;
        if (wave < LAST_WAVE) send(at(report, wave));
        else {
          window.clearInterval(timer);
          send(report);
          resolve(report);
        }
      }, request.allowPull ? 600 : 350);
      return () => window.clearInterval(timer);
    });
  },
  netdiag_doctor_trust: (a) => {
    if (String(a.fingerprint).toLowerCase() !== ROOT_FINGERPRINT) return fail("Run the doctor again: that certificate isn't the one your network shows now.");
    trusted = true;
    return null;
  },
};
