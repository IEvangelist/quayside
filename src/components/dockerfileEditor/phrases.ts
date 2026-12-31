import type { Translate } from "../../lib/i18n";

/**
 * Every phrase CodeMirror shows in the Dockerfile editor (its search panel, go to line, folding and
 * diagnostics), through the app's catalog, for `EditorState.phrases`.
 */
export function editorPhrases(t: Translate): Record<string, string> {
  return {
    // @codemirror/view
    "Control character": t("dockerfileEditor.phrase.controlCharacter", "Control character"),
    // @codemirror/language
    "Fold line": t("dockerfileEditor.phrase.foldLine", "Fold line"),
    "Unfold line": t("dockerfileEditor.phrase.unfoldLine", "Unfold line"),
    "folded code": t("dockerfileEditor.phrase.foldedCode", "folded code"),
    "Folded lines": t("dockerfileEditor.phrase.foldedLines", "Folded lines"),
    to: t("dockerfileEditor.phrase.to", "to"),
    unfold: t("dockerfileEditor.phrase.unfold", "unfold"),
    // @codemirror/commands
    "Selection deleted": t("dockerfileEditor.phrase.selectionDeleted", "Selection deleted"),
    // @codemirror/search
    Find: t("dockerfileEditor.phrase.find", "Find"),
    Replace: t("dockerfileEditor.phrase.replaceField", "Replace"),
    next: t("dockerfileEditor.phrase.next", "next"),
    previous: t("dockerfileEditor.phrase.previous", "previous"),
    all: t("dockerfileEditor.phrase.all", "all"),
    "match case": t("dockerfileEditor.phrase.matchCase", "match case"),
    regexp: t("dockerfileEditor.phrase.regexp", "regexp"),
    "by word": t("dockerfileEditor.phrase.byWord", "by word"),
    replace: t("dockerfileEditor.phrase.replace", "replace"),
    "replace all": t("dockerfileEditor.phrase.replaceAll", "replace all"),
    close: t("dockerfileEditor.phrase.close", "close"),
    "current match": t("dockerfileEditor.phrase.currentMatch", "current match"),
    "on line": t("dockerfileEditor.phrase.onLine", "on line"),
    "replaced match on line $": t("dockerfileEditor.phrase.replacedMatch", "replaced match on line $"),
    "replaced $ matches": t("dockerfileEditor.phrase.replacedMatches", "replaced $ matches"),
    "Go to line": t("dockerfileEditor.phrase.goToLine", "Go to line"),
    go: t("dockerfileEditor.phrase.go", "go"),
    // @codemirror/lint
    Diagnostics: t("dockerfileEditor.phrase.diagnostics", "Diagnostics"),
    "No diagnostics": t("dockerfileEditor.phrase.noDiagnostics", "No diagnostics"),
    // @codemirror/autocomplete
    Completions: t("dockerfileEditor.phrase.completions", "Completions"),
  };
}
