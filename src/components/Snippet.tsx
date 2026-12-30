import { useQuery } from "@tanstack/react-query";
import { highlight } from "../lib/highlight";
import { CopyButton } from "./DetailLayout";

export type SnippetLang = "json" | "yaml" | "powershell" | "shellscript" | "nginx";

/** A best guess at what a generated snippet is written in, for the ones that don't say. */
export function guessSnippetLang(text: string): SnippetLang | undefined {
  const first = text.trimStart();
  if (/^[[{]/.test(first)) return "json";
  if (/^(New-Item|Set-Content|\$env:|Get-|Remove-Item)/m.test(first)) return "powershell";
  if (/^(wslc|docker|podman|curl|export|sudo)\b/.test(first)) return "shellscript";
  if (/^\s*(resolver|location|upstream|proxy_pass|server)\b[^:\n]*[;{]/m.test(text)) return "nginx";
  if (/^[\w.-]+:(\s|$)/m.test(first)) return "yaml";
  return undefined;
}

/** Config or a command, shown as written and highlighted like the file previews, with a copy button. */
export function Snippet({ text, label, lang, ariaLabel }: { text: string; label: string; lang?: SnippetLang; ariaLabel?: string }) {
  const language = lang ?? guessSnippetLang(text);
  const html = useQuery({
    queryKey: ["snippet", language, text],
    queryFn: () => highlight(text, language!),
    enabled: !!language,
    staleTime: Infinity,
  });
  return (
    <div className="net-snippet" data-copy-scope="">
      {html.data ? (
        // Shiki escapes the code; the markup is its own spans. The scroller takes focus, so keys scroll a long line.
        <div className="net-snippet-code mono" translate="no" tabIndex={0} aria-label={ariaLabel} dangerouslySetInnerHTML={{ __html: html.data }} />
      ) : (
        <pre className="net-snippet-code mono" translate="no" tabIndex={0} aria-label={ariaLabel}>
          {text}
        </pre>
      )}
      <CopyButton value={text} label={label} />
    </div>
  );
}
