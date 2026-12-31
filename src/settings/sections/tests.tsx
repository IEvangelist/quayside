import { useQueryClient } from "@tanstack/react-query";
import { Eraser, FlaskConical, Pin, Plus, Trash } from "lucide-react";
import { useState } from "react";
import { useNavigate } from "react-router";
import { StablePortDialog, type StablePortTarget } from "../../components/StablePortDialog";
import { Button, IconButton } from "../../components/ui";
import { SwitchControl } from "../../components/pageControls";
import { useActivity } from "../../lib/activity";
import type { EngineErrorPayload } from "../../lib/api";
import { useFeatures } from "../../lib/features";
import { T, useT, type Translate } from "../../lib/i18n";
import { FLAG, TESTS_KEY, testsApi, useTests, type TestsView } from "../../lib/tests";
import type { SettingsSection, SettingsGroupId } from "../types";

export const id = "tests";
export const order = 71;
export const group: SettingsGroupId = "developer";
export const heading = (t: Translate) => t("settings.tests.title", "Test sessions");

function useChange() {
  const client = useQueryClient();
  const { notify } = useActivity();
  return (run: () => Promise<TestsView>, failed: string) =>
    void run().then(
      (view) => client.setQueryData(TESTS_KEY, view),
      (e: EngineErrorPayload) => notify({ tone: "danger", title: failed, description: e.message }, "failure"),
    );
}

function StablePorts({ view }: { view: TestsView }) {
  const t = useT();
  const change = useChange();
  const [adding, setAdding] = useState<StablePortTarget | null>(null);
  return (
    <div className="settings-stable-ports">
      {view.stablePorts.length === 0 ? (
        <p className="subtle">{t("settings.tests.testsStablePorts.empty", "None yet. Add one here, or from a session's Ports tab with Keep at a Fixed Port.")}</p>
      ) : (
        <ul className="settings-stable-list" aria-label={t("settings.tests.testsStablePorts.label", "Stable ports")}>
          {view.stablePorts.map((r) => {
            const port = String(r.containerPort);
            // i18n-ignore: an address
            const address = <span className="mono">localhost:{r.hostPort}</span>;
            return (
              <li key={`${r.image}:${r.containerPort}`}>
                <Pin size={14} aria-hidden="true" />
                <span className="settings-stable-text">
                  <span className="mono" translate="no">
                    {r.image}
                  </span>
                  <span className="subtle">
                    {" "}
                    {r.listening > 0 ? (
                      <T
                        id="settings.tests.testsStablePorts.listening"
                        message={{ one: "{{port}} on {{address}} · listening for {{count}} container", other: "{{port}} on {{address}} · listening for {{count}} containers" }}
                        values={{ port, address, count: r.listening }}
                      />
                    ) : (
                      <T id="settings.tests.testsStablePorts.port" message="{{port}} on {{address}}" values={{ port, address }} />
                    )}
                  </span>
                </span>
                <IconButton
                  size="sm"
                  icon={Trash}
                  label={t("settings.tests.testsStablePorts.remove", "Stop keeping {{image}}'s {{port}} at {{hostPort}}", { image: r.image, port, hostPort: String(r.hostPort) })}
                  tooltip={t("settings.tests.testsStablePorts.removeTooltip", "Remove")}
                  onPress={() => change(() => testsApi.stablePort(r.image, r.containerPort, null), t("settings.tests.testsStablePorts.removeFailed", "Couldn't remove the stable port"))}
                />
              </li>
            );
          })}
        </ul>
      )}
      <Button size="sm" icon={Plus} onPress={() => setAdding({ image: "", port: null })}>
        {t("settings.tests.testsStablePorts.add", "Add Stable Port…")}
      </Button>
      <StablePortDialog target={adding} onClose={() => setAdding(null)} />
    </div>
  );
}

