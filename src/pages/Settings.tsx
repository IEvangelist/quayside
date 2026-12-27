import { NoResults } from "../components/NoResults";
import { Check, ClipboardPaste, Copy, Download, KeyRound, Monitor, Moon, RefreshCw, RotateCcw, Sparkles, Sun, Telescope, type LucideIcon } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Button as AriaButton, Radio, RadioGroup, Switch, Input, TextField } from "react-aria-components";
import { EngineAction, engineSentence } from "../components/EngineSwitcher";
import { EngineReset } from "../components/EngineReset";
import { describeSignIn, SignInAgainButton, signInExpires, SignOutButton, useRegistries } from "../components/Registries";
import { exploreHref } from "../lib/registry";
import { elsewhereLamp, engineLamp, Lamp } from "../components/status";
import { Button, Kbd, SearchFilter, SwitchControl } from "../components/ui";
import { osName, platform, trayArea } from "../lib/platform";
import { useActivity } from "../lib/activity";
import { enginesElsewhere, useEngine } from "../lib/engine";
import { FontPicker, FontSample, PalettePicker } from "../components/Appearance";
import type { FontRole } from "../lib/fonts";
import { accents, defaultPreferences, usePreferences, type Accent, type Preferences, LOG_LINE_LIMITS, LOG_LINE_PRESETS } from "../lib/preferences";
import { shortcutList } from "../lib/shortcuts";
import { useUi } from "../lib/ui";
import { EngineResourcesPanel } from "../components/EngineResources";
import { EngineUpdateButton, useEngineVersions, versionHint } from "../components/EngineUpdates";
import { disable as disableAutostart, enable as enableAutostart, isEnabled as isAutostartEnabled } from "@tauri-apps/plugin-autostart";
import { Section } from "../components/Section";
import { AboutPanel } from "../components/About";
import { useNavigate, useSearchParams } from "react-router";
import { formatCount, formatRelative } from "../lib/format";
import { PageHeading } from "../components/PageHeading";
import { useUpdates } from "../lib/updates";
import { aiStateLine, useAi } from "../lib/ai";
import { mcpStateLine, useMcpStatus } from "../lib/mcp";
import { DockerApiStatusLine, DockerApiSwitch, DockerContextActions, dockerContextHint, DockerEndpoints, DockerToolsActions, dockerToolsHint } from "../components/DockerApi";
import { useDockerApi, useDockerTools } from "../lib/dockerApi";
import { clusterHint, KubeClusterActions, KubeClusterLine, KubeClusterSwitch, KubectlActions, kubectlHint } from "../components/KubeCluster";
import { useKubeCluster } from "../lib/kube";

interface SettingRow {
  id: string;
  label: string;
  hint?: string;
  keywords?: string;
  render: () => ReactNode;
  wide?: boolean;
  isSwitch?: { key: keyof Preferences };
  /** A small tag after the label, such as "In use". */
  tag?: string;
  /** Extra content under the hint, such as a font sample. */
  preview?: () => ReactNode;
  /** A plain note with no control; the hint is all there is. */
  note?: boolean;
  /** The control is the whole row, with its own heading (About). */
  bare?: boolean;
}

interface Section {
  id: string;
  title: string;
  resetKeys?: (keyof Preferences)[];
  rows: SettingRow[];
  /** Short label-and-value rows flow into columns when there's room. */
  grid?: boolean;
}

/** Marks each case-insensitive occurrence of the search in a label or hint. */
function Highlight({ text, query }: { text: string; query: string }) {
  const needle = query.trim().toLowerCase();
  if (!needle) return <>{text}</>;
  const parts: ReactNode[] = [];
  const lower = text.toLowerCase();
  let at = 0;
  for (let i = lower.indexOf(needle); i >= 0; i = lower.indexOf(needle, i + needle.length)) {
    if (i > at) parts.push(text.slice(at, i));
    parts.push(
      <mark key={i} className="search-hit">
        {text.slice(i, i + needle.length)}
      </mark>,
    );
    at = i + needle.length;
  }
  if (at < text.length) parts.push(text.slice(at));
  return <>{parts}</>;
}

/** One of a few mutually exclusive choices, as a joined segmented control. */
function Choice<T extends string>({ label, value, options, onChange }: { label: string; value: T; options: { id: T; label: string; icon?: LucideIcon }[]; onChange: (v: T) => void }) {
  return (
    <RadioGroup className="segmented choice" aria-label={label} value={value} onChange={(v) => onChange(v as T)} orientation="horizontal">
      {options.map((o) => {
        const Icon = o.icon;
        return (
          <Radio key={o.id} value={o.id} className="segment">
            {Icon && <Icon size={14} aria-hidden="true" />}
            {o.label}
          </Radio>
        );
      })}
    </RadioGroup>
  );
}

