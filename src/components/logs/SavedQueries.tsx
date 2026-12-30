import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Bookmark, Trash2, Undo2 } from "lucide-react";
import { memo, useEffect, useId, useRef, useState, type CSSProperties } from "react";
import { Button as AriaButton, Dialog, DialogTrigger, Form, Input, Label, Popover, TextField } from "react-aria-components";
import { formatCount } from "../../lib/format";
import { useT } from "../../lib/i18n";
import { logQueryApi, type QueryScope, type SavedQuery } from "../../lib/logquery";
import { Button, IconButton } from "../ui";

export const savedKey = (scope: QueryScope) => ["log-queries", scope.kind, scope.name];

/** How long Undo stays after a query is removed, counted only while the pointer and focus are elsewhere. */
export const UNDO_MS = 10_000;

/** A query just removed, and where it was in the list, so its Undo row takes its place. */
interface Removed {
  query: SavedQuery;
  index: number;
}

/**
 * Saved queries for an app or a container: the Saved button in the Logs toolbar. An app's are
 * shared by its merged logs and each of its containers' Logs tabs. Removing one leaves Undo in its
 * place for 10 seconds, which puts it back where it was (WCAG 3.3.4). Memoized: lines arriving in
 * the tab don't render it.
 */
export const SavedQueries = memo(function SavedQueries({ scope, query, valid, onPick }: { scope: QueryScope; query: string; valid: boolean; onPick: (query: string) => void }) {
  const t = useT();
  const client = useQueryClient();
  const key = savedKey(scope);
  const saved = useQuery({ queryKey: key, queryFn: () => logQueryApi.saved(scope), staleTime: 60_000 });
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  const [removed, setRemoved] = useState<Removed | null>(null);
  // The pointer or focus on the Undo row holds its time.
  const [hovered, setHovered] = useState(false);
  const [focused, setFocused] = useState(false);
  const removedText = useId();
  const undoRow = useRef<HTMLLIElement>(null);
  const listRef = useRef<HTMLUListElement>(null);
  const fieldRef = useRef<HTMLInputElement>(null);
  /** Where focus goes once the list renders: the Undo button, a query put back (its id), or the name field. */
  const focusNext = useRef<string | null>(null);
  const list: SavedQuery[] = saved.data ?? [];
  const canSave = valid && query.trim() !== "" && name.trim() !== "";
  const title =
    scope.kind === "app"
      ? t("savedQueries.title.app", "Saved queries for the {{name}} app", { name: scope.name })
      : t("savedQueries.title.container", "Saved queries for {{name}}", { name: scope.name });

  // Another app's or container's list has nothing to undo.
  const scopeId = `${scope.kind}:${scope.name}`;
  useEffect(() => setRemoved(null), [scopeId]);

  const left = useRef(UNDO_MS);
  useEffect(() => {
    left.current = UNDO_MS;
  }, [removed]);
  const held = hovered || focused;
  useEffect(() => {
    if (!removed || held) return;
    const started = Date.now();
    const timer = window.setTimeout(() => setRemoved(null), left.current);
    return () => {
      window.clearTimeout(timer);
      left.current -= Date.now() - started;
    };
  }, [removed, held]);

  useEffect(() => {
    const next = focusNext.current;
    if (!next) return;
    focusNext.current = null;
    const el =
      next === "undo"
        ? undoRow.current?.querySelector("button")
        : next === "field"
          ? fieldRef.current
          : [...(listRef.current?.querySelectorAll<HTMLElement>("[data-query]") ?? [])].find((row) => row.dataset.query === next)?.querySelector<HTMLElement>(".saved-query-run");
    el?.focus();
  });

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

  const remove = async (s: SavedQuery) => {
    const index = list.findIndex((q) => q.id === s.id);
    if (!(await run(() => logQueryApi.remove(scope, s.id)))) return;
    focusNext.current = "undo";
    setHovered(false);
    setFocused(false);
    setRemoved({ query: s, index });
  };

  const undo = async () => {
    if (!removed) return;
    const back = removed.query;
    const ok = await run(() => logQueryApi.restore(back));
    focusNext.current = ok ? back.id : "field";
    setHovered(false);
    setFocused(false);
    setRemoved(null);
  };

  // The removed query's Undo row sits where it was; `null` marks it.
  const rows: (SavedQuery | null)[] = list.filter((q) => q.id !== removed?.query.id);
  if (removed) rows.splice(Math.min(removed.index, rows.length), 0, null);

  return (
    <DialogTrigger
      onOpenChange={(open) => {
        if (open) setError(null);
        // Closing takes the pointer and focus off the Undo row, so its time runs on.
        setHovered(false);
        setFocused(false);
      }}
    >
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
              {rows.length === 0 ? (
                <p className="saved-queries-empty">{t("savedQueries.empty", "None yet. Name the query in the field to keep it here.")}</p>
              ) : (
                <ul className="saved-queries-list" ref={listRef}>
                  {rows.map((s) =>
                    s ? (
                      <li key={s.id} className="saved-query" data-query={s.id} data-current={s.query === query.trim() || undefined}>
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
                        <IconButton size="sm" icon={Trash2} label={t("savedQueries.remove", "Remove {{name}}", { name: s.name })} isDisabled={pending} onPress={() => void remove(s)} />
                      </li>
                    ) : (
                      removed && (
                        <li
                          key="removed"
                          ref={undoRow}
                          className="saved-query saved-query-removed"
                          style={{ "--undo-timeout": `${UNDO_MS}ms` } as CSSProperties}
                          onPointerEnter={() => setHovered(true)}
                          onPointerLeave={() => setHovered(false)}
                          onFocus={() => setFocused(true)}
                          onBlur={(e) => !e.currentTarget.contains(e.relatedTarget) && setFocused(false)}
                        >
                          <span className="saved-query-removed-text" id={removedText}>
                            <span className="truncate">{t("savedQueries.removed", "Removed {{name}}", { name: removed.query.name })}</span>
                            <code className="saved-query-text truncate" translate="no">
                              {removed.query.query}
                            </code>
                          </span>
                          <Button size="sm" variant="quiet" icon={Undo2} aria-describedby={removedText} isPending={pending} onPress={() => void undo()}>
                            {t("savedQueries.undo", "Undo")}
                          </Button>
                          <span className="saved-query-timer" aria-hidden="true" />
                        </li>
                      )
                    ),
                  )}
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
                      ref={fieldRef}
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
});
