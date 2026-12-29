import { BrandMark, EngineGlyph, GitHubMark } from "@app/components/art";
import PodmanMark from "@app/components/PodmanMark";
import {
  ArrowRight,
  ArrowUpRight,
  BookOpen,
  Box,
  Bug,
  Check,
  ChevronDown,
  Download,
  Files,
  FileText,
  Globe,
  Grid3x3,
  Keyboard,
  ListChecks,
  Menu,
  Monitor,
  Moon,
  Newspaper,
  Rss,
  Scale,
  ScrollText,
  Sun,
  Tag,
  Users,
  X,
} from "lucide-react";
import { useEffect, useState, useSyncExternalStore, type CSSProperties, type ReactNode } from "react";
import { Button, Menu as AriaMenu, MenuItem, MenuTrigger, Popover, Separator } from "react-aria-components";
import { Link, useLocation } from "react-router";
import { lampIcons, lampTone } from "../lamps.mjs";
import { REPO_URL, shots, type MatrixEngine, type Release, type Support } from "../data";
import { useRelease } from "../release";
import { Search } from "./Search";

export const BASE = import.meta.env.BASE_URL;

export { BrandMark, GitHubMark };

const BRAND_FILE: Record<Exclude<MatrixEngine, "docker" | "podman" | "windows">, string> = { wslc: "wsl", apple: "apple-container" };

export function EngineLogo({ kind, size = 20 }: { kind: MatrixEngine; size?: number }) {
  if (kind === "docker" || kind === "windows") return <EngineGlyph kind={kind} size={size} />;
  // Imported directly: the app loads it lazily, which would leave prerendered pages without it.
  if (kind === "podman")
    return (
      <span className="engine-logo" data-engine="podman" style={{ width: size, height: size }} aria-hidden="true">
        <PodmanMark />
      </span>
    );
  return (
    <span className="engine-logo" data-engine={kind} style={{ width: size, height: size }} aria-hidden="true">
      <img src={`${BASE}brands/${BRAND_FILE[kind]}.png`} alt="" loading="lazy" decoding="async" draggable={false} />
    </span>
  );
}

export function LampIcon({ status, size = 16 }: { status: Support["status"]; size?: number }) {
  return (
    <svg
      className="lamp-icon"
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      dangerouslySetInnerHTML={{ __html: lampIcons[status] }}
    />
  );
}

/** A lamp shape plus a word: status is never color alone. */
export function SupportLamp({ support, showNote = true }: { support: Support; showNote?: boolean }) {
  return (
    <span className="lamp" data-tone={lampTone[support.status]}>
      <LampIcon status={support.status} size={15} />
      <span>
        <strong className="lamp-word">{support.label}</strong>
        {showNote && support.note && <span className="lamp-note"> · {support.note}</span>}
      </span>
    </span>
  );
}

/**
 * A real screenshot from the app, in whichever theme the page is showing. Both variants render;
 * the hidden one is display:none, so lazy loading means the browser never fetches it. For the hero,
 * entry-server.tsx preloads the right one per color scheme, so lazy doesn't delay LCP.
 * ocus crops to [x%, y%, zoom]. When the shot has a Mac or Linux capture (<id>-mac, <id>-linux),
 * visitors on that OS see it instead, picked by CSS from the OS index.html marks before first paint.
 */
export function Shot({ id, eager = false, className, focus }: { id: string; eager?: boolean; className?: string; focus?: [number, number, number] }) {
  const variants = (["mac", "linux"] as const).filter((os) => shots[`${id}-${os}`]);
  if (!variants.length || !shots[id]) return <ShotFrame id={id} eager={eager} className={className} focus={focus} />;
  const rest = OSES.filter((os) => !(variants as readonly string[]).includes(os)).join(" ");
  return (
    <>
      <ShotFrame id={id} eager={eager} className={className} focus={focus} os={rest} />
      {variants.map((os) => (
        <ShotFrame key={os} id={`${id}-${os}`} eager={eager} className={className} focus={focus} os={os} />
      ))}
    </>
  );
}

