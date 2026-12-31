// Reads one engine's cell of the docs/compatibility.md matrix: its status, the word shown and its notes.

// "Yes (CI) (its service)" is the word Yes and two notes. A cell with text between or after its
// parentheses ("Engine: No (x). New containers: Yes") has no notes; it's shown whole.
function splitNotes(t) {
  const open = t.indexOf("(");
  if (open < 0) return { word: t, notes: [] };
  const notes = [];
  let depth = 0;
  let from = -1;
  for (let i = open; i < t.length; i++) {
    const c = t[i];
    if (c === "(") {
      if (depth++ === 0) from = i + 1;
    } else if (c === ")") {
      if (depth === 0) return { word: t, notes: [] };
      if (--depth === 0) notes.push(t.slice(from, i).trim());
    } else if (depth === 0 && !/\s/.test(c)) {
      return { word: t, notes: [] };
    }
  }
  return depth === 0 ? { word: t.slice(0, open).trim(), notes } : { word: t, notes: [] };
}

export function classify(text) {
  // Cells are plain text, so a link keeps its words and drops its address.
  const t = text
    .trim()
    .replace(/`/g, "")
    .replace(/\[([^\]]+)\]\([^)\s]+\)/g, "$1");
  const { word, notes } = splitNotes(t);
  const note = notes.join(" · ");
  const w = word.toLowerCase();
  const status =
    w.startsWith("yes") || w.startsWith("not needed") || w.startsWith("polled")
      ? "yes"
      : w.startsWith("built")
        ? "built"
        : w.startsWith("unverified") || w.startsWith("not run")
          ? "unverified"
          : w.startsWith("not yet")
            ? "planned"
            : w.startsWith("no")
              ? "no"
              : "built";
  const label = status === "yes" && /^yes$/i.test(word) ? "Verified" : /^no$/i.test(word) ? "Not supported" : /^not yet$/i.test(word) ? "Planned" : word;
  return { word, label, note, status };
}
