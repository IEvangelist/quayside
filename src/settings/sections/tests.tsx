import { useQueryClient } from "@tanstack/react-query";
import { Eraser, FlaskConical, Pin, Plus, Trash } from "lucide-react";
import { useState } from "react";
import { useNavigate } from "react-router";
import { StablePortDialog, type StablePortTarget } from "../../components/StablePortDialog";
import { Button, IconButton, SwitchControl } from "../../components/ui";
import { useActivity } from "../../lib/activity";
import type { EngineErrorPayload } from "../../lib/api";
import { useFeatures } from "../../lib/features";
import { pluralize } from "../../lib/format";
import { FLAG, TESTS_KEY, testsApi, useTests, type TestsView } from "../../lib/tests";
import type { SettingsSection } from "../types";

export const id = "tests";
export const order = 71;

const KEYWORDS = "testcontainers tests test sessions session ryuk reaper keep containers stable ports fixed port record history junit pytest go test dotnet test";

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
  const change = useChange();
  const [adding, setAdding] = useState<StablePortTarget | null>(null);
  return (
    <div className="settings-stable-ports">
      {view.stablePorts.length === 0 ? (
        <p className="subtle">None yet. Add one here, or from a session's Ports tab with Keep at a Fixed Port.</p>
      ) : (
        <ul className="settings-stable-list" aria-label="Stable ports">
          {view.stablePorts.map((r) => (
            <li key={`${r.image}:${r.containerPort}`}>
              <Pin size={14} aria-hidden="true" />
              <span className="settings-stable-text">
                <span className="mono" translate="no">
                  {r.image}
                </span>
                <span className="subtle">
                  {" "}
                  {r.containerPort} on <span className="mono">localhost:{r.hostPort}</span>
                  {r.listening > 0 && ` · listening for ${pluralize(r.listening, "container")}`}
                </span>
              </span>
              <IconButton
                size="sm"
                icon={Trash}
                label={`Stop keeping ${r.image}'s ${r.containerPort} at ${r.hostPort}`}
                tooltip="Remove"
                onPress={() => change(() => testsApi.stablePort(r.image, r.containerPort, null), "Couldn't remove the stable port")}
              />
            </li>
          ))}
        </ul>
      )}
      <Button size="sm" icon={Plus} onPress={() => setAdding({ image: "", port: null })}>
        Add Stable Port…
      </Button>
      <StablePortDialog target={adding} onClose={() => setAdding(null)} />
    </div>
  );
}

/** Settings > Test sessions: recording, Keep Containers and Stable Ports, and the history. */
export function useSection(): SettingsSection | null {
  const tests = useTests();
  const { data: features } = useFeatures();
  const navigate = useNavigate();
  const change = useChange();
  const view = tests.data;
  const flag = features?.features.find((f) => f.id === FLAG);
  const ended = view?.sessions.filter((s) => s.ended != null).length ?? 0;
  const rows: SettingsSection["rows"] = [
    {
      id: "tests-record",
      label: "Record test sessions",
      hint: "Testcontainers runs that go through Quayside's Docker API show on the Tests page: each container, its image and ports, and when it started, was ready and went. Quayside keeps the last 50 in its data folder.",
      keywords: KEYWORDS,
      render: () => (
        <SwitchControl
          label="Record test sessions"
          isSelected={view?.record ?? true}
          isDisabled={!view}
          onChange={(record) => change(() => testsApi.settings({ record }), "Couldn't change recording")}
        />
      ),
    },
  ];
  if (flag && !flag.hidden && !flag.active) {
    const locked = flag.lock?.by === "policy" && flag.lock.rule !== "on";
    rows.push({
      id: "tests-labs-off",
      label: "Keep containers and stable ports",
      tag: "Off",
      hint: locked
        ? "Your organization's policy keeps these off, so they can't be turned on here."
        : "Keep Containers holds back a test run's removals so you can look inside its containers, and Stable Ports gives a container port a fixed address on this computer. They're in Labs.",
      keywords: KEYWORDS,
      render: () =>
        locked ? null : (
          <Button size="sm" icon={FlaskConical} onPress={() => navigate(`/settings?section=labs&confirm=${FLAG}`)}>
            Turn On in Labs
          </Button>
        ),
    });
  }
  if (flag?.active && view) {
    rows.push(
      {
        id: "tests-keep",
        label: "Keep containers",
        hint: view.record
          ? "Holds back removals from test runs until you release them on the Tests page. A run waits at its first removal, so its containers stay for you to look inside."
          : "Needs recording on: Quayside has to know which containers a test run made.",
        keywords: KEYWORDS,
        render: () => (
          <SwitchControl label="Keep containers" isSelected={view.keep} isDisabled={!view.record} onChange={(keep) => change(() => testsApi.settings({ keep }), "Couldn't change Keep Containers")} />
        ),
      },
      {
        id: "tests-stable-ports",
        label: "Stable ports",
        hint: view.here
          ? "While a test container from an image runs, its port also listens on 127.0.0.1 at the port you pick, forwarded to the random one Testcontainers published."
          : "Stable ports need an engine on this computer; the one in use runs elsewhere.",
        keywords: KEYWORDS,
        wide: true,
        render: () => <StablePorts view={view} />,
      },
    );
  }
  rows.push({
    id: "tests-history",
    label: "History",
    hint: view ? `${pluralize(view.sessions.length, "session")} kept, ${ended} of them ended.` : "Reading…",
    keywords: KEYWORDS,
    render: () => (
      <Button size="sm" variant="quiet" icon={Eraser} isDisabled={ended === 0} onPress={() => change(testsApi.clear, "Couldn't clear the history")}>
        Clear History
      </Button>
    ),
  });
  return { id, title: "Test sessions", rows };
}
