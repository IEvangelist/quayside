import { useQuery } from "@tanstack/react-query";
import { Braces, ChevronDown, Download, Fingerprint, Tag } from "lucide-react";
import { useMemo } from "react";
import { Button as AriaButton, Breadcrumb, Breadcrumbs, Link } from "react-aria-components";
import { useNavigate, useSearchParams } from "react-router";
import { CopyButton, DetailHeader, MetaItem } from "../components/DetailLayout";
import { LayerBrowser, type LayerSource } from "../components/LayerBrowser";
import { ActionMenu, Button, EmptyState } from "../components/ui";
import { api } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { formatBytes, pluralize } from "../lib/format";
import { useUi } from "../lib/ui";

/** `ghcr.io/owner/app:1.0` → repository `ghcr.io/owner/app`, tag `1.0`. */
export function splitReference(reference: string) {
  const at = reference.indexOf("@");
  if (at >= 0) return { repository: reference.slice(0, at), tag: reference.slice(at + 1) };
  const slash = reference.lastIndexOf("/");
  const colon = reference.lastIndexOf(":");
  return colon > slash ? { repository: reference.slice(0, colon), tag: reference.slice(colon + 1) } : { repository: reference, tag: "latest" };
}

const REGISTRY_LABELS: [string, string][] = [
  ["quay.io/", "Quay"],
  ["mcr.microsoft.com/", "Microsoft"],
  ["ghcr.io/", "GitHub"],
];

/** A remote image's layers and files, read from the registry without pulling it. */
export function ExploreFilesPage() {
  const [params, setParams] = useSearchParams();
  const reference = params.get("ref") ?? "";
  const platform = params.get("platform");
  const engine = useActiveKind();
  const navigate = useNavigate();
  const { pull } = useActivity();
  const { setActivityOpen } = useUi();
  const source = useMemo<LayerSource>(() => ({ kind: "remote", reference, platform }), [reference, platform]);
  // The same query the browser runs, so the header shares its result.
  const meta = useQuery({
    queryKey: ["layers", "remote", reference, platform],
    queryFn: () => api.layersRemote(reference, platform),
    enabled: !!reference,
    staleTime: 5 * 60_000,
    retry: false,
  });
  const { repository, tag } = splitReference(reference);
  const registry = REGISTRY_LABELS.find(([prefix]) => repository.startsWith(prefix))?.[1] ?? "Docker Hub";
  const short = repository.replace(/^(quay\.io|mcr\.microsoft\.com|ghcr\.io|docker\.io)\//, "");
  const info = meta.data;
  const download = info?.layers.reduce((sum, l) => sum + l.size, 0) ?? 0;

  if (!reference) {
    return (
      <div className="page">
        <EmptyState title="Choose an image to look inside">Open a repository in Explore, then choose Browse Files on one of its tags.</EmptyState>
      </div>
    );
  }

  return (
    <div className="page page-detail">
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/explore">Explore</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link href={`/explore/repo?name=${encodeURIComponent(repository)}&tab=tags`}>{short}</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">Files</Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>

      <DetailHeader
        title={
          <span className="image-title">
            <span>{short}</span>
            <span className="image-tag mono">
              <Tag size={12} aria-hidden="true" />
              {tag}
            </span>
          </span>
        }
        status={
          <>
            <span>{registry}</span>
            {info?.platform && <MetaItem>{info.platform}</MetaItem>}
            {info && <MetaItem>{pluralize(info.layers.length, "layer")}</MetaItem>}
            {download > 0 && <MetaItem>{`${formatBytes(download)} compressed`}</MetaItem>}
            {info?.digest && (
              <MetaItem title={info.digest}>
                <Fingerprint size={12} aria-hidden="true" /> <span className="mono">{info.digest.replace("sha256:", "").slice(0, 12)}</span>
                <CopyButton value={info.digest} label="Copy manifest digest" />
              </MetaItem>
            )}
          </>
        }
        actions={
          <>
            {info && info.platforms.length > 1 && (
              <ActionMenu
                label="Platform"
                actions={info.platforms.map((p) => ({ id: p, label: p, hint: p === info.platform ? "Showing" : undefined }))}
                onAction={(id) => setParams((p) => (p.set("platform", id), p.delete("layer"), p.delete("open"), p), { replace: true })}
                trigger={
                  <AriaButton className="btn" aria-label={`Platform: ${info.platform ?? "default"}`}>
                    <span className="btn-label mono">{info.platform}</span>
                    <ChevronDown size={14} aria-hidden="true" />
                  </AriaButton>
                }
              />
            )}
            <Button icon={Braces} onPress={() => navigate(`/explore/manifest?ref=${encodeURIComponent(reference)}`)}>
              View Manifest
            </Button>
            <Button variant="primary" icon={Download} onPress={() => (pull(engine, reference), setActivityOpen(true))}>
              Pull
            </Button>
          </>
        }
      />

      <LayerBrowser source={source} />
    </div>
  );
}
