import { useCallback, useEffect, useRef } from "react";
import { useSearchParams } from "react-router";

/**
 * Writes to the page's query string that build on each other. The router's setter starts from the
 * params its last render saw, so two writes before a render would undo the first, as when a
 * debounced query lands just after a toggle. Each write here starts from the one before it, until a
 * render catches up.
 */
export function useParamWriter(): (change: (params: URLSearchParams) => void) => void {
  const [params, setParams] = useSearchParams();
  const setter = useRef(setParams);
  setter.current = setParams;
  const seen = useRef(params);
  seen.current = params;
  const ahead = useRef<URLSearchParams | null>(null);
  useEffect(() => {
    ahead.current = null;
  }, [params]);
  return useCallback((change) => {
    const next = new URLSearchParams(ahead.current ?? seen.current);
    change(next);
    ahead.current = next;
    setter.current(next, { replace: true });
  }, []);
}