function ShotFrame({ id, eager, className, focus, os }: { id: string; eager: boolean; className?: string; focus?: [number, number, number]; os?: string }) {
  const shot = shots[id];
  if (!shot) {
    return (
      <div className={`shot-frame shot-missing ${className ?? ""}`}>
        <p>
          Screenshot <code>{id}</code> comes from the demo build.
        </p>
      </div>
    );
  }
  const img = (theme: "light" | "dark") => (
    <img
      className={`shot-${theme}`}
      src={`${BASE}${shot[theme]}`}
      alt={shot.alt}
      width={shot.width}
      height={shot.height}
      loading="lazy"
      fetchPriority={eager ? "high" : "auto"}
      decoding="async"
    />
  );
  return (
    <div className={`shot-frame ${className ?? ""}`} data-os-only={os} style={focus ? ({ "--focus-x": `${focus[0]}%`, "--focus-y": `${focus[1]}%`, "--focus-zoom": focus[2] } as CSSProperties) : undefined}>
      <button type="button" className="shot-zoom" aria-label="Enlarge screenshot" aria-description={shot.alt}>
        {img("light")}
        {img("dark")}
      </button>
    </div>
  );
}

export function Kbd({ keys }: { keys: string[] }) {
  return (
    <span className="keys">
      {keys.map((k, i) => (
        <kbd key={i}>{k}</kbd>
      ))}
    </span>
  );
}

type Theme = "system" | "light" | "dark";

const reducedMotion = () => typeof matchMedia !== "undefined" && matchMedia("(prefers-reduced-motion: reduce)").matches;

/** The new theme spreads out from the toggle as a circle of light. */
function revealTheme(from: HTMLElement, apply: () => void) {
  if (!document.startViewTransition || reducedMotion()) {
    apply();
    return;
  }
  const r = from.getBoundingClientRect();
  const x = r.left + r.width / 2;
  const y = r.top + r.height / 2;
  const radius = Math.hypot(Math.max(x, innerWidth - x), Math.max(y, innerHeight - y));
  document.documentElement.dataset.themeSwap = "";
  const transition = document.startViewTransition(apply);
  void transition.ready.then(() => {
    document.documentElement.animate(
      { clipPath: [`circle(0px at ${x}px ${y}px)`, `circle(${radius}px at ${x}px ${y}px)`] },
      { duration: 520, easing: "cubic-bezier(0.16, 1, 0.3, 1)", pseudoElement: "::view-transition-new(root)" },
    );
  });
  void transition.finished.finally(() => delete document.documentElement.dataset.themeSwap);
}

const themeOrder: Theme[] = ["system", "light", "dark"];
const themeInfo: Record<Theme, { icon: typeof Sun; name: string }> = {
  system: { icon: Monitor, name: "System" },
  light: { icon: Sun, name: "Light" },
  dark: { icon: Moon, name: "Dark" },
};

function store(theme: Theme) {
  try {
    if (theme === "system") localStorage.removeItem("quayside-site.theme");
    else localStorage.setItem("quayside-site.theme", theme);
  } catch {
    // Storage can be blocked (private windows, strict settings); the theme still applies for this visit.
  }
}

function applyTheme(theme: Theme) {
  if (theme === "system") delete document.documentElement.dataset.theme;
  else document.documentElement.dataset.theme = theme;
  store(theme);
}
/** One button that cycles System, Light and Dark. */
export function ThemeSwitch() {
  const [theme, setTheme] = useState<Theme>("system");
  // boot script in index.html already applied the saved theme; read it from the page, not storage.
  useEffect(() => {
    const shown = document.documentElement.dataset.theme;
    if (shown === "light" || shown === "dark") setTheme(shown);
  }, []);
  const next = themeOrder[(themeOrder.indexOf(theme) + 1) % themeOrder.length];
  const { icon: Icon, name } = themeInfo[theme];
  const label = `Theme: ${name}. Switch to ${themeInfo[next].name.toLowerCase()}`;
  return (
    <button
      type="button"
      className="icon-button theme-toggle"
      aria-label={label}
      title={label}
      onClick={(e) => {
        setTheme(next);
        revealTheme(e.currentTarget, () => applyTheme(next));
      }}
    >
      <Icon key={theme} className="theme-icon" size={18} aria-hidden="true" />
    </button>
  );
}
export type Os = "windows" | "windows-arm" | "mac" | "linux";

export const OSES: Os[] = ["windows", "windows-arm", "mac", "linux"];

