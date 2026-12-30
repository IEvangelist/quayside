import { useQuery } from "@tanstack/react-query";
import { CircleHelp, Search, X } from "lucide-react";
import { memo, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type RefObject } from "react";
import { Button as AriaButton, Dialog, DialogTrigger, Heading, Popover } from "react-aria-components";
import { formatCount } from "../../lib/format";
import { t, useT } from "../../lib/i18n";
import { applySuggestion, lex, logQueryApi, suggest, suggestContext, type QueryError, type Suggestion, type Token } from "../../lib/logquery";

/** Examples in the help, each with what it finds. Choosing one puts it in the field. Query syntax goes in as values, so it stays as it's typed. */
const examples = (): [string, string][] => [
  ["timeout", t("queryField.example.word", "Entries with the word anywhere, in any case: the line, its message, fields and stack trace")],
  // i18n-ignore: a query
  ['"connection refused"', t("queryField.example.phrase", "The phrase")],
  ["-health", t("queryField.example.not", "Entries without the word")],
  ["level>=warn", t("queryField.example.level", "Warnings, errors and fatal entries")],
  ["service:api", t("queryField.example.service", "One service's entries in an app's logs")],
  ["req.url:/checkout", t("queryField.example.contains", "A field that holds the value; a number matches the whole number")],
  ["status=500", t("queryField.example.equals", "A field that is exactly the value; {{any}} matches anything", { any: "*" })],
  ["msg~^time(d)?out", t("queryField.example.regex", "A field that matches a regular expression")],
  ["responseTime>500", t("queryField.example.compare", "A numeric field above a value: {{operators}}", { operators: "> >= < <=" })],
  ["@-15m", t("queryField.example.time", "Written in the last 15 minutes; {{window}} for a window", { window: "@-1h..-30m" })],
  // i18n-ignore: a query
  ["timeout OR refused", t("queryField.example.or", "Either; group terms with {{parens}}", { parens: "( )" })],
];

const KIND_CLASS: Record<Token["kind"], string> = {
  word: "q-word",
  phrase: "q-phrase",
  field: "q-field",
  op: "q-op",
  value: "q-value",
  not: "q-not",
  or: "q-keyword",
  and: "q-keyword",
  open: "q-paren",
  close: "q-paren",
  time: "q-time",
};

/** The query, colored by token, with the error's span underlined. Sits behind the input. */
function Highlight({ query, error }: { query: string; error: QueryError | null }) {
  const parts = useMemo(() => {
    const tokens = lex(query);
    const out: { text: string; className?: string; error?: boolean }[] = [];
    let at = 0;
    const errorFrom = error ? error.at : -1;
    const errorTo = error ? error.at + Math.max(1, error.len) : -1;
    const push = (from: number, to: number, className?: string) => {
      // Split at the error's edges, so its span reads as one underline.
      const cuts = [from, to, errorFrom, errorTo].filter((c) => c > from && c < to);
      const points = [from, ...cuts.sort((a, b) => a - b), to];
      for (let i = 0; i < points.length - 1; i++) {
        const [a, b] = [points[i], points[i + 1]];
        if (a === b) continue;
        out.push({ text: query.slice(a, b), className, error: error !== null && a >= errorFrom && b <= errorTo });
      }
    };
    for (const token of tokens) {
      if (token.at > at) push(at, token.at);
      push(token.at, token.at + token.len, KIND_CLASS[token.kind]);
      at = token.at + token.len;
    }
    if (at < query.length) push(at, query.length);
    // An error at the very end (something missing) marks a space after the text.
    if (error && error.at >= query.length) out.push({ text: " ", error: true });
    return out;
  }, [query, error]);
  return (
    <>
      {parts.map((p, i) => (
        <span key={i} className={p.className} data-error={p.error || undefined}>
          {p.text}
        </span>
      ))}
    </>
  );
}

/**
 * The Logs tab's query field. It reads as a search box: type words to find them, and fields,
 * levels and time ranges as the query language has them, with suggestions from the fields the
 * view's entries have. The query runs in the backend; this only edits it. Memoized: lines arriving
 * in the tab don't render it.
 */
