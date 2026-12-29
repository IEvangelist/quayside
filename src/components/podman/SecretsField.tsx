import { Plus, X } from "lucide-react";
import { useId } from "react";
import { Input, Link, Text } from "react-aria-components";
import { T, useT } from "../../lib/i18n";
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
  const t = useT();
  const listId = useId();
  const update = (id: number, patch: Partial<SecretRow>) => onChange(rows.map((r) => (r.id === id ? { ...r, ...patch } : r)));
  return (
    <fieldset className="run-section" data-section="secrets">
      <legend className="field-label">{t("secretsField.label", "Secrets")}</legend>
      <Text className="field-description">
        {t("secretsField.hint", "Podman's secrets, as files in {{path}} or environment variables. Only their names pass through Quayside.", { path: "/run/secrets" })}
        {names?.length === 0 && (
          <>
            {" "}
            <T
              id="secretsField.none"
              message="There are none yet. {{#make}}Make one{{/make}}."
              values={{
                make: (text) => (
                  <Link className="link" onPress={() => openPodmanDialog({ kind: "secret" })}>
                    {text}
                  </Link>
                ),
              }}
            />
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
              <Input
                className="input mono"
                aria-label={t("secretsField.secret.label", "Secret")}
                placeholder={t("secretsField.secret.placeholder", "Secret…")}
                list={listId}
                value={row.name}
                onChange={(e) => update(row.id, { name: e.target.value })}
                spellCheck={false}
                autoComplete="off"
              />
              <Segmented
                label={t("secretsField.as.label", "Give it as")}
                value={row.env ? "env" : "file"}
                onChange={(v) => update(row.id, { env: v === "env" })}
                options={[
                  { id: "file", label: t("secretsField.as.file", "File") },
                  { id: "env", label: t("secretsField.as.variable", "Variable") },
                ]}
              />
              <Input
                className="input mono"
                aria-label={row.env ? t("secretsField.target.variableLabel", "Variable name") : t("secretsField.target.fileLabel", "File path")}
                placeholder={row.env ? `${(row.name.trim() || "NAME").replace(/[^A-Za-z0-9_]/g, "_").toUpperCase()}…` : `${secretMountText({ ...row, target: null })}…`}
                value={row.target ?? ""}
                onChange={(e) => update(row.id, { target: e.target.value })}
                spellCheck={false}
                autoComplete="off"
              />
              <IconButton size="sm" label={t("secretsField.remove", "Remove secret")} icon={X} onPress={() => onChange(rows.filter((r) => r.id !== row.id))} />
            </div>
            {problem && <p className="field-error">{problem}</p>}
          </div>
        );
      })}
      <Button size="sm" variant="quiet" icon={Plus} onPress={() => onChange([...rows, newRow()])}>
        {t("secretsField.add", "Add Secret")}
      </Button>
    </fieldset>
  );
}
