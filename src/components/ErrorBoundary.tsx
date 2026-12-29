import { Check, Copy, RotateCw, TriangleExclamationPoint } from "lucide-react";
import { Component, useEffect, useRef, useState, type ErrorInfo, type ReactNode } from "react";
import { recordUiError } from "../lib/diagnostics";
import { useT } from "../lib/i18n";
import { useAppVersion } from "./Splash";
import { BareTitleBar } from "./TitleBar";
import { Banner, Button, EmptyState } from "./ui";

export interface FallbackProps {
  error: Error;
  componentStack: string | null;
  reset: () => void;
}

interface Props {
  /** Where the boundary sits, so the log says what crashed. */
  scope: string;
  /** Changing this clears a caught error, so moving to another page tries again. */
  resetKey?: unknown;
  fallback: (props: FallbackProps) => ReactNode;
  children: ReactNode;
}

interface State {
  error: Error | null;
  componentStack: string | null;
}

function toError(thrown: unknown): Error {
  if (thrown instanceof Error) return thrown;
  const message = thrown && typeof thrown === "object" && "message" in thrown ? (thrown as { message: unknown }).message : thrown;
  return new Error(String(message));
}

/** The page the app was on, from the hash router's URL, so it works outside the router too. */
const currentRoute = () => window.location.hash.replace(/^#/, "") || "/";

/** Catches a render error below it and shows `fallback` instead of a blank window. */
export class ErrorBoundary extends Component<Props, State> {
  state: State = { error: null, componentStack: null };

  static getDerivedStateFromError(error: unknown): Partial<State> {
    return { error: toError(error) };
  }

  componentDidCatch(error: unknown, info: ErrorInfo) {
    this.setState({ componentStack: info.componentStack ?? null });
    recordUiError(`${this.props.scope} crashed`, error, currentRoute(), info.componentStack);
  }

  componentDidUpdate(prevProps: Props, prevState: State) {
    // Only an error that was already showing clears; one thrown during this same update stays.
    if (prevState.error && this.state.error && !Object.is(prevProps.resetKey, this.props.resetKey)) this.reset();
  }

  reset = () => this.setState({ error: null, componentStack: null });

  render() {
    const { error, componentStack } = this.state;
    return error ? this.props.fallback({ error, componentStack, reset: this.reset }) : this.props.children;
  }
}

/** What "Copy Details" puts on the clipboard: enough to file a useful bug report. */
export function crashReport(error: Error, componentStack: string | null, version: string | null, route: string) {
  const stack = error.stack?.includes(error.message) ? error.stack : [`${error.name}: ${error.message}`, error.stack].filter(Boolean).join("\n");
  // i18n-ignore: the report people paste into a bug report stays English, for the maintainers who read it.
  return [`Quayside ${version || "(unknown version)"}`, `Route: ${route}`, "", stack, ...(componentStack ? ["", `Component stack:${componentStack}`] : [])].join("\n");
}

function CopyDetails({ text, size }: { text: string; size?: "sm" }) {
  const t = useT();
  const [state, setState] = useState<"idle" | "copied" | "failed">("idle");
  return (
    <>
      <Button
        size={size}
        icon={state === "copied" ? Check : Copy}
        onPress={() =>
          navigator.clipboard.writeText(text).then(
            () => setState("copied"),
            () => setState("failed"),
          )
        }
      >
        {state === "copied" ? t("errorBoundary.copy.copied", "Copied") : state === "failed" ? t("errorBoundary.copy.failed", "Couldn't Copy") : t("errorBoundary.copy.button", "Copy Details")}
      </Button>
      <span className="visually-hidden" role="status">
        {state === "copied" ? t("errorBoundary.copy.status.copied", "Copied the details") : state === "failed" ? t("errorBoundary.copy.status.failed", "Couldn't copy the details") : ""}
      </span>
    </>
  );
}

function ErrorDetails({ error }: { error: Error }) {
  const t = useT();
  return (
    <details className="crash-details">
      <summary>{t("errorBoundary.details", "Error details")}</summary>
      <pre className="detail-block" translate="no">
        {error.message || error.name}
      </pre>
    </details>
  );
}

/** Shown in place of a page that crashed; the title bar, sidebar and status bar keep working. */
export function ViewCrash({ error, componentStack, reset }: FallbackProps) {
  const t = useT();
  const version = useAppVersion();
  const box = useRef<HTMLDivElement>(null);

  useEffect(() => {
    // Focus was inside the view that crashed, so hand it to the way out.
    if (!document.activeElement || document.activeElement === document.body) box.current?.querySelector<HTMLElement>("button")?.focus();
  }, []);

  return (
    <div className="page" ref={box}>
      <Banner
        tone="danger"
        icon={TriangleExclamationPoint}
        title={t("errorBoundary.view.title", "This view hit a problem")}
        actions={
          <>
            <Button
              size="sm"
              variant="primary"
              icon={RotateCw}
              onPress={() => {
                reset();
                requestAnimationFrame(() => document.getElementById("main")?.focus({ preventScroll: true }));
              }}
            >
              {t("errorBoundary.view.reload", "Reload View")}
            </Button>
            <CopyDetails size="sm" text={crashReport(error, componentStack, version, currentRoute())} />
          </>
        }
      >
        <p>{t("errorBoundary.view.body", "The rest of Quayside still works. Reload the view to try again, or copy the details for a bug report.")}</p>
        <ErrorDetails error={error} />
      </Banner>
    </div>
  );
}

/** Shown when the app itself can't render: a window you can still move and close, and a way back. */
export function AppCrash({ error, componentStack }: FallbackProps) {
  const t = useT();
  const version = useAppVersion();
  return (
    <div className="window">
      <BareTitleBar />
      <div className="window-body">
        <main className="page">
          <div role="alert">
            <EmptyState
              title={t("errorBoundary.app.title", "Quayside hit a problem")}
              actions={
                <>
                  <Button variant="primary" icon={RotateCw} autoFocus onPress={() => window.location.reload()}>
                    {t("errorBoundary.app.reload", "Reload Quayside")}
                  </Button>
                  <CopyDetails text={crashReport(error, componentStack, version, currentRoute())} />
                </>
              }
            >
              <p>{t("errorBoundary.app.body", "Reloading usually gets things going again. If it keeps happening, copy the details into a bug report.")}</p>
              <ErrorDetails error={error} />
            </EmptyState>
          </div>
        </main>
      </div>
    </div>
  );
}
