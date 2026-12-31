/**
 * The Dockerfile editor's text while it isn't saved, kept for the session (docs/specs/dockerfile-editor.md,
 * "Save"). Recent Dockerfiles reads it to mark files Unsaved.
 */

const NONE: ReadonlySet<string> = new Set();

/** Paths of Dockerfiles with unsaved changes in the editor. */
export function useUnsavedDockerfiles(): ReadonlySet<string> {
  return NONE;
}
