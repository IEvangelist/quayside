import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Bookmark, Trash2 } from "lucide-react";
import { useState } from "react";
import { Button as AriaButton, Dialog, DialogTrigger, Form, Input, Label, Popover, TextField } from "react-aria-components";
import { formatCount } from "../../lib/format";
import { useT } from "../../lib/i18n";
import { logQueryApi, type QueryScope, type SavedQuery } from "../../lib/logquery";
import { Button, IconButton } from "../ui";

export const savedKey = (scope: QueryScope) => ["log-queries", scope.kind, scope.name];

/**
 * Saved queries for an app or a container: the Saved button in the Logs toolbar. An app's are
 * shared by its merged logs and each of its containers' Logs tabs.
 */
export function SavedQueries({ scope, query, valid, onPick }: { scope: QueryScope; query: string; valid: boolean; onPick: (query: string) => void }) {
  const t = useT();
  const client = useQueryClient();
  const key = savedKey(scope);
  const saved = useQuery({ queryKey: key, queryFn: () => logQueryApi.saved(scope), staleTime: 60_000 });
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  const list: SavedQuery[] = saved.data ?? [];
  const canSave = valid && query.trim() !== "" && name.trim() !== "";
  const title =
    scope.kind === "app"
      ? t("savedQueries.title.app", "Saved queries for the {{name}} app", { name: scope.name })
      : t("savedQueries.title.container", "Saved queries for {{name}}", { name: scope.name });

  const run = async (work: () => Promise<SavedQuery[]>) => {
    setPending(true);
    setError(null);
    try {
      client.setQueryData(key, await work());
      return true;
    } catch (e) {
      setError((e as { message?: string }).message ?? t("savedQueries.failed", "Quayside couldn't save it."));
      return false;
    } finally {
      setPending(false);
    }
  };

  return (
    <DialogTrigger onOpenChange={(open) => open && setError(null)}>
      <AriaButton className="btn btn-sm btn-quiet">
        <Bookmark size={14} aria-hidden="true" />
        <span className="btn-label">{t("savedQueries.button", "Saved")}</span>
        {list.length > 0 && <span className="segment-count num">{formatCount(list.length)}</span>}
      </AriaButton>
      <Popover className="popover saved-queries" placement="bottom end" offset={6}>
        <Dialog className="saved-queries-dialog" aria-label={title}>
          {({ close }) => (
            <>
              <p className="saved-queries-title">{title}</p>
              {list.length === 0 ? (
                <p className="saved-queries-empty">{t("savedQueries.empty", "None yet. Name the query in the field to keep it here.")}</p>
              ) : (
                <ul className="saved-queries-list">
                  {list.map((s) => (
                    <li key={s.id} className="saved-query" data-current={s.query === query.trim() || undefined}>
                      <AriaButton
                        className="saved-query-run"
                        onPress={() => {
                          onPick(s.query);
                          close();
                        }}
                      >
                        <span className="saved-query-name truncate">{s.name}</span>
                        <code className="saved-query-text truncate" translate="no">
                          {s.query}
                        </code>
                      </AriaButton>
                      <IconButton size="sm" icon={Trash2} label={t("savedQueries.remove", "Remove {{name}}", { name: s.name })} isDisabled={pending} onPress={() => void run(() => logQueryApi.remove(scope, s.id))} />
                    </li>
                  ))}
                </ul>
              )}
              <Form
                className="saved-queries-form"
                onSubmit={async (e) => {
                  e.preventDefault();
                  if (!canSave) return;
                  if (await run(() => logQueryApi.save(scope, name.trim(), query.trim()))) setName("");
                }}
              >
                <TextField className="field" value={name} onChange={setName} maxLength={60} isInvalid={!!error}>
                  <Label className="field-label">{t("savedQueries.name.label", "Save the current query as")}</Label>
                  <span className="saved-queries-row">
                    <Input
                      className="input"
                      placeholder={query.trim() ? t("savedQueries.name.placeholder", "Name, such as Slow checkouts") : t("savedQueries.name.placeholderNoQuery", "Write a query first")}
                      autoComplete="off"
                    />
                    <Button type="submit" size="sm" variant="primary" isDisabled={!canSave} isPending={pending}>
                      {t("savedQueries.save", "Save")}
                    </Button>
                  </span>
                </TextField>
                {!valid && query.trim() !== "" && <p className="field-description">{t("savedQueries.invalid", "Fix the query to save it.")}</p>}
                {error && (
                  <p className="field-error" role="alert">
                    {error}
                  </p>
                )}
              </Form>
            </>
          )}
        </Dialog>
      </Popover>
    </DialogTrigger>
  );
}
