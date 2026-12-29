/**
 * The pseudo-locale: each message with its letters accented and about a third more text, in
 * brackets, so a layout shows where a longer translation would be cut off. Text that reads plainly
 * hasn't gone through the catalog yet. Placeholders such as {{name}} stay as they are.
 */

const ACCENTED: Record<string, string> = {
  a: "á", b: "ƀ", c: "ç", d: "ð", e: "é", f: "ƒ", g: "ĝ", h: "ĥ", i: "î", j: "ĵ", k: "ķ", l: "ļ", m: "ɱ",
  n: "ñ", o: "ö", p: "þ", q: "ǫ", r: "ŕ", s: "š", t: "ţ", u: "û", v: "ṽ", w: "ŵ", x: "ẋ", y: "ý", z: "ž",
  A: "Å", B: "Ɓ", C: "Ç", D: "Ð", E: "É", F: "Ƒ", G: "Ĝ", H: "Ĥ", I: "Î", J: "Ĵ", K: "Ķ", L: "Ļ", M: "Ṁ",
  N: "Ñ", O: "Ö", P: "Þ", Q: "Ǫ", R: "Ŕ", S: "Š", T: "Ţ", U: "Û", V: "Ṽ", W: "Ŵ", X: "Ẋ", Y: "Ý", Z: "Ž",
};

/** What the extra third is made of: words, so it wraps where real text would. */
const FILLER = " ŏñé ţŵŏ ţĥŕéé ƒŏûŕ ƒîṽé šîẋ šéṽéñ éîĝĥţ ñîñé ţéñ éļéṽéñ ţŵéļṽé ţĥîŕţééñ ƒŏûŕţééñ ƒîƒţééñ šîẋţééñ";

/** About how much longer translations run than English. */
export const EXPANSION = 0.35;

const PLACEHOLDER = /(\{\{[^}]*\}\})/;

export function pseudo(text: string): string {
  let letters = 0;
  const body = text
    .split(PLACEHOLDER)
    .map((part, i) => {
      if (i % 2 === 1) return part;
      letters += part.length;
      return part.replace(/[A-Za-z]/g, (c) => ACCENTED[c] ?? c);
    })
    .join("");
  const extra = Math.max(2, Math.round(letters * EXPANSION));
  let filler = FILLER;
  while (filler.length <= extra) filler += FILLER;
  // A word's last letter rather than a space before the bracket.
  const pad = filler.slice(0, extra);
  return `[${body}${pad.endsWith(" ") ? filler.slice(0, extra + 1) : pad}]`;
}
