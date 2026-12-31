import { listen } from "@tauri-apps/api/event";
import { useQuery } from "@tanstack/react-query";
import { TriangleExclamationPoint } from "lucide-react";
import { useEffect, useRef, useState, type RefObject } from "react";
import { useNavigate } from "react-router";
import { useActivity, type Tone } from "../../lib/activity";
import type { EngineErrorPayload } from "../../lib/api";
import { useActiveKind } from "../../lib/engine";
import { t, useT } from "../../lib/i18n";
import { bindListener } from "../../lib/listen";
import {
  qextApi,
  QEXT_KEY,
  type Frame,
  type FrameContext,
  type QuaysideExtension,
} from "../../lib/quaysideExtensions";
import { callError, currentTheme, isPageMessage, QEXT_RELOAD, type FrameTheme } from "../../lib/quaysideExtensionsHost";
import { Banner } from "../ui";

/**
 * An extension's page in a frame, and the window's side of its `postMessage` calls
 * (src-tauri/src/extensions/quayside/sdk.js). `hello` and `ready` are answered here; every other
 * call goes to the backend with the origin it came from, which checks that origin and the
 * permission the method needs, and records the call.
 */

/** Calls the window carries out itself once the backend allowed them. */
function after(method: string, result: unknown, ext: QuaysideExtension, act: { notify: (tone: Tone, title: string, body: string) => void; navigate: (to: string) => void }) {
  const r = (result ?? {}) as { title?: string; body?: string | null; tone?: string; route?: string };
  if (method === "notify" && r.title) {
    const tone: Tone = r.tone === "danger" || r.tone === "warn" || r.tone === "ok" ? r.tone : "info";
    const name = ext.manifest.name;
    // Says whose it is, so a page can't pass itself off as Quayside.
    act.notify(
      tone,
      r.title,
      r.body ? t("extensionFrame.notify.withBody", "{{body}} · From the {{name}} extension", { body: r.body, name }) : t("extensionFrame.notify.from", "From the {{name}} extension", { name }),
    );
  } else if (method === "navigate" && r.route) {
    act.navigate(r.route);
  }
}

/** Watches the window's theme, calling back with each change. */
function useThemeChanges(onChange: (theme: FrameTheme) => void, enabled: boolean) {
  const callback = useRef(onChange);
  callback.current = onChange;
  useEffect(() => {
    if (!enabled) return;
    let last = JSON.stringify(currentTheme());
    const check = () => {
      const theme = currentTheme();
      const text = JSON.stringify(theme);
      if (text !== last) {
        last = text;
        callback.current(theme);
      }
    };
    const observer = new MutationObserver(check);
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme", "data-palette", "data-accent", "data-reach", "style"] });
    const scheme = typeof matchMedia === "function" ? matchMedia("(prefers-color-scheme: dark)") : null;
    scheme?.addEventListener("change", check);
    return () => {
      observer.disconnect();
      scheme?.removeEventListener("change", check);
    };
  }, [enabled]);
}

