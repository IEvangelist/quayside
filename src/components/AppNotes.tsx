import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Plus, Trash } from "lucide-react";
import { useState, type FormEvent, type KeyboardEvent } from "react";
import { Label, TextArea, TextField } from "react-aria-components";
import { api, toEngineError, type AppNote } from "../lib/api";
import { useActiveKind } from "../lib/engine";
import { formatAge } from "../lib/format";
import { Button, IconButton } from "./ui";

const MAX_TEXT = 500;

/** Short facts about an app that Quayside hands to AI assistants and agents with everything else it reads. */
export function AppNotesPanel({ app }: { app: string }) {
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
          <Label className="field-label">Add a note</Label>
          <TextArea className="input" rows={2} placeholder="db takes 40 s to start on this PC" onKeyDown={onKeyDown} />
        </TextField>
        <div className="app-notes-bar">
          <span className="subtle">Quayside gives these notes to AI assistants and agents that look at this app. Secrets are hidden when you save.</span>
          <span className={length > MAX_TEXT ? "field-error num" : "subtle num"}>
            {length}/{MAX_TEXT}
          </span>
          <Button type="submit" size="sm" icon={Plus} isDisabled={!length || length > MAX_TEXT} isPending={saving}>
            Add Note
          </Button>
        </div>
        {error && (
          <p className="field-error" role="alert">
            {error}
          </p>
        )}
      </form>
      {notes.isSuccess && list.length === 0 ? (
        <p className="subtle app-notes-empty">No notes yet. Add what an assistant should know before it starts, like a service that needs the VPN.</p>
      ) : (
        <ul className="app-notes-list" aria-label="Notes">
          {list.map((n) => (
            <li key={n.id} className="app-notes-item">
              <div className="app-notes-body">
                <p className="app-notes-text">{n.text}</p>
                <span className="subtle app-notes-meta" title={new Date(n.createdMs).toLocaleString()}>
                  {n.agent ?? "You"} · {formatAge(n.createdMs / 1000)}
                </span>
              </div>
              <IconButton icon={Trash} size="sm" label="Delete note" tooltip="Delete" onPress={() => void remove(n)} />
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
