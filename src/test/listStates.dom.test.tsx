// @vitest-environment jsdom
// NoResults and ListStates show each list's own whole messages (docs/specs/w5-i18n-sweep.md): what
// didn't match, what's loading and what couldn't be listed. A sentence built around a noun can't make
// its words agree with it in other languages, so neither builds one.
import { act, cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { EngineErrorPayload } from "../lib/api";
import { switchLanguage, T, t } from "../lib/i18n";
import { pseudo } from "../lib/pseudo";

const engine = { name: "Podman" as string | null };
vi.mock("../lib/engine", () => ({ useEngine: () => ({ activeInfo: engine.name == null ? undefined : { displayName: engine.name } }) }));

const { NoResults } = await import("../components/NoResults");
const { quipFor } = await import("../components/NoResultsArt");
const { ListStates } = await import("../components/ListStates");

afterEach(async () => {
  cleanup();
  engine.name = "Podman";
  await act(() => switchLanguage("en"));
});

/** A message as the pseudo-locale shows it, placeholders filled. */
const inPseudo = (english: string, values: Record<string, string> = {}) => pseudo(english).replace(/\{\{(\w+)\}\}/g, (_, name: string) => values[name]);

/** The volumes list's messages, as Resources gives them. */
function VolumesList(props: { isPending?: boolean; error?: EngineErrorPayload | null; failed?: null; total?: number; shown?: number; query?: string; onClearFilters?: () => void }) {
  const query = props.query ?? "";
  return (
    <ListStates
      what="volumes"
      loading={t("resources.volumes.loading", "Loading volumes")}
      failed={
        props.failed === null
          ? null
          : (name) => t("resources.volumes.failed", { named: "Couldn't list volumes from {{engine}}", other: "Couldn't list volumes from the engine" }, { select: name ? "named" : "other", engine: name ?? "" })
      }
      fact={query ? <T id="resources.volumes.noResults.query" message="No volumes match “{{query}}”." values={{ query: <span className="no-results-query">{query}</span> }} /> : t("resources.volumes.noResults.filters", "No volumes match these filters.")}
      isPending={props.isPending ?? false}
      error={props.error ?? null}
      refetch={() => {}}
      isRefetching={false}
      total={props.total ?? 2}
      shown={props.shown ?? 2}
      onClearFilters={props.onClearFilters ?? (() => {})}
      query={query}
      empty={<p>Empty</p>}
    >
      <p>Rows</p>
    </ListStates>
  );
}

const failure: EngineErrorPayload = { code: "notReady", message: "The engine didn't answer.", detail: null };

describe("NoResults", () => {
  it("shows the caller's fact, and what wasn't found only picks the quip", async () => {
    render(<NoResults what="widgets" query="redis" fact="Nothing called redis is here." />);
    const status = await screen.findByRole("status");
    expect(within(status).getByText(quipFor("widgets:redis"))).toBeTruthy();
    expect(within(status).getByText("Nothing called redis is here.")).toBeTruthy();
    expect(status.textContent).not.toMatch(/widgets/);
  });

  it("keeps the quip's line when the language changes, and shows both in it", async () => {
    const fact = <T id="containers.noResults.query" message="No containers match “{{query}}”." values={{ query: <span className="no-results-query">redis</span> }} />;
    const { rerender } = render(<NoResults what="containers" query="redis" fact={fact} />);
    await screen.findByRole("status");
    const english = quipFor("containers:redis");
    await act(() => switchLanguage("pseudo"));
    rerender(<NoResults what="containers" query="redis" fact={fact} />);
    const status = screen.getByRole("status");
    expect(within(status).getByText(quipFor("containers:redis"))).toBeTruthy();
    expect(quipFor("containers:redis")).toBe(pseudo(english));
    expect(status.querySelector(".no-results-fact")!.textContent).toBe(inPseudo("No containers match “{{query}}”.", { query: "redis" }));
    expect(status.querySelector(".no-results-query")!.textContent).toBe("redis");
  });
});

describe("ListStates", () => {
  it("says what's loading in the list's own words", () => {
    render(<VolumesList isPending />);
    expect(screen.getByRole("status", { name: "Loading volumes" })).toBeTruthy();
  });

  it("names the engine that couldn't list it, or says the engine when there's no name", () => {
    const { unmount } = render(<VolumesList error={failure} />);
    expect(within(screen.getByRole("alert")).getByText("Couldn't list volumes from Podman")).toBeTruthy();
    unmount();
    engine.name = null;
    render(<VolumesList error={failure} />);
    expect(within(screen.getByRole("alert")).getByText("Couldn't list volumes from the engine")).toBeTruthy();
  });

  it("titles the banner with the error itself for a list that reads its own errors", () => {
    render(<VolumesList error={failure} failed={null} />);
    expect(within(screen.getByRole("alert")).getAllByText("The engine didn't answer.")).toHaveLength(2);
  });

  it("says what didn't match, and Clear Filters clears them", async () => {
    const onClearFilters = vi.fn();
    render(<VolumesList shown={0} query="pg" onClearFilters={onClearFilters} />);
    const status = await screen.findByRole("status");
    expect(status.querySelector(".no-results-fact")!.textContent).toBe("No volumes match “pg”.");
    await userEvent.click(within(status).getByRole("button", { name: "Clear Filters" }));
    expect(onClearFilters).toHaveBeenCalledOnce();
  });

  it("follows the language, the engine's name inside the message", async () => {
    await act(() => switchLanguage("pseudo"));
    const { unmount } = render(<VolumesList error={failure} />);
    expect(within(screen.getByRole("alert")).getByText(inPseudo("Couldn't list volumes from {{engine}}", { engine: "Podman" }))).toBeTruthy();
    unmount();
    render(<VolumesList shown={0} />);
    expect((await screen.findByRole("status")).querySelector(".no-results-fact")!.textContent).toBe(inPseudo("No volumes match these filters."));
  });
});