const subscribeOs = (onChange: () => void) => {
  addEventListener("quayside:os", onChange);
  return () => removeEventListener("quayside:os", onChange);
};
const readOs = (): Os => {
  const os = document.documentElement.dataset.os as Os | undefined;
  return os && OSES.includes(os) ? os : "windows";
};

/**
 * The visitor's OS, which index.html's head script detects before first paint; Windows when it
 * can't tell. Prerendered HTML is Windows, so copy that's visible before hydration renders every
 * OS's variant and CSS shows the right one (see OsOnly).
 */
export function useOs(): Os {
  return useSyncExternalStore(subscribeOs, readOs, () => "windows");
}

/** Shown only to visitors on these systems; the rest of the page hides it with CSS, from first paint. */
export function OsOnly({ os, children }: { os: Os | Os[]; children: ReactNode }) {
  return <span data-os-only={([] as Os[]).concat(os).join(" ")}>{children}</span>;
}

/** The detected OS's entry first; the rest keep their order. */
export function byOs<T>(items: T[], os: Os, key: (item: T) => Os | Os[]) {
  const rank = (item: T) => {
    const k = ([] as Os[]).concat(key(item));
    return k.includes(os) ? 0 : os === "windows-arm" && k.includes("windows") ? 1 : 2;
  };
  return [...items].sort((a, b) => rank(a) - rank(b));
}

/** The release file for each OS. */
export function assetFor(release: Release, os: Os) {
  const a = release.assets;
  return { windows: a.x64, "windows-arm": a.arm64 ?? a.x64, mac: a.mac, linux: a.appImage }[os] ?? null;
}

export const DOWNLOAD_LABEL: Record<Os, string> = {
  windows: "Download for Windows",
  "windows-arm": "Download for Windows on Arm",
  mac: "Download for macOS (preview)",
  linux: "Download for Linux (preview)",
};

export const PLATFORMS: { os: Os; label: string; note: string }[] = [
  { os: "windows", label: "Windows", note: "x64 setup" },
  { os: "windows-arm", label: "Windows on Arm", note: "Arm64 setup" },
  { os: "mac", label: "macOS", note: "Preview, Apple silicon" },
  { os: "linux", label: "Linux", note: "Preview, x64 AppImage" },
];

/**
 * Downloads the build for the visitor's OS. With `menu`, a chevron beside it lists the other
 * platforms and the install page.
 */
export function DownloadButton({ size = "md", menu = false, children }: { size?: "sm" | "md" | "lg"; menu?: boolean; children?: ReactNode }) {
  const os = useOs();
  const release = useRelease();
  const main = OSES.map((o) => (
    <a key={o} className="button button-primary download-main" data-size={size} href={assetFor(release, o)?.url ?? release.url} data-os={o} data-os-only={o}>
      <Download size={size === "lg" ? 18 : 16} aria-hidden="true" />
      {children ?? DOWNLOAD_LABEL[o]}
    </a>
  ));
  if (!menu) return <>{main}</>;
  return (
    <div className="download-split" data-size={size}>
      {main}
      <MenuTrigger>
        <Button className="button button-primary download-more" data-size={size} aria-label="Other platforms">
          <ChevronDown size={size === "lg" ? 18 : 16} aria-hidden="true" />
        </Button>
        <Popover className="page-menu-popover" placement="bottom end" offset={6}>
          <AriaMenu className="page-menu" aria-label="Download for another platform">
            {byOs(PLATFORMS, os, (p) => p.os).map((p) => (
              <MenuItem key={p.os} id={p.os} className="page-menu-item" href={assetFor(release, p.os)?.url ?? release.url} textValue={p.label}>
                {p.os === os ? <Check size={16} aria-hidden="true" /> : <Download size={16} aria-hidden="true" />}
                <span>
                  {p.label}
                  <small>{p.os === os ? `Detected · ${p.note}` : p.note}</small>
                </span>
              </MenuItem>
            ))}
            <Separator className="page-menu-sep" />
            <MenuItem id="all" className="page-menu-item" href={`${BASE}docs/install`} textValue="All downloads and install steps">
              <ListChecks size={16} aria-hidden="true" />
              <span>All downloads and install steps</span>
            </MenuItem>
          </AriaMenu>
        </Popover>
      </MenuTrigger>
    </div>
  );
}
export const headerLinks = [
  { to: "/#features", label: "Features" },
  { to: "/docs/compatibility", label: "Compatibility" },
  { to: "/docs/introduction", label: "Docs" },
  { to: "/contributors", label: "Contributors" },
  { to: "/blog", label: "Blog" },
];

