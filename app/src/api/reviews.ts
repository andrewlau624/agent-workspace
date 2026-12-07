// Reviews. No backend yet: WS5 replaces these bodies with its Tauri commands and adds `mock/reviews.ts`.
import type { Review, ReviewEntry } from "../types/reviews";

export const reviewsApi = {
  list: async (): Promise<ReviewEntry[]> => [],
  get: async (_id: string): Promise<Review | null> => null,
};
