import { Ban, Eraser, FileCode, FolderOpen, Layers } from "lucide-react";
import { useState } from "react";
import { Link } from "react-aria-components";
import { useNavigate } from "react-router";
import { bakeHref, baseName, chooseBake, forgetBake, recentBakes, unsupportedReason } from "../lib/buildkit";
import { useEngine } from "../lib/engine";
import { useT } from "../lib/i18n";
import { Button, IconButton } from "./ui";

/** The Builds page's Bake section: Bake files opened before, and opening another. */
export function BakeFiles() {
  const t = useT();
  const navigate = useNavigate();
  const { activeInfo } = useEngine();
  const unsupported = unsupportedReason(activeInfo, "builds.bake");
  const [list, setList] = useState(recentBakes);
  return (
    <section className="df-recent bake-files" aria-labelledby="bake-files-title">
      <div className="df-recent-head">
        <h2 id="bake-files-title" className="df-recent-title">
          {t("bakeFiles.title", "Bake")}
        </h2>
        <span className="subtle">{t("bakeFiles.lede", "Build every image a docker-bake.hcl, docker-bake.json or Compose file defines, in one run.")}</span>
        <span className="toolbar-spacer" />
        <Button size="sm" icon={FileCode} isDisabled={!!unsupported} onPress={() => void chooseBake(false, navigate)}>
          {t("bakeFiles.open", "Open Bake File…")}
        </Button>
        <Button size="sm" icon={FolderOpen} isDisabled={!!unsupported} onPress={() => void chooseBake(true, navigate)}>
          {t("bakeFiles.folder", "Bake a Folder…")}
        </Button>
      </div>
      {unsupported ? (
        <p className="bake-why">
          <Ban size={14} aria-hidden="true" />
          <span>{unsupported}</span>
        </p>
      ) : (
        list.length > 0 && (
          <ul className="df-recent-list">
            {list.map((r) => (
              <li key={[r.folder, ...r.files].join("|")} className="df-recent-item">
                <Link className="df-recent-link" onPress={() => navigate(bakeHref(r))}>
                  <Layers size={16} aria-hidden="true" />
                  <span className="df-recent-text">
                    <span className="df-recent-name mono" translate="no">
                      {r.files.length ? r.files.map(baseName).join(", ") : baseName(r.folder)}
                    </span>
                    <span className="df-recent-folder mono truncate subtle" title={[r.folder, ...r.files].join("\n")} translate="no">
                      {r.folder}
                    </span>
                  </span>
                  <span className="df-recent-counts subtle">
                    {t("bakeFiles.targets", { one: "{{count}} target", other: "{{count}} targets" }, { count: r.targets })} · {t("bakeFiles.groups", { one: "{{count}} group", other: "{{count}} groups" }, { count: r.groups })}
                  </span>
                </Link>
                <IconButton
                  size="sm"
                  icon={Eraser}
                  label={t("bakeFiles.remove.label", "Remove {{name}} from the Bake list", { name: baseName(r.folder) })}
                  tooltip={t("bakeFiles.remove.tooltip", "Remove from list")}
                  onPress={() => {
                    forgetBake(r);
                    setList(recentBakes());
                  }}
                />
              </li>
            ))}
          </ul>
        )
      )}
    </section>
  );
}
