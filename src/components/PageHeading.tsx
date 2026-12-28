import { Blocks, Boxes, Database, EthernetPort, Group, Hammer, HardDrive, Layers, LayoutTemplate, ListChecks, Network, Rocket, Settings, ShieldCheck, Sparkles, Stethoscope, Telescope, type LucideIcon } from "lucide-react";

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
  Storage: Database,
  Security: ShieldCheck,
  Explore: Telescope,
  Templates: LayoutTemplate,
  Deploy: Rocket,
  AI: Sparkles,
  Diagnostics: Stethoscope,
  Compatibility: ListChecks,
  Settings,
};

/** A top-level page's title: its sidebar icon in a soft accent tile, then the name. */
export function PageHeading({ children }: { children: keyof typeof ICONS & string }) {
  const Icon = ICONS[children];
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
