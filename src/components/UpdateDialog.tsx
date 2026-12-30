import { openUrl } from "@tauri-apps/plugin-opener";
import { ArrowRight, Download, RotateCw, TriangleExclamationPoint } from "lucide-react";
import { lazy, Suspense, useEffect, useState } from "react";
import { Dialog, Heading, Modal, ModalOverlay } from "react-aria-components";
import { useJobs, type Job } from "../lib/activity";
import { formatBytes } from "../lib/format";
import { T, useT } from "../lib/i18n";
import { formatLocale } from "../lib/locale";
import { useUpdates, type ManagedUpdate } from "../lib/updates";
import { Banner, Button, DialogBody } from "./ui";

// Markdown rendering (marked and DOMPurify) isn't needed until there are notes to show.
const MarkdownView = lazy(() => import("./FilePreview").then((m) => ({ default: m.MarkdownView })));
const UpdateCommand = lazy(() => import("./UpdateCommand"));

const RELEASES = "https://github.com/IEvangelist/quayside/releases";

/** How many jobs are running, which a restart waits for. */
const countRunning = (jobs: Job[]) => jobs.reduce((count, job) => count + (job.status === "running" ? 1 : 0), 0);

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
  const t = useT();
  const { download } = managed;
  return (
    <div className="dialog-actions">
      {download ? (
        <>
          <Button onPress={close}>{t("updateDialog.later", "Later")}</Button>
          <Button variant="primary" icon={Download} autoFocus onPress={() => void openUrl(download)}>
            {t("updateDialog.managed.download", "Download Bundle")}
          </Button>
        </>
      ) : (
        <Button variant="primary" autoFocus onPress={close}>
          {t("updateDialog.managed.close", "Close")}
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
  const t = useT();
  const u = useUpdates();
  const running = useJobs(countRunning);
  const [restartWhenDone, setRestartWhenDone] = useState(false);
  const info = u.info;

  // "Update Now" downloads, then restarts as soon as nothing is running.
  useEffect(() => {
    if (restartWhenDone && u.status === "ready" && running === 0) {
      setRestartWhenDone(false);
      void u.install();
    }
  }, [restartWhenDone, u, running]);

  useEffect(() => {
    if (!u.dialogOpen || u.status === "error") setRestartWhenDone(false);
  }, [u.dialogOpen, u.status]);

  if (!info) return null;
  const fraction = u.progress?.total ? Math.min(1, u.progress.downloaded / u.progress.total) : null;
  const waiting = restartWhenDone && u.status === "ready" && running > 0;
  const released = info.dateMs ? new Date(info.dateMs).toLocaleDateString(formatLocale(), { year: "numeric", month: "long", day: "numeric" }) : null;
  const title = u.status === "installing" ? t("updateDialog.title.installing", "Restarting…") : u.status === "ready" ? t("updateDialog.title.ready", "Ready to restart") : t("updateDialog.title.available", "Update available");

  return (
    <ModalOverlay className="modal-overlay" isOpen={u.dialogOpen} onOpenChange={u.setDialogOpen} isDismissable={u.status !== "installing"}>
      <Modal className="modal modal-wide">
        <Dialog className="dialog update-dialog" aria-describedby="update-versions">
          {({ close }) => (
            <>
              <Heading slot="title" className="dialog-title">
                {title}
              </Heading>
              <DialogBody className="update-body">
                <p id="update-versions" className="update-versions">
                  <span className="update-version num">{info.currentVersion}</span>
                  <ArrowRight size={14} aria-label={t("updateDialog.versions.to", "to")} />
                  <span className="update-version update-version-new num">{info.version}</span>
                  {released && <span className="subtle">{t("updateDialog.released", "Released {{date}}", { date: released })}</span>}
                </p>

                {info.notes ? (
                  <div className="update-notes" tabIndex={0} aria-label={t("updateDialog.notes", "Release notes")}>
                    <Suspense fallback={null}>
                      <MarkdownView text={info.notes} />
                    </Suspense>
                  </div>
                ) : (
                  <p className="muted">
                    <T
                      id="updateDialog.notesLink"
                      message="See what changed in the {{#link}}release notes{{/link}}."
                      values={{
                        link: (text) => (
                          <a href={`${RELEASES}/tag/v${info.version}`} onClick={(e) => (e.preventDefault(), void openUrl(`${RELEASES}/tag/v${info.version}`))}>
                            {text}
                          </a>
                        ),
                      }}
                    />
                  </p>
                )}

                {u.managed && <ManagedSteps managed={u.managed} />}

                {u.status === "downloading" && (
                  <div className="progress update-progress" role="group" aria-label={t("updateDialog.download.label", "Download")}>
                    <div className="progress-track" role="progressbar" aria-label={t("updateDialog.download.progress", "Downloading the update")} aria-valuemin={0} aria-valuemax={100} aria-valuenow={fraction == null ? undefined : Math.round(fraction * 100)}>
                      <div className="progress-fill" style={{ transform: `scaleX(${fraction ?? 0})` }} />
                    </div>
                    <span className="subtle num" aria-live="polite">
                      {u.progress?.total
                        ? t("updateDialog.download.ofTotal", "{{downloaded}} of {{total}} · {{percent}}%", { downloaded: formatBytes(u.progress.downloaded), total: formatBytes(u.progress.total), percent: Math.round((fraction ?? 0) * 100) })
                        : t("updateDialog.download.downloaded", "{{size}} downloaded", { size: formatBytes(u.progress?.downloaded ?? 0) })}
                    </span>
                  </div>
                )}

                {u.status === "ready" && (
                  <p className="muted" aria-live="polite">
                    {waiting
                      ? t(
                          "updateDialog.ready.waiting",
                          { one: "Waiting for {{count}} running task to finish, then Quayside restarts into {{version}}.", other: "Waiting for {{count}} running tasks to finish, then Quayside restarts into {{version}}." },
                          { count: running, version: info.version },
                        )
                      : u.progress?.total
                        ? t("updateDialog.ready.verifiedSize", "Downloaded and verified ({{size}}). Quayside closes, installs {{version}} and opens again; your containers keep running.", { size: formatBytes(u.progress.total), version: info.version })
                        : t("updateDialog.ready.verified", "Downloaded and verified. Quayside closes, installs {{version}} and opens again; your containers keep running.", { version: info.version })}
                  </p>
                )}

                {u.status === "error" && u.error && (
                  <Banner tone="danger" icon={TriangleExclamationPoint} title={u.error.message}>
                    {u.error.detail ?? t("updateDialog.error.nothingInstalled", "Nothing was installed; you're still on {{version}}.", { version: info.currentVersion })}
                  </Banner>
                )}
              </DialogBody>
              {u.managed ? (
                <ManagedActions managed={u.managed} close={close} />
              ) : (
                <div className="dialog-actions">
                  {u.status === "downloading" ? (
                    <Button onPress={u.cancelDownload}>{t("updateDialog.cancelDownload", "Cancel Download")}</Button>
                  ) : (
                    <Button onPress={close} isDisabled={u.status === "installing"}>
                      {t("updateDialog.later", "Later")}
                    </Button>
                  )}
                  {u.status === "ready" ? (
                    waiting ? (
                      <Button variant="primary" icon={RotateCw} onPress={() => void u.install()}>
                        {t("updateDialog.restartNow", "Restart Now")}
                      </Button>
                    ) : (
                      <Button variant="primary" icon={RotateCw} autoFocus onPress={() => setRestartWhenDone(true)}>
                        {t("updateDialog.restartAndUpdate", "Restart and Update")}
                      </Button>
                    )
                  ) : u.status === "installing" ? (
                    <Button variant="primary" isPending>
                      {t("updateDialog.restarting", "Restarting")}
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
                      {u.status === "error" ? t("updateDialog.retry", "Try Again") : t("updateDialog.updateNow", "Update Now")}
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
