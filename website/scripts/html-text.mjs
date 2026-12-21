import { parseFragment } from "parse5";

export function htmlText(html, { separateTags = false } = {}) {
  function text(node) {
    if (node.nodeName === "#text") return node.value;
    if (["script", "style", "svg", "figure"].includes(node.tagName)) return separateTags ? " " : "";
    if (node.tagName === "a" && node.attrs.some(({ name, value }) => name === "class" && value === "anchor")) return "";
    const content = node.childNodes?.map(text).join("") ?? "";
    return separateTags && node.tagName ? ` ${content} ` : content;
  }

  return text(parseFragment(html)).trim();
}