/** Settings > Test sessions: recording, Keep Containers and Stable Ports, and the history. */
export function useSection(): SettingsSection | null {
  const t = useT();
  const tests = useTests();
  const { data: features } = useFeatures();
  const navigate = useNavigate();
  const change = useChange();
  const view = tests.data;
  const flag = features?.features.find((f) => f.id === FLAG);
  const ended = view?.sessions.filter((s) => s.ended != null).length ?? 0;
  const keywords = t(
    "settings.tests.keywords",
    "testcontainers tests test sessions session ryuk reaper keep containers stable ports fixed port record history junit pytest go test dotnet test",
  );
  const recordLabel = t("settings.tests.testsRecord.label", "Record test sessions");
  const rows: SettingsSection["rows"] = [
    {
      id: "tests-record",
      label: recordLabel,
      hint: t(
        "settings.tests.testsRecord.hint",
        "Testcontainers runs that go through Quayside's Docker API show on the Tests page: each container, its image and ports, and when it started, was ready and went. Quayside keeps the last 50 in its data folder.",
      ),
      keywords,
      render: () => (
        <SwitchControl
          label={recordLabel}
          isSelected={view?.record ?? true}
          isDisabled={!view}
          onChange={(record) => change(() => testsApi.settings({ record }), t("settings.tests.testsRecord.failed", "Couldn't change recording"))}
        />
      ),
    },
  ];
  if (flag && !flag.hidden && !flag.active) {
    const locked = flag.lock?.by === "policy" && flag.lock.rule !== "on";
    rows.push({
      id: "tests-labs-off",
      label: t("settings.tests.testsLabsOff.label", "Keep containers and stable ports"),
      tag: t("settings.tests.testsLabsOff.tag", "Off"),
      hint: locked
        ? t("settings.tests.testsLabsOff.locked", "Your organization's policy keeps these off, so they can't be turned on here.")
        : t(
            "settings.tests.testsLabsOff.hint",
            "Keep Containers holds back a test run's removals so you can look inside its containers, and Stable Ports gives a container port a fixed address on this computer. They're in Labs.",
          ),
      keywords,
      render: () =>
        locked ? null : (
          <Button size="sm" icon={FlaskConical} onPress={() => navigate(`/settings?section=labs&confirm=${FLAG}`)}>
            {t("settings.tests.testsLabsOff.turnOn", "Turn On in Labs")}
          </Button>
        ),
    });
  }
  if (flag?.active && view) {
    const keepLabel = t("settings.tests.testsKeep.label", "Keep containers");
    rows.push(
      {
        id: "tests-keep",
        label: keepLabel,
        hint: view.record
          ? t(
              "settings.tests.testsKeep.hint",
              "Holds back removals from test runs until you release them on the Tests page. A run waits at its first removal, so its containers stay for you to look inside.",
            )
          : t("settings.tests.testsKeep.needsRecording", "Needs recording on: Quayside has to know which containers a test run made."),
        keywords,
        render: () => (
          <SwitchControl
            label={keepLabel}
            isSelected={view.keep}
            isDisabled={!view.record}
            onChange={(keep) => change(() => testsApi.settings({ keep }), t("settings.tests.testsKeep.failed", "Couldn't change Keep Containers"))}
          />
        ),
      },
      {
        id: "tests-stable-ports",
        label: t("settings.tests.testsStablePorts.label", "Stable ports"),
        hint: view.here
          ? t(
              "settings.tests.testsStablePorts.hint",
              "While a test container from an image runs, its port also listens on 127.0.0.1 at the port you pick, forwarded to the random one Testcontainers published.",
            )
          : t("settings.tests.testsStablePorts.elsewhere", "Stable ports need an engine on this computer; the one in use runs elsewhere."),
        keywords,
        wide: true,
        render: () => <StablePorts view={view} />,
      },
    );
  }
  rows.push({
    id: "tests-history",
    label: t("settings.tests.testsHistory.label", "History"),
    hint: view
      ? t("settings.tests.testsHistory.hint", { one: "{{count}} session kept, {{ended}} of them ended.", other: "{{count}} sessions kept, {{ended}} of them ended." }, { count: view.sessions.length, ended })
      : t("settings.tests.testsHistory.reading", "Reading…"),
    keywords,
    render: () => (
      <Button size="sm" variant="quiet" icon={Eraser} isDisabled={ended === 0} onPress={() => change(testsApi.clear, t("settings.tests.testsHistory.clearFailed", "Couldn't clear the history"))}>
        {t("settings.tests.testsHistory.clear", "Clear History")}
      </Button>
    ),
  });
  return { id, title: heading(t), rows };
}
