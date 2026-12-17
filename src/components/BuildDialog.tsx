import { open } from "@tauri-apps/plugin-dialog";
import { Check, FileCode, Folder, Hammer, Plus, X } from "lucide-react";
import { useEffect, useState } from "react";
import { Checkbox, Dialog, Heading, Input, Label, Modal, ModalOverlay, Text, TextField } from "react-aria-components";
import { engineCli } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind } from "../lib/engine";
import { useUi } from "../lib/ui";
import { validateNewReference } from "./ImageActions";
import { Button, IconButton } from "./ui";

type ArgRow = { id: number; key: string; value: string };
let nextId = 1;

const folderName = (path: string) => path.split(/[\\/]/).filter(Boolean).pop() ?? "";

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
export function BuildDialog({ isOpen, onClose }: { isOpen: boolean; onClose: () => void }) {
  const engine = useActiveKind();
  const { build } = useActivity();
  const { setActivityOpen } = useUi();
  const [context, setContext] = useState("");
  const [dockerfile, setDockerfile] = useState("");
  const [tag, setTag] = useState("");
  const [args, setArgs] = useState<ArgRow[]>([]);
  const [target, setTarget] = useState("");
  const [noCache, setNoCache] = useState(false);
  const [pull, setPull] = useState(false);
  const [submitted, setSubmitted] = useState(false);

  useEffect(() => {
    if (isOpen) setSubmitted(false);
  }, [isOpen]);

  const contextProblem = context.trim() ? null : "Choose the folder that holds your Dockerfile.";
  const tagProblem = tag.trim() ? validateNewReference(tag) : null;
  const argProblem = args.some((a) => !/^[A-Za-z_][A-Za-z0-9_]*$/.test(a.key.trim())) ? "Build argument names use letters, numbers and _." : null;

  const chooseFolder = async () => {
    const picked = await open({ directory: true, title: "Choose the build context folder" });
    if (typeof picked !== "string") return;
    setContext(picked);
    if (!tag.trim()) setTag(`${folderName(picked).toLowerCase().replace(/[^a-z0-9._-]+/g, "-")}:latest`);
  };

  const chooseDockerfile = async () => {
    const picked = await open({ title: "Choose a Dockerfile", defaultPath: context || undefined });
    if (typeof picked === "string") setDockerfile(picked);
  };

  const submit = () => {
    setSubmitted(true);
    if (contextProblem || tagProblem || argProblem) return;
    build(engine, {
      context: context.trim(),
      dockerfile: dockerfile.trim() || undefined,
      tags: tag.trim() ? [tag.trim()] : [],
      buildArgs: args.map((a) => ({ key: a.key.trim(), value: a.value })),
      target: target.trim() || undefined,
      noCache,
      pull,
    });
    setActivityOpen(true);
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
            <div>
              <Heading slot="title" className="dialog-title">
                Build an Image
              </Heading>
              <p className="muted">
                Same as <span className="mono">{engineCli[engine]} build</span>. Progress shows in Activity, step by step.
              </p>
            </div>

            <div className="field">
              <span className="field-label" id="build-context-label">
                Folder
              </span>
              <div className="run-row run-row-picker">
                <Input
                  className="input mono"
                  aria-labelledby="build-context-label"
                  value={context}
                  onChange={(e) => setContext(e.target.value)}
                  placeholder="C:\projects\app…"
                  spellCheck={false}
                  aria-invalid={(submitted && !!contextProblem) || undefined}
                  autoFocus
                />
                <Button icon={Folder} onPress={() => void chooseFolder()}>
                  Browse…
                </Button>
              </div>
              <Text className="field-description">The build context: everything in it is sent to the builder, so keep a .dockerignore up to date.</Text>
              {submitted && contextProblem && <p className="field-error">{contextProblem}</p>}
            </div>

            <div className="field">
              <span className="field-label" id="build-file-label">
                Dockerfile
              </span>
              <div className="run-row run-row-picker">
                <Input
                  className="input mono"
                  aria-labelledby="build-file-label"
                  value={dockerfile}
                  onChange={(e) => setDockerfile(e.target.value)}
                  placeholder="Dockerfile in the folder…"
                  spellCheck={false}
                />
                <Button icon={FileCode} onPress={() => void chooseDockerfile()}>
                  Browse…
                </Button>
              </div>
            </div>

            <TextField className="field" value={tag} onChange={setTag} isInvalid={submitted && !!tagProblem} name="build-tag">
              <Label className="field-label">Name and tag</Label>
              <Input className="input mono" placeholder="app:dev…" spellCheck={false} autoComplete="off" />
              <Text slot="description" className="field-description">
                Leave empty to build an untagged image.
              </Text>
              {submitted && tagProblem && <p className="field-error">{tagProblem}</p>}
            </TextField>

            <fieldset className="run-section">
              <legend className="field-label">Build arguments</legend>
              {args.map((row) => {
                const update = (patch: Partial<ArgRow>) => setArgs((list) => list.map((a) => (a.id === row.id ? { ...a, ...patch } : a)));
                return (
                  <div key={row.id} className="run-row run-row-env">
                    <Input className="input mono" aria-label="Argument name" placeholder="NAME…" value={row.key} onChange={(e) => update({ key: e.target.value })} spellCheck={false} />
                    <span className="subtle" aria-hidden="true">
                      =
                    </span>
                    <Input className="input mono" aria-label="Value" placeholder="value…" value={row.value} onChange={(e) => update({ value: e.target.value })} spellCheck={false} />
                    <IconButton size="sm" label="Remove argument" icon={X} onPress={() => setArgs((list) => list.filter((a) => a.id !== row.id))} />
                  </div>
                );
              })}
              {submitted && argProblem && <p className="field-error">{argProblem}</p>}
              <Button size="sm" variant="quiet" icon={Plus} onPress={() => setArgs((list) => [...list, { id: nextId++, key: "", value: "" }])}>
                Add Argument
              </Button>
            </fieldset>

            <TextField className="field" value={target} onChange={setTarget} name="build-target">
              <Label className="field-label">Target stage</Label>
              <Input className="input mono" placeholder="Last stage…" spellCheck={false} autoComplete="off" />
            </TextField>

            <div className="field build-toggles">
              <Toggle label="Don't use the cache" hint="slower, but rebuilds every step" isSelected={noCache} onChange={setNoCache} />
              <Toggle label="Pull newer base images" hint="checks the registry for updated FROM images" isSelected={pull} onChange={setPull} />
            </div>

            <div className="dialog-actions">
              <Button onPress={onClose}>Cancel</Button>
              <Button type="submit" variant="primary" icon={Hammer}>
                Build
              </Button>
            </div>
          </form>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
