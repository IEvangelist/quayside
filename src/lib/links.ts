const LINK_ROUTE =
  /^\/(containers|images|apps|kubernetes|deploy|extensions|ai|explore|builds|volumes|networks|ports|devices|pods|storage|machines|sandboxes|models|tests|move|engines|security|settings|diagnostics|compatibility)(\?(tab|section|registry)=[a-z0-9-]{1,40})?$/;

/**
 * A page a quayside://open link may open (src-tauri/src/links.rs checks the same): a top-level
 * page, with at most a tab, Settings section or registry. Links come from any web page, so they
 * only ever navigate.
 */
export function isLinkRoute(route: string): boolean {
  return LINK_ROUTE.test(route);
}
