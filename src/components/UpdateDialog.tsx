import { openUrl } from "@tauri-apps/plugin-opener";
import { ArrowRight, Download, RotateCw, TriangleExclamationPoint } from "lucide-react";
import { lazy, Suspense, useEffect, useState } from "react";
import { Dialog, Heading, Modal, ModalOverlay } from "react-aria-components";
import { useActivity } from "../lib/activity";
import { formatBytes, pluralize } from "../lib/format";
import { useUpdates, type ManagedUpdate } from "../lib/updates";
import { Banner, Button } from "./ui";

// Markdown rendering (marked and DOMPurify) isn't needed until there are notes to show.
const MarkdownView = lazy(() => import("./FilePreview").then((m) => ({ default: m.MarkdownView })));
const UpdateCommand = lazy(() => import("./UpdateCommand"));

const RELEASES = "https://github.com/IEvangelist/quayside/releases";

/** What to do when Flatpak or Scoop installs the update instead of Quayside. */
function ManagedSteps({ managed }: { managed: ManagedUpdate }) {
  return (
    <div className="update-managed">
      <p className="muted">{managed.how}</p>
      <Suspense fallback={null}>
        <UpdateCommand managed={managed} />
      </Suspense>
    </div>
  );
}

/** For a bundle, Later and the download; otherwise the command above is the next step, so just Close. */
function ManagedActions({ managed, close }: { managed: ManagedUpdate; close: () => void }) {
  const { download } = managed;
  return (
    <div className="dialog-actions">
      {download ? (
        <>
          <Button onPress={close}>Later</Button>
          <Button variant="primary" icon={Download} autoFocus onPress={() => void openUrl(download)}>
            Download Bundle
          </Button>
        </>
      ) : (
        <Button variant="primary" autoFocus onPress={close}>
          Close
        </Button>
      )}
    </div>
  );
}

/**
 * The one place an update happens: what's new, then download, then restart. A restart waits for
 * running jobs (pulls, builds, scans) unless you choose to restart anyway. When Flatpak or Scoop
 * installed Quayside, it says how they update it instead.
 */
export function UpdateDialog() {
  const u = useUpdates();
  const { runningCount } = useActivity();
  const [restartWhenDone, setRestartWhenDone] = useState(false);
  const info = u.info;

  // "Update Now" downloads, then restarts as soon as nothing is running.
  useEffect(() => {
    if (restartWhenDone && u.status === "ready" && runningCount === 0) {
      setRestartWhenDone(false);
      void u.install();
    }
  }, [restartWhenDone, u, runningCount]);

  useEffect(() => {
    if (!u.dialogOpen || u.status === "error") setRestartWhenDone(false);
  }, [u.dialogOpen, u.status]);

  if (!info) return null;
  const fraction = u.progress?.total ? Math.min(1, u.progress.downloaded / u.progress.total) : null;
  const waiting = restartWhenDone && u.status === "ready" && runningCount > 0;
  const released = info.dateMs ? new Date(info.dateMs).toLocaleDateString(undefined, { year: "numeric", month: "long", day: "numeric" }) : null;
  const title = u.status === "installing" ? "Restarting…" : u.status === "ready" ? "Ready to restart" : "Update available";

  return (
    <ModalOverlay className="modal-overlay" isOpen={u.dialogOpen} onOpenChange={u.setDialogOpen} isDismissable={u.status !== "installing"}>
      <Modal className="modal update-modal">
        <Dialog className="dialog update-dialog" aria-describedby="update-versions">
          {({ close }) => (
            <>
              <Heading slot="title" className="dialog-title">
                {title}
              </Heading>
              <div className="dialog-body update-body">
                <p id="update-versions" className="update-versions">
                  <span className="update-version num">{info.currentVersion}</span>
                  <ArrowRight size={14} aria-label="to" />
                  <span className="update-version update-version-new num">{info.version}</span>
                  {released && <span className="subtle">Released {released}</span>}
                </p>

                {info.notes ? (
                  <div className="update-notes" tabIndex={0} aria-label="Release notes">
                    <Suspense fallback={null}>
                      <MarkdownView text={info.notes} />
                    </Suspense>
                  </div>
                ) : (
                  <p className="muted">
                    See what changed in the{" "}
                    <a href={`${RELEASES}/tag/v${info.version}`} onClick={(e) => (e.preventDefault(), void openUrl(`${RELEASES}/tag/v${info.version}`))}>
                      release notes
                    </a>
                    .
                  </p>
                )}

                {u.managed && <ManagedSteps managed={u.managed} />}

                {u.status === "downloading" && (
                  <div className="progress update-progress" role="group" aria-label="Download">
                    <div className="progress-track" role="progressbar" aria-label="Downloading the update" aria-valuemin={0} aria-valuemax={100} aria-valuenow={fraction == null ? undefined : Math.round(fraction * 100)}>
                      <div className="progress-fill" style={{ transform: `scaleX(${fraction ?? 0})` }} />
                    </div>
                    <span className="subtle num" aria-live="polite">
                      {u.progress?.total
                        ? `${formatBytes(u.progress.downloaded)} of ${formatBytes(u.progress.total)} · ${Math.round((fraction ?? 0) * 100)}%`
                        : `${formatBytes(u.progress?.downloaded ?? 0)} downloaded`}
                    </span>
                  </div>
                )}

                {u.status === "ready" && (
                  <p className="muted" aria-live="polite">
                    {waiting
                      ? `Waiting for ${pluralize(runningCount, "running task")} to finish, then Quayside restarts into ${info.version}.`
                      : `Downloaded and verified${u.progress?.total ? ` (${formatBytes(u.progress.total)})` : ""}. Quayside closes, installs ${info.version} and opens again; your containers keep running.`}
                  </p>
                )}

                {u.status === "error" && u.error && (
                  <Banner tone="danger" icon={TriangleExclamationPoint} title={u.error.message}>
                    {u.error.detail ?? "Nothing was installed; you're still on " + info.currentVersion + "."}
                  </Banner>
                )}
              </div>
              {u.managed ? (
                <ManagedActions managed={u.managed} close={close} />
              ) : (
                <div className="dialog-actions">
                  {u.status === "downloading" ? (
                    <Button onPress={u.cancelDownload}>Cancel Download</Button>
                  ) : (
                    <Button onPress={close} isDisabled={u.status === "installing"}>
                      Later
                    </Button>
                  )}
                  {u.status === "ready" ? (
                    waiting ? (
                      <Button variant="primary" icon={RotateCw} onPress={() => void u.install()}>
                        Restart Now
                      </Button>
                    ) : (
                      <Button variant="primary" icon={RotateCw} autoFocus onPress={() => setRestartWhenDone(true)}>
                        Restart and Update
                      </Button>
                    )
                  ) : u.status === "installing" ? (
                    <Button variant="primary" isPending>
                      Restarting
                    </Button>
                  ) : (
                    <Button
                      variant="primary"
                      icon={Download}
                      autoFocus
                      isPending={u.status === "downloading"}
                      isDisabled={u.status === "downloading"}
                      onPress={() => {
                        setRestartWhenDone(true);
                        void u.download();
                      }}
                    >
                      {u.status === "error" ? "Try Again" : "Update Now"}
                    </Button>
                  )}
                </div>
              )}
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