/** Accent colors as swatches: the color is the choice; the row's tag names the current one. */
function AccentPicker({ value, onChange }: { value: Accent; onChange: (a: Accent) => void }) {
  return (
    <div className="accent-picker">
      <RadioGroup className="accent-swatches" aria-label="Accent color" value={value} onChange={(v) => onChange(v as Accent)} orientation="horizontal">
        {accents.map((a) => (
          <Radio key={a.id} value={a.id} className="accent-swatch" data-swatch={a.id} aria-label={a.label}>
            {({ isSelected }) => (
              <>
                <span className="accent-dot" aria-hidden="true">
                  {isSelected && <Check size={14} strokeWidth={3} />}
                </span>
                <span className="accent-tip" aria-hidden="true">
                  {a.label}
                </span>
              </>
            )}
          </Radio>
        ))}
      </RadioGroup>
    </div>
  );
}


/**
 * Presets as chips plus a Custom field for anything else; values outside the bounds are clamped
 * rather than refused, and the clamp is shown.
 */
function NumberChoice({
  label,
  value,
  presets,
  min,
  max,
  unit,
  onChange,
}: {
  label: string;
  value: number;
  presets: { value: number; label: string }[];
  min: number;
  max: number;
  unit: string;
  onChange: (v: number) => void;
}) {
  const isPreset = presets.some((p) => p.value === value);
  const [custom, setCustom] = useState(!isPreset);
  const [draft, setDraft] = useState(String(value));
  useEffect(() => setDraft(String(value)), [value]);
  const commit = () => {
    const n = Math.round(Number(draft.replace(/[,\s_]/g, "")));
    if (!Number.isFinite(n) || n <= 0) return setDraft(String(value));
    const clamped = Math.min(max, Math.max(min, n));
    setDraft(String(clamped));
    onChange(clamped);
  };
  return (
    <div className="number-choice">
      <span className="number-choice-label" aria-hidden="true">
        {label}
      </span>
      <RadioGroup
        className="segmented choice"
        aria-label={label}
        orientation="horizontal"
        value={custom ? "custom" : String(value)}
        onChange={(v) => {
          if (v === "custom") return setCustom(true);
          setCustom(false);
          onChange(Number(v));
        }}
      >
        {presets.map((p) => (
          <Radio key={p.value} value={String(p.value)} className="segment">
            {p.label}
          </Radio>
        ))}
        <Radio value="custom" className="segment">
          Custom
        </Radio>
      </RadioGroup>
      {custom && (
        <TextField className="number-choice-field" aria-label={`${label}, custom`} value={draft} onChange={setDraft} onBlur={commit} onKeyDown={(e) => (e.key === "Enter" ? commit() : e.continuePropagation())}>
          <Input className="input num" inputMode="numeric" />
          <span className="subtle">
            {unit} · {formatCount(min)}–{formatCount(max)}
          </span>
        </TextField>
      )}
    </div>
  );
}

/** Reflects and changes whether Windows starts Quayside at sign-in; the OS owns this setting. */
/** Check Now, or the next step when an update is already in hand. */
function UpdateCheck() {
  const u = useUpdates();
  if (u.status === "available" || u.status === "ready" || u.status === "downloading") {
    return (
      <Button variant="primary" icon={Download} onPress={() => u.setDialogOpen(true)}>
        {u.status === "ready" ? "Restart to Update" : u.status === "downloading" ? "Downloading…" : `Get ${u.info?.version}`}
      </Button>
    );
  }
  return (
    <Button icon={RefreshCw} isPending={u.status === "checking"} isDisabled={u.status === "checking" || u.status === "installing"} onPress={() => void u.check(true)}>
      Check Now
    </Button>
  );
}

/** Where updates stand, in one line under the label. */
function UpdateStatusLine() {
  const u = useUpdates();
  const checked = u.lastChecked ? `Last checked ${formatRelative(Math.floor(u.lastChecked / 1000))}.` : "Not checked yet.";
  const line =
    u.status === "checking"
      ? "Checking…"
      : u.status === "current"
        ? `You're on the latest version, ${u.currentVersion ?? ""}. ${checked}`
        : u.status === "available"
          ? `Quayside ${u.info?.version} is available; you have ${u.info?.currentVersion}.`
          : u.status === "downloading"
            ? `Downloading ${u.info?.version}…`
            : u.status === "ready"
              ? `${u.info?.version} is downloaded and ready. Restart to finish.`
              : u.status === "error" && u.error
                ? u.error.message
                : `You have ${u.currentVersion ?? "…"}. ${checked}`;
  return (
    <span className="setting-hint update-status" data-tone={u.status === "error" ? "danger" : u.status === "available" || u.status === "ready" ? "info" : undefined} aria-live="polite">
      {line}
    </span>
  );
}

function StartAtLogin() {
  const { notify } = useActivity();
  const [enabled, setEnabled] = useState<boolean | null>(null);
  useEffect(() => {
    void isAutostartEnabled().then(setEnabled, () => setEnabled(false));
  }, []);
  return (
    <SwitchControl
      label="Start Quayside when you sign in"
      isSelected={enabled ?? false}
      onChange={async (next) => {
        setEnabled(next);
        try {
          await (next ? enableAutostart() : disableAutostart());
        } catch (e) {
          setEnabled(!next);
          notify({ tone: "danger", title: "Couldn't change startup", description: (e as Error).message }, "failure");
        }
      }}
    />
  );
}