/** Docs owns every /docs page except the ones with their own header link; Blog owns every post. */
function isCurrent(to: string, pathname: string) {
  if (to.includes("#")) return false;
  const path = pathname.replace(/\/$/, "");
  const own = headerLinks.some((l) => l.label !== "Docs" && path === l.to);
  if (to === "/docs/introduction") return path.startsWith("/docs") && !own;
  if (to === "/blog") return path === "/blog" || path.startsWith("/blog/");
  return path === to;
}
export function SiteHeader() {
  const [open, setOpen] = useState(false);
  const location = useLocation();
  useEffect(() => setOpen(false), [location.pathname, location.hash]);
  return (
    <header className="site-header" data-open={open || undefined} data-docs={location.pathname.startsWith("/docs") || undefined}>
      <div className="site-header-inner">
        <Link to="/" className="site-brand" aria-label="Quayside home">
          <BrandMark size={28} />
          <span>Quayside</span>
        </Link>
        <nav className="site-nav" aria-label="Site" id="site-nav">
          <ul>
            {headerLinks.map((l) => (
              <li key={l.to}>
                <Link to={l.to} aria-current={isCurrent(l.to, location.pathname) ? "page" : undefined}>
                  {l.label}
                </Link>
              </li>
            ))}
          </ul>
        </nav>
        <div className="site-tools">
          <Search />
          <a className="icon-button" href={REPO_URL} target="_blank" rel="noopener" aria-label="Quayside on GitHub (opens in a new tab)" title="Quayside on GitHub">
            <GitHubMark size={18} />
          </a>
          <ThemeSwitch />
          <DownloadButton size="sm">Download</DownloadButton>
          <button type="button" className="icon-button site-menu-toggle" aria-expanded={open} aria-controls="site-nav" aria-label={open ? "Close menu" : "Open menu"} onClick={() => setOpen((o) => !o)}>
            {open ? <X size={18} aria-hidden="true" /> : <Menu size={18} aria-hidden="true" />}
          </button>
        </div>
      </div>
    </header>
  );
}

type FooterIcon = (props: { size?: number; "aria-hidden"?: boolean | "true" }) => ReactNode;

const footerColumns: [string, [string, string, FooterIcon][]][] = [
  [
    "Product",
    [
      ["Download", "/docs/install", Download],
      ["Release notes", "/docs/release-notes", ScrollText],
      ["Engine compatibility", "/docs/compatibility", Grid3x3],
    ],
  ],
  [
    "Docs",
    [
      ["Introduction", "/docs/introduction", BookOpen],
      ["Container details", "/docs/container-details", Box],
      ["Keyboard shortcuts", "/docs/keyboard-shortcuts", Keyboard],
      ["llms.txt", `${BASE}llms.txt`, FileText],
      ["All docs as one file", `${BASE}llms-full.txt`, Files],
    ],
  ],
  [
    "Project",
    [
      ["Source on GitHub", REPO_URL, GitHubMark],
      ["Contributors", "/contributors", Users],
      ["Blog", "/blog", Newspaper],
      ["Report a bug", `${REPO_URL}/issues/new`, Bug],
      ["MIT license", `${REPO_URL}/blob/main/LICENSE`, Scale],
    ],
  ],
];

const ENGINES: { kind: MatrixEngine; name: string }[] = [
  { kind: "wslc", name: "WSL Containers" },
  { kind: "docker", name: "Docker Engine" },
  { kind: "podman", name: "Podman" },
  { kind: "apple", name: "Apple's containers" },
];

function FooterLink({ href, children }: { href: string; children: ReactNode }) {
  if (href.startsWith("/") && !href.startsWith(BASE)) return <Link to={href}>{children}</Link>;
  const external = href.startsWith("https://");
  return (
    <a href={href} {...(external ? { target: "_blank", rel: "noopener" } : {})}>
      {children}
      {external && (
        <>
          <ArrowUpRight className="site-footer-external" size={13} aria-hidden="true" />
          <span className="sr-only"> (opens in a new tab)</span>
        </>
      )}
    </a>
  );
}

