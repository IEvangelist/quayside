import { Blocks, Box, Boxes, Database, EthernetPort, Gauge, Group, Hammer, HardDrive, Layers, LayoutTemplate, ListChecks, Network, Puzzle, Rocket, Server, Settings, ShieldCheck, ShipWheel, Sparkles, Stethoscope, Telescope, TestTubeDiagonal, Usb, type LucideIcon } from "lucide-react";

/** The same glyphs the sidebar uses, by page, so a page's title matches the item that opened it. */
const ICONS = {
  containers: Boxes,
  pods: Group,
  apps: Blocks,
  images: Layers,
  builds: Hammer,
  volumes: HardDrive,
  networks: Network,
  ports: EthernetPort,
  devices: Usb,
  storage: Database,
  machines: Server,
  security: ShieldCheck,
  explore: Telescope,
  templates: LayoutTemplate,
  kubernetes: ShipWheel,
  sandboxes: Box,
  tests: TestTubeDiagonal,
  engines: Gauge,
  deploy: Rocket,
  extensions: Puzzle,
  ai: Sparkles,
  diagnostics: Stethoscope,
  compatibility: ListChecks,
  settings: Settings,
} satisfies Record<string, LucideIcon>;

export type PageIcon = keyof typeof ICONS;

/**
 * A top-level page's title: its sidebar icon in a soft accent tile, then the name. `icon` names the
 * page, since the title changes with the language; a page whose glyph loads with it rather than at
 * startup (a Labs page's) passes the glyph itself, and one that shows an icon of its own, such as an
 * extension's, passes null.
 */
export function PageHeading({ children, icon }: { children: string; icon: PageIcon | LucideIcon | null }) {
  const Icon = typeof icon === "string" ? ICONS[icon] : icon;
  return (
    <h1 className="page-heading">
      {Icon && (
        <span className="page-heading-icon" aria-hidden="true">
          <Icon size={18} />
        </span>
      )}
      {children}
    </h1>
  );
}