/** Answers a frame's calls, and tells it when the theme or where it shows changes. Returns how to send it an event. */
export function useFrameBridge(frame: RefObject<HTMLIFrameElement | null>, ext: QuaysideExtension | undefined, target: Frame | undefined, context: FrameContext, onReady?: () => void) {
  const navigate = useNavigate();
  const { notify } = useActivity();
  const engine = useActiveKind();
  const state = useRef({ context, onReady, engine });
  state.current = { context, onReady, engine };

  const post = (event: string, data: unknown) => {
    const win = frame.current?.contentWindow;
    if (win && target) win.postMessage({ quayside: "qx-event", event, data }, target.origin);
  };

  useEffect(() => {
    if (!ext || !target) return;
    const id = ext.manifest.id;
    const onMessage = (event: MessageEvent) => {
      const win = frame.current?.contentWindow;
      if (!win || event.source !== win || !isPageMessage(event.data)) return;
      const m = event.data;
      // Replies go only to the extension's origin: a page the frame wandered to never reads them.
      const reply = (body: object) => win.postMessage({ quayside: "qx-reply", id: m.id, ...body }, target.origin);
      if (m.method === "ready") {
        state.current.onReady?.();
        return;
      }
      if (m.method === "hello") {
        reply({ result: { context: state.current.context, theme: currentTheme() } });
        return;
      }
      qextApi.call(state.current.engine ?? null, id, event.origin, m.method, m.params ?? {}).then(
        (result) => {
          after(m.method, result, ext, {
            notify: (tone, title, body) => notify({ tone, title, description: body }, tone === "danger" ? "failure" : "info"),
            navigate,
          });
          reply({ result: result ?? null });
        },
        (e) => reply({ error: callError(e) }),
      );
    };
    window.addEventListener("message", onMessage);
    return () => window.removeEventListener("message", onMessage);
  }, [ext, target, frame, navigate, notify]);

  const contextText = JSON.stringify(context);
  const sent = useRef(contextText);
  useEffect(() => {
    if (sent.current === contextText) return;
    sent.current = contextText;
    post("context", JSON.parse(contextText));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [contextText]);

  useThemeChanges((theme) => post("theme", theme), !!target);
  return post;
}

/** Bumps when a dev folder's files change, so its frames load them again. */
function useReloads(id: string) {
  const [nonce, setNonce] = useState(0);
  useEffect(() => bindListener(listen<string>(QEXT_RELOAD, ({ payload }) => payload === id && setNonce((n) => n + 1)), QEXT_RELOAD), [id]);
  return nonce;
}

/** Where a page or tab's frame loads from: asked once per extension version. */
export function useFrameTarget(ext: QuaysideExtension | undefined, page: string | null, tab: string | null) {
  return useQuery({
    queryKey: [...QEXT_KEY, "frame", ext?.manifest.id, page, tab, ext?.updatedMs],
    queryFn: () => qextApi.frame(ext!.manifest.id, page, tab),
    enabled: !!ext?.enabled,
    staleTime: Infinity,
    retry: false,
  });
}

/** Chromium doesn't match :focus on a frame whose page has focus, so the frame is marked here. */
function useFocusMark(frame: RefObject<HTMLIFrameElement | null>) {
  useEffect(() => {
    const mark = () => window.setTimeout(() => frame.current?.toggleAttribute("data-focused", document.activeElement === frame.current), 0);
    window.addEventListener("blur", mark);
    window.addEventListener("focus", mark);
    document.addEventListener("focusin", mark);
    return () => {
      window.removeEventListener("blur", mark);
      window.removeEventListener("focus", mark);
      document.removeEventListener("focusin", mark);
    };
  }, [frame]);
}

/** One of an extension's pages or tabs, shown. */
export function ExtensionFrame({ ext, page = null, tab = null, context, title }: { ext: QuaysideExtension; page?: string | null; tab?: string | null; context: FrameContext; title: string }) {
  const t = useT();
  const frame = useRef<HTMLIFrameElement>(null);
  const target = useFrameTarget(ext, page, tab);
  const nonce = useReloads(ext.manifest.id);
  const [loaded, setLoaded] = useState(false);
  useFrameBridge(frame, ext, target.data, context);
  useFocusMark(frame);
  useEffect(() => setLoaded(false), [nonce, target.data?.url]);

  if (target.error) {
    return (
      <Banner tone="danger" icon={TriangleExclamationPoint} title={t("extensionFrame.openFailed", "Couldn't open {{name}}", { name: ext.manifest.name })}>
        {(target.error as unknown as EngineErrorPayload).message}
      </Banner>
    );
  }
  return (
    <div className="qext-frame-wrap" data-loaded={loaded || undefined}>
      {!loaded && <span className="qext-frame-loading skeleton" aria-hidden="true" />}
      {target.data && (
        <iframe
          key={nonce}
          ref={frame}
          className="extension-frame qext-frame"
          title={title}
          src={target.data.url}
          sandbox="allow-scripts allow-same-origin allow-forms allow-downloads"
          allow="clipboard-write"
          referrerPolicy="no-referrer"
          onLoad={() => setLoaded(true)}
        />
      )}
    </div>
  );
}

/** An extension's tab on a container's, image's or app's page. Loaded with the tab, so pages without one pay nothing. */
export default function ExtensionTab({ ext, tab, context, title }: { ext: QuaysideExtension; tab: string; context: FrameContext; title: string }) {
  return <ExtensionFrame ext={ext} tab={tab} context={context} title={title} />;
}

/** An extension's hidden page, for its tools and palette commands. */
export function ServiceFrame({
  ext,
  onReady,
  onPost,
  onFailed,
}: {
  ext: QuaysideExtension;
  onReady: () => void;
  onPost: (post: (event: string, data: unknown) => void) => void;
  onFailed: (message: string) => void;
}) {
  const t = useT();
  const frame = useRef<HTMLIFrameElement>(null);
  const target = useFrameTarget(ext, null, null);
  const nonce = useReloads(ext.manifest.id);
  const post = useFrameBridge(frame, ext, target.data, { kind: "service" }, onReady);
  const handed = useRef(onPost);
  handed.current = onPost;
  useEffect(() => handed.current(post));
  useEffect(() => {
    if (target.error) onFailed((target.error as unknown as EngineErrorPayload).message);
  }, [target.error, onFailed]);
  if (!target.data) return null;
  return (
    <iframe
      key={nonce}
      ref={frame}
      className="qext-service"
      title={t("extensionFrame.service.title", "{{name}}, running in the background", { name: ext.manifest.name })}
      src={target.data.url}
      sandbox="allow-scripts allow-same-origin allow-forms"
      referrerPolicy="no-referrer"
      tabIndex={-1}
      aria-hidden="true"
    />
  );
}
