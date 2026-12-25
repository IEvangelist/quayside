import { getTauriVersion } from "@tauri-apps/api/app";
import { openUrl } from "@tauri-apps/plugin-opener";
import { BookOpen, Bug, ChevronRight, Copy, ListChecks, ScrollText, Stethoscope, type LucideIcon } from "lucide-react";
import { useEffect, useState } from "react";
import { useNavigate } from "react-router";
import { Button as AriaButton, Link } from "react-aria-components";
import { useActivity } from "../lib/activity";
import { DOCS_URL } from "../lib/docs";
import { useEngine } from "../lib/engine";
import { BrandMark, GitHubMark } from "./art";
import { useAppVersion } from "./Splash";
import { REPO_URL } from "./TitleBar";
import { Button } from "./ui";
import { formatDateTime, formatRelative } from "../lib/format";
import { compareUrl, releaseUrl, useUpdates, type UpdateHistoryEntry } from "../lib/updates";

/** "Edg/131.0.2903.70" in the user agent is the WebView2 runtime Quayside renders in. */
function webviewVersion() {
  return navigator.userAgent.match(/Edg\/([\d.]+)/)?.[1] ?? null;
}

function platformName() {
  const ua = navigator.userAgent;
  if (ua.includes("Windows")) return "Windows";
  if (ua.includes("Mac")) return "macOS";
  if (ua.includes("Linux")) return "Linux";
  return "Unknown";
}

function HelpLink({ icon: Icon, title, body, onPress }: { icon: LucideIcon; title: string; body: string; onPress: () => void }) {
  return (
    <Link className="about-help" onPress={onPress}>
      <span className="about-help-icon" aria-hidden="true">
        <Icon size={16} />
      </span>
      <span className="about-help-text">
        <span className="about-help-title">{title}</span>
        <span className="about-help-body">{body}</span>
      </span>
      <ChevronRight size={14} className="about-help-go" aria-hidden="true" />
    </Link>
  );
}

/** How many updates the history shows before "Show all". */
const HISTORY_SHOWN = 5;

