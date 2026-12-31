import type { DiffLine } from "../../lib/ai";

/** Past this many changed lines on each side, Compare shows the two blocks whole rather than lining them up. */
const MAX_MIDDLE = 2_000;

/**
 * A line diff with `context` lines around each change, in the shape the backend's diffs have, for
 * comparing the file on disk with the editor's text. Lines the two share at the start and end are
 * set aside first, so a small change in a long file costs little.
 */
export function lineDiff(before: string, after: string, context = 3): DiffLine[] {
  const a = before === "" ? [] : before.replace(/\n$/, "").split("\n");
  const b = after === "" ? [] : after.replace(/\n$/, "").split("\n");
  let start = 0;
  while (start < a.length && start < b.length && a[start] === b[start]) start++;
  let endA = a.length;
  let endB = b.length;
  while (endA > start && endB > start && a[endA - 1] === b[endB - 1]) {
    endA--;
    endB--;
  }
  const all: DiffLine[] = [];
  for (let i = 0; i < start; i++) all.push({ kind: "context", old: i + 1, new: i + 1, text: a[i] });
  const midA = a.slice(start, endA);
  const midB = b.slice(start, endB);
  if (midA.length > MAX_MIDDLE || midB.length > MAX_MIDDLE) {
    midA.forEach((text, i) => all.push({ kind: "remove", old: start + i + 1, new: null, text }));
    midB.forEach((text, i) => all.push({ kind: "add", old: null, new: start + i + 1, text }));
  } else {
    // The longest common subsequence of the middle, read from the end.
    const lcs = Array.from({ length: midA.length + 1 }, () => new Uint32Array(midB.length + 1));
    for (let i = midA.length - 1; i >= 0; i--) for (let j = midB.length - 1; j >= 0; j--) lcs[i][j] = midA[i] === midB[j] ? lcs[i + 1][j + 1] + 1 : Math.max(lcs[i + 1][j], lcs[i][j + 1]);
    let i = 0;
    let j = 0;
    while (i < midA.length || j < midB.length) {
      if (i < midA.length && j < midB.length && midA[i] === midB[j]) {
        all.push({ kind: "context", old: start + i + 1, new: start + j + 1, text: midA[i] });
        i++;
        j++;
      } else if (j < midB.length && (i >= midA.length || lcs[i][j + 1] >= lcs[i + 1][j])) {
        all.push({ kind: "add", old: null, new: start + j + 1, text: midB[j] });
        j++;
      } else {
        all.push({ kind: "remove", old: start + i + 1, new: null, text: midA[i] });
        i++;
      }
    }
  }
  for (let k = 0; k < a.length - endA; k++) all.push({ kind: "context", old: endA + k + 1, new: endB + k + 1, text: a[endA + k] });
  const changed = all.map((l) => l.kind !== "context");
  const near = all.map((_, k) => changed.slice(Math.max(0, k - context), k + context + 1).some(Boolean));
  const lastNear = near.lastIndexOf(true);
  const out: DiffLine[] = [];
  all.forEach((line, k) => {
    if (near[k]) out.push(line);
    else if (out.length && out[out.length - 1].kind !== "gap" && k < lastNear) out.push({ kind: "gap", old: null, new: null, text: "" });
  });
  return out;
}
