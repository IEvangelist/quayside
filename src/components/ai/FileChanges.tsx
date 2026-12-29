import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Undo2 } from "lucide-react";
import { useEffect } from "react";
import { api, type McpFileEditView } from "../../lib/api";
import { useActivity } from "../../lib/activity";
import { formatRelative } from "../../lib/format";
import { useT } from "../../lib/i18n";
import { Button } from "../ui";

export const FILE_EDITS_KEY = ["mcp-file-edits"];

/** The app files agents and Quayside's assistant changed, newest first, each with Undo Change. `refreshKey` changing reads the list again; `hideEmpty` leaves out the empty state. */
export function FileChanges({ refreshKey, hideEmpty = false }: { refreshKey: unknown; hideEmpty?: boolean }) {
  const t = useT();
  const { data = [] } = useQuery({ queryKey: FILE_EDITS_KEY, queryFn: api.mcpFileEdits });
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  useEffect(() => {
    void queryClient.invalidateQueries({ queryKey: FILE_EDITS_KEY });
  }, [queryClient, refreshKey]);
  const undo = useMutation({
    mutationFn: (edit: McpFileEditView) => api.mcpUndoFileEdit(edit.id),
    onSuccess: (edit) =>
      notify(
        {
          tone: "ok",
          title: edit.created ? t("fileChanges.undo.deleted", "Deleted {{file}}", { file: edit.shown }) : t("fileChanges.undo.undone", "Undid the change to {{file}}", { file: edit.shown }),
          description: t("fileChanges.undo.changedBy", "{{owner}} · changed by {{client}}", { owner: edit.owner, client: edit.client }),
        },
        "success",
      ),
    onError: (e, edit) => notify({ tone: "danger", title: t("fileChanges.undo.failed", "Couldn't undo the change to {{file}}", { file: edit.shown }), description: (e as { message: string }).message }, "failure"),
    onSettled: () => queryClient.invalidateQueries({ queryKey: FILE_EDITS_KEY }),
  });

  /** Why a change can't be undone any more, or null when it can. */
  const stateHint = (state: McpFileEditView["state"]): string | null =>
    state === "changed"
      ? t("fileChanges.state.changed", "Changed since, so it can't be undone")
      : state === "missing"
        ? t("fileChanges.state.missing", "Deleted since, so there's nothing to undo")
        : null;

  if (hideEmpty && data.length === 0) return null;
  return (
    <section className="ai-pane" aria-labelledby="ai-file-changes">
      <h3 className="ai-pane-title" id="ai-file-changes">
        {t("fileChanges.title", "Recent file changes")}
      </h3>
      {data.length === 0 ? (
        <p className="summary-empty">
          {t("fileChanges.empty", "Nothing yet. Compose files, Dockerfiles and .dockerignore files that agents change show here, and you can undo each change.")}
        </p>
      ) : (
        <ul className="ai-agent-list" aria-labelledby="ai-file-changes">
          {data.map((edit) => {
            const hint = stateHint(edit.state);
            const owner = edit.build ? t("fileChanges.owner.build", "{{owner}} build", { owner: edit.owner }) : edit.owner;
            return (
              <li key={edit.id} className="ai-agent-row" title={edit.location}>
                <time className="ai-agent-time num" dateTime={new Date(edit.atMs).toISOString()}>
                  {formatRelative(edit.atMs / 1000)}
                </time>
                <span className="ai-agent-who truncate">{edit.client}</span>
                <span className="ai-agent-what">
                  <span className="truncate mono" translate="no">
                    {edit.shown}
                  </span>
                  <span className="ai-agent-tool">{hint ? `${owner} · ${hint}` : edit.created ? t("fileChanges.owner.created", "{{owner}} · created", { owner }) : owner}</span>
                </span>
                <Button
                  size="sm"
                  variant="quiet"
                  icon={Undo2}
                  isDisabled={!!hint || (undo.isPending && undo.variables?.id === edit.id)}
                  aria-label={
                    hint
                      ? t("fileChanges.undo.labelWhy", "Undo Change to {{file}}. {{why}}", { file: edit.shown, why: hint })
                      : t("fileChanges.undo.label", "Undo Change to {{file}}", { file: edit.shown })
                  }
                  onPress={() => undo.mutate(edit)}
                >
                  {t("fileChanges.undo.button", "Undo Change")}
                </Button>
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}
