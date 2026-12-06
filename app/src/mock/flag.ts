// VITE_COCKPIT_MOCK=all, or running outside Tauri (`bun run dev:mock`): every call is
// served by src/mock. Inside the app nothing is mocked.
import { isTauri } from "@tauri-apps/api/core";

export type MockMode = "all" | "off";

export const MOCK_MODE: MockMode = !isTauri() || import.meta.env.VITE_COCKPIT_MOCK === "all" ? "all" : "off";
