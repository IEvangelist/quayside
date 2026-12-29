import { ChevronDown } from "lucide-react";
import { useId, useState, type ReactNode } from "react";
import { useLocation } from "react-router";
import { useT } from "../lib/i18n";
import { readJson, writeJson } from "../lib/storage";
import { Collapsible } from "./DetailFocus";
import { IconButton } from "./ui";

const STORAGE_KEY = "quayside.sections.v1";

function readCollapsed(): Record<string, boolean> {
  return readJson<Record<string, boolean>>(STORAGE_KEY, {});
}

/** Remembers sections per kind of page ("containers/*", "settings"), not per object. */
function scopeOf(pathname: string) {
  const parts = pathname.split("/").filter(Boolean);
  return parts.length > 1 ? `${parts[0]}/*` : (parts[0] ?? "home");
}

export function slug(text: string) {
  return text
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "");
}

/**
 * A content section whose header has a right-aligned chevron that folds the whole section away.
 * Clicking the title toggles it too. Folded state is remembered for that kind of page.
 */
export function Section({
  id,
  title,
  count,
  actions,
  children,
  className = "summary-section",
  headClassName = "summary-head",
  titleClassName = "stencil",
  titleId,
  elementId,
  defaultCollapsed = false,
}: {
  /** The section element's own id, for in-page navigation. */
  elementId?: string;
  id?: string;
  title: ReactNode;
  count?: ReactNode;
  actions?: ReactNode;
  children: ReactNode;
  className?: string;
  headClassName?: string;
  titleClassName?: string;
  titleId?: string;
  /** Start folded until the user opens it; their choice is remembered like any other. */
  defaultCollapsed?: boolean;
}) {
  const t = useT();
  const location = useLocation();
  const generated = useId();
  const headingId = titleId ?? `section-${generated}`;
  const bodyId = `${headingId}-body`;
  const key = `${scopeOf(location.pathname)}:${id ?? (typeof title === "string" ? slug(title) : headingId)}`;
  const [collapsed, setCollapsed] = useState(() => readCollapsed()[key] ?? defaultCollapsed);
  const label = typeof title === "string" ? title : null;

  const toggle = () =>
    setCollapsed((was) => {
      const next = !was;
      const all = readCollapsed();
      if (next === defaultCollapsed) delete all[key];
      else all[key] = next;
      writeJson(STORAGE_KEY, all);
      return next;
    });

  return (
    <section id={elementId} className={className} aria-labelledby={headingId} data-collapsed={collapsed || undefined}>
      <header
        className={`${headClassName} section-head`}
        onClick={(e) => {
          // The whole row is a mouse target; its own buttons and links keep their meaning.
          if (!(e.target as Element).closest("button, a, input, [role=switch], [role=menu]")) toggle();
        }}
      >
        {/* The chevron is the accessible control; the row is a larger mouse target for it. */}
        <h2 id={headingId} className={`${titleClassName} section-title`}>
          {title}
        </h2>
        {count != null && <span className="summary-count num">{count}</span>}
        <span className="toolbar-spacer" />
        {!collapsed && actions}
        <IconButton
          size="sm"
          icon={ChevronDown}
          label={label === null ? (collapsed ? t("section.expandSection", "Expand section") : t("section.collapseSection", "Collapse section")) : collapsed ? t("section.expandTitle", "Expand {{title}}", { title: label }) : t("section.collapseTitle", "Collapse {{title}}", { title: label })}
          tooltip={collapsed ? t("section.expand", "Expand") : t("section.collapse", "Collapse")}
          aria-expanded={!collapsed}
          aria-controls={bodyId}
          onPress={toggle}
        />
      </header>
      <div id={bodyId} className="section-body">
        <Collapsible collapsed={collapsed}>{children}</Collapsible>
      </div>
    </section>
  );
}
