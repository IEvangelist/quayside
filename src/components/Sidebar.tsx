import {
  Blocks,
  Box,
  Boxes,
  ChevronDown,
  Database,
  Ellipsis,
  EthernetPort,
  Eye,
  EyeOff,
  Gauge,
  Group,
  Hammer,
  HardDrive,
  Layers,
  LayoutTemplate,
  Network,
  PanelLeftClose,
  PanelLeftOpen,
  Puzzle,
  Rocket,
  Server,
  Settings,
  ShieldCheck,
  ShipWheel,
  Sparkles,
  Stethoscope,
  Telescope,
  TestTubeDiagonal,
  Usb,
  type LucideIcon,
} from "lucide-react";
import { lazy, Suspense, useId, useLayoutEffect, useRef, useState, type ComponentType, type RefObject } from "react";
import { Button as AriaButton, Header, Menu, MenuItem, MenuSection, MenuTrigger, Popover, Separator, type Key } from "react-aria-components";
import { NavLink, useLocation, useNavigate } from "react-router";
import { EngineSwitcher } from "./EngineSwitcher";
import { useEngine } from "../lib/engine";
import { isOn, useFeatures } from "../lib/features";
import { formatCount } from "../lib/format";
import { useT, type Translate } from "../lib/i18n";
import { attention, useInsights } from "../lib/insights";
import { useMenuResolver, type MenuSpec } from "../lib/contextMenu";
import { ariaShortcut, shortcutText } from "../lib/platform";
import { useContainers, useImages, useNetworks, useVolumes } from "../lib/queries";
import { useSidebarLayout } from "../lib/sidebarLayout";
import { overflowPages, type FitGroup, type FitSizes } from "../lib/sidebarFit";
import { pagesOf, useQuaysideExtensions } from "../lib/quaysideExtensions";
import { useUi, useUiFlags } from "../lib/ui";

const ModelsIcon = lazy(() => import("../lib/models").then((m) => ({ default: m.ModelsIcon })));

type Icon =
  | LucideIcon
  | ComponentType<{
      className?: string;
      size?: number;
      "aria-hidden"?: boolean | "true";
    }>;

interface Alert {
  count: number;
  tone: "danger" | "warn";
  words: string;
}

interface Item {
  to: string;
  icon: Icon;
  label: string;
  count?: number;
  alert?: Alert;
}

interface NavGroup {
  id: string;
  label: string;
  items: Item[];
}

