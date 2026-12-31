import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { FieldError, Input, Label, Text, TextField } from "react-aria-components";
import { FormDialog } from "./pageControls";
import { useActivity } from "../lib/activity";
import type { EngineErrorPayload } from "../lib/api";
import { useT } from "../lib/i18n";
import { TESTS_KEY, testsApi } from "../lib/tests";

/** What a stable port starts from: an image and its port from a session, or nothing from Settings. */
export interface StablePortTarget {
  image: string;
  port: number | null;
}

/** The suggested fixed port: 10000 above the container's, when that's a port. */
export function suggestedPort(port: number): number {
  return port + 10_000 <= 65_535 ? port + 10_000 : port;
}

/**
 * Keep at a Fixed Port: while a test container from the image runs, its port also listens on
 * 127.0.0.1 at the port picked here (Labs flag `testcontainers-control`).
 */
export function StablePortDialog({ target, onClose }: { target: StablePortTarget | null; onClose: () => void }) {
  const t = useT();
  const client = useQueryClient();
  const { notify } = useActivity();
  const [image, setImage] = useState("");
  const [containerPort, setContainerPort] = useState("");
  const [port, setPort] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  useEffect(() => {
    if (!target) return;
    setImage(target.image.split("@")[0].replace(/:[^/:]+$/, ""));
    setContainerPort(target.port ? String(target.port) : "");
    setPort(target.port ? String(suggestedPort(target.port)) : "");
    setError(null);
  }, [target]);
  const submit = async () => {
    const inside = Number(containerPort);
    const host = Number(port);
    if (!image.trim()) return (setError(t("stablePortDialog.imageMissing", "Give the image, such as postgres.")), false);
    if (!Number.isInteger(inside) || inside < 1 || inside > 65_535) return (setError(t("stablePortDialog.containerPortInvalid", "Give the container's port, such as 5432.")), false);
    if (!Number.isInteger(host) || host < 1024 || host > 65_535) return (setError(t("stablePortDialog.portInvalid", "Pick a port from 1024 to 65535.")), false);
    setPending(true);
    try {
      const view = await testsApi.stablePort(image.trim(), inside, host);
      client.setQueryData(TESTS_KEY, view);
      void client.invalidateQueries({ queryKey: TESTS_KEY });
      notify({ tone: "ok", title: t("stablePortDialog.kept", "{{image}}'s {{containerPort}} also listens on localhost:{{port}} from now on", { image: image.trim(), containerPort: String(inside), port: String(host) }) }, "info");
      return true;
    } catch (e) {
      setError((e as EngineErrorPayload).message);
      return false;
    } finally {
      setPending(false);
    }
  };
  const fromSession = !!target?.port;
  return (
    <FormDialog isOpen={!!target} onOpenChange={(open) => !open && onClose()} title={t("stablePortDialog.title", "Keep at a Fixed Port")} submitLabel={t("stablePortDialog.submit", "Keep Port")} isPending={pending} onSubmit={submit}>
      <p className="muted">{t("stablePortDialog.intro", "While a test container from this image runs, its port also listens on 127.0.0.1 at the port you pick, so a database tool connects to the same address every run.")}</p>
      <TextField className="field" value={image} onChange={(v) => (setImage(v), setError(null))} autoFocus={!fromSession} name="stable-image">
        <Label className="field-label">{t("stablePortDialog.image.label", "Image")}</Label>
        <Input className="input mono" spellCheck={false} autoComplete="off" />
        <Text slot="description" className="field-description">
          {t("stablePortDialog.image.hint", "Without a tag, every tag of the image counts.")}
        </Text>
      </TextField>
      {!fromSession && (
        <TextField className="field" value={containerPort} onChange={(v) => (setContainerPort(v), setError(null), !port && /^\d+$/.test(v) && setPort(String(suggestedPort(Number(v)))))} name="stable-container-port" inputMode="numeric">
          <Label className="field-label">{t("stablePortDialog.containerPort.label", "Container port")}</Label>
          <Input className="input mono tests-port-input" autoComplete="off" />
        </TextField>
      )}
      <TextField className="field" value={port} onChange={(v) => (setPort(v), setError(null))} isInvalid={!!error} autoFocus={fromSession} name="stable-port" inputMode="numeric">
        <Label className="field-label">{fromSession ? t("stablePortDialog.port.labelFor", "Port on this computer for {{containerPort}}", { containerPort: String(target?.port) }) : t("stablePortDialog.port.label", "Port on this computer")}</Label>
        <Input className="input mono tests-port-input" autoComplete="off" />
        <FieldError className="field-error">{error}</FieldError>
      </TextField>
    </FormDialog>
  );
}
