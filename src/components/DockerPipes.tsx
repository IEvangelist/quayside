import { useQueryClient } from "@tanstack/react-query";
import { CircleCheck, TriangleExclamationPoint } from "lucide-react";
import { api } from "../lib/api";
import { useActivity } from "../lib/activity";
import { DOCKER_API_KEY, useDockerApi } from "../lib/dockerApi";
import { holderLabel, type PipeWarning } from "../lib/dockerPipes";
import { useT } from "../lib/i18n";
import { Lamp } from "./status";
import { Button } from "./ui";

/** Who holds a pipe Docker clients use, as a warning. */
export function PipeWarningLamp({ warning }: { warning: PipeWarning }) {
  useT();
  return <Lamp spec={{ tone: "warn", label: holderLabel(warning.holder), icon: TriangleExclamationPoint }} />;
}

/** The fix Quayside can make itself: the quayside context, which only ever points at a pipe Quayside holds. */
export function UseQuaysideContext() {
  const t = useT();
  const { data } = useDockerApi();
  const client = useQueryClient();
  const { notify } = useActivity();
  if (!data) return null;
  if (data.context.current) return <Lamp spec={{ tone: "ok", label: t("dockerPipes.quaysideContext.using", "Using the quayside context"), icon: CircleCheck, filled: false }} />;
  const use = async () => {
    try {
      client.setQueryData(DOCKER_API_KEY, await api.dockerContextSet(true));
      notify({ tone: "ok", title: t("dockerPipes.quaysideContext.done", "The docker CLI now uses Quayside") }, "success");
    } catch (e) {
      notify({ tone: "danger", title: t("dockerPipes.quaysideContext.failed", "Couldn't change Docker's context"), description: (e as { message: string }).message }, "failure");
    }
  };
  return (
    <Button size="sm" onPress={() => void use()}>
      {t("dockerPipes.quaysideContext.use", "Use Quayside's Context")}
    </Button>
  );
}
