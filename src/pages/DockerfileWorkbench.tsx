import { openUrl, revealItemInDir } from "@tauri-apps/plugin-opener";
import { BookOpen, Code, FileCode, FolderOpen, Hammer, ListChecks, PackageMinus, RefreshCw, TriangleExclamationPoint } from "lucide-react";
import { useState } from "react";
import { Breadcrumb, Breadcrumbs, Link, Tab, TabList, TabPanel, Tabs, type Key } from "react-aria-components";
import { useNavigate, useSearchParams } from "react-router";
import { ContainerArt } from "../components/art";
import { suggestTag } from "../components/BuildDialog";
import { CopyButton, DetailHeader, MetaItem } from "../components/DetailLayout";
import { BaseAdvicePanel, DockerfileCode, FindingsList, LearnPanel, StagesStrip, useDockerfileCheck, useFixReview } from "../components/DockerfileChecks";
import { Banner, Button, EmptyState, IconButton, SkeletonRows } from "../components/ui";
import { useActivity } from "../lib/activity";
import { findingCounts, vscodeFileLink } from "../lib/craft";
import { pluralize } from "../lib/format";
import { useUi } from "../lib/ui";

const parts = (path: string) => path.split(/[\\/]/).filter(Boolean);
/** "api/Dockerfile": the file with its folder, so two Dockerfiles named alike can be told apart. */
const fileName = (path: string) => parts(path).slice(-2).join("/") || path;

/**
 * The Dockerfile workbench: a Dockerfile with Quayside's checks on its lines, what each
 * instruction does, its stages, smaller base images, and fixes reviewed as diffs before they're
 * written. Build… runs it once it's right.
 */
export function DockerfileWorkbenchPage() {
  const [params, setParams] = useSearchParams();
  const path = params.get("path");
  const context = params.get("context");
  const navigate = useNavigate();
  const { openBuild } = useUi();
  const { notify } = useActivity();
  const check = useDockerfileCheck(path, context);
  const [selected, setSelected] = useState<string | null>(null);
  const { review, dialog } = useFixReview(check.data);
  const tab = params.get("tab") ?? "findings";
  const setTab = (k: Key) => setParams((p) => (p.set("tab", String(k)), p), { replace: true });

  if (!path) {
    return (
      <div className="page">
        <EmptyState art={<ContainerArt />} title="Choose a Dockerfile" actions={<Button onPress={() => navigate("/builds")}>Back to Builds</Button>}>
          Open a Dockerfile from the Builds page to check it.
        </EmptyState>
      </div>
    );
  }

  const name = fileName(path);
  const data = check.data;
  const counts = data ? findingCounts(data.findings) : null;
  const finalImage = data?.stages.find((s) => s.isFinal);
  const baseStage = (() => {
    let at = finalImage;
    while (at && at.fromStage != null) at = data?.stages[at.fromStage];
    return at;
  })();
  const build = () =>
    data && openBuild({ context: data.context, dockerfile: data.path, tags: [suggestTag(data.context)], buildArgs: [], noCache: false, pull: false }, (id) => navigate(`/builds/${id}`));
  const selectedLine = data?.findings.find((f) => f.id === selected)?.line;

  return (
    <div className="page page-detail df-page">
      <div className="detail-crumbs">
        <Breadcrumbs className="breadcrumbs">
          <Breadcrumb>
            <Link href="/builds">Builds</Link>
          </Breadcrumb>
          <Breadcrumb>
            <Link aria-current="page">{name}</Link>
          </Breadcrumb>
        </Breadcrumbs>
      </div>
      <DetailHeader
        title={
          <span className="df-title">
            <FileCode size={20} aria-hidden="true" />
            <span className="mono" translate="no">
              {name}
            </span>
          </span>
        }
        status={
          <>
            <MetaItem title={path}>
              <span className="mono truncate df-path" translate="no">
                {path}
              </span>
            </MetaItem>
            {counts && <MetaItem>{counts.problems + counts.warnings === 0 ? "No problems or warnings" : [counts.problems && pluralize(counts.problems, "problem"), counts.warnings && pluralize(counts.warnings, "warning")].filter(Boolean).join(", ")}</MetaItem>}
            {data && data.stages.length > 1 && <MetaItem>{pluralize(data.stages.length, "stage")}</MetaItem>}
          </>
        }
        actions={
          <>
            <CopyButton value={path} label="Copy Dockerfile path" />
            <IconButton icon={FolderOpen} label="Show in folder" tooltip="Show in folder" onPress={() => void revealItemInDir(path).catch((e: unknown) => notify({ tone: "danger", title: "Couldn't show the file", description: String(e) }, "failure"))} />
            <IconButton icon={RefreshCw} label="Check again" tooltip="Check again" isDisabled={check.isFetching} onPress={() => void check.refetch()} />
            <Button icon={Code} onPress={() => void openUrl(vscodeFileLink(path, selectedLine)).catch((e: unknown) => notify({ tone: "danger", title: "Couldn't open VS Code", description: String((e as { message?: string })?.message ?? e) }, "failure"))}>
              Open in VS Code
            </Button>
            <Button variant="primary" icon={Hammer} isDisabled={!data} onPress={build}>
              Build…
            </Button>
          </>
        }
      />

      {check.isPending ? (
        <SkeletonRows rows={8} label="Checking the Dockerfile" />
      ) : check.error ? (
        <Banner tone="danger" icon={TriangleExclamationPoint} title="Couldn't check this Dockerfile" actions={<Button onPress={() => void check.refetch()}>Try Again</Button>}>
          {check.error.message}
        </Banner>
      ) : data ? (
        <>
          {data.contextTruncated && (
            <Banner tone="info" icon={TriangleExclamationPoint} title="The build folder is large" quiet>
              Quayside looked at the first few thousand files in {data.context} for what belongs in .dockerignore.
            </Banner>
          )}
          <StagesStrip check={data} />
          <div className="df-workbench">
            <div className="df-source">
              <DockerfileCode check={data} selected={selected} onSelect={(id) => (setSelected(id), setTab("findings"))} />
            </div>
            <Tabs className="tabs df-side" selectedKey={tab} onSelectionChange={setTab}>
              <TabList className="tab-list" aria-label="Dockerfile views">
                <Tab id="findings" className="tab">
                  <ListChecks size={14} aria-hidden="true" /> Findings{data.findings.length ? ` (${data.findings.length})` : ""}
                </Tab>
                <Tab id="base" className="tab">
                  <PackageMinus size={14} aria-hidden="true" /> Base Image
                </Tab>
                <Tab id="learn" className="tab">
                  <BookOpen size={14} aria-hidden="true" /> Learn
                </Tab>
              </TabList>
              <TabPanel id="findings" className="tab-panel">
                <FindingsList check={data} selected={selected} onSelect={setSelected} onFix={review} />
              </TabPanel>
              <TabPanel id="base" className="tab-panel">
                {baseStage?.image ? (
                  <BaseAdvicePanel image={baseStage.image} line={baseStage.line} onUse={(id) => review([id])} />
                ) : (
                  <p className="subtle">The final image doesn't start from a registry image Quayside can look up (it's scratch, a variable or another stage).</p>
                )}
              </TabPanel>
              <TabPanel id="learn" className="tab-panel">
                <LearnPanel />
              </TabPanel>
            </Tabs>
          </div>
        </>
      ) : null}
      {dialog}
    </div>
  );
}