const releaseDate = (iso: string | null) =>
  iso ? new Date(iso).toLocaleDateString("en-US", { month: "short", day: "numeric", year: "numeric", timeZone: "UTC" }) : null;

export function SiteFooter() {
  const release = useRelease();
  const published = releaseDate(release.publishedAt);
  return (
    <footer className="site-footer">
      <div className="site-footer-inner">
        <div className="site-footer-brand">
          <Link to="/" className="site-brand" aria-label="Quayside home">
            <BrandMark size={32} />
            <span>Quayside</span>
          </Link>
          <p>A native desktop app for containers on WSL Containers, Docker Engine, Podman or Apple's containers, for Windows, macOS and Linux.</p>
          <ul className="site-footer-engines" aria-label="Works with">
            {ENGINES.map((e) => (
              <li key={e.kind} title={e.name}>
                <EngineLogo kind={e.kind} size={22} />
                <span className="sr-only">{e.name}</span>
              </li>
            ))}
          </ul>
          <div className="site-footer-actions">
            <DownloadButton size="sm">Download {release.version}</DownloadButton>
            <Link className="site-footer-release" to="/docs/release-notes">
              <Tag size={14} aria-hidden="true" />
              <span>
                What's new in {release.version}
                {published && <small>{published}</small>}
              </span>
            </Link>
          </div>
        </div>
        {footerColumns.map(([title, links]) => (
          <nav key={title} aria-label={title}>
            <h2>{title}</h2>
            <ul>
              {links.map(([label, href, Icon]) => (
                <li key={label}>
                  <FooterLink href={href}>
                    <Icon size={16} aria-hidden="true" />
                    {label}
                  </FooterLink>
                </li>
              ))}
            </ul>
          </nav>
        ))}
      </div>
      <div className="site-footer-bar">
        <p>
          © 2026-Present{" "}
          <a href="https://davidpine.dev" target="_blank" rel="noopener">
            David Pine<span className="sr-only"> (opens in a new tab)</span>
          </a>
          . MIT licensed.
        </p>
        <p className="site-footer-legal">
          <Link to="/docs/privacy">Privacy</Link>
          <Link to="/docs/terms">Terms of use</Link>
          <span>Docker, Podman, WSL and Apple marks belong to their owners.</span>
        </p>
        <ul className="site-footer-social" aria-label="Elsewhere on the web">
          <li>
            <a className="icon-button" href={REPO_URL} target="_blank" rel="noopener" aria-label="Quayside on GitHub (opens in a new tab)" title="GitHub">
              <GitHubMark size={18} />
            </a>
          </li>
          <li>
            <a className="icon-button" href={`${REPO_URL}/releases`} target="_blank" rel="noopener" aria-label="Releases on GitHub (opens in a new tab)" title="Releases">
              <Tag size={18} aria-hidden="true" />
            </a>
          </li>
          <li>
            <a className="icon-button" href={`${BASE}blog/rss.xml`} aria-label="Blog RSS feed" title="RSS feed">
              <Rss size={18} aria-hidden="true" />
            </a>
          </li>
          <li>
            <a className="icon-button" href="https://davidpine.dev" target="_blank" rel="noopener" aria-label="David Pine's website (opens in a new tab)" title="davidpine.dev">
              <Globe size={18} aria-hidden="true" />
            </a>
          </li>
        </ul>
      </div>
      <p
        className="site-footer-word"
        aria-hidden="true"
        onPointerMove={(e) => {
          if (e.pointerType === "touch") return;
          const box = e.currentTarget.getBoundingClientRect();
          e.currentTarget.style.setProperty("--x", `${e.clientX - box.left}px`);
          e.currentTarget.style.setProperty("--y", `${e.clientY - box.top}px`);
          e.currentTarget.dataset.glow = "";
        }}
        onPointerLeave={(e) => delete e.currentTarget.dataset.glow}
      >
        Quayside
      </p>
    </footer>
  );
}
export function TextLink({ to, children }: { to: string; children: ReactNode }) {
  return (
    <Link className="text-link" to={to}>
      {children}
      <ArrowRight size={15} aria-hidden="true" />
    </Link>
  );
}
