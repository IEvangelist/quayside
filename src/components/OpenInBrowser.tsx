import { useQuery } from "@tanstack/react-query";
import { Check, ChevronDown, ExternalLink } from "lucide-react";
import { useState } from "react";
import { Header, Menu, MenuItem, MenuSection, MenuTrigger, Popover, Separator, type Key } from "react-aria-components";
import { useActivity } from "../lib/activity";
import type { PortBinding } from "../lib/api";
import { chosenWebPort, endpointsApi, probesKey, rememberBrowserPort, useBrowserPorts, type Probe, type WebPort } from "../lib/endpoints";
import { T, t, useT } from "../lib/i18n";
import { useNamedUrl } from "../lib/localDomains";
import { openPort } from "./status";
import { Button, IconButton } from "./ui";

/** What answers at a port, in a few words for a menu hint. */
export function answerHint(p: Probe | undefined): string {
  if (!p) return t("openInBrowser.answer.checking", "Checking…");
  const a = p.answer;
  switch (a.kind) {
    case "http":
      return a.title ? `HTTP ${a.status} · ${a.title}` : `HTTP ${a.status}`;
    case "https":
      return a.title ? `HTTPS · ${a.title}` : "HTTPS";
    case "tcp":
      return t("openInBrowser.answer.tcp", "TCP open");
    case "noReply":
      return t("openInBrowser.answer.noReply", "No reply");
    case "closed":
      return t("openInBrowser.answer.closed", "Closed");
  }
}

/**
 * A running container's Open in Browser. One web port opens at once. With several, the first press
 * asks which, and the one picked is remembered for that container (by name, which survives
 * recreating it), so later presses open it straight away; the chevron beside it changes it. While
 * local domains are on, a port with a name opens at its name.
 */
export function OpenInBrowser({ name, ports }: { name: string; ports: PortBinding[] }) {
  const t = useT();
  const saved = useBrowserPorts();
  const named = useNamedUrl();
  const { notify } = useActivity();
  const [open, setOpen] = useState(false);
  const { choices, chosen, remembered } = chosenWebPort(name, ports, saved);
  const checks = choices.flatMap((c) => (c.check ? [c.check] : []));
  // This container holds each of them: another that takes a port over later is asked afresh.
  const owners = checks.map(() => name);
  // Asked only while the menu is open, so the choice shows what each port answers with.
  const probes = useQuery({ queryKey: probesKey(checks, owners), queryFn: () => endpointsApi.probe(checks, false, owners), enabled: open && checks.length > 0, staleTime: 55_000 });
  const routeOf = (w: WebPort) => named({ name }, w.containerPort);
  const urlOf = (w: WebPort) => routeOf(w)?.url ?? w.url;
  const shownOf = (w: WebPort) => routeOf(w)?.name ?? w.address;
  if (choices.length === 0) return null;
  if (choices.length === 1) {
    return (
      <Button variant="primary" icon={ExternalLink} onPress={() => openPort(urlOf(choices[0]))}>
        {t("openInBrowser.open", "Open in Browser")}
      </Button>
    );
  }

  const pick = (w: WebPort) => {
    rememberBrowserPort(name, w.containerPort);
    openPort(urlOf(w));
    if (chosen?.containerPort !== w.containerPort || !remembered) notify({ tone: "ok", title: t("openInBrowser.remembered", "Open in Browser now opens {{address}} for {{name}}", { address: shownOf(w), name }) }, "info");
  };
  const onAction = (key: Key) => {
    if (key === "ask") {
      rememberBrowserPort(name, null);
      notify({ tone: "ok", title: t("openInBrowser.forgotten", "Open in Browser asks which port to open for {{name}}", { name }) }, "info");
      return;
    }
    const w = choices.find((c) => String(c.containerPort) === String(key));
    if (w) pick(w);
  };
  const menu = (
    <Popover className="popover" placement="bottom end" offset={4}>
      <Menu className="menu" onAction={onAction}>
        <MenuSection>
          <Header className="palette-section-title">{t("openInBrowser.menu.title", "Opens the port you pick from now on")}</Header>
          {choices.map((w) => {
            const probe = w.check ? probes.data?.find((p) => p.check === w.check) : undefined;
            const current = remembered && chosen?.containerPort === w.containerPort;
            const answer = w.check ? answerHint(probe) : t("openInBrowser.menu.port", "Port {{port}}", { port: String(w.containerPort) });
            const route = routeOf(w);
            return (
              <MenuItem
                key={w.containerPort}
                id={String(w.containerPort)}
                className="menu-item"
                textValue={t("openInBrowser.menu.item", "{{address}}, container port {{port}}", { address: shownOf(w), port: String(w.containerPort) })}
              >
                {current ? <Check size={16} aria-hidden="true" /> : <ExternalLink size={16} aria-hidden="true" />}
                <span className="menu-item-label mono" translate="no">
                  {current ? (
                    <T
                      id="openInBrowser.menu.current"
                      message="{{address}}{{#hidden}}, opens now{{/hidden}}"
                      values={{ address: shownOf(w), hidden: (text) => <span className="visually-hidden">{text}</span> }}
                    />
                  ) : (
                    shownOf(w)
                  )}
                </span>
                <span className="menu-item-hint">{route ? `${w.address} · ${answer}` : answer}</span>
              </MenuItem>
            );
          })}
        </MenuSection>
        {remembered ? <Separator className="menu-separator" /> : null}
        {remembered ? (
          <MenuSection>
            <MenuItem id="ask" className="menu-item" textValue={t("openInBrowser.menu.ask", "Ask Each Time")}>
              <span className="menu-item-label">{t("openInBrowser.menu.ask", "Ask Each Time")}</span>
            </MenuItem>
          </MenuSection>
        ) : null}
      </Menu>
    </Popover>
  );

  if (!chosen) {
    return (
      <MenuTrigger isOpen={open} onOpenChange={setOpen}>
        <Button variant="primary" icon={ExternalLink}>
          {t("openInBrowser.choose", "Open in Browser…")}
        </Button>
        {menu}
      </MenuTrigger>
    );
  }
  return (
    <>
      <MenuTrigger isOpen={open} onOpenChange={setOpen}>
        <IconButton
          icon={ChevronDown}
          label={t("openInBrowser.change.label", "Choose the port Open in Browser opens for {{name}}", { name })}
          tooltip={t("openInBrowser.change.tooltip", "Choose Port")}
        />
        {menu}
      </MenuTrigger>
      <Button variant="primary" icon={ExternalLink} onPress={() => openPort(urlOf(chosen))}>
        {t("openInBrowser.open", "Open in Browser")}
      </Button>
    </>
  );
}
