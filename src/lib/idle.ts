/** Runs work once the page is idle, or after a delay where requestIdleCallback is missing (WebKitGTK). `timeout` caps the idle wait. Returns a cancel function. */
export function whenIdle(run: () => void, timeout?: number): () => void {
  if (!("requestIdleCallback" in window)) {
    const timer = setTimeout(run, 2000);
    return () => clearTimeout(timer);
  }
  const id = requestIdleCallback(run, timeout === undefined ? undefined : { timeout });
  return () => cancelIdleCallback(id);
}
