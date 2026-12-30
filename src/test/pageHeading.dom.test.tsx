// @vitest-environment jsdom
// A page's heading shows its sidebar glyph by the page's key, so the glyph stays in every language (B16, docs/retrospectives/0.12.md).
import { cleanup, render } from "@testing-library/react";
import { BrainCircuit } from "lucide-react";
import { afterEach, describe, expect, it } from "vitest";
import { PageHeading } from "../components/PageHeading";
import { flatten, switchLanguage, t } from "../lib/i18n";

afterEach(async () => {
  cleanup();
  await switchLanguage("en");
});

/** Each heading's text, and the glyph in its tile. */
const shown = () =>
  [...document.querySelectorAll("h1.page-heading")].map((h) => [h.textContent, h.querySelector(".page-heading-icon svg")?.getAttribute("class")?.match(/\blucide-([a-z-]+)/)?.[1] ?? null]);

describe("a page's heading", () => {
  it("keeps its glyph in German, where the titles differ from English's", async () => {
    await switchLanguage("de", { load: () => Promise.resolve(flatten({ containers: { title: "Container" }, templates: { page: { title: "Vorlagen" } }, settings: { title: "Einstellungen" } })) });
    render(
      <>
        <PageHeading icon="containers">{t("containers.title", "Containers")}</PageHeading>
        <PageHeading icon="templates">{t("templates.page.title", "Templates")}</PageHeading>
        <PageHeading icon="settings">{t("settings.title", "Settings")}</PageHeading>
      </>,
    );
    expect(shown()).toEqual([
      ["Container", "boxes"],
      ["Vorlagen", "layout-template"],
      ["Einstellungen", "settings"],
    ]);
  });

  it("has the sidebar's glyphs for Kubernetes, Sandboxes and Extensions, takes one that loads with its page, and leaves out the tile when the page shows an icon of its own", () => {
    render(
      <>
        <PageHeading icon="kubernetes">Kubernetes</PageHeading>
        <PageHeading icon="sandboxes">Sandboxes</PageHeading>
        <PageHeading icon="extensions">Extensions</PageHeading>
        <PageHeading icon={BrainCircuit}>Models</PageHeading>
        <PageHeading icon={null}>Disk Usage</PageHeading>
      </>,
    );
    expect(shown()).toEqual([
      ["Kubernetes", "ship-wheel"],
      ["Sandboxes", "box"],
      ["Extensions", "puzzle"],
      ["Models", "brain-circuit"],
      ["Disk Usage", null],
    ]);
    expect(document.querySelectorAll(".page-heading-icon")).toHaveLength(4);
  });
});
