import { Plus, X } from "lucide-react";
import { useId } from "react";
import { Input, Link, Text } from "react-aria-components";
import { secretMountProblem, secretMountText, type SecretMount } from "../../lib/podman";
import { openPodmanDialog } from "../../lib/podmanOpen";
import { Button, IconButton, Segmented } from "../ui";

export type SecretRow = SecretMount & { id: number };

/**
 * The Run dialog's Secrets section, on Podman: each row names a secret and how the container gets
 * it, as a file in /run/secrets or an environment variable. Only names pass through here; values
 * stay with Podman.
 */
export function SecretsField({
  rows,
  names,
  submitted,
  onChange,
  newRow,
}: {
  rows: SecretRow[];
  /** The secrets there are, once read. */
  names: string[] | undefined;
  submitted: boolean;
  onChange: (rows: SecretRow[]) => void;
  newRow: () => SecretRow;
}) {
  const listId = useId();
  const update = (id: number, patch: Partial<SecretRow>) => onChange(rows.map((r) => (r.id === id ? { ...r, ...patch } : r)));
  return (
    <fieldset className="run-section" data-section="secrets">
      <legend className="field-label">Secrets</legend>
      <Text className="field-description">
        Podman's secrets, as files in /run/secrets or environment variables. Only their names pass through Quayside.
        {names?.length === 0 && (
          <>
            {" "}
            There are none yet.{" "}
            <Link className="link" onPress={() => openPodmanDialog({ kind: "secret" })}>
              Make one
            </Link>
            .
          </>
        )}
      </Text>
      <datalist id={listId}>
        {(names ?? []).map((n) => (
          <option key={n} value={n} />
        ))}
      </datalist>
      {rows.map((row) => {
        const problem = submitted || row.name ? secretMountProblem(row, names) : null;
        return (
          <div key={row.id} className="run-row-wrap">
            <div className="run-row run-row-secret">
              <Input className="input mono" aria-label="Secret" placeholder="Secret…" list={listId} value={row.name} onChange={(e) => update(row.id, { name: e.target.value })} spellCheck={false} autoComplete="off" />
              <Segmented
                label="Give it as"
                value={row.env ? "env" : "file"}
                onChange={(v) => update(row.id, { env: v === "env" })}
                options={[
                  { id: "file", label: "File" },
                  { id: "env", label: "Variable" },
                ]}
              />
              <Input
                className="input mono"
                aria-label={row.env ? "Variable name" : "File path"}
                placeholder={row.env ? `${(row.name.trim() || "NAME").replace(/[^A-Za-z0-9_]/g, "_").toUpperCase()}…` : `${secretMountText({ ...row, target: null })}…`}
                value={row.target ?? ""}
                onChange={(e) => update(row.id, { target: e.target.value })}
                spellCheck={false}
                autoComplete="off"
              />
              <IconButton size="sm" label="Remove secret" icon={X} onPress={() => onChange(rows.filter((r) => r.id !== row.id))} />
            </div>
            {problem && <p className="field-error">{problem}</p>}
          </div>
        );
      })}
      <Button size="sm" variant="quiet" icon={Plus} onPress={() => onChange([...rows, newRow()])}>
        Add Secret
      </Button>
    </fieldset>
  );
}
