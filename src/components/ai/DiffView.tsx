import { FileCode } from "lucide-react";
import { Fragment } from "react";
import type { DiffLine } from "../../lib/ai";

/** Every file a change writes, each with its diff; a new one says it's new. */
export function FileDiffs({ files }: { files: { path: string; created: boolean; diff: DiffLine[] }[] }) {
  return (
    <>
      {files.map((f) => (
        <Fragment key={f.path}>
          {f.created && (
            <p className="subtle">
              Creates{" "}
              <span className="mono" translate="no">
                {f.path}
              </span>
              .
            </p>
          )}
          <DiffView file={f.path} diff={f.diff} />
        </Fragment>
      ))}
    </>
  );
}

/** A change to a file as a diff: a sign and a hidden word mark each line, the tint only repeats them. */
export function DiffView({ file, diff }: { file: string; diff: DiffLine[] }) {
  const name = file.split(/[\\/]/).pop() ?? file;
  const label = (l: DiffLine) => (l.kind === "add" ? "Added: " : l.kind === "remove" ? "Removed: " : "");
  return (
    <figure className="assist-diff" aria-label={`Change to ${name}`}>
      <figcaption className="assist-diff-head">
        <FileCode size={14} aria-hidden="true" />
        <span className="mono truncate" translate="no" title={file}>
          {name}
        </span>
      </figcaption>
      <pre className="assist-diff-body mono" translate="no" tabIndex={0} aria-label={`Lines changed in ${name}`}>
        {diff.map((l, i) =>
          l.kind === "gap" ? (
            <span key={i} className="diff-line" data-kind="gap">
              <span className="diff-no" />
              <span className="diff-no" />
              <span className="diff-sign" aria-hidden="true">
                ⋯
              </span>
              <span className="visually-hidden">Unchanged lines left out</span>
            </span>
          ) : (
            <span key={i} className="diff-line" data-kind={l.kind}>
              <span className="diff-no" aria-hidden="true">
                {l.old ?? ""}
              </span>
              <span className="diff-no" aria-hidden="true">
                {l.new ?? ""}
              </span>
              <span className="diff-sign" aria-hidden="true">
                {l.kind === "add" ? "+" : l.kind === "remove" ? "−" : " "}
              </span>
              <span className="visually-hidden">{label(l)}</span>
              {l.text}
            </span>
          ),
        )}
      </pre>
    </figure>
  );
}
