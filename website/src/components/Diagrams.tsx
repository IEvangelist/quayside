import { Check, ChevronDown, Download, Image as ImageIcon, Link as LinkIcon, Maximize2, Share2, X } from "lucide-react";
import { useEffect, useRef, useState, type RefObject } from "react";
import { createPortal } from "react-dom";
import { Button, Dialog, Header, Heading, Menu, MenuItem, MenuSection, MenuTrigger, Modal, ModalOverlay, Popover, Separator } from "react-aria-components";
import { saveFile, standaloneSvg, svgToPng } from "../diagram-export";
import { SITE } from "./PageActions";

interface Slot {
  id: string;
  el: HTMLElement;
}

interface Open {
  id: string;
  title: string;
  markup: string;
}

const figureOf = (id: string, root: ParentNode | null) => root?.querySelector<HTMLElement>(`#diagram-${CSS.escape(id)}`) ?? null;
const titleOf = (fig: HTMLElement) => fig.querySelector("svg.dg > title")?.textContent ?? "Diagram";

/** The diagram's own SVG, with its colors resolved and written into the file. */
function exportSvg(fig: HTMLElement) {
  const svg = fig.querySelector<SVGSVGElement>("svg.dg")!;
  const frame = fig.querySelector<HTMLElement>(".diagram-frame") ?? fig;
  return standaloneSvg(svg, getComputedStyle(frame).backgroundColor);
}

/** A copy for the viewer, without the ids the page's copy already uses. */
function viewerMarkup(fig: HTMLElement, title: string) {
  const svg = fig.querySelector<SVGSVGElement>("svg.dg")!.cloneNode(true) as SVGSVGElement;
  svg.querySelectorAll("[id]").forEach((el) => el.removeAttribute("id"));
  svg.removeAttribute("aria-labelledby");
  svg.removeAttribute("style");
  svg.setAttribute("aria-label", title);
  return svg.outerHTML;
}

/** Where a diagram's page lives, for its share link: `docs/<slug>` or `blog/<slug>`, and the site section it's in. */
export interface DiagramPage {
  path: string;
  section: string;
}

function ShareMenu({ id, page, root }: { id: string; page: DiagramPage; root: () => ParentNode | null }) {
  const [status, setStatus] = useState("");
  const [canShare, setCanShare] = useState(false);
  const [canCopyImage, setCanCopyImage] = useState(false);
  useEffect(() => {
    setCanShare("share" in navigator);
    setCanCopyImage(typeof ClipboardItem !== "undefined" && !!navigator.clipboard?.write);
  }, []);
  useEffect(() => {
    if (!status) return;
    const t = setTimeout(() => setStatus(""), 2400);
    return () => clearTimeout(t);
  }, [status]);

  const url = `${SITE}${page.path}#diagram-${id}`;
  const name = `quayside-${id}`;

  const onAction = async (key: React.Key) => {
    const fig = figureOf(id, root());
    if (!fig) return;
    const title = titleOf(fig);
    try {
      switch (key) {
        case "svg":
          return saveFile(new Blob([exportSvg(fig)], { type: "image/svg+xml" }), `${name}.svg`);
        case "png":
          return saveFile(await svgToPng(exportSvg(fig)), `${name}.png`);
        case "image":
          // Safari only keeps the user's click if the clipboard gets the promise, not the PNG.
          await navigator.clipboard.write([new ClipboardItem({ "image/png": svgToPng(exportSvg(fig)) })]);
          return setStatus("Image copied");
        case "link":
          await navigator.clipboard.writeText(url);
          return setStatus("Link copied");
        case "share":
          return await navigator.share({ title: `${title} · ${page.section}`, url }).catch(() => undefined);
      }
    } catch {
      setStatus(key === "image" ? "Couldn't copy the image. Download it instead." : key === "link" ? "Couldn't copy the link." : "Couldn't save the diagram.");
    }
  };

  return (
    <>
      <MenuTrigger>
        <Button className="button diagram-share" data-size="sm">
          <Share2 size={15} aria-hidden="true" />
          Share
          <ChevronDown size={14} aria-hidden="true" />
        </Button>
        <Popover className="page-menu-popover diagram-menu-popover" placement="bottom end" offset={6}>
          <Menu className="page-menu" onAction={(k) => void onAction(k)} aria-label="Share diagram">
            <MenuSection>
              <Header className="page-menu-head">Download</Header>
              <MenuItem id="svg" className="page-menu-item" textValue="Download SVG">
                <Download size={16} aria-hidden="true" />
                <span>
                  Download SVG
                  <small>Sharp at any size, in the theme you're reading</small>
                </span>
              </MenuItem>
              <MenuItem id="png" className="page-menu-item" textValue="Download PNG">
                <Download size={16} aria-hidden="true" />
                <span>
                  Download PNG
                  <small>An image for slides, chats and issues</small>
                </span>
              </MenuItem>
            </MenuSection>
            <Separator className="page-menu-sep" />
            <MenuSection>
              <Header className="page-menu-head">Share</Header>
              {canCopyImage ? (
                <MenuItem id="image" className="page-menu-item" textValue="Copy image">
                  <ImageIcon size={16} aria-hidden="true" />
                  <span>Copy image</span>
                </MenuItem>
              ) : null}
              <MenuItem id="link" className="page-menu-item" textValue="Copy link">
                <LinkIcon size={16} aria-hidden="true" />
                <span>Copy link</span>
              </MenuItem>
              {canShare ? (
                <MenuItem id="share" className="page-menu-item" textValue="Share">
                  <Share2 size={16} aria-hidden="true" />
                  <span>Share…</span>
                </MenuItem>
              ) : null}
            </MenuSection>
          </Menu>
        </Popover>
      </MenuTrigger>
      <span className="diagram-status" role="status">
        {status && !status.startsWith("Couldn't") ? <Check size={14} aria-hidden="true" /> : null}
        {status}
      </span>
    </>
  );
}

