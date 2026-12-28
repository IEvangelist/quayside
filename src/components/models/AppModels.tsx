/**
 * An app's models (Compose `models:`, docs: local-models#models-in-compose-files), under its Services
 * table: the text the app graph's model nodes show. Each model's key, what it pulls, the services
 * that use it and who serves it.
 */
import { FlaskConical } from "lucide-react";
import { Cell, Row, Table, TableBody, TableHeader } from "react-aria-components";
import { useNavigate } from "react-router";
import type { AppModel } from "../../lib/api";
import { useColumnLayout, type ColumnSpec } from "../../lib/columns";
import { useFeature } from "../../lib/features";
import { SortableColumn, TableFrame } from "../../lib/list";
import { appModelLamp, contextText, servedByText } from "../../lib/models";
import { Lamp } from "../status";
import { Button } from "../ui";

const COLUMNS: (ColumnSpec & { id: "key" | "model" | "usedBy" | "servedBy"; label: string })[] = [
  { id: "key", label: "Name", min: 112, max: 220, grow: 1 },
  { id: "model", label: "Model", min: 150, max: 340, grow: 1 },
  { id: "usedBy", label: "Used by", min: 96, max: 240, hide: 1 },
  { id: "servedBy", label: "Served by", min: 160, max: 320, grow: 1 },
];

export function AppModels({ app }: { app: AppModel }) {
  const on = useFeature("local-models");
  const navigate = useNavigate();
  const models = (app.models ?? []).map((m) => ({ ...m, id: m.key }));
  const layout = useColumnLayout("app-models", COLUMNS, models);
  if (models.length === 0) return null;
  return (
    <section className="app-models" aria-labelledby="app-models-title">
      <h3 className="app-models-title" id="app-models-title">
        Models
      </h3>
      {!on && (
        <p className="subtle app-models-off">
          Local models is off, so Quayside starts {app.name} without its models.{" "}
          <Button size="sm" variant="quiet" icon={FlaskConical} onPress={() => navigate("/settings?section=labs&confirm=local-models")}>
            Turn On in Labs
          </Button>
        </p>
      )}
      <TableFrame ref={layout.ref} {...layout.containerProps}>
        <Table aria-label={`Models in ${app.name}`} className="table">
          <TableHeader columns={layout.columns} dependencies={[layout.columnProps]}>
            {(col) => (
              <SortableColumn id={col.id} {...layout.columnProps(col.id)} allowsSorting={false} isRowHeader={col.id === "key"}>
                {col.label}
              </SortableColumn>
            )}
          </TableHeader>
          <TableBody items={models} dependencies={[layout.columns, on]}>
            {(m) => (
              <Row id={m.key} columns={layout.columns} dependencies={[on]}>
                {(col) => {
                  switch (col.id) {
                    case "key":
                      return (
                        <Cell textValue={m.key}>
                          <span className="cell-title mono" translate="no">
                            {m.key}
                          </span>
                        </Cell>
                      );
                    case "model":
                      return (
                        <Cell textValue={m.model}>
                          <span className="cell-primary">
                            <span className="mono truncate" translate="no" title={m.model}>
                              {m.model}
                            </span>
                            {m.contextSize ? <span className="cell-sub">{contextText(m.contextSize)} context</span> : null}
                          </span>
                        </Cell>
                      );
                    case "usedBy":
                      return (
                        <Cell textValue={m.usedBy.join(", ")}>
                          <span className="mono">{m.usedBy.join(", ")}</span>
                        </Cell>
                      );
                    default:
                      return (
                        <Cell textValue={servedByText(m, on)}>
                          <span className="cell-primary">
                            <Lamp spec={appModelLamp(m)} />
                            <span className="cell-sub">{servedByText(m, on)}</span>
                          </span>
                        </Cell>
                      );
                  }
                }}
              </Row>
            )}
          </TableBody>
        </Table>
      </TableFrame>
    </section>
  );
}
