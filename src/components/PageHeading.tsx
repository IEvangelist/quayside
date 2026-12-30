import { Blocks, Boxes, Database, EthernetPort, Group, Hammer, HardDrive, Layers, LayoutTemplate, ListChecks, Network, Puzzle, Rocket, Server, Settings, ShieldCheck, Sparkles, Stethoscope, Telescope, TestTubeDiagonal, Usb, type LucideIcon } from "lucide-react";

/** The same glyphs the sidebar uses, so a page's title matches the item that opened it. */
const ICONS: Record<string, LucideIcon> = {
  Containers: Boxes,
  Pods: Group,
  Apps: Blocks,
  Images: Layers,
  Builds: Hammer,
  Volumes: HardDrive,
  Networks: Network,
  Ports: EthernetPort,
  Devices: Usb,
  Storage: Database,
  Machines: Server,
  Security: ShieldCheck,
  Explore: Telescope,
  Extensions: Puzzle,
  Templates: LayoutTemplate,
  Tests: TestTubeDiagonal,
  Deploy: Rocket,
  AI: Sparkles,
  Diagnostics: Stethoscope,
  Compatibility: ListChecks,
  Settings,
};

/**
 * A top-level page's title: its sidebar icon in a soft accent tile, then the name. A page whose
 * glyph loads with it rather than at startup (a Labs page's) passes `icon`.
 */
export function PageHeading({ children, icon }: { children: keyof typeof ICONS & string; icon?: LucideIcon }) {
  const Icon = icon ?? ICONS[children];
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
