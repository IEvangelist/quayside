import { afterStartup } from "../components/afterStartup";

/**
 * React Aria's virtualizer for long tables and the measuring that goes with it, kept out of the
 * startup bundle: it loads the moment a table passes `VIRTUALIZE_PAST` rows, or once Quayside is idle
 * (docs/performance.md, "Long tables").
 */
export const virtualTable = afterStartup(() => import("./virtualTable"));