/** The pages in their groups. Pages that don't apply to this engine or Labs setup are left out. */
function useGroups(t: Translate): NavGroup[] {
  const containers = useContainers();
  const images = useImages();
  const volumes = useVolumes();
  const networks = useNetworks();
  const features = useFeatures().data;
  // Pods are Podman's own; the item shows only while it's the engine in use.
  const podman = useEngine().active?.kind === "podman";
  const models = isOn(features, "local-models");
  const machines = isOn(features, "linux-machines");
  const devices = isOn(features, "usb-devices");
  const groups: NavGroup[] = [
    {
      id: "engine",
      label: t("nav.group.engine", "Engine"),
      items: [
        {
          to: "/containers",
          icon: Boxes,
          label: t("nav.containers", "Containers"),
          count: containers.data?.length,
        },
        ...(podman ? [{ to: "/pods", icon: Group, label: t("nav.pods", "Pods") }] : []),
        { to: "/apps", icon: Blocks, label: t("nav.apps", "Apps") },
        {
          to: "/images",
          icon: Layers,
          label: t("nav.images", "Images"),
          count: images.data?.length,
        },
        { to: "/builds", icon: Hammer, label: t("nav.builds", "Builds") },
        {
          to: "/volumes",
          icon: HardDrive,
          label: t("nav.volumes", "Volumes"),
          count: volumes.data?.length,
        },
        {
          to: "/networks",
          icon: Network,
          label: t("nav.networks", "Networks"),
          count: networks.data?.length,
        },
        { to: "/ports", icon: EthernetPort, label: t("nav.ports", "Ports") },
        ...(devices ? [{ to: "/devices", icon: Usb, label: t("nav.devices", "Devices") }] : []),
      ],
    },
    {
      id: "workflows",
      label: t("nav.group.workflows", "Workflows"),
      items: [
        { to: "/explore", icon: Telescope, label: t("nav.explore", "Explore") },
        {
          to: "/templates",
          icon: LayoutTemplate,
          label: t("nav.templates", "Templates"),
        },
        ...(models
          ? [
              {
                to: "/models",
                icon: ModelsIcon,
                label: t("nav.models", "Models"),
              },
            ]
          : []),
        { to: "/deploy", icon: Rocket, label: t("nav.deploy", "Deploy") },
        {
          to: "/kubernetes",
          icon: ShipWheel,
          label: t("nav.kubernetes", "Kubernetes"),
        },
        { to: "/sandboxes", icon: Box, label: t("nav.sandboxes", "Sandboxes") },
        {
          to: "/tests",
          icon: TestTubeDiagonal,
          label: t("nav.tests", "Tests"),
        },
        { to: "/engines", icon: Gauge, label: t("nav.engines", "Engines") },
        ...(machines
          ? [
              {
                to: "/machines",
                icon: Server,
                label: t("nav.machines", "Machines"),
              },
            ]
          : []),
        {
          to: "/security",
          icon: ShieldCheck,
          label: t("nav.security", "Security"),
        },
        { to: "/storage", icon: Database, label: t("nav.storage", "Storage") },
      ],
    },
  ];
  // Pages Quayside extensions add, while they're on.
  const extensionPages = pagesOf(useQuaysideExtensions().data);
  if (extensionPages.length) {
    groups.push({
      id: "extension-pages",
      label: t("nav.extensionPages", "Extensions"),
      items: extensionPages.map((e) => ({ to: e.href, icon: Puzzle, label: e.page.title })),
    });
  }
  return groups;
}

function ItemIcon({ icon: Icon }: { icon: Icon }) {
  return (
    <Suspense fallback={<span className="nav-icon nav-icon-blank" aria-hidden="true" />}>
      <Icon className="nav-icon" size={16} aria-hidden="true" />
    </Suspense>
  );
}

function accessibleName(item: Item) {
  return item.alert ? `${item.label}, ${item.alert.words}` : item.count != null ? `${item.label} ${formatCount(item.count)}` : item.label;
}

function NavItem({ item, overflowed, folded, tool }: { item: Item; overflowed?: boolean; folded?: boolean; tool?: boolean }) {
  const { sidebarRail } = useUiFlags();
  const name = accessibleName(item);
  const link = (
    <NavLink
        to={item.to}
        className="nav-link"
        data-label={item.alert ? name : item.label}
        data-alert={item.alert?.tone}
        aria-label={name}
        // The rail draws its own label beside the icon; the tool row's icons need a tooltip in the full sidebar.
        title={tool && !sidebarRail ? name : undefined}
      >
        <ItemIcon icon={item.icon} />
        <span className="nav-label">{item.label}</span>{" "}
        {item.count != null && (
          <span className="nav-count" aria-hidden="true">
            {formatCount(item.count)}
          </span>
        )}
        {item.alert && (
          <span className="nav-count nav-alert" data-tone={item.alert.tone} aria-hidden="true">
            {formatCount(item.alert.count)}
          </span>
        )}
      </NavLink>
  );
  if (tool) return <li>{link}</li>;
  // A folded group keeps its pages laid out at no height, so folding and unfolding can slide.
  return (
    <li className="nav-fold" data-nav-item={item.to} data-folded={folded || undefined} data-overflow={overflowed || undefined} inert={overflowed || folded || undefined}>
      <div className="nav-fold-clip">
        <div className="nav-fold-inner">{link}</div>
      </div>
    </li>
  );
}

