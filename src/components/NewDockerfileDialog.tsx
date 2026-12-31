import { useMutation, useQuery } from "@tanstack/react-query";
import { open } from "@tauri-apps/plugin-dialog";
import { Check, CircleCheck, CircleX, FileCode, FilePlus, FolderOpen, Info, TriangleExclamationPoint } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { Checkbox, Dialog, FieldError, Heading, Input, Label, Modal, ModalOverlay, Radio, RadioGroup, Text, TextField } from "react-aria-components";
import { CodeView } from "./FilePreview";
import { Lamp, type LampSpec } from "./status";
import { Banner, Button, DialogBody, modalClass } from "./ui";
import { useActivity } from "../lib/activity";
import { STACK_NAMES, type Review } from "../lib/containerize";
import { findingCounts, recentDockerfiles, rememberDockerfile, type DockerfileCheck } from "../lib/craft";
import {
  folderChoices,
  folderName,
  isFullPath,
  lastFolder,
  nameProblem,
  rememberFolder,
  startersApi,
  suffixOf,
  suggestName,
  type NameProblem,
  type Starter,
  type Starters,
} from "../lib/dockerfileStarters";
import { T, useT, type Translate } from "../lib/i18n";
import { formatList } from "../lib/lists";

/** A file in a folder, with the folder's own separator. */
const inFolder = (folder: string, name: string) => `${folder.replace(/[\\/]+$/, "")}${folder.includes("\\") ? "\\" : "/"}${name}`;
const sameFolder = (a: string | null, b: string | null) => !!a && !!b && a.replace(/[\\/]+$/, "").toLowerCase() === b.replace(/[\\/]+$/, "").toLowerCase();
/** An image reference that wraps only after a slash or a colon, never inside a name or a tag. */
const breakable = (image: string) =>
  image.split(/(?<=[/:])/).flatMap((part, i) => {
    const segment = (
      <span key={i} className="nd-image-part">
        {part}
      </span>
    );
    return i ? [<wbr key={`b${i}`} />, segment] : [segment];
  });
/** The .dockerignore's name, set as code. */
const IGNORE_FILE = (
  <span className="mono" translate="no">
    {/* i18n-ignore: a file name, the same in every language */}
    .dockerignore
  </span>
);

/** A starter's name: what Quayside found for the detected one, else its language or what it makes. */
function starterName(t: Translate, s: Starter, found: Starters["report"]): string {
  if (s.kind === "detected" && found) {
    return found.framework ? t("newDockerfile.starter.detected", "{{framework}} on {{stack}}", { framework: found.framework, stack: found.label }) : found.label;
  }
  if (s.stack) return STACK_NAMES[s.stack];
  if (s.id === "static") return t("newDockerfile.starter.static", "Static site");
  if (s.id === "multistage") return t("newDockerfile.starter.multistage", "Multi-stage build");
  return t("newDockerfile.starter.empty", "Empty file");
}

/** What a starter installs with, runs and listens on, in a few words. */
const starterFacts = (t: Translate, s: Starter) =>
  [s.tool, s.entry, s.port != null ? t("newDockerfile.starter.port", "port {{port}}", { port: String(s.port) }) : null].filter((x): x is string => !!x).join(" · ");

function nameProblemText(t: Translate, problem: NameProblem, name: string, folder: string): string {
  switch (problem) {
    case "empty":
      return t("newDockerfile.name.empty", "Name the file.");
    case "characters":
      return t("newDockerfile.name.characters", "Use letters, numbers, dots, dashes and underscores.");
    case "form":
      return t("newDockerfile.name.form", "Name it Dockerfile or Containerfile, or add to that name, as in Dockerfile.dev or api.Dockerfile.");
    case "device":
      return t("newDockerfile.name.device", "Windows keeps {{name}} for a device. Choose another name.", { name: name.split(".")[0] });
    case "runnable":
      return t("newDockerfile.name.runnable", "A file ending in .{{ending}} can run as a program. Choose another ending.", { ending: name.split(".").pop() ?? "" });
    case "exists":
      return t("newDockerfile.name.exists", "{{folder}} already has a file named {{name}}.", { folder: folderName(folder), name });
  }
}

