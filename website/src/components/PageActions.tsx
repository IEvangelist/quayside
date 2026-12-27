import { Bot, Check, ChevronDown, Copy, ExternalLink, FileText, Link as LinkIcon, Share2 } from "lucide-react";
import { useEffect, useState } from "react";
import { Button, Header, Menu, MenuItem, MenuSection, MenuTrigger, Popover, Separator } from "react-aria-components";
import { BASE } from "./ui";

export const SITE = "https://ievangelist.github.io/quayside/";

type Done = "page" | "link" | null;

/** Copy the page as Markdown, open it in an assistant, or share the link. */
export function PageActions({ slug, title }: { slug: string; title: string }) {
  const [done, setDone] = useState<Done>(null);
  const [canShare, setCanShare] = useState(false);
  useEffect(() => setCanShare(typeof navigator !== "undefined" && "share" in navigator), []);
  useEffect(() => {
    if (!done) return;
    const t = setTimeout(() => setDone(null), 1800);
    return () => clearTimeout(t);
  }, [done]);

  const pageUrl = `${SITE}docs/${slug}`;
  const mdPath = `${BASE}docs/${slug}.md`;
  const mdUrl = `${pageUrl}.md`;
  const ask = `Read ${mdUrl} so you can answer questions about it.`;

  const copyPage = async () => {
    try {
      const text = await (await fetch(mdPath)).text();
      await navigator.clipboard.writeText(text);
      setDone("page");
    } catch {
      window.open(mdPath, "_blank", "noopener");
    }
  };
  const copyLink = async () => {
    await navigator.clipboard.writeText(pageUrl);
    setDone("link");
  };
  const open = (url: string) => window.open(url, "_blank", "noopener");

  const onAction = (key: React.Key) => {
    switch (key) {
      case "view":
        return open(mdPath);
      case "chatgpt":
        return open(`https://chatgpt.com/?hints=search&q=${encodeURIComponent(ask)}`);
      case "claude":
        return open(`https://claude.ai/new?q=${encodeURIComponent(ask)}`);
      case "copilot":
        return open(`https://github.com/copilot?prompt=${encodeURIComponent(ask)}`);
      case "link":
        return void copyLink();
      case "share":
        return void navigator.share({ title: `${title} · Quayside docs`, url: pageUrl }).catch(() => undefined);
      case "x":
        return open(`https://x.com/intent/post?text=${encodeURIComponent(`${title} · Quayside docs`)}&url=${encodeURIComponent(pageUrl)}`);
      case "linkedin":
        return open(`https://www.linkedin.com/sharing/share-offsite/?url=${encodeURIComponent(pageUrl)}`);
      case "bluesky":
        return open(`https://bsky.app/intent/compose?text=${encodeURIComponent(`${title} · Quayside docs ${pageUrl}`)}`);
    }
  };

  return (
    <div className="page-actions">
      <button type="button" className="button page-copy" data-size="sm" onClick={() => void copyPage()}>
        {done === "page" ? <Check size={15} aria-hidden="true" /> : <Copy size={15} aria-hidden="true" />}
        {done === "page" ? "Copied" : "Copy page"}
      </button>
      <MenuTrigger>
        <Button className="button page-more" data-size="sm" aria-label="More page actions">
          <ChevronDown size={15} aria-hidden="true" />
        </Button>
        <Popover className="page-menu-popover" placement="bottom end" offset={6}>
          <Menu className="page-menu" onAction={onAction} aria-label="Page actions">
            <MenuSection>
              <Header className="page-menu-head">Markdown</Header>
              <MenuItem id="view" className="page-menu-item" textValue="View as Markdown">
                <FileText size={16} aria-hidden="true" />
                <span>
                  View as Markdown
                  <small>The page as plain text, for agents and editors</small>
                </span>
              </MenuItem>
              <MenuItem id="chatgpt" className="page-menu-item" textValue="Open in ChatGPT">
                <Bot size={16} aria-hidden="true" />
                <span>Open in ChatGPT</span>
                <ExternalLink className="page-menu-ext" size={13} aria-hidden="true" />
              </MenuItem>
              <MenuItem id="claude" className="page-menu-item" textValue="Open in Claude">
                <Bot size={16} aria-hidden="true" />
                <span>Open in Claude</span>
                <ExternalLink className="page-menu-ext" size={13} aria-hidden="true" />
              </MenuItem>
              <MenuItem id="copilot" className="page-menu-item" textValue="Open in GitHub Copilot">
                <Bot size={16} aria-hidden="true" />
                <span>Open in GitHub Copilot</span>
                <ExternalLink className="page-menu-ext" size={13} aria-hidden="true" />
              </MenuItem>
            </MenuSection>
            <Separator className="page-menu-sep" />
            <MenuSection>
              <Header className="page-menu-head">Share</Header>
              <MenuItem id="link" className="page-menu-item" textValue="Copy link">
                {done === "link" ? <Check size={16} aria-hidden="true" /> : <LinkIcon size={16} aria-hidden="true" />}
                <span>{done === "link" ? "Link copied" : "Copy link"}</span>
              </MenuItem>
              {canShare ? (
                <MenuItem id="share" className="page-menu-item" textValue="Share">
                  <Share2 size={16} aria-hidden="true" />
                  <span>Share…</span>
                </MenuItem>
              ) : null}
              <MenuItem id="x" className="page-menu-item" textValue="Share on X">
                <Share2 size={16} aria-hidden="true" />
                <span>Share on X</span>
                <ExternalLink className="page-menu-ext" size={13} aria-hidden="true" />
              </MenuItem>
              <MenuItem id="linkedin" className="page-menu-item" textValue="Share on LinkedIn">
                <Share2 size={16} aria-hidden="true" />
                <span>Share on LinkedIn</span>
                <ExternalLink className="page-menu-ext" size={13} aria-hidden="true" />
              </MenuItem>
              <MenuItem id="bluesky" className="page-menu-item" textValue="Share on Bluesky">
                <Share2 size={16} aria-hidden="true" />
                <span>Share on Bluesky</span>
                <ExternalLink className="page-menu-ext" size={13} aria-hidden="true" />
              </MenuItem>
            </MenuSection>
          </Menu>
        </Popover>
      </MenuTrigger>
      <span className="sr-only" role="status">
        {done === "page" ? "Page copied as Markdown" : done === "link" ? "Link copied" : ""}
      </span>
    </div>
  );
}