/** Each update Quayside installed, newest first, linked to its release notes and the changes since the version before. */
export function UpdateHistory({ history, current }: { history: UpdateHistoryEntry[]; current: string | null }) {
  const [all, setAll] = useState(false);
  if (history.length === 0) return null;
  const shown = all ? history : history.slice(0, HISTORY_SHOWN);
  return (
    <section className="about-history" aria-labelledby="about-history">
      <div className="about-subhead">
        <h4 id="about-history">Update history</h4>
      </div>
      <table className="about-history-table" aria-labelledby="about-history">
        <thead>
          <tr>
            <th scope="col">Version</th>
            <th scope="col">Updated from</th>
            <th scope="col">Installed</th>
            <th scope="col">
              <span className="visually-hidden">Links</span>
            </th>
          </tr>
        </thead>
        <tbody>
          {shown.map((h) => (
            <tr key={`${h.to}-${h.at}`}>
              <th scope="row">
                <span className="about-history-version">
                  <Link className="link num" aria-label={`Release notes for Quayside ${h.to}`} onPress={() => void openUrl(releaseUrl(h.to))}>
                    {h.to}
                  </Link>
                  {h.to === current && <span className="tag">Running</span>}
                  {h.to.includes("-") && <span className="tag">Preview</span>}
                </span>
              </th>
              <td className="num subtle">{h.from}</td>
              <td>
                <time className="num" dateTime={new Date(h.at).toISOString()} title={formatRelative(h.at / 1000)}>
                  {formatDateTime(h.at / 1000)}
                </time>
              </td>
              <td className="about-history-links">
                <Link className="link" aria-label={`Changes from ${h.from} to ${h.to}`} onPress={() => void openUrl(compareUrl(h.from, h.to))}>
                  Changes
                </Link>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      {history.length > HISTORY_SHOWN && (
        <Button size="sm" variant="quiet" aria-expanded={all} onPress={() => setAll((a) => !a)}>
          {all ? "Show Fewer" : `Show All ${history.length}`}
        </Button>
      )}
    </section>
  );
}

/** Who Quayside is, exactly which build is running on what, and where to go for help. */
export function AboutPanel() {
  const version = useAppVersion();
  const [tauri, setTauri] = useState<string | null>(null);
  const { activeInfo } = useEngine();
  const { notify } = useActivity();
  const navigate = useNavigate();
  const updates = useUpdates();
  useEffect(() => {
    void getTauriVersion().then(setTauri, () => setTauri(null));
  }, []);

  const engineVersion = activeInfo && "version" in activeInfo.state ? activeInfo.state.version : null;
  const details: [string, string][] = [
    ["Quayside", version || "Unknown"],
    ["Engine", activeInfo ? `${activeInfo.displayName}${engineVersion ? ` ${engineVersion}` : ""}` : "None selected"],
    ["Platform", platformName()],
    ["WebView2", webviewVersion() ?? "Unknown"],
    ["Tauri", tauri ?? "Unknown"],
  ];
  const summary = details.map(([k, v]) => `${k}: ${v}`).join("\n");

  const copy = async () => {
    await navigator.clipboard.writeText(summary);
    notify({ tone: "ok", title: "Copied system details" }, "info");
  };

  const reportBug = () => {
    const body = ["**What happened?**", "", "", "**What did you expect to happen?**", "", "", "**Steps to reproduce**", "1. ", "", "---", "```", summary, "```"].join("\n");
    void openUrl(`${REPO_URL}/issues/new?${new URLSearchParams({ body })}`);
  };

  return (
    <div className="about">
      <div className="about-hero">
        <BrandMark size={64} />
        <div className="about-intro">
          <div className="about-title-line">
            <h3 className="about-title">Quayside</h3>
            {/* Quay is said like key; people often guess kway. */}
            <span className="about-say" aria-label="pronounced key-side">
              <span className="about-ipa">/ˈkiː.saɪd/</span> key-side
            </span>
            {version && <span className="about-version num">Version {version}</span>}
            {updates.status === "available" || updates.status === "ready" ? (
              <AriaButton className="about-update" onPress={() => updates.setDialogOpen(true)}>
                {updates.status === "ready" ? `${updates.info?.version} ready to install` : `${updates.info?.version} available`}
              </AriaButton>
            ) : (
              updates.status === "current" && <span className="about-current">Up to date</span>
            )}
          </div>
          <p>Run and manage containers on WSL Containers, Docker Engine and Podman.</p>
          <div className="about-hero-actions">
            <Button size="sm" icon={ScrollText} onPress={() => void openUrl(`${REPO_URL}/releases`)}>
              Release Notes
            </Button>
            <AriaButton className="btn btn-sm btn-quiet" onPress={() => void openUrl(REPO_URL)}>
              <GitHubMark size={14} aria-hidden="true" />
              <span className="btn-label">View on GitHub</span>
            </AriaButton>
          </div>
        </div>
      </div>

      <div className="about-body">
        <section className="about-system" aria-labelledby="about-system">
          <div className="about-subhead">
            <h4 id="about-system">System</h4>
            <Button size="sm" variant="quiet" icon={Copy} onPress={() => void copy()}>
              Copy
            </Button>
          </div>
          <dl className="about-details">
            {details.map(([k, v]) => (
              <div key={k}>
                <dt>{k}</dt>
                <dd className="mono" translate="no" title={v}>
                  {v}
                </dd>
              </div>
            ))}
          </dl>
        </section>

        <section className="about-helps" aria-labelledby="about-help">
          <div className="about-subhead">
            <h4 id="about-help">Get help</h4>
          </div>
          <HelpLink icon={BookOpen} title="Documentation" body="How every part of Quayside works, on the docs site." onPress={() => void openUrl(`${DOCS_URL}introduction`)} />
          <HelpLink icon={Bug} title="Report a bug" body="Opens a GitHub issue with these system details filled in." onPress={reportBug} />
          <HelpLink icon={Stethoscope} title="Diagnostics" body="Health checks, Quayside's call log and a support bundle." onPress={() => navigate("/diagnostics")} />
          <HelpLink icon={ListChecks} title="Engine compatibility" body="What works on WSL Containers, Docker Engine and Podman, and how it was checked." onPress={() => navigate("/compatibility")} />
        </section>
      </div>
      <UpdateHistory history={updates.history} current={updates.currentVersion} />
      <p className="about-legal">
        <Link className="about-legal-link" onPress={() => void openUrl(`${DOCS_URL}privacy`)}>
          Privacy
        </Link>
        <span aria-hidden="true">·</span>
        <Link className="about-legal-link" onPress={() => void openUrl(`${DOCS_URL}terms`)}>
          Terms of Use
        </Link>
        <span aria-hidden="true">·</span>
        <Link className="about-legal-link" onPress={() => void openUrl(`${REPO_URL}/blob/main/LICENSE`)}>
          MIT License
        </Link>
      </p>
    </div>
  );
}