function SidebarToggle() {
  const { toggleSidebar } = useUi();
  const { sidebarRail } = useUiFlags();
  const t = useT();
  const label = sidebarRail ? t("nav.expand", "Expand Sidebar") : t("nav.collapse", "Collapse Sidebar");
  const Icon = sidebarRail ? PanelLeftOpen : PanelLeftClose;
  const hint = `${label} (${shortcutText("Ctrl+B")})`;
  return (
    <li title={sidebarRail ? undefined : hint}>
      <AriaButton className="nav-link nav-toggle" data-label={hint} aria-label={label} aria-keyshortcuts={ariaShortcut("Control+B")} onPress={toggleSidebar}>
        <Icon className="nav-icon" size={16} aria-hidden="true" />
        <span className="nav-label">{label}</span>
      </AriaButton>
    </li>
  );
}

/** Pages that didn't fit or were hidden, one menu away. */
function MoreMenu({ overflow, hidden, active, onShowAll }: { overflow: Item[]; hidden: Item[]; active: boolean; onShowAll: () => void }) {
  const navigate = useNavigate();
  const t = useT();
  const label = t("nav.more.label", "More");
  const count = overflow.length + hidden.length;
  const name = t("nav.more.name", { one: "More, {{count}} page", other: "More, {{count}} pages" }, { count });
  const row = (item: Item) => (
    <MenuItem key={item.to} id={item.to} className="menu-item" textValue={item.label}>
      <ItemIcon icon={item.icon} />
      <span className="menu-item-label">{item.label}</span>
      {item.count != null && <span className="menu-item-hint">{formatCount(item.count)}</span>}
    </MenuItem>
  );
  return (
    <MenuTrigger>
      <AriaButton className="nav-link nav-toggle nav-more" data-label={name} data-active={active || undefined} aria-label={name}>
        <Ellipsis className="nav-icon" size={16} aria-hidden="true" />
        <span className="nav-label">{label}</span>{" "}
        <span className="nav-count" aria-hidden="true">
          {formatCount(count)}
        </span>
      </AriaButton>
      <Popover className="popover" placement="end bottom" offset={6} shouldFlip>
        <Menu className="menu" aria-label={label} onAction={(key: Key) => (key === "show-all" ? onShowAll() : navigate(String(key)))}>
          {overflow.length > 0 && <MenuSection>{overflow.map(row)}</MenuSection>}
          {overflow.length > 0 && hidden.length > 0 && <Separator className="menu-separator" />}
          {hidden.length > 0 && (
            <MenuSection>
              <Header className="menu-header">{t("nav.more.hidden", "Hidden")}</Header>
              {hidden.map(row)}
            </MenuSection>
          )}
          {hidden.length > 0 && <Separator className="menu-separator" />}
          {hidden.length > 0 && (
            <MenuSection>
              <MenuItem id="show-all" className="menu-item" textValue={t("nav.showAll", "Show Hidden Pages")}>
                <Eye size={16} aria-hidden="true" />
                <span className="menu-item-label">{t("nav.showAll", "Show Hidden Pages")}</span>
              </MenuItem>
            </MenuSection>
          )}
        </Menu>
      </Popover>
    </MenuTrigger>
  );
}

const same = (a: string[], b: string[]) => a.length === b.length && a.every((x, i) => x === b[i]);

/** A rendered element's height, or 0 when there's none. */
const tall = (el: Element | null | undefined) => (el instanceof HTMLElement ? el.offsetHeight : 0);

/**
 * Finds the pages that don't fit the window's height, keeping each group's heading and first pages
 * in view (`overflowPages`). They leave the layout and More lists them instead. Sizes come from the
 * sidebar as drawn, so text size, density and short windows (app.css) all count.
 */
