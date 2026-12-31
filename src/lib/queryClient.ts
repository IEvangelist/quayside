import { QueryClient } from "@tanstack/react-query";
import { queryDefaults } from "./queryDefaults";

/**
 * The window's one query cache. Components reach it through `useQueryClient()`; code that runs
 * outside React, such as the Dockerfile editor's completion, reads the lists the app already holds
 * from here instead of asking the engine again.
 */
export const queryClient = new QueryClient({ defaultOptions: { queries: queryDefaults } });
