import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { api, type EngineErrorPayload, type ObjectType } from "./api";
import { useActivity } from "./activity";
import { useActiveKind } from "./engine";
import { t } from "./i18n";
import { LIST_STALE, useEngineMutation } from "./queries";

/**
 * Queries and changes only pages opened later use: an object's inspect output, whether an item a
 * page was opened for is gone, creating a volume, pins and disk usage. Apart from queries.ts, whose
 * lists startup reads, so they load with those pages.
 */

export function useInspect(object: ObjectType, id: string | undefined) {
  const engine = useActiveKind();
  return useQuery({
    queryKey: [engine, `${object}s`, "inspect", id],
    queryFn: () => api.inspect(engine, object, id!),
    enabled: !!id,
    // Engine events and actions invalidate it (its key sits under the list's), so flipping panels needn't re-run inspect.
    staleTime: LIST_STALE,
  });
}

/**
 * Whether an item missing from a cached list is really gone. A list read before the item appeared
 * (opened through the API or MCP, or a deep link) doesn't have it yet, so refetch once and only call
 * it missing when a list read since then still lacks it.
 */
export function missingState(present: boolean, known: boolean, checkedAt: number | null, readAt: number): "present" | "checking" | "missing" {
  if (present) return "present";
  return known && checkedAt !== null && readAt >= checkedAt ? "missing" : "checking";
}

export function useConfirmedMissing(
  query: { data: unknown; isError: boolean; dataUpdatedAt: number; errorUpdatedAt: number; refetch: () => Promise<unknown> },
  present: boolean,
  key: string,
) {
  const [check, setCheck] = useState<{ key: string; at: number } | null>(null);
  const known = query.data !== undefined || query.isError;
  const checkedAt = check?.key === key ? check.at : null;
  const { refetch } = query;
  useEffect(() => {
    if (present || !known || checkedAt !== null) return;
    setCheck({ key, at: Date.now() });
    void refetch();
  }, [present, known, checkedAt, key, refetch]);
  return missingState(present, known, checkedAt, Math.max(query.dataUpdatedAt, query.errorUpdatedAt));
}

export function useCreateVolume() {
  return useEngineMutation((engine, v: { name: string }) => api.createVolume(engine, v.name), {
    invalidate: ["volumes"],
    failure: (v) => t("queries.createVolume.failed", "Couldn't create volume {{name}}", { name: v.name }),
    success: (v) => t("queries.createVolume.done", "Created volume {{name}}", { name: v.name }),
  });
}

/** Pins apply on every engine, so every engine's image list refreshes. */
export function usePin() {
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  return useMutation({
    /** `repository` is a reference, or a held image's ID; `label` names it in the toast when that reads better. */
    mutationFn: (v: { repository: string; pinned: boolean; label?: string }) => api.pinImage(v.repository, v.pinned),
    onSuccess: (_, v) =>
      notify(
        {
          tone: "ok",
          title:
            v.label && !v.pinned
              ? t("queries.pin.stoppedKeeping", "Stopped keeping {{name}}", { name: v.label })
              : t("queries.pin.done", { pin: "Pinned {{name}}", other: "Unpinned {{name}}" }, { select: v.pinned ? "pin" : "unpin", name: v.label ?? v.repository }),
        },
        "info",
      ),
    onError: (error: EngineErrorPayload, v) =>
      notify(
        {
          tone: "danger",
          title: t("queries.pin.failed", { pin: "Couldn't pin {{name}}", other: "Couldn't unpin {{name}}" }, { select: v.pinned ? "pin" : "unpin", name: v.label ?? v.repository }),
          description: error.message,
        },
        "failure",
      ),
    onSettled: () => void queryClient.invalidateQueries({ predicate: (q) => q.queryKey[1] === "images" || q.queryKey[1] === "disk" }),
  });
}

export function useDiskUsage() {
  const engine = useActiveKind();
  return useQuery({ queryKey: [engine, "disk"], queryFn: () => api.diskUsage(engine), staleTime: 10_000 });
}
