import { Compartment, type Extension } from "@codemirror/state";
import { ViewPlugin } from "@codemirror/view";
import type { EngineKind } from "./api";

/**
 * Completion for the Dockerfile editor (docs/specs/dockerfile-editor.md, "Completion"). The editor
 * adds this extension and never adds `autocompletion()` itself, so there's one configuration.
 */
export interface CompletionDeps {
  /** The engine whose images and sign-ins completion reads. */
  engine: () => EngineKind | null;
  /** The build folder, for COPY and ADD sources. Null for none. */
  context: () => string | null;
}

type Loaded = typeof import("./dockerfileCompletion/completion");
let loaded: Loaded | undefined;
let loading: Promise<Loaded> | undefined;

/**
 * Loads completion's code, a chunk of its own with CodeMirror's autocomplete, so the editor can
 * show the file without waiting for it. A failed load is tried again the next time.
 */
export function loadCompletion(): Promise<Loaded> {
  loading ??= import("./dockerfileCompletion/completion").then(
    (module) => (loaded = module),
    (error: unknown) => {
      loading = undefined;
      throw error;
    },
  );
  return loading;
}

/**
 * Everything completion adds to the editor: autocompletion with its keymap, and hovers on images.
 * Until its chunk has loaded, a stand-in loads it and then turns completion on in the same editor.
 */
export function dockerfileCompletion(deps: CompletionDeps): Extension {
  if (loaded) return loaded.completion(deps);
  void loadCompletion().catch(() => {});
  const slot = new Compartment();
  return [
    slot.of([]),
    ViewPlugin.define((view) => {
      let open = true;
      loadCompletion().then(
        (module) => {
          if (open) view.dispatch({ effects: slot.reconfigure(module.completion(deps)) });
        },
        () => {},
      );
      return {
        destroy() {
          open = false;
        },
      };
    }),
  ];
}