/** Quayside's checks of a starter: a lamp for the worst, how many notes, and each problem or warning. */
function CheckResult({ review, folder }: { review: Review; folder: string | null }) {
  const t = useT();
  const counts = findingCounts(review.findings);
  const lamp: LampSpec = counts.problems
    ? { tone: "danger", icon: CircleX, label: t("newDockerfile.check.problems", { one: "{{count}} problem", other: "{{count}} problems" }, { count: counts.problems }) }
    : counts.warnings
      ? { tone: "warn", icon: TriangleExclamationPoint, label: t("newDockerfile.check.warnings", { one: "{{count}} warning", other: "{{count}} warnings" }, { count: counts.warnings }) }
      : { tone: "ok", icon: CircleCheck, label: t("newDockerfile.check.clean", "No problems or warnings") };
  const shown = review.findings.filter((f) => f.severity !== "note");
  return (
    <div className="nd-check">
      <p className="nd-check-line">
        <Lamp spec={lamp} />
        {counts.notes > 0 && <span className="subtle">{t("newDockerfile.check.notes", { one: "{{count}} note", other: "{{count}} notes" }, { count: counts.notes })}</span>}
      </p>
      {shown.length > 0 && (
        <ul className="nd-check-list">
          {shown.map((f) => (
            <li key={f.id}>
              <span className="subtle num">{t("newDockerfile.check.line", "Line {{line}}", { line: String(f.line) })}</span> {f.title}
            </li>
          ))}
        </ul>
      )}
      <p className="nd-check-where subtle">
        {folder
          ? t("newDockerfile.check.inFolder", "Checked with what's in {{folder}}.", { folder: folderName(folder) })
          : t("newDockerfile.check.alone", "Checked on its own. Choose a folder to check it with what's in it.")}
      </p>
    </div>
  );
}

/**
 * New Dockerfile: a folder, a starter that fits what Quayside finds in it, and a file name. The
 * starter's preview shows what Create writes and what Quayside's checks find in it; Create writes
 * the file, and the starter's .dockerignore when the folder has none, then hands back its check.
 */
