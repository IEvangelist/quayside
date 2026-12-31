import {
  Archive,
  ArrowRightLeft,
  BellRing,
  BrainCircuit,
  Building2,
  ClipboardCheck,
  Cloud,
  Bot,
  Box,
  Blocks,
  Boxes,
  Code,
  Command,
  Compass,
  Contrast,
  Cpu,
  Database,
  Download,
  EthernetPort,
  FlaskConical,
  FolderCode,
  Globe,
  Gpu,
  Grid3x3,
  Group,
  Hammer,
  HardDrive,
  Images,
  Keyboard,
  Layers,
  LifeBuoy,
  Lock,
  LockKeyhole,
  Network,
  PackageOpen,
  PanelsTopLeft,
  Plug,
  Puzzle,
  Radar,
  RefreshCw,
  Rocket,
  Scale,
  ScrollText,
  Server,
  ServerCog,
  Settings,
  ShieldCheck,
  ShipWheel,
  Sparkles,
  SquareTerminal,
  Stethoscope,
  Telescope,
  Terminal,
  TestTubeDiagonal,
  LayoutTemplate,
  Usb,
  type LucideIcon,
} from "lucide-react";

export interface NavItem {
  slug: string;
  title: string;
  icon: LucideIcon;
  /** Nests the item under another page in the sidebar. */
  parent?: string;
  /** Shorter sidebar label for a nested item; the title still names the page elsewhere. */
  label?: string;
}

export interface NavGroup {
  title: string;
  items: NavItem[];
}

/** The docs, grouped the way the app's sidebar is. Pages without content yet are left out of the nav. */
export const docsNav: NavGroup[] = [
  {
    title: "Get started",
    items: [
      { slug: "introduction", title: "Introduction", icon: Compass },
      { slug: "install", title: "Install", icon: Download },
      { slug: "engines", title: "Choose an engine", icon: Cpu },
      { slug: "updates", title: "Updates", icon: RefreshCw },
    ],
  },
  {
    title: "Run and manage",
    items: [
      { slug: "containers", title: "Containers", icon: Boxes },
      { slug: "container-details", title: "Container details", icon: PanelsTopLeft, parent: "containers", label: "Details" },
      { slug: "gpus", title: "GPUs", icon: Gpu, parent: "containers" },
      { slug: "usb-devices", title: "USB devices", icon: Usb, parent: "containers" },
      { slug: "podman", title: "Podman", icon: Group },
      { slug: "apps", title: "Apps", icon: Blocks },
      { slug: "app-details", title: "App details", icon: PanelsTopLeft, parent: "apps", label: "Details" },
      { slug: "kubernetes", title: "Kubernetes apps", icon: ShipWheel, parent: "apps", label: "Kubernetes" },
      { slug: "dev-containers", title: "Dev containers", icon: FolderCode, parent: "apps" },
      { slug: "compose-to-kubernetes", title: "Compose to Kubernetes", icon: ArrowRightLeft, parent: "apps", label: "To Kubernetes" },
      { slug: "images", title: "Images", icon: Layers },
      { slug: "image-details", title: "Image details", icon: PanelsTopLeft, parent: "images", label: "Details" },
      { slug: "builds", title: "Builds", icon: Hammer },
      { slug: "containerize", title: "Containerize a folder", icon: PackageOpen, parent: "builds", label: "Containerize" },
      { slug: "volumes", title: "Volumes", icon: HardDrive },
      { slug: "networks", title: "Networks", icon: Network },
      { slug: "ports", title: "Ports", icon: EthernetPort },
      { slug: "local-domains", title: "Local domains", icon: LockKeyhole, parent: "ports" },
      { slug: "storage", title: "Storage", icon: Database },
      { slug: "machines", title: "Linux machines", icon: Server },
      { slug: "sandboxes", title: "Sandboxes", icon: Box },
      { slug: "testcontainers", title: "Test sessions", icon: TestTubeDiagonal },
      { slug: "security", title: "Security", icon: ShieldCheck },
    ],
  },
  {
    title: "Go further",
    items: [
      { slug: "explore", title: "Explore", icon: Telescope },
      { slug: "templates", title: "Templates", icon: LayoutTemplate },
      { slug: "deploy", title: "Deploy", icon: Rocket },
      { slug: "cloud-networks", title: "Cloud networks", icon: Cloud, parent: "deploy" },
      { slug: "extensions", title: "Extensions", icon: Puzzle },
      { slug: "extension-api", title: "Extension API", icon: Code, parent: "extensions", label: "Build your own" },
      { slug: "docker-api", title: "Docker API and CLI", icon: Plug },
      { slug: "wsl-integration", title: "Docker inside WSL distros", icon: Terminal, parent: "docker-api", label: "WSL distros" },
      { slug: "command-line", title: "Command line", icon: SquareTerminal },
      { slug: "ai", title: "AI and agents", icon: Sparkles },
      { slug: "local-models", title: "Local models", icon: BrainCircuit, parent: "ai" },
      { slug: "mcp-server", title: "MCP server", icon: Bot },
      { slug: "mcp-gateway", title: "MCP gateway", icon: ServerCog, parent: "mcp-server", label: "Gateway" },
      { slug: "diagnostics", title: "Diagnostics", icon: Stethoscope },
      { slug: "opentelemetry", title: "OpenTelemetry and Aspire", icon: Radar, parent: "diagnostics", label: "OpenTelemetry" },
      { slug: "settings", title: "Settings", icon: Settings },
      { slug: "network-settings", title: "Network settings", icon: Globe, parent: "settings", label: "Network" },
      { slug: "labs", title: "Labs", icon: FlaskConical, parent: "settings" },
      { slug: "managed-settings", title: "Managed settings", icon: Building2, parent: "settings" },
      { slug: "offline", title: "Offline bundles", icon: Archive, parent: "settings" },
    ],
  },
  {
    title: "Everywhere in the app",
    items: [
      { slug: "command-palette", title: "Command palette", icon: Command },
      { slug: "keyboard-shortcuts", title: "Keyboard shortcuts", icon: Keyboard },
      { slug: "activity", title: "Activity and notifications", icon: BellRing },
      { slug: "accessibility", title: "Accessibility", icon: Contrast },
      { slug: "accessibility-conformance", title: "Accessibility conformance report", icon: ClipboardCheck, parent: "accessibility", label: "Conformance report" },
    ],
  },
  {
    title: "Reference",
    items: [
      { slug: "compatibility", title: "Engine compatibility", icon: Grid3x3 },
      { slug: "release-notes", title: "Release notes", icon: ScrollText },
      { slug: "gallery", title: "Screenshot gallery", icon: Images },
      { slug: "troubleshooting", title: "Troubleshooting", icon: LifeBuoy },
      { slug: "build-from-source", title: "Build from source", icon: Code },
      { slug: "privacy", title: "Privacy", icon: Lock },
      { slug: "terms", title: "Terms of use", icon: Scale },
    ],
  },
];

