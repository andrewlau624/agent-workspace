import type { Topic } from "../types";

/** Whether a change to the tables `changed` concerns a query that reads `topics` (every table when undefined). */
export const reads = (topics: readonly Topic[] | undefined, changed: readonly string[]): boolean =>
  topics === undefined || changed.some((t) => (topics as readonly string[]).includes(t));