/** AI and the MCP server in one line, under Settings' pointer to the AI page. */
function AiStatusLine() {
  const ai = aiStateLine(useAi().data);
  const mcp = mcpStateLine(useMcpStatus().data);
  if (!ai) return null;
  const said = ai.tone === "idle" ? "AI is off." : ai.tone === "ok" ? `AI is ${ai.text.replace(/^Ready/, "ready")}.` : "AI is almost ready.";
  return (
    <span className="setting-hint ai-status" data-tone={ai.tone === "idle" ? undefined : ai.tone}>
      {said}
      {mcp && ` ${mcp}.`}
    </span>
  );
}

/** How much of the scroll pane the pinned page header covers. */
const stickyHead = (main: HTMLElement) => main.querySelector<HTMLElement>(".page > .page-header")?.offsetHeight ?? 0;

export function SettingsPage() {
  const { preferences, update, reset, replace } = usePreferences();
  const { engines, active, connected } = useEngine();
  const { notify } = useActivity();
  const navigate = useNavigate();
  const [query, setQuery] = useState("");
  const [currentSection, setCurrentSection] = useState("about");
  const registries = useRegistries();
  const dockerApi = useDockerApi();
  const dockerTools = useDockerTools();
  const kubeCluster = useKubeCluster();
  const engineVersions = useEngineVersions();
  const { openSignIn } = useUi();
  const [fontPreview, setFontPreview] = useState<Record<FontRole, string | null>>({ ui: null, mono: null, prose: null });
  const previewFont = useMemo(
    () => Object.fromEntries((["ui", "mono", "prose"] as const).map((r) => [r, (family: string | null) => setFontPreview((p) => (p[r] === family ? p : { ...p, [r]: family }))])) as Record<FontRole, (family: string | null) => void>,
    [],
  );

  const switchRow = (key: keyof Preferences, label: string, hint?: string): SettingRow => ({
    id: key,
    label,
    hint,
    isSwitch: { key },
    render: () => null,
  });

  const sections: Section[] = [
    {
      id: "about",
      title: "About",
      rows: [
        {
          id: "about-quayside",
          label: "About Quayside",
          keywords: "about version release notes report bug github tauri webview platform",
          bare: true,
          render: () => <AboutPanel />,
        },
      ],
    },
    {
      id: "registries",
      title: "Registries",
      rows: [
        ...(registries.data ?? []).map<SettingRow>((r) => {
          const expires = signInExpires(r);
          const how = describeSignIn(r);
          return {
            id: `registry-${r.server}`,
            label: r.server,
            hint: `Signed in${how ? ` ${how}` : ""}.${expires ? " The token expires after a few hours; sign in again when pulls or pushes start failing." : ""}`,
            keywords: "registry sign in login logout docker hub ghcr acr ecr gcr artifact credentials cli",
            render: () => (
              <div style={{ display: "flex", gap: "var(--s2)" }}>
                <Button size="sm" variant="quiet" icon={Telescope} onPress={() => navigate(exploreHref(r.server))}>
                  Browse
                </Button>
                {expires && <SignInAgainButton server={r.server} />}
                <SignOutButton server={r.server} />
              </div>
            ),
          };
        }),
        {
          id: "registry-add",
          label: registries.data?.length ? "Another registry" : "Sign in to a registry",
          hint: active
            ? "Private images, pushes and private tabs in Explore need you to be signed in. GitHub, Azure, AWS and Google registries sign in with their own CLI, so there's nothing to type. The engine keeps your token; Quayside only remembers which registries you used."
            : "Choose an engine first. Each engine keeps its own sign-ins.",
          keywords: "registry sign in login docker hub ghcr acr ecr gcr artifact credentials token cli oauth",
          render: () => (
            <Button size="sm" variant="primary" icon={KeyRound} isDisabled={!active} onPress={() => openSignIn()}>
              Sign In…
            </Button>
          ),
        },
      ],
    },
    {
      id: "updates",
      title: "Updates",
      resetKeys: ["updateMode", "updateChannel"],
      rows: [
        {
          id: "update-check",
          label: "Check for updates",
          keywords: "update upgrade new version latest release check",
          render: () => <UpdateCheck />,
          preview: () => <UpdateStatusLine />,
        },
        {
          id: "update-mode",
          label: "Install updates",
          hint: "Automatic downloads in the background and asks before restarting. Notify only tells you. Manual waits for you to check.",
          keywords: "automatic auto background download notify manual",
          render: () => (
            <Choice
              label="Install updates"
              value={preferences.updateMode}
              onChange={(updateMode) => update({ updateMode })}
              options={[
                { id: "auto", label: "Automatic" },
                { id: "notify", label: "Notify Me" },
                { id: "manual", label: "Manual" },
              ]}
            />
          ),
        },
        {
          id: "update-channel",
          label: "Channel",
          hint: "Preview gets new features first, as soon as they're built. Stable gets them once they've settled.",
          keywords: "channel preview beta stable insider prerelease",
          render: () => (
            <Choice
              label="Update channel"
              value={preferences.updateChannel}
              onChange={(updateChannel) => update({ updateChannel })}
              options={[
                { id: "stable", label: "Stable" },
                { id: "preview", label: "Preview" },
              ]}
            />
          ),
        },
      ],
    },
    {
      id: "appearance",
      title: "Appearance",
      resetKeys: ["theme", "palette", "accent", "accentReach", "textScale", "fontUi", "fontMono", "fontProse", "density", "motion", "nativeTitleBar"],
      rows: [
        {
          id: "theme",
          label: "Theme",
          hint: `System follows your ${osName} light or dark setting${platform === "windows" ? ", including high contrast" : ""}.`,
          keywords: "dark light mode color scheme",
          render: () => (
            <Choice
              label="Theme"
              value={preferences.theme}
              onChange={(theme) => update({ theme })}
              options={[
                { id: "system", label: "System", icon: Monitor },
                { id: "light", label: "Light", icon: Sun },
                { id: "dark", label: "Dark", icon: Moon },
              ]}
            />
          ),
        },
        {
          id: "palette",
          label: "Palette",
          hint: "The neutrals behind everything: surfaces, lines and text. Each has a light and a dark side.",
          keywords: "theme colors scheme high contrast warm cool neutral",
          wide: true,
          render: () => <PalettePicker value={preferences.palette} onChange={(palette) => update({ palette })} />,
        },
        {
          id: "accent",
          label: "Accent color",
          hint: "Used for primary actions, selection and progress.",
          keywords: "colour highlight",
          tag: accents.find((a) => a.id === preferences.accent)?.label,
          render: () => <AccentPicker value={preferences.accent} onChange={(accent) => update({ accent })} />,
        },
        {
          id: "accent-reach",
          label: "Accent reach",
          hint: "Subtle keeps the accent to controls. Tinted adds a wash of it to the title bar, sidebar and status bar. Vivid also fills the status bar and the current page in the sidebar.",
          keywords: "accent colour color tint chrome title bar sidebar status bar vivid subtle",
          render: () => (
            <Choice
              label="Accent reach"
              value={preferences.accentReach}
              onChange={(accentReach) => update({ accentReach })}
              options={[
                { id: "subtle", label: "Subtle" },
                { id: "tinted", label: "Tinted" },
                { id: "vivid", label: "Vivid" },
              ]}
            />
          ),
        },
        {
          id: "text-size",
          label: "Text size",
          hint: `Scales text, spacing and controls together, so layouts keep their proportions. 100% is the default; 200% meets WCAG's resize-text level without ${osName} display scaling.`,
          keywords: "font size zoom bigger smaller scale accessibility",
          render: () => (
            <Choice
              label="Text size"
              value={String(preferences.textScale)}
              onChange={(v) => update({ textScale: Number(v) as Preferences["textScale"] })}
              options={[
                { id: "90", label: "90%" },
                { id: "100", label: "100%" },
                { id: "110", label: "110%" },
                { id: "120", label: "120%" },
                { id: "150", label: "150%" },
                { id: "200", label: "200%" },
              ]}
            />
          ),
        },
        {
          id: "font-ui",
          label: "Interface font",
          hint: "Menus, tables, buttons and headings.",
          keywords: "typeface family font chrome",
          preview: () => <FontSample role="ui" value={preferences.fontUi} preview={fontPreview.ui} />,
          render: () => <FontPicker role="ui" label="Interface font" value={preferences.fontUi} onChange={(fontUi) => update({ fontUi })} onPreview={previewFont.ui} />,
        },
        {
          id: "font-mono",
          label: "Code font",
          hint: "Logs, the terminal, files and identifiers. New terminals pick it up.",
          keywords: "monospace typeface family font logs terminal ligatures",
          preview: () => <FontSample role="mono" value={preferences.fontMono} preview={fontPreview.mono} />,
          render: () => <FontPicker role="mono" label="Code font" value={preferences.fontMono} onChange={(fontMono) => update({ fontMono })} onPreview={previewFont.mono} />,
        },
        {
          id: "font-prose",
          label: "Reading font",
          hint: "READMEs and markdown previews.",
          keywords: "serif typeface family font prose readme markdown",
          preview: () => <FontSample role="prose" value={preferences.fontProse} preview={fontPreview.prose} />,
          render: () => <FontPicker role="prose" label="Reading font" value={preferences.fontProse} onChange={(fontProse) => update({ fontProse })} onPreview={previewFont.prose} />,
        },
        {
          id: "density",
          label: "Density",
          hint: "Compact fits more rows on screen and hides secondary row details.",
          keywords: "compact comfortable rows spacing",
          render: () => (
            <Choice
              label="Density"
              value={preferences.density}
              onChange={(density) => update({ density })}
              options={[
                { id: "comfortable", label: "Comfortable" },
                { id: "compact", label: "Compact" },
              ]}
            />
          ),
        },
        {
          id: "motion",
          label: "Motion",
          hint: `Reduce turns off transitions and spinners. System follows ${osName}'s ${platform === "windows" ? "animation effects" : "reduce motion"} setting.`,
          keywords: "animation reduce accessibility",
          render: () => (
            <Choice
              label="Motion"
              value={preferences.motion}
              onChange={(motion) => update({ motion })}
              options={[
                { id: "system", label: "System" },
                { id: "reduced", label: "Reduce" },
              ]}
            />
          ),
        },
        ...(platform === "linux"
          ? [switchRow("nativeTitleBar", "Use the system title bar", "Your desktop draws the title bar and window buttons. Quayside's search and tools stay in a bar below it.")]
          : []),
      ],
    },
    {
      id: "engines",
      title: "Engines",
      rows: [
        ...engines.map<SettingRow>((info) => ({
          id: `engine-${info.kind}`,
          label: info.displayName,
          hint: [engineSentence(info), versionHint(engineVersions.data, info.kind)].filter(Boolean).join(" "),
          keywords: "engine wsl docker podman machine default version update install upgrade reset clean delete everything factory",
          render: () => (
            <span style={{ display: "inline-flex", flexWrap: "wrap", justifyContent: "flex-end", gap: "var(--s3)", alignItems: "center" }}>
              <Lamp spec={engineLamp(info.state, active?.kind === info.kind ? connected : true)} />
              <EngineUpdateButton info={info} />
              <EngineReset info={info} />
              <EngineAction info={info} isCurrent={active?.kind === info.kind} />
            </span>
          ),
        })),
        ...enginesElsewhere(engines).map<SettingRow>((e) => ({
          id: `engine-${e.kind}`,
          label: e.displayName,
          hint: e.reason,
          keywords: "engine wsl apple container mac windows unavailable",
          render: () => <Lamp spec={elsewhereLamp} />,
        })),
        {
          id: "engine-move",
          label: "Move to another engine",
          hint: "Bring apps, containers, volumes and images from one engine to another, like from Docker Desktop to WSL Containers or Podman. Nothing is deleted from the engine they come from.",
          keywords: "move migrate transfer docker desktop copy containers volumes images",
          render: () => (
            <Button size="sm" onPress={() => navigate("/move")}>
              Move…
            </Button>
          ),
        },
        {
          id: "engine-data-location",
          label: "Where data lives",
          hint: "See which folder and drive Quayside and each engine keep their data on, and move it to a drive with more room.",
          keywords: "storage location folder drive disk space move data vhdx path",
          render: () => (
            <Button size="sm" onPress={() => navigate("/storage")}>
              Open Storage
            </Button>
          ),
        },
        {
          id: "engine-default",
          label: "Which engine opens",
          hint: "Quayside opens with the engine you last used. If it isn't ready, Quayside asks you instead of switching on its own.",
          keywords: "default engine startup",
          note: true,
          render: () => null,
        },
      ],
    },
    ...(active
      ? [
          {
            id: "resources",
            title: "Engine resources",
            rows: [
              {
                id: "engine-resources",
                label: engines.find((e) => e.kind === active.kind)?.displayName ?? "The engine",
                tag: "In use",
                hint: "The processors, memory and disk the engine in use may use. Changes apply when it restarts.",
                keywords: "resources cpu cpus memory ram disk idle timeout restart engine ports network",
                wide: true,
                render: () => <EngineResourcesPanel engine={active.kind} engineName={engines.find((e) => e.kind === active.kind)?.displayName ?? "The engine"} />,
              } satisfies SettingRow,
            ],
          } satisfies Section,
        ]
      : []),
    {
      id: "docker-api",
      title: "Docker API",
      rows: [
        {
          id: "docker-api-on",
          label: "Docker API",
          hint: "Lets Docker clients (the docker CLI, Compose, Testcontainers, VS Code's container tools) use the engine selected here, WSL Containers included. Only you can connect, and anything that can connect can run containers as you.",
          keywords: "docker api socket pipe named pipe docker_engine docker_host compose testcontainers devcontainers vscode client daemon dockerd emulation",
          preview: () => <DockerApiStatusLine />,
          render: () => <DockerApiSwitch />,
        },
        ...(dockerApi.data?.enabled
          ? [
              {
                id: "docker-api-endpoints",
                label: "Where clients connect",
                hint: `Set DOCKER_HOST to one of these, or use the quayside context.${platform === "windows" ? " Windows' default pipe works with no setup at all, when Docker Desktop and Podman aren't using it." : ""}`,
                keywords: "docker_host npipe pipe socket address endpoint default docker_engine",
                wide: true,
                render: () => <DockerEndpoints />,
              } satisfies SettingRow,
              {
                id: "docker-context",
                label: "Docker context",
                hint: dockerContextHint(dockerApi.data),
                keywords: "docker context use switch current default",
                render: () => <DockerContextActions />,
              } satisfies SettingRow,
            ]
          : []),
        {
          id: "docker-cli",
          label: "docker CLI, Compose and Buildx",
          hint: dockerToolsHint(dockerTools.data, active?.kind ?? null),
          keywords: "docker cli compose buildx install download path terminal command line plugin",
          render: () => <DockerToolsActions />,
        },
      ],
    },
    {
      id: "kubernetes",
      title: "Kubernetes",
      rows: [
        {
          id: "kube-cluster",
          label: "Quayside's cluster",
          hint: clusterHint(kubeCluster.data),
          keywords: "kubernetes k8s k3s cluster local kind minikube k3d wsl distro kubeconfig helm",
          preview: () => <KubeClusterLine />,
          render: () => <KubeClusterActions />,
        },
        ...(kubeCluster.data && kubeCluster.data.state !== "notInstalled"
          ? [
              {
                id: "kube-cluster-context",
                label: "Add the quayside context to your kubeconfig",
                hint: kubeCluster.data.inKubeconfig ? "kubectl, Helm and your editor reach the cluster as quayside. It's added each time the cluster starts." : "It's added the next time the cluster starts.",
                keywords: "kubeconfig context kubectl helm",
                render: () => <KubeClusterSwitch field="addContext" label="Add the quayside context to your kubeconfig" />,
              } satisfies SettingRow,
              {
                id: "kube-cluster-autostart",
                label: "Start the cluster with Quayside",
                hint: "It stops when Quayside quits either way.",
                keywords: "kubernetes cluster start automatically startup",
                render: () => <KubeClusterSwitch field="startWithQuayside" label="Start the cluster with Quayside" />,
              } satisfies SettingRow,
            ]
          : []),
        {
          id: "kubectl",
          label: "kubectl",
          hint: kubectlHint(kubeCluster.data),
          keywords: "kubectl kubernetes cli download install",
          render: () => <KubectlActions />,
        },
      ],
    },
    {
      id: "startup",
      title: "Startup",
      resetKeys: ["closeToTray"],
      rows: [
        {
          id: "start-at-login",
          label: "Start Quayside when you sign in",
          hint: `Quayside opens in ${trayArea}, so your engine and containers are ready without a window in the way.`,
          keywords: "startup login sign in autostart boot launch windows",
          render: () => <StartAtLogin />,
        },
        switchRow("closeToTray", "Keep running when the window closes", `Closing the window leaves Quayside in ${trayArea}, watching your containers. Quit from its menu there.`),
      ],
    },
    {
      id: "notifications",
      title: "Notifications",
      resetKeys: ["desktopNotifications", "notifyOnSuccess", "notifyOnFailure", "notifyOnDisconnect"],
      rows: [
        switchRow("desktopNotifications", `${osName} notifications`, `Show a ${osName} notification when Quayside is in the background. In-app notifications always appear.`),
        switchRow("notifyOnSuccess", "When a job finishes", "Pulls and engine setup that complete successfully."),
        switchRow("notifyOnFailure", "When a job fails", "Pulls, setup and actions that end in an error."),
        switchRow("notifyOnDisconnect", "When the engine stops responding", "Quayside keeps retrying and tells you when it's back."),
      ],
    },
    {
      id: "logs",
      title: "Logs",
      resetKeys: ["logTimestamps", "logWrap", "logMaxLines", "diagnosticsDays", "diagnosticsMaxMb"],
      rows: [
        switchRow("logTimestamps", "Show timestamps", "Prefix each log line with the time it was written."),
        switchRow("logWrap", "Wrap long lines", "Turn off to scroll long lines horizontally."),
        {
          id: "log-max-lines",
          label: "Container log history",
          hint: "Quayside keeps the newest lines and trims older ones as new lines arrive, so long-running containers stay fast. The engine still has the full log.",
          keywords: "log logs cap limit lines history window trim buffer",
          wide: true,
          render: () => (
            <NumberChoice
              label="Lines kept"
              value={preferences.logMaxLines}
              presets={LOG_LINE_PRESETS.map((n) => ({ value: n, label: `${formatCount(n)} lines` }))}
              min={LOG_LINE_LIMITS.min}
              max={LOG_LINE_LIMITS.max}
              unit="lines"
              onChange={(v) => update({ logMaxLines: v })}
            />
          ),
        },
        {
          id: "diagnostics-retention",
          label: "Quayside's own logs",
          hint: "The Diagnostics call log on disk. Older days are removed first, and today's log is always kept.",
          keywords: "diagnostics logs retention days size disk cap",
          wide: true,
          render: () => (
            <div className="number-choices">
              <NumberChoice
                label="Days kept"
                value={preferences.diagnosticsDays}
                presets={[3, 7, 14, 30].map((d) => ({ value: d, label: `${d} days` }))}
                min={1}
                max={365}
                unit="days"
                onChange={(v) => update({ diagnosticsDays: v })}
              />
              <NumberChoice
                label="Up to"
                value={preferences.diagnosticsMaxMb}
                presets={[50, 100, 250, 500].map((m) => ({ value: m, label: `${m} MB` }))}
                min={10}
                max={10_240}
                unit="MB"
                onChange={(v) => update({ diagnosticsMaxMb: v })}
              />
            </div>
          ),
        },
        {
          id: "opentelemetry",
          label: "OpenTelemetry",
          hint: "Send the Diagnostics call log to a collector such as the Aspire dashboard as traces, metrics and logs. Turn it on and pick what to send on the Diagnostics page.",
          keywords: "opentelemetry otel otlp telemetry traces spans metrics logs collector aspire dashboard jaeger observability export",
          render: () => (
            <Button size="sm" onPress={() => navigate("/diagnostics?tab=opentelemetry")}>
              Open Diagnostics
            </Button>
          ),
        },
      ],
    },
    // AI and the MCP server live on the AI page; this row is how searching Settings finds them.
    {
      id: "ai",
      title: "AI and Agents",
      rows: [
        {
          id: "ai-page",
          label: "AI and agents",
          hint: "The AI provider and model, GitHub sign-in, what Quayside can explain right now, and the MCP server that lets agents use Quayside are all on the AI page.",
          keywords:
            "ai artificial intelligence assist explain copilot github sign in token openai azure foundry ollama local model llm provider api key endpoint runtime preview mcp model context protocol server agent agents claude vscode tools",
          preview: () => <AiStatusLine />,
          render: () => (
            <Button size="sm" icon={Sparkles} onPress={() => navigate("/ai")}>
              Open AI
            </Button>
          ),
        },
      ],
    },
    {
      id: "keyboard",
      title: "Keyboard",
      grid: true,
      rows: shortcutList.map((s) => ({
        id: `kbd-${s.id}`,
        label: s.label,
        keywords: "shortcut hotkey",
        render: () => <Kbd keys={s.keys} />,
      })),
    },
    {
      id: "backup",
      title: "Backup",
      rows: [
        {
          id: "export",
          label: "Copy or import settings",
          hint: "Settings are copied as JSON you can save or share. Importing replaces your current appearance, notification and log settings.",
          keywords: "export import backup restore json",
          render: () => (
            <span style={{ display: "inline-flex", gap: "var(--s2)", flexWrap: "wrap" }}>
              <Button
                size="sm"
                icon={Copy}
                onPress={async () => {
                  await navigator.clipboard.writeText(JSON.stringify(preferences, null, 2));
                  notify({ tone: "ok", title: "Copied settings as JSON" }, "info");
                }}
              >
                Copy Settings
              </Button>
              <Button
                size="sm"
                icon={ClipboardPaste}
                onPress={async () => {
                  try {
                    const parsed = JSON.parse(await navigator.clipboard.readText()) as Partial<Preferences>;
                    if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) throw new Error("not an object");
                    replace(parsed);
                    notify({ tone: "ok", title: "Imported settings" }, "info");
                  } catch {
                    notify({ tone: "danger", title: "Couldn't import settings", description: "Copy settings JSON from Quayside first, then try again." }, "failure");
                  }
                }}
              >
                Import from Clipboard
              </Button>
            </span>
          ),
        },
      ],
    },
  ];

  const q = query.trim().toLowerCase();
  const filtered = sections
    .map((s) => ({
      ...s,
      rows: q ? s.rows.filter((r) => `${s.title} ${r.label} ${r.hint ?? ""} ${r.keywords ?? ""}`.toLowerCase().includes(q)) : s.rows,
    }))
    .filter((s) => s.rows.length > 0);
  const sectionKey = filtered.map((s) => s.id).join(",");
  const pinned = useRef<string | null>(null);

  // The page header (title and search) pins to the top while scrolling; CSS reads its height too.
  const header = useRef<HTMLElement>(null);
  useLayoutEffect(() => {
    const el = header.current;
    if (!el) return;
    const sync = () => el.parentElement?.style.setProperty("--sticky-head", `${el.offsetHeight}px`);
    sync();
    const ro = new ResizeObserver(sync);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // Track the section at the top of the scroll area. A section picked from the index stays
  // current even when it's too short to reach the top, until the user scrolls on their own.
  useEffect(() => {
    const main = document.getElementById("main");
    if (!main) return;
    let frame = 0;
    const update = () => {
      frame = 0;
      if (pinned.current) return;
      const sections = [...main.querySelectorAll<HTMLElement>(".settings-section")];
      if (sections.length === 0) return;
      const atBottom = main.scrollTop + main.clientHeight >= main.scrollHeight - 2;
      const line = main.getBoundingClientRect().top + stickyHead(main) + 48;
      let current = sections[0];
      for (const section of sections) if (section.getBoundingClientRect().top <= line) current = section;
      if (atBottom) current = sections[sections.length - 1];
      setCurrentSection(current.id.replace("settings-", ""));
    };
    const onScroll = () => (frame ||= requestAnimationFrame(update));
    const release = () => {
      pinned.current = null;
    };
    main.addEventListener("scroll", onScroll, { passive: true });
    main.addEventListener("wheel", release, { passive: true });
    main.addEventListener("touchmove", release, { passive: true });
    main.addEventListener("keydown", release);
    update();
    return () => {
      cancelAnimationFrame(frame);
      main.removeEventListener("scroll", onScroll);
      main.removeEventListener("wheel", release);
      main.removeEventListener("touchmove", release);
      main.removeEventListener("keydown", release);
    };
  }, [sectionKey]);

  // Deep links such as /settings?section=about open on that section.
  const [params] = useSearchParams();
  const wanted = params.get("section");
  useEffect(() => {
    // AI and MCP Server used to be sections here; they're on the AI page now.
    if (wanted === "ai" || wanted === "mcp") {
      navigate(wanted === "mcp" ? "/ai?section=agents" : "/ai", { replace: true });
      return;
    }
    // Wait for the page to finish laying out (palette previews, fonts), or the scroll lands short.
    if (!wanted) return;
    const id = window.setTimeout(() => goToSection(wanted), 300);
    return () => window.clearTimeout(id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [wanted]);

  const goToSection = (id: string) => {
    pinned.current = id;
    setCurrentSection(id);
    // Scroll only the content pane; scrollIntoView would also scroll the window itself.
    const main = document.getElementById("main");
    const section = document.getElementById(`settings-${id}`);
    if (main && section) {
      const top = section.getBoundingClientRect().top - main.getBoundingClientRect().top + main.scrollTop - stickyHead(main) - 16;
      main.scrollTo({ top, behavior: window.matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth" });
    }
  };

  return (
    <div className="page">
      <header className="page-header" ref={header}>
        <div className="page-title">
          <PageHeading>Settings</PageHeading>
        </div>
        <SearchFilter label="Search settings" value={query} onChange={setQuery} placeholder="Search settings…" />
      </header>
      <div className="settings">
        <nav className="settings-nav" aria-label="Settings sections">
          {filtered.map((s) => (
            <AriaButton
              key={s.id}
              className="nav-link settings-link"
              aria-current={currentSection === s.id ? "location" : undefined}
              onPress={() => goToSection(s.id)}
            >
              {s.title}
            </AriaButton>
          ))}
        </nav>
        <div className="settings-sections">
          {filtered.length === 0 && (
            <NoResults what="settings" query={query} onClear={() => setQuery("")} clearLabel="Clear Search">
              Try a different word, like “theme”, “font” or “notifications”.
            </NoResults>
          )}
          {filtered.map((section) => {
            const modified = section.resetKeys?.some((k) => JSON.stringify(preferences[k]) !== JSON.stringify(defaultPreferences[k])) ?? false;
            const text = (row: SettingRow) => (
              <span className="setting-text">
                <span className="setting-label">
                  <span>
                    <Highlight text={row.label} query={query} />
                  </span>
                  {row.tag && <span className="setting-tag">{row.tag}</span>}
                </span>
                {row.hint && (
                  <span className="setting-hint">
                    <Highlight text={row.hint} query={query} />
                  </span>
                )}
                {row.preview?.()}
              </span>
            );
            return (
              <Section
                key={section.id}
                id={section.id}
                elementId={`settings-${section.id}`}
                titleId={`settings-${section.id}-title`}
                title={section.title}
                className="settings-section"
                headClassName="settings-head"
                titleClassName=""
                actions={
                  modified && (
                    <Button size="sm" variant="quiet" icon={RotateCcw} onPress={() => reset(section.resetKeys)}>
                      Reset {section.title}
                    </Button>
                  )
                }
              >
                <div className="settings-rows" data-layout={section.grid ? "grid" : undefined}>
                  {section.rows.map((row) =>
                    row.isSwitch ? (
                      <Switch
                        key={row.id}
                        className="setting switch"
                        isSelected={Boolean(preferences[row.isSwitch.key])}
                        onChange={(v) => update({ [row.isSwitch!.key]: v } as Partial<Preferences>)}
                      >
                        {text(row)}
                        <span className="switch-track" aria-hidden="true">
                          <span className="switch-thumb" />
                        </span>
                      </Switch>
                    ) : row.bare ? (
                      <div key={row.id} className="setting setting-wide setting-bare">
                        {row.render()}
                      </div>
                    ) : row.note ? (
                      <p key={row.id} className="setting setting-note">
                        <Highlight text={row.hint ?? row.label} query={query} />
                      </p>
                    ) : (
                      <div key={row.id} className={row.wide ? "setting setting-wide" : "setting"}>
                        {text(row)}
                        {row.render()}
                      </div>
                    ),
                  )}
                </div>
              </Section>
            );
          })}
        </div>
      </div>
    </div>
  );
}
