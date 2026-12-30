import { open } from "@tauri-apps/plugin-dialog";
import { Check, FileCode, Folder, Hammer, Plus, TriangleExclamationPoint, X } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { Button as AriaButton, Checkbox, Dialog, Heading, Input, Label, Modal, ModalOverlay, Text, TextField } from "react-aria-components";
import { useQuery } from "@tanstack/react-query";
import { api, engineCli, supportOf, type BuildSpec } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind, useEngine } from "../lib/engine";
import { T, useT } from "../lib/i18n";
import { useUi } from "../lib/ui";
import { validateNewReference } from "./ImageActions";
import { useNavigate } from "react-router";
import { craftApi, findingCounts, workbenchHref } from "../lib/craft";
import { BuildAdvanced, advancedOf, advancedProblems, advancedSpec, advancedUsed, emptyAdvanced, type Advanced } from "./BuildAdvanced";
import { Banner, Button, DialogBody, IconButton } from "./ui";

type ArgRow = { id: number; key: string; value: string };
type SecretRow = { id: number; name: string; file: string };
let nextId = 1;

/** Platforms most builds target; any `os/arch[/variant]` can be typed. */
const PLATFORMS = ["linux/amd64", "linux/arm64"];

const folderName = (path: string) => path.split(/[\\/]/).filter(Boolean).pop() ?? "";

/** A tag from a folder name: "My App" becomes "my-app:latest". */
export const suggestTag = (folder: string) => `${folderName(folder).toLowerCase().replace(/[^a-z0-9._-]+/g, "-")}:latest`;

/** Waits for typing to settle before reading the Dockerfile. */
function useSettled<T>(value: T, ms: number) {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const t = window.setTimeout(() => setSettled(value), ms);
    return () => window.clearTimeout(t);
  }, [value, ms]);
  return settled;
}

function Toggle({ label, hint, isSelected, onChange }: { label: string; hint: string; isSelected: boolean; onChange: (v: boolean) => void }) {
  return (
    <Checkbox className="checkbox" isSelected={isSelected} onChange={onChange}>
      {({ isSelected: on }) => (
        <>
          <span className="checkbox-box" aria-hidden="true">
            {on && <Check size={12} strokeWidth={3} />}
          </span>
          <span>
            {label} <span className="subtle">· {hint}</span>
          </span>
        </>
      )}
    </Checkbox>
  );
}