export function NewDockerfileDialog({
  folder: given,
  onClose,
  onCreated,
  onOpen,
}: {
  /** The folder to start in; the last one used when it's not given. */
  folder?: string | null;
  onClose: () => void;
  /** The new file's check, to open it. */
  onCreated: (check: DockerfileCheck) => void;
  /** Opens a Dockerfile that's in the folder already. */
  onOpen: (path: string) => void;
}) {
  const t = useT();
  const { notify } = useActivity();
  const [start] = useState(() => given?.trim() || lastFolder());
  const [typed, setTyped] = useState(start ?? "");
  const [folder, setFolder] = useState<string | null>(start && isFullPath(start) ? start : null);
  const [touched, setTouched] = useState(false);
  const [picked, setPicked] = useState<string | null>(null);
  const [typedName, setTypedName] = useState<string | null>(null);
  const [writeIgnore, setWriteIgnore] = useState(true);
  const [submitted, setSubmitted] = useState(false);
  const [found, setFound] = useState<string | null>(null);
  const recent = useMemo(() => folderChoices(lastFolder(), recentDockerfiles()), []);

  // A typed folder is read once typing pauses, or at once on Enter or leaving the field.
  const commit = (text: string) => {
    const next = text.trim();
    setFolder(isFullPath(next) ? next : null);
  };
  useEffect(() => {
    const timer = window.setTimeout(() => commit(typed), 400);
    return () => window.clearTimeout(timer);
  }, [typed]);
  const use = (path: string) => {
    setTyped(path);
    setFolder(path);
  };
  const choose = async () => {
    const path = await open({ directory: true, multiple: false, title: t("newDockerfile.folder.picker", "Choose a folder for the new Dockerfile"), defaultPath: folder ?? undefined });
    if (typeof path === "string") use(path);
  };

  // Every language's starter is there before a folder is; the folder's own come when it's read.
  const alone = useQuery({ queryKey: ["craft", "starters", null], queryFn: () => startersApi.starters(null), staleTime: Infinity, retry: false });
  const read = useQuery({ queryKey: ["craft", "starters", folder], queryFn: () => startersApi.starters(folder), enabled: !!folder, staleTime: 5_000, retry: false });
  const ofFolder = folder && read.data && !read.error ? read.data : null;
  const shown = ofFolder ?? alone.data;
  const starters = shown?.starters ?? [];
  const selected = starters.find((s) => s.id === picked) ?? starters.find((s) => s.kind === "detected") ?? null;
  const existing = ofFolder?.existing ?? [];
  const name = typedName ?? suggestName(existing, selected ? suffixOf(selected) : "app");
  const problem = nameProblem(name, existing);
  const taken = problem === "exists" ? inFolder(folder ?? "", existing.find((e) => e.toLowerCase() === name.toLowerCase()) ?? name) : found;
  useEffect(() => setFound(null), [name, folder]);

  const create = useMutation({
    mutationFn: (s: Starter) => startersApi.create(folder!, name, s.text, writeIgnore ? s.dockerignore : null),
    onSuccess: (r) => {
      if (r.kind === "exists") return setFound(r.path);
      rememberFolder(folder!);
      rememberDockerfile(r.check);
      const values = { name, folder: folderName(folder!) };
      notify(
        { tone: "ok", title: r.wroteIgnore ? t("newDockerfile.created.withIgnore", "Created {{name}} and .dockerignore in {{folder}}", values) : t("newDockerfile.created.title", "Created {{name}} in {{folder}}", values) },
        "success",
      );
      onCreated(r.check);
    },
  });

  const folderProblem = read.error
    ? read.error.message
    : typed.trim() && !folder && (touched || submitted)
      ? t("newDockerfile.folder.fullPath", "Type the folder's full path, or choose it with Choose Folder….")
      : null;
  const why = !typed.trim()
    ? t("newDockerfile.why.noFolder", "Choose a folder first")
    : !folder
      ? t("newDockerfile.why.fullPath", "Type the folder's full path")
      : read.isPending
        ? t("newDockerfile.why.reading", "Reading the folder…")
        : read.error
          ? t("newDockerfile.why.unreadable", "Choose a folder Quayside can read")
          : !selected
            ? t("newDockerfile.why.noStarter", "Choose a starter")
            : problem || taken
              ? t("newDockerfile.why.name", "Change the file name first")
              : null;
  const submit = () => {
    setSubmitted(true);
    if (!why && selected && !create.isPending) create.mutate(selected);
  };

  const report = ofFolder?.report ?? null;
  const detected = starters.find((s) => s.kind === "detected");
  const others = starters.filter((s) => s.kind !== "detected");
  const ignore = selected?.dockerignore != null && !!ofFolder;
  const showNameError = !!problem && (typedName !== null || submitted || problem === "exists");

  return (
    <ModalOverlay className="modal-overlay" isOpen onOpenChange={(o) => !o && onClose()} isDismissable>
      <Modal className={modalClass("full")}>
        <Dialog className="dialog nd-dialog">
          <form
            className="run-form"
            onSubmit={(e) => {
              e.preventDefault();
              submit();
            }}
          >
            <div className="dialog-header">
              <Heading slot="title" className="dialog-title">
                {t("newDockerfile.title", "New Dockerfile")}
              </Heading>
              <p className="dialog-description">{t("newDockerfile.lede", "Start from what Quayside finds in the folder, from a language, or from an empty file. Create writes it and opens it in the editor.")}</p>
            </div>
            <DialogBody className="nd-body">
              <div className="nd-where">
                <div className="nd-folder">
                  <TextField
                    className="field"
                    value={typed}
                    onChange={setTyped}
                    onBlur={() => {
                      setTouched(true);
                      commit(typed);
                    }}
                    onKeyDown={(e) => {
                      // React Aria stops a key here unless told otherwise, and Escape has to reach the dialog.
                      if (e.key !== "Enter") return e.continuePropagation();
                      e.preventDefault();
                      commit(typed);
                    }}
                    isInvalid={!!folderProblem}
                    validationBehavior="aria"
                    autoFocus={!start}
                    name="new-dockerfile-folder"
                  >
                    <Label className="field-label">{t("newDockerfile.folder.label", "Folder")}</Label>
                    <div className="run-row run-row-picker">
                      {/* i18n-ignore: an example path */}
                      <Input className="input mono" placeholder="C:\src\app" spellCheck={false} autoComplete="off" />
                      <Button icon={FolderOpen} onPress={() => void choose()}>
                        {t("newDockerfile.folder.choose", "Choose Folder…")}
                      </Button>
                    </div>
                    {!folderProblem && read.isFetching && folder && (
                      <Text slot="description" className="field-description">
                        {t("newDockerfile.folder.reading", "Reading {{folder}}…", { folder: folderName(folder) })}
                      </Text>
                    )}
                    <FieldError className="field-error">{folderProblem}</FieldError>
                  </TextField>
                  {recent.some((r) => !sameFolder(r, folder)) && (
                    <div className="nd-recent" role="group" aria-labelledby="nd-recent-label">
                      <span id="nd-recent-label" className="subtle">
                        {t("newDockerfile.folder.recent", "Recent folders")}
                      </span>
                      {recent
                        .filter((r) => !sameFolder(r, folder))
                        .map((r) => (
                          <Button key={r} size="sm" variant="quiet" icon={FolderOpen} onPress={() => use(r)} aria-label={t("newDockerfile.folder.use", "{{name}}, {{path}}", { name: folderName(r), path: r })}>
                            <span title={r} translate="no">
                              {folderName(r)}
                            </span>
                          </Button>
                        ))}
                    </div>
                  )}
                </div>
                <div className="nd-name">
                  <TextField className="field" value={name} onChange={(v) => setTypedName(v)} isInvalid={showNameError || !!found} validationBehavior="aria" name="new-dockerfile-name">
                    <Label className="field-label">{t("newDockerfile.name.label", "File name")}</Label>
                    <Input className="input mono" spellCheck={false} autoComplete="off" />
                    {!showNameError && !found && existing.length > 0 && (
                      <Text slot="description" className="field-description">
                        {t("newDockerfile.name.hintTaken", "The folder has {{names}} already.", { names: formatList(existing, "and", 3) })}
                      </Text>
                    )}
                    <FieldError className="field-error">
                      {found ? nameProblemText(t, "exists", name, folder ?? "") : showNameError && problem ? nameProblemText(t, problem, name, folder ?? "") : null}
                    </FieldError>
                  </TextField>
                  {taken && (showNameError || found) && (
                    <Button size="sm" icon={FileCode} onPress={() => onOpen(taken)}>
                      {t("newDockerfile.name.open", "Open It")}
                    </Button>
                  )}
                </div>
              </div>

              <div className="nd-layout">
                <div className="nd-choose">
                  {ofFolder && !report && (
                    <div className="nd-none" role="status">
                      <Info size={16} aria-hidden="true" />
                      <span>
                        {ofFolder.subprojects.length > 0
                          ? t("newDockerfile.found.subfolders", "Quayside found no project in {{folder}} itself, but found these in its subfolders:", { folder: folderName(folder!) })
                          : t("newDockerfile.found.none", "Quayside found no project it knows in {{folder}}. Choose a starter below.", { folder: folderName(folder!) })}
                      </span>
                      {ofFolder.subprojects.length > 0 && (
                        <span className="nd-subprojects">
                          {ofFolder.subprojects.map((s) => (
                            <Button key={s.folder} size="sm" onPress={() => use(inFolder(folder!, s.folder.replace(/\//g, folder!.includes("\\") ? "\\" : "/")))}>
                              {t("newDockerfile.found.subfolder", "{{folder}} ({{stack}})", { folder: s.folder, stack: STACK_NAMES[s.stack] })}
                            </Button>
                          ))}
                        </span>
                      )}
                    </div>
                  )}
                  <RadioGroup className="nd-starters" value={selected?.id ?? null} onChange={(id) => setPicked(id)} aria-label={t("newDockerfile.starters.label", "Starter")}>
                    {detected && (
                      <Radio value={detected.id} className="nd-starter nd-starter-detected">
                        <span className="nd-starter-mark" aria-hidden="true" />
                        <span className="nd-starter-body">
                          <span className="nd-starter-head">
                            <span className="nd-starter-name">{starterName(t, detected, report)}</span>
                            <span className="tag">{t("newDockerfile.starter.found", "Found in {{folder}}", { folder: folderName(folder ?? "") })}</span>
                          </span>
                          {detected.image && (
                            <span className="nd-starter-image mono" translate="no">
                              {breakable(detected.image)}
                            </span>
                          )}
                          {report && report.evidence.length > 0 && (
                            <span className="nd-starter-detail">
                              {t("newDockerfile.starter.evidence", "From {{files}}", { files: formatList([...new Set(report.evidence.map((e) => e.file))], "and", 4) })}
                            </span>
                          )}
                        </span>
                      </Radio>
                    )}
                    <span className="nd-starters-title field-label" aria-hidden="true">
                      {detected ? t("newDockerfile.starters.or", "Or start from") : t("newDockerfile.starters.title", "Start from")}
                    </span>
                    <div className="nd-starter-grid">
                      {others.map((s) => (
                        <Radio key={s.id} value={s.id} className="nd-starter">
                          <span className="nd-starter-mark" aria-hidden="true" />
                          <span className="nd-starter-body">
                            <span className="nd-starter-name">{starterName(t, s, report)}</span>
                            {s.image ? (
                              <span className="nd-starter-image mono" translate="no" title={s.image}>
                                {breakable(s.image)}
                              </span>
                            ) : (
                              <span className="nd-starter-image subtle">{t("newDockerfile.starter.emptyDetail", "Write it yourself")}</span>
                            )}
                          </span>
                        </Radio>
                      ))}
                    </div>
                  </RadioGroup>
                  {!shown && alone.isPending && <p className="subtle">{t("newDockerfile.starters.loading", "Loading starters…")}</p>}
                  {!shown && alone.error && (
                    <Banner tone="danger" icon={CircleX} title={t("newDockerfile.starters.failed", "Couldn't load the starters")}>
                      {alone.error.message}
                    </Banner>
                  )}
                </div>

                <section className="nd-preview" aria-labelledby="nd-preview-title">
                  <h3 id="nd-preview-title" className="nd-preview-title">
                    {selected ? t("newDockerfile.preview.title", "Preview of {{starter}}", { starter: starterName(t, selected, report) }) : t("newDockerfile.preview.none", "Preview")}
                  </h3>
                  {selected && starterFacts(t, selected) && (
                    <p className="nd-preview-facts mono" translate="no">
                      {starterFacts(t, selected)}
                    </p>
                  )}
                  {!selected ? (
                    <p className="nd-preview-empty subtle">{t("newDockerfile.preview.choose", "Choose a starter to see the Dockerfile it writes.")}</p>
                  ) : selected.text === "" ? (
                    <p className="nd-preview-empty subtle">{t("newDockerfile.preview.empty", "The file starts empty. Quayside checks it as you write it, once it has a FROM line.")}</p>
                  ) : (
                    <>
                      <div className="nd-code" tabIndex={0} role="region" aria-labelledby="nd-preview-title">
                        <CodeView text={selected.text.replace(/\n$/, "")} lang="docker" />
                      </div>
                      {selected.review && <CheckResult review={selected.review} folder={ofFolder ? folder : null} />}
                    </>
                  )}
                  {ignore ? (
                    <Checkbox className="checkbox" isSelected={writeIgnore} onChange={setWriteIgnore}>
                      {({ isSelected }) => (
                        <>
                          <span className="checkbox-box" aria-hidden="true">
                            {isSelected && <Check size={12} strokeWidth={3} />}
                          </span>
                          <span>
                            <T id="newDockerfile.ignore.write" message="Add a {{file}} too, so the build leaves out what the image doesn't need" values={{ file: IGNORE_FILE }} />
                          </span>
                        </>
                      )}
                    </Checkbox>
                  ) : (
                    ofFolder?.ignoreExists && (
                      <p className="field-description">
                        <T id="newDockerfile.ignore.kept" message="The folder's {{file}} stays as it is." values={{ file: IGNORE_FILE }} />
                      </p>
                    )
                  )}
                </section>
              </div>

              {create.error && (
                <Banner tone="danger" icon={CircleX} title={t("newDockerfile.failed", "Couldn't create the Dockerfile")}>
                  {create.error.message}
                </Banner>
              )}
            </DialogBody>
            <div className="dialog-actions">
              <p className="dialog-status" role="status">
                {folder && selected && !why
                  ? writeIgnore && ignore
                    ? t("newDockerfile.status.withIgnore", "Creates {{name}} and .dockerignore in {{folder}}.", { name, folder: folderName(folder) })
                    : t("newDockerfile.status.file", "Creates {{name}} in {{folder}}.", { name, folder: folderName(folder) })
                  : ""}
              </p>
              <Button onPress={onClose}>{t("newDockerfile.cancel", "Cancel")}</Button>
              <Button type="submit" variant="primary" icon={FilePlus} isPending={create.isPending} unavailable={why}>
                {t("newDockerfile.create", "Create")}
              </Button>
            </div>
          </form>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