/**
 * Adds Enlarge and Share to every diagram in a page of rendered Markdown, and opens a diagram in a
 * larger view when it's clicked or enlarged.
 */
export function DiagramTools({ prose, page, html }: { prose: RefObject<HTMLElement | null>; page: DiagramPage; html: string }) {
  const [slots, setSlots] = useState<Slot[]>([]);
  const [open, setOpen] = useState<Open | null>(null);
  const root = () => prose.current;

  const enlarge = (id: string) => {
    const fig = figureOf(id, prose.current);
    if (!fig) return;
    const title = titleOf(fig);
    setOpen({ id, title, markup: viewerMarkup(fig, title) });
  };
  const enlargeRef = useRef(enlarge);
  enlargeRef.current = enlarge;

  useEffect(() => {
    const el = prose.current;
    if (!el) return;
    setSlots([...el.querySelectorAll<HTMLElement>(".diagram-actions[data-diagram]")].map((s) => ({ id: s.dataset.diagram!, el: s })));
    const onClick = (e: MouseEvent) => {
      const svg = (e.target as Element | null)?.closest?.(".diagram-frame svg.dg");
      const id = svg?.closest<HTMLElement>("figure.diagram")?.id.replace(/^diagram-/, "");
      if (id) enlargeRef.current(id);
    };
    el.addEventListener("click", onClick);
    return () => el.removeEventListener("click", onClick);
  }, [prose, html]);

  return (
    <>
      {slots.map(({ id, el }) =>
        createPortal(
          <>
            <button type="button" className="button diagram-enlarge" data-size="sm" onClick={() => enlarge(id)}>
              <Maximize2 size={15} aria-hidden="true" />
              Enlarge
            </button>
            <ShareMenu id={id} page={page} root={root} />
          </>,
          el,
          id,
        ),
      )}
      <ModalOverlay className="diagram-overlay" isOpen={!!open} onOpenChange={(o) => !o && setOpen(null)} isDismissable>
        <Modal className="diagram-modal">
          <Dialog className="diagram-dialog">
            {({ close }) =>
              open && (
                <>
                  <div className="diagram-dialog-head">
                    <Heading slot="title" className="diagram-dialog-title">
                      {open.title}
                    </Heading>
                    <div className="diagram-dialog-actions">
                      <ShareMenu id={open.id} page={page} root={root} />
                      <Button className="icon-button diagram-close" aria-label="Close diagram" onPress={close}>
                        <X size={20} aria-hidden="true" />
                      </Button>
                    </div>
                  </div>
                  <div className="diagram-view" dangerouslySetInnerHTML={{ __html: open.markup }} />
                </>
              )
            }
          </Dialog>
        </Modal>
      </ModalOverlay>
    </>
  );
}
