import { CopyPlus, RotateCw, TriangleExclamationPoint } from "lucide-react";
import type { Container } from "../lib/api";
import { opSupport, openContainerOp } from "../lib/containerOps";
import { useEngine } from "../lib/engine";
import { useT } from "../lib/i18n";
import type { EnginePortability, PortabilityFinding } from "../lib/portability";
import { columnName, duplicable, useContainerPortability } from "../lib/portabilityRemote";
import { imageCheck, PortabilityReportView } from "./Portability";
import { Section } from "./Section";
import { Banner, Button, SkeletonRows } from "./ui";

/**
 * A container's Portability tab (docs/specs/portability-remote.md): the app tab's cards, findings and
 * table, checked from the container's inspect when the tab opens. A container has no file to change,
 * so where Duplicate can make the fix, a finding offers Duplicate with This Changed instead.
 */
export default function ContainerPortability({ container }: { container: Container }) {
  const { active, activeInfo } = useEngine();
  const t = useT();
  const query = useContainerPortability(active?.kind, container.id);
  const canDuplicate = opSupport(activeInfo, "duplicate").ok;

  if (query.error) {
    return (
      <Banner
        tone="danger"
        icon={TriangleExclamationPoint}
        title={t("portability.container.error", "Couldn't check {{name}}", { name: container.name })}
        actions={
          <Button size="sm" onPress={() => void query.refetch()}>
            {t("portability.container.retry", "Try Again")}
          </Button>
        }
      >
        {query.error.message}
      </Banner>
    );
  }
  const report = query.data;
  if (!report) return <SkeletonRows rows={4} label={t("portability.container.loading", "Checking {{name}} against every engine", { name: container.name })} />;

  const extra = (f: PortabilityFinding, e: EnginePortability) => (
    <>
      {canDuplicate && duplicable(f) && (
        <Button size="sm" icon={CopyPlus} onPress={() => openContainerOp("duplicate", container, { ids: f.duplicate ?? [], for: columnName(e) })}>
          {t("portability.container.duplicate", "Duplicate with This Changed…")}
        </Button>
      )}
      {imageCheck(f, e)}
    </>
  );

  return (
    <div className="summary portability">
      <Section
        id="container-portability"
        title={t("portability.title", "Portability")}
        actions={
          <Button size="sm" variant="quiet" icon={RotateCw} isPending={query.isRefetching} onPress={() => void query.refetch()}>
            {t("portability.checkAgain", "Check Again")}
          </Button>
        }
      >
        <PortabilityReportView
          report={report}
          file={null}
          subject={container.name}
          intro={t(
            "portability.container.intro",
            "Quayside read how {{name}} was made and checked the {{count}} settings it knows engines treat differently. Nothing ran or changed on an engine.",
            { name: container.name, count: report.checked },
          )}
          extra={extra}
        />
      </Section>
    </div>
  );
}