function useOverflow(region: RefObject<HTMLDivElement | null>, more: RefObject<HTMLUListElement | null>, groups: FitGroup[], hiddenCount: number) {
  const [overflow, setOverflow] = useState<string[]>([]);
  const latest = useRef({ hiddenCount, groups, overflow });
  latest.current = { hiddenCount, groups, overflow };
  // More's height while it isn't drawn: what it was last time, or a page row and its rule.
  const moreHeight = useRef<number | null>(null);
  useLayoutEffect(() => {
    const el = region.current;
    if (!el) return;
    const measure = () => {
      const { hiddenCount, groups, overflow } = latest.current;
      const sidebar = el.parentElement!;
      const style = getComputedStyle(sidebar);
      const gap = parseFloat(style.rowGap) || 0;
      const moreList = more.current;
      // Everything but the groups, the spacer and More keeps its height: the engine plate and the tools.
      const fixed = [...sidebar.children].filter((c) => c !== el && c !== moreList && !c.classList.contains("nav-spacer") && c.getClientRects().length > 0);
      const inner = sidebar.clientHeight - (parseFloat(style.paddingTop) || 0) - (parseFloat(style.paddingBottom) || 0);
      const free = inner - fixed.reduce((sum, c) => sum + tall(c), 0) - gap * (fixed.length + 1);
      const sizes: FitSizes = {
        heading: Math.max(0, ...[...el.querySelectorAll(".nav-heading")].map(tall)),
        headingGap: parseFloat(getComputedStyle(el.querySelector(".nav-group") ?? el).rowGap) || 0,
        page: Math.max(0, ...[...el.querySelectorAll(".nav-fold-inner")].map(tall)),
        groupGap: parseFloat(getComputedStyle(el).rowGap) || 0,
      };
      if (!sizes.page) return;
      if (moreList) moreHeight.current = moreList.offsetHeight;
      const withMore = free - (moreHeight.current ?? sizes.page + 9) - gap;
      // More shows for hidden pages anyway; otherwise it only takes room once something overflows.
      const fitsWithout = hiddenCount === 0 && overflowPages(groups, sizes, free).length === 0;
      const next = fitsWithout ? [] : overflowPages(groups, sizes, withMore);
      if (!same(next, overflow)) setOverflow(next);
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    observer.observe(el.parentElement!);
    return () => observer.disconnect();
  });
  return overflow;
}

function GroupHeading({ group, collapsed, rail, listId, onToggle }: { group: NavGroup; collapsed: boolean; rail: boolean; listId: string; onToggle: () => void }) {
  if (rail) {
    return (
      <span className="nav-heading" id={`${listId}-h`}>
        <span className="nav-heading-text">{group.label}</span>
      </span>
    );
  }
  return (
    <AriaButton className="nav-heading nav-heading-toggle" id={`${listId}-h`} aria-expanded={!collapsed} aria-controls={listId} onPress={onToggle}>
      <span className="nav-heading-text">{group.label}</span>
      <ChevronDown className="nav-heading-chevron" size={14} aria-hidden="true" />
    </AriaButton>
  );
}

export function Sidebar() {
  const t = useT();
  const { pathname } = useLocation();
  const { sidebarRail } = useUiFlags();
  const groups = useGroups(t);
  const { layout, setCollapsed, setHidden, showAll } = useSidebarLayout();
  const region = useRef<HTMLDivElement>(null);
  const more = useRef<HTMLUListElement>(null);
  const baseId = useId();
  const isActive = (to: string) => pathname === to || pathname.startsWith(`${to}/`);

  const all = groups.flatMap((g) => g.items);
  const hiddenItems = all.filter((i) => layout.hidden.includes(i.to));
  // The pages laid out under each heading that's drawn: a folded group keeps only the current page.
  const laidOut: FitGroup[] = groups.flatMap((group) => {
    const visible = group.items.filter((i) => !layout.hidden.includes(i.to));
    const collapsed = !sidebarRail && layout.collapsed.includes(group.id);
    return visible.length ? [{ pages: visible.filter((i) => !collapsed || isActive(i.to)).map((i) => i.to) }] : [];
  });
  const overflowIds = useOverflow(region, more, laidOut, hiddenItems.length);
  const overflowItems = all.filter((i) => overflowIds.includes(i.to));
  const moreActive = [...hiddenItems, ...overflowItems].some((i) => isActive(i.to));

  const { shown } = useInsights();
  const { count, tone } = attention(shown);
  const aiAlert = tone
    ? {
        count,
        tone,
        words: t(
          "nav.ai.attention",
          {
            one: "1 insight needs attention",
            other: "{{count}} insights need attention",
          },
          { count },
        ),
      }
    : undefined;
  const tools: Item[] = [
    {
      to: "/extensions",
      icon: Puzzle,
      label: t("nav.extensions", "Extensions"),
    },
    {
      to: "/ai",
      icon: Sparkles,
      label: t("nav.ai.label", "AI"),
      alert: aiAlert,
    },
    {
      to: "/diagnostics",
      icon: Stethoscope,
      label: t("nav.diagnostics", "Diagnostics"),
    },
    { to: "/settings", icon: Settings, label: t("nav.settings", "Settings") },
  ];

  const hiddenLeft = layout.hidden.length > 0;
  const showAllAction = {
    id: "show-all",
    label: t("nav.showAll", "Show Hidden Pages"),
    icon: Eye,
    separatorBefore: true,
  };
  const menu = useMenuResolver((target): MenuSpec | null => {
    const itemEl = target.closest<HTMLElement>(".nav-groups [data-nav-item]");
    const item = itemEl && all.find((i) => i.to === itemEl.dataset.navItem);
    if (item) {
      return {
        label: item.label,
        actions: [
          {
            id: "hide",
            label: t("nav.hide", "Hide from Sidebar"),
            icon: EyeOff,
          },
          ...(hiddenLeft ? [showAllAction] : []),
        ],
        onAction: (id) => (id === "hide" ? setHidden(item.to, true) : showAll()),
      };
    }
    const groupEl = target.closest<HTMLElement>("[data-nav-group]");
    const group = groupEl && !sidebarRail && groups.find((g) => g.id === groupEl.dataset.navGroup);
    if (group) {
      const collapsed = layout.collapsed.includes(group.id);
      return {
        label: group.label,
        actions: [
          {
            id: "toggle",
            label: collapsed ? t("nav.group.expandShort", "Expand") : t("nav.group.collapseShort", "Collapse"),
            icon: ChevronDown,
          },
          ...(hiddenLeft ? [showAllAction] : []),
        ],
        onAction: (id) => (id === "toggle" ? setCollapsed(group.id, !collapsed) : showAll()),
      };
    }
    return null;
  });

  return (
    <nav className="sidebar" aria-label={t("nav.label", "Primary")} ref={menu}>
      <EngineSwitcher />
      <div className="nav-groups" ref={region}>
        {groups.map((group) => {
          const listId = `${baseId}-${group.id}`;
          // The rail has no headings to press, so it always shows every group open.
          const collapsed = !sidebarRail && layout.collapsed.includes(group.id);
          const visible = group.items.filter((i) => !layout.hidden.includes(i.to));
          if (visible.length === 0) return null;
          const folded = (i: Item) => collapsed && !isActive(i.to);
          const open = visible.filter((i) => !folded(i));
          const allOverflow = open.length > 0 && open.every((i) => overflowIds.includes(i.to));
          return (
            <div className="nav-group" key={group.id} data-nav-group={group.id} data-collapsed={collapsed || undefined} data-overflow={allOverflow || undefined} inert={allOverflow || undefined}>
              <GroupHeading group={group} collapsed={collapsed} rail={sidebarRail} listId={listId} onToggle={() => setCollapsed(group.id, !collapsed)} />
              <ul className="nav" id={listId} aria-labelledby={`${listId}-h`}>
                {visible.map((item) => (
                  <NavItem key={item.to} item={item} folded={folded(item)} overflowed={overflowIds.includes(item.to)} />
                ))}
              </ul>
            </div>
          );
        })}
      </div>
      <span className="nav-spacer" />
      {(overflowItems.length > 0 || hiddenItems.length > 0) && (
        <ul className="nav nav-more-list" ref={more}>
          <li>
            <MoreMenu overflow={overflowItems} hidden={hiddenItems} active={moreActive} onShowAll={showAll} />
          </li>
        </ul>
      )}
      <ul className="nav nav-tools" aria-label={t("nav.tools", "Tools")}>
        {tools.map((item) => (
          <NavItem key={item.to} item={item} tool />
        ))}
        <SidebarToggle />
      </ul>
    </nav>
  );
}
