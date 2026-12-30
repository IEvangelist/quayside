/** Fired to open the Run dialog from places outside the UI provider, such as a finished pull's notification. */
export const RUN_EVENT = "quayside:run";

/** Opens the Run dialog for `image`, or, without one, the picker that chooses it. */
export function requestRun(image?: string) {
  window.dispatchEvent(new CustomEvent(RUN_EVENT, { detail: image ?? "" }));
}
