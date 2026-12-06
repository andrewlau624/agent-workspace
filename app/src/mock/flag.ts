// ┌──────────────────────────────────────────────────────────────────────────┐
// │ THE ONE MOCK FLAG                                                        │
// │ VITE_COCKPIT_MOCK = all | unwired | off                                  │
// │   all      no backend at all: every call is served by src/mock (browser  │
// │            preview, screenshots). Forced when not running inside Tauri.  │
// │   unwired  default inside the app: core-backed calls hit Rust, everything│
// │            listed in app/WIRING.md is served by src/mock.                │
// │   off      phase 2: nothing is mocked; an unwired call throws loudly.    │
// └──────────────────────────────────────────────────────────────────────────┘
import { isTauri } from "@tauri-apps/api/core";

export type MockMode = "all" | "unwired" | "off";

function resolve(): MockMode {
  const raw = import.meta.env.VITE_COCKPIT_MOCK as string | undefined;
  if (!isTauri() || raw === "all") return "all";
  if (raw === "off") return "off";
  return "unwired";
}

export const MOCK_MODE: MockMode = resolve();