export const QueryField = memo(function QueryField({
  label,
  value,
  onChange,
  error,
  errorId,
  view,
  inputRef,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  error: QueryError | null;
  /** The element that says what's wrong, while something is. */
  errorId: string;
  /** The view whose fields and values to suggest. */
  view: string;
  inputRef?: RefObject<HTMLInputElement | null>;
}) {
  const t = useT();
  const ownRef = useRef<HTMLInputElement>(null);
  const input = inputRef ?? ownRef;
  const layer = useRef<HTMLSpanElement>(null);
  const [caret, setCaret] = useState(0);
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const [focused, setFocused] = useState(false);
  const uid = useId();
  const listId = `${uid}-suggestions`;

  const ctx = useMemo(() => suggestContext(value, caret), [value, caret]);
  const field = ctx?.kind === "value" ? ctx.field : null;
  const catalog = useQuery({
    queryKey: ["log-fields", view, field],
    queryFn: () => logQueryApi.fields(view, field),
    enabled: focused && open,
    staleTime: 5_000,
  });
  // `t` too: the suggestions' details are in the window's language.
  const suggestions = useMemo(() => (open ? suggest(ctx, catalog.data, formatCount) : []), [open, ctx, catalog.data, t]);
  const showing = open && suggestions.length > 0;
  const activeIndex = Math.min(active, suggestions.length - 1);

  // The colored copy scrolls with the text when the query is longer than the field. It reads
  // `scrollLeft`, a layout, so it runs when the text changes rather than after every render.
  const sync = () => {
    const el = input.current;
    if (el && layer.current) layer.current.style.transform = `translateX(${-el.scrollLeft}px)`;
  };
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useLayoutEffect(sync, [value]);

  useEffect(() => setActive(0), [ctx?.kind, ctx?.from]);

  const take = (s: Suggestion) => {
    const next = applySuggestion(value, s);
    onChange(next.query);
    // A value ends the term; a field goes on to its values.
    setOpen(s.kind !== "value" && s.kind !== "time");
    requestAnimationFrame(() => {
      const el = input.current;
      if (!el) return;
      el.focus();
      el.setSelectionRange(next.caret, next.caret);
      setCaret(next.caret);
      sync();
    });
  };

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Escape") {
      if (showing) {
        e.preventDefault();
        e.stopPropagation();
        setOpen(false);
      } else if (value) {
        e.preventDefault();
        onChange("");
      }
      return;
    }
    if (e.key === "ArrowDown" && !showing) {
      e.preventDefault();
      setOpen(true);
      return;
    }
    if (!showing) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const step = e.key === "ArrowDown" ? 1 : -1;
      setActive((a) => (a + step + suggestions.length) % suggestions.length);
    } else if (e.key === "Enter" || (e.key === "Tab" && !e.shiftKey)) {
      e.preventDefault();
      take(suggestions[activeIndex]);
    }
  };

  const track = () => {
    const el = input.current;
    if (el) setCaret(el.selectionStart ?? el.value.length);
    sync();
  };

  return (
    <div className="search query-field" data-invalid={error ? true : undefined} data-empty={value === "" || undefined}>
      <Search className="search-icon" size={14} aria-hidden="true" />
      <span className="query-box">
        <span className="query-layer" aria-hidden="true">
          <span ref={layer} className="query-layer-text">
            <Highlight query={value} error={error} />
          </span>
        </span>
        <input
          ref={input}
          className="input query-input"
          type="text"
          role="combobox"
          aria-label={label}
          aria-autocomplete="list"
          aria-expanded={showing}
          aria-controls={showing ? listId : undefined}
          aria-activedescendant={showing ? `${listId}-${activeIndex}` : undefined}
          aria-invalid={error ? true : undefined}
          aria-describedby={error ? errorId : undefined}
          placeholder={t("queryField.placeholder", "Search or query logs: {{example}}", { example: "level>=warn timeout" })}
          spellCheck={false}
          autoComplete="off"
          autoCorrect="off"
          autoCapitalize="off"
          value={value}
          onChange={(e) => {
            onChange(e.target.value);
            setCaret(e.target.selectionStart ?? e.target.value.length);
            setOpen(true);
          }}
          onKeyDown={onKeyDown}
          onKeyUp={track}
          onClick={track}
          onSelect={track}
          onScroll={sync}
          onFocus={() => {
            setFocused(true);
            track();
          }}
          onBlur={() => {
            setFocused(false);
            setOpen(false);
          }}
        />
        {value !== "" && (
          <AriaButton className="btn btn-icon btn-quiet btn-sm query-clear" aria-label={t("queryField.clear", "Clear query")} onPress={() => onChange("")}>
            <X size={14} aria-hidden="true" />
          </AriaButton>
        )}
        <DialogTrigger>
          <AriaButton className="btn btn-icon btn-quiet btn-sm query-help-button" aria-label={t("queryField.help.label", "Query help")}>
            <CircleHelp size={14} aria-hidden="true" />
          </AriaButton>
          <Popover className="popover query-help" placement="bottom end" offset={6}>
            <Dialog className="query-help-dialog" aria-label={t("queryField.help.label", "Query help")}>
              {({ close }) => (
                <>
                  <Heading slot="title" className="query-help-title">
                    {t("queryField.help.title", "Query logs")}
                  </Heading>
                  <p className="query-help-lead">{t("queryField.help.lead", "Terms that all have to match, separated by spaces. Choose one to try it.")}</p>
                  <ul className="query-help-list">
                    {examples().map(([example, what]) => (
                      <li key={example}>
                        <AriaButton
                          className="query-help-example"
                          onPress={() => {
                            onChange(example);
                            close();
                            requestAnimationFrame(() => input.current?.focus());
                          }}
                        >
                          <code translate="no">{example}</code>
                          <span>{what}</span>
                        </AriaButton>
                      </li>
                    ))}
                  </ul>
                </>
              )}
            </Dialog>
          </Popover>
        </DialogTrigger>
      </span>
      {showing && (
        <div className="query-suggestions" role="listbox" id={listId} aria-label={t("queryField.suggestions", "Suggestions")} data-overlay>
          {suggestions.map((s, i) => (
            <div
              key={`${s.kind}:${s.label}`}
              id={`${listId}-${i}`}
              role="option"
              aria-selected={i === activeIndex}
              className="query-suggestion"
              data-kind={s.kind}
              // The field keeps focus while a suggestion is chosen with the mouse.
              onMouseDown={(e) => e.preventDefault()}
              onMouseEnter={() => setActive(i)}
              onClick={() => take(s)}
            >
              <span className="query-suggestion-label" translate="no">
                {s.label}
              </span>
              {s.detail && <span className="query-suggestion-detail">{s.detail}</span>}
            </div>
          ))}
        </div>
      )}
    </div>
  );
});
