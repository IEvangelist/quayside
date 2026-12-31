import { autocompletion, type Completion } from "@codemirror/autocomplete";
import type { Extension } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import type { CompletionDeps } from "../dockerfileCompletion";
import { preferenceNow } from "../preferences";
import { imageHover, variableHover } from "./hover";
import { localSource } from "./local";
import { pathSource } from "./paths";
import { registrySource } from "./registry";
import { completionUi, reopen } from "./ui";

/** When each editor's document last changed, so registries are asked 150 ms after the last keystroke. */
const edits = new WeakMap<EditorView, number>();
const lastEdit = (view: EditorView | undefined) => (view && edits.get(view)) || 0;

/** Everything completion adds to the editor: autocompletion with its keymap, and hovers on images. */
export function completion(deps: CompletionDeps): Extension {
  const enabled = () => preferenceNow("imageSuggestions");
  return [
    autocompletion({
      override: [localSource(deps), pathSource(deps), registrySource({ engine: deps.engine, enabled, lastEdit })],
      activateOnCompletion: (completion: Completion) => reopen.has(completion),
      // Sources answer in well under a millisecond; a registry waits its own 150 ms. Shorter than
      // CodeMirror's 100 ms each, so the list is usable sooner while a registry is being asked.
      activateOnTypingDelay: 40,
      updateSyncTime: 40,
      icons: false,
      tooltipClass: () => "cm-df-completion",
    }),
    EditorView.updateListener.of((update) => {
      if (update.docChanged) edits.set(update.view, Date.now());
    }),
    imageHover({ engine: deps.engine, enabled }),
    variableHover,
    completionUi(),
  ];
}