/** Builds an image from a folder with a Dockerfile. Progress streams into Activity. */
export function BuildDialog({
  isOpen,
  initial,
  onStarted,
  onClose,
}: {
  isOpen: boolean;
  /** An earlier build's settings, to edit and run again. */
  initial?: BuildSpec;
  onStarted?: (id: string) => void;
  onClose: () => void;
}) {
  const t = useT();
  const engine = useActiveKind();
  const { activeInfo } = useEngine();
  const { build } = useActivity();
  const { setActivityOpen } = useUi();
  const [context, setContext] = useState("");
  const [dockerfile, setDockerfile] = useState("");
  const [tag, setTag] = useState("");
  const [args, setArgs] = useState<ArgRow[]>([]);
  const [secrets, setSecrets] = useState<SecretRow[]>([]);
  const [platform, setPlatform] = useState("");
  const [target, setTarget] = useState("");
  const [noCache, setNoCache] = useState(false);
  const [pull, setPull] = useState(false);
  const [advanced, setAdvanced] = useState<Advanced>(emptyAdvanced);
  const [advancedOpen, setAdvancedOpen] = useState(false);
  const [submitted, setSubmitted] = useState(false);
  const secretsSupport = supportOf(activeInfo, "builds.secrets");
  const secretsUnsupported = secretsSupport?.support === "unsupported" ? secretsSupport.reason : null;
  const platformSupport = supportOf(activeInfo, "builds.platforms");
  const platformUnsupported = platformSupport?.support === "unsupported" ? platformSupport.reason : null;
  const contextSupport = supportOf(activeInfo, "builds.context");
  const contextUnsupported = contextSupport?.support === "unsupported" ? contextSupport.reason : null;

  useEffect(() => {
    if (!isOpen) return;
    setSubmitted(false);
    if (initial) {
      setContext(initial.context);
      setDockerfile(initial.dockerfile ?? "");
      setTag(initial.tags[0] ?? "");
      setArgs(initial.buildArgs.map((a) => ({ id: nextId++, key: a.key, value: a.value })));
      setSecrets((initial.secrets ?? []).map((s) => ({ id: nextId++, name: s.id, file: s.file })));
      setPlatform(initial.platform ?? "");
      setTarget(initial.target ?? "");
      setNoCache(initial.noCache);
      setPull(initial.pull);
      const earlier = advancedOf(initial);
      setAdvanced(earlier);
      setAdvancedOpen(advancedUsed(earlier));
    }
  }, [isOpen, initial]);

  // Read the Dockerfile to suggest its stages and build arguments.
  const source = useSettled(dockerfile.trim() || context.trim(), 350);
  const hints = useQuery({ queryKey: ["dockerfile-hints", source], queryFn: () => api.buildResolveDrop(source), enabled: isOpen && !!source, retry: false, staleTime: 5_000 });
  const stages = hints.data?.info.stages ?? [];
  const checked = useQuery({
    queryKey: ["craft", "check", hints.data?.file ?? null, context.trim() || null],
    queryFn: () => craftApi.check(hints.data!.file, context.trim() || null),
    enabled: isOpen && !!hints.data?.file,
    retry: false,
    staleTime: 5_000,
  });
  const counts = checked.data ? findingCounts(checked.data.findings) : null;
  const navigate = useNavigate();
  const review = (text: ReactNode) => (
    <AriaButton
      className="link"
      onPress={() => {
        onClose();
        navigate(workbenchHref(checked.data!.path, checked.data!.context));
      }}
    >
      {text}
    </AriaButton>
  );
  const missingArgs = (hints.data?.info.args ?? []).filter((a) => !args.some((r) => r.key.trim() === a.key));

  const contextProblem = context.trim() ? null : t("buildDialog.context.problem", "Choose the folder that holds your Dockerfile.");
  const tagProblem = tag.trim() ? validateNewReference(tag) : null;
  const argProblem = args.some((a) => !/^[A-Za-z_][A-Za-z0-9_]*$/.test(a.key.trim())) ? t("buildDialog.args.problem", "Build argument names use letters, numbers and _.") : null;
  const secretProblem = secretsUnsupported
    ? null
    : secrets.some((s) => !/^[A-Za-z0-9_.-]+$/.test(s.name.trim()))
      ? t("buildDialog.secrets.idProblem", "Secret ids use letters, numbers, dots, dashes and _.")
      : secrets.some((s) => !s.file.trim() || s.file.includes(","))
        ? t("buildDialog.secrets.fileProblem", "Choose a file for each secret, with no commas in its path.")
        : null;
  const platformProblem = !platformUnsupported && platform.trim() && !/^[a-z0-9_]+\/[a-z0-9_]+(\/[a-z0-9_]+)?$/.test(platform.trim()) ? t("buildDialog.platform.problem", "Use the form linux/arm64.") : null;

  const chooseFolder = async () => {
    const picked = await open({ directory: true, title: t("buildDialog.context.choose", "Choose the build context folder") });
    if (typeof picked !== "string") return;
    setContext(picked);
    if (!tag.trim()) setTag(suggestTag(picked));
  };

  const chooseDockerfile = async () => {
    const picked = await open({ title: t("buildDialog.file.choose", "Choose a Dockerfile"), defaultPath: context || undefined });
    if (typeof picked === "string") setDockerfile(picked);
  };

  const chooseSecretFile = async (row: number) => {
    const picked = await open({ title: t("buildDialog.secrets.choose", "Choose the file that holds the secret"), defaultPath: context || undefined });
    if (typeof picked === "string") setSecrets((list) => list.map((s) => (s.id === row ? { ...s, file: picked } : s)));
  };

  const submit = () => {
    setSubmitted(true);
    const advancedProblem = advancedProblems(advanced, activeInfo).any;
    if (advancedProblem) setAdvancedOpen(true);
    if (contextUnsupported || contextProblem || tagProblem || argProblem || secretProblem || platformProblem || advancedProblem) return;
    const id = build(engine, {
      context: context.trim(),
      dockerfile: dockerfile.trim() || undefined,
      tags: tag.trim() ? [tag.trim()] : [],
      buildArgs: args.map((a) => ({ key: a.key.trim(), value: a.value })),
      target: target.trim() || undefined,
      noCache,
      pull,
      secrets: secretsUnsupported ? [] : secrets.map((s) => ({ id: s.name.trim(), file: s.file.trim() })),
      platform: (!platformUnsupported && platform.trim()) || undefined,
      ...advancedSpec(advanced, activeInfo),
    });
    if (onStarted) onStarted(id);
    else setActivityOpen(true);
    onClose();
  };

  return (
    <ModalOverlay className="modal-overlay" isOpen={isOpen} onOpenChange={(o) => !o && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog">
          <form
            className="run-form"
            onSubmit={(e) => {
              e.preventDefault();
              submit();
            }}
          >
            <div className="dialog-header">
              <Heading slot="title" className="dialog-title">
                {t("buildDialog.title", "Build an Image")}
              </Heading>
              <p className="muted">
                <T
                  id="buildDialog.lede"
                  message="Same as {{command}}. Progress shows in Activity, step by step."
                  values={{
                    // i18n-ignore: a command, typed as it is.
                    command: <span className="mono">{engineCli[engine]} build</span>,
                  }}
                />
              </p>
            </div>

            <DialogBody>
            {contextUnsupported && (
              <Banner
                tone="warn"
                icon={TriangleExclamationPoint}
                title={activeInfo ? t("buildDialog.context.unsupported", "{{engine}} can't build from this computer", { engine: activeInfo.displayName }) : t("buildDialog.context.unsupportedThisEngine", "This engine can't build from this computer")}
              >
                {contextUnsupported}
              </Banner>
            )}

            <div className="field">
              <span className="field-label" id="build-context-label">
                {t("buildDialog.context.label", "Folder")}
              </span>
              <div className="run-row run-row-picker">
                <Input
                  className="input mono"
                  aria-labelledby="build-context-label"
                  value={context}
                  onChange={(e) => setContext(e.target.value)}
                  // i18n-ignore: an example path.
                  placeholder="C:\projects\app…"
                  spellCheck={false}
                  aria-invalid={(submitted && !!contextProblem) || undefined}
                  autoFocus
                />
                <Button icon={Folder} onPress={() => void chooseFolder()}>
                  {t("buildDialog.browse", "Browse…")}
                </Button>
              </div>
              <Text className="field-description">{t("buildDialog.context.hint", "The build context: everything in it is sent to the builder, so keep a .dockerignore up to date.")}</Text>
              {submitted && contextProblem && <p className="field-error">{contextProblem}</p>}
            </div>

            <div className="field">
              <span className="field-label" id="build-file-label">
                {/* i18n-ignore: a file name, the same in every language. */}
                Dockerfile
              </span>
              <div className="run-row run-row-picker">
                <Input
                  className="input mono"
                  aria-labelledby="build-file-label"
                  value={dockerfile}
                  onChange={(e) => setDockerfile(e.target.value)}
                  placeholder={t("buildDialog.file.placeholder", "Dockerfile in the folder…")}
                  spellCheck={false}
                />
                <Button icon={FileCode} onPress={() => void chooseDockerfile()}>
                  {t("buildDialog.browse", "Browse…")}
                </Button>
              </div>
              {counts && counts.problems + counts.warnings > 0 && (
                <p className="field-description build-checks">
                  {counts.problems && counts.warnings ? (
                    <T
                      id="buildDialog.checks.both"
                      message={{
                        one: "Quayside's checks found {{count}} problem and {{warnings}} in this Dockerfile. You can still build. {{#review}}Review in the workbench{{/review}}",
                        other: "Quayside's checks found {{count}} problems and {{warnings}} in this Dockerfile. You can still build. {{#review}}Review in the workbench{{/review}}",
                      }}
                      values={{ count: counts.problems, warnings: t("buildDialog.checks.warningCount", { one: "{{count}} warning", other: "{{count}} warnings" }, { count: counts.warnings }), review }}
                    />
                  ) : counts.problems ? (
                    <T
                      id="buildDialog.checks.problems"
                      message={{
                        one: "Quayside's checks found {{count}} problem in this Dockerfile. You can still build. {{#review}}Review in the workbench{{/review}}",
                        other: "Quayside's checks found {{count}} problems in this Dockerfile. You can still build. {{#review}}Review in the workbench{{/review}}",
                      }}
                      values={{ count: counts.problems, review }}
                    />
                  ) : (
                    <T
                      id="buildDialog.checks.warnings"
                      message={{
                        one: "Quayside's checks found {{count}} warning in this Dockerfile. You can still build. {{#review}}Review in the workbench{{/review}}",
                        other: "Quayside's checks found {{count}} warnings in this Dockerfile. You can still build. {{#review}}Review in the workbench{{/review}}",
                      }}
                      values={{ count: counts.warnings, review }}
                    />
                  )}
                </p>
              )}
            </div>

            <TextField className="field" value={tag} onChange={setTag} isInvalid={submitted && !!tagProblem} name="build-tag">
              <Label className="field-label">{t("buildDialog.tag.label", "Name and tag")}</Label>
              {/* i18n-ignore: an example image reference, typed as it is. */}
              <Input className="input mono" placeholder="app:dev…" spellCheck={false} autoComplete="off" />
              <Text slot="description" className="field-description">
                {t("buildDialog.tag.hint", "Leave empty to build an untagged image.")}
              </Text>
              {submitted && tagProblem && <p className="field-error">{tagProblem}</p>}
            </TextField>

            <fieldset className="run-section">
              <legend className="field-label">{t("buildDialog.args.label", "Build arguments")}</legend>
              {args.map((row) => {
                const update = (patch: Partial<ArgRow>) => setArgs((list) => list.map((a) => (a.id === row.id ? { ...a, ...patch } : a)));
                return (
                  <div key={row.id} className="run-row run-row-env">
                    <Input className="input mono" aria-label={t("buildDialog.args.name", "Argument name")} placeholder={t("buildDialog.args.namePlaceholder", "NAME…")} value={row.key} onChange={(e) => update({ key: e.target.value })} spellCheck={false} />
                    <span className="subtle" aria-hidden="true">
                      =
                    </span>
                    <Input className="input mono" aria-label={t("buildDialog.args.value", "Value")} placeholder={t("buildDialog.args.valuePlaceholder", "value…")} value={row.value} onChange={(e) => update({ value: e.target.value })} spellCheck={false} />
                    <IconButton size="sm" label={t("buildDialog.args.remove", "Remove argument")} icon={X} onPress={() => setArgs((list) => list.filter((a) => a.id !== row.id))} />
                  </div>
                );
              })}
              {submitted && argProblem && <p className="field-error">{argProblem}</p>}
              <div className="suggest-row">
                <Button size="sm" variant="quiet" icon={Plus} onPress={() => setArgs((list) => [...list, { id: nextId++, key: "", value: "" }])}>
                  {t("buildDialog.args.add", "Add Argument")}
                </Button>
                {missingArgs.length > 0 && (
                  <>
                    <span className="subtle">{t("buildDialog.args.fromDockerfile", "From the Dockerfile:")}</span>
                    {missingArgs.map((a) => (
                      <AriaButton
                        key={a.key}
                        className="suggest-chip mono"
                        aria-label={t("buildDialog.args.addSuggested", "Add build argument {{argument}}", { argument: a.value != null ? `${a.key}=${a.value}` : a.key })}
                        onPress={() => setArgs((list) => [...list, { id: nextId++, key: a.key, value: a.value ?? "" }])}
                      >
                        <Plus size={12} aria-hidden="true" />
                        <span>
                          {a.key}
                          {a.value != null && <span className="subtle">={a.value}</span>}
                        </span>
                      </AriaButton>
                    ))}
                  </>
                )}
              </div>
            </fieldset>

            <TextField className="field" value={target} onChange={setTarget} name="build-target">
              <Label className="field-label">{t("buildDialog.target.label", "Target stage")}</Label>
              <Input className="input mono" placeholder={t("buildDialog.target.placeholder", "Last stage…")} spellCheck={false} autoComplete="off" />
              {stages.length > 0 && (
                <div className="suggest-row" role="group" aria-label={t("buildDialog.target.stages", "Stages in the Dockerfile")}>
                  {stages.map((s) => (
                    <AriaButton key={s} className="suggest-chip mono" aria-pressed={target.trim() === s} onPress={() => setTarget(target.trim() === s ? "" : s)}>
                      {s}
                    </AriaButton>
                  ))}
                </div>
              )}
            </TextField>

            <fieldset className="run-section" disabled={!!secretsUnsupported}>
              <legend className="field-label">{t("buildDialog.secrets.label", "Secrets")}</legend>
              {secretsUnsupported ? (
                <p className="field-description">{secretsUnsupported}</p>
              ) : (
                <>
                  {secrets.map((row) => {
                    const update = (patch: Partial<SecretRow>) => setSecrets((list) => list.map((s) => (s.id === row.id ? { ...s, ...patch } : s)));
                    return (
                      <div key={row.id} className="run-row run-row-secret">
                        <Input className="input mono" aria-label={t("buildDialog.secrets.id", "Secret id")} placeholder={t("buildDialog.secrets.idPlaceholder", "id…")} value={row.name} onChange={(e) => update({ name: e.target.value })} spellCheck={false} />
                        <Input className="input mono" aria-label={t("buildDialog.secrets.file", "Secret file")} placeholder={t("buildDialog.secrets.filePlaceholder", "File holding the secret…")} value={row.file} onChange={(e) => update({ file: e.target.value })} spellCheck={false} />
                        <Button size="sm" icon={FileCode} onPress={() => void chooseSecretFile(row.id)}>
                          {t("buildDialog.browse", "Browse…")}
                        </Button>
                        <IconButton size="sm" label={t("buildDialog.secrets.remove", "Remove secret")} icon={X} onPress={() => setSecrets((list) => list.filter((s) => s.id !== row.id))} />
                      </div>
                    );
                  })}
                  {submitted && secretProblem && <p className="field-error">{secretProblem}</p>}
                  <div className="suggest-row">
                    <Button size="sm" variant="quiet" icon={Plus} onPress={() => setSecrets((list) => [...list, { id: nextId++, name: "", file: "" }])}>
                      {t("buildDialog.secrets.add", "Add Secret")}
                    </Button>
                    <span className="subtle">
                      <T
                        id="buildDialog.secrets.hint"
                        message="For {{syntax}}. Quayside keeps the file's path, never what's in it."
                        values={{
                          // i18n-ignore: Dockerfile syntax, typed as it is.
                          syntax: <span className="mono">RUN --mount=type=secret,id=…</span>,
                        }}
                      />
                    </span>
                  </div>
                </>
              )}
            </fieldset>

            <TextField className="field" value={platform} onChange={setPlatform} isDisabled={!!platformUnsupported} isInvalid={submitted && !!platformProblem} name="build-platform">
              <Label className="field-label">{t("buildDialog.platform.label", "Platform")}</Label>
              <Input className="input mono" placeholder={t("buildDialog.platform.placeholder", "This PC's platform…")} spellCheck={false} autoComplete="off" />
              {platformUnsupported ? (
                <Text slot="description" className="field-description">
                  {platformUnsupported}
                </Text>
              ) : (
                <>
                  <div className="suggest-row" role="group" aria-label={t("buildDialog.platform.common", "Common platforms")}>
                    {PLATFORMS.map((p) => (
                      <AriaButton key={p} className="suggest-chip mono" aria-pressed={platform.trim() === p} onPress={() => setPlatform(platform.trim() === p ? "" : p)}>
                        {p}
                      </AriaButton>
                    ))}
                  </div>
                  <Text slot="description" className="field-description">
                    {t("buildDialog.platform.hint", "RUN steps for another processor need emulation (QEMU) in the engine.")}
                  </Text>
                </>
              )}
              {submitted && platformProblem && <p className="field-error">{platformProblem}</p>}
            </TextField>

            <div className="field build-toggles">
              <Toggle label={t("buildDialog.noCache.label", "Don't use the cache")} hint={t("buildDialog.noCache.hint", "slower, but rebuilds every step")} isSelected={noCache} onChange={setNoCache} />
              <Toggle label={t("buildDialog.pull.label", "Pull newer base images")} hint={t("buildDialog.pull.hint", "checks the registry for updated FROM images")} isSelected={pull} onChange={setPull} />
            </div>

            <BuildAdvanced value={advanced} onChange={setAdvanced} info={activeInfo} submitted={submitted} isOpen={advancedOpen} onOpenChange={setAdvancedOpen} />
            </DialogBody>

            <div className="dialog-actions">
              <Button onPress={onClose}>{t("buildDialog.cancel", "Cancel")}</Button>
              <Button type="submit" variant="primary" icon={Hammer} isDisabled={!!contextUnsupported}>
                {t("buildDialog.build", "Build")}
              </Button>
            </div>
          </form>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
