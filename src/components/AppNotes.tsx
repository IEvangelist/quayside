import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Plus, Trash } from "lucide-react";
import { useState, type FormEvent, type KeyboardEvent } from "react";
import { Label, TextArea, TextField } from "react-aria-components";
import { api, toEngineError, type AppNote } from "../lib/api";
import { useActiveKind } from "../lib/engine";
import { formatAge } from "../lib/formatAge";
import { useT } from "../lib/i18n";
import { formatLocale } from "../lib/locale";
import { Button, IconButton } from "./ui";

const MAX_TEXT = 500;

/** Short facts about an app that Quayside hands to AI assistants and agents with everything else it reads. */
export function AppNotesPanel({ app }: { app: string }) {
  const t = useT();
  const engine = useActiveKind();
  const client = useQueryClient();
  const key = useNotesKey(app);
  const notes = useQuery({ queryKey: key, queryFn: () => api.appNotes(engine, app), staleTime: 5_000 });
  const [draft, setDraft] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const length = [...draft.trim()].length;

  const add = async (e?: FormEvent) => {
    e?.preventDefault();
    if (!length || length > MAX_TEXT || saving) return;
    setSaving(true);
    try {
      await api.appNoteAdd(engine, app, draft);
      setDraft("");
      setError(null);
    } catch (err) {
      setError(toEngineError(err).message);
    } finally {
      setSaving(false);
      void client.invalidateQueries({ queryKey: key });
    }
  };
  const remove = async (note: AppNote) => {
    try {
      await api.appNoteDelete(engine, app, note.id);
      setError(null);
    } catch (err) {
      setError(toEngineError(err).message);
    } finally {
      void client.invalidateQueries({ queryKey: key });
    }
  };
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) void add();
  };

  const list = notes.data ?? [];
  return (
    <div className="app-notes">
      <form className="app-notes-form" onSubmit={(e) => void add(e)}>
        <TextField className="field" value={draft} onChange={setDraft} isInvalid={length > MAX_TEXT}>
          <Label className="field-label">{t("appNotes.add.label", "Add a note")}</Label>
          <TextArea className="input" rows={2} placeholder={t("appNotes.add.placeholder", "db takes 40 s to start on this PC")} onKeyDown={onKeyDown} />
        </TextField>
        <div className="app-notes-bar">
          <span className="subtle">{t("appNotes.add.hint", "Quayside gives these notes to AI assistants and agents that look at this app. Secrets are hidden when you save.")}</span>
          <span className={length > MAX_TEXT ? "field-error num" : "subtle num"}>
            {length}/{MAX_TEXT}
          </span>
          <Button type="submit" size="sm" icon={Plus} isDisabled={!length || length > MAX_TEXT} isPending={saving}>
            {t("appNotes.add.button", "Add Note")}
          </Button>
        </div>
        {error && (
          <p className="field-error" role="alert">
            {error}
          </p>
        )}
      </form>
      {notes.isSuccess && list.length === 0 ? (
        <p className="subtle app-notes-empty">{t("appNotes.empty", "No notes yet. Add what an assistant should know before it starts, like a service that needs the VPN.")}</p>
      ) : (
        <ul className="app-notes-list" aria-label={t("appNotes.list.label", "Notes")}>
          {list.map((n) => (
            <li key={n.id} className="app-notes-item">
              <div className="app-notes-body">
                <p className="app-notes-text">{n.text}</p>
                <span className="subtle app-notes-meta" title={new Date(n.createdMs).toLocaleString(formatLocale())}>
                  {n.agent ?? t("appNotes.list.you", "You")} · {formatAge(n.createdMs / 1000)}
                </span>
              </div>
              <IconButton icon={Trash} size="sm" label={t("appNotes.list.delete.label", "Delete note")} tooltip={t("appNotes.list.delete.tooltip", "Delete")} onPress={() => void remove(n)} />
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

/** Notes on a Kubernetes app don't depend on the engine; a Compose app's do. */
function useNotesKey(app: string) {
  const engine = useActiveKind();
  return ["app-notes", app.startsWith("k8s/") ? "k8s" : engine, app];
}

/** How many notes an app has, for its tab. */
export function useAppNoteCount(app: string): number {
  const engine = useActiveKind();
  const key = useNotesKey(app);
  return useQuery({ queryKey: key, queryFn: () => api.appNotes(engine, app), staleTime: 5_000 }).data?.length ?? 0;
}
