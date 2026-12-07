import "@fontsource/ibm-plex-sans/latin-400.css";
import "@fontsource/ibm-plex-sans/latin-500.css";
import "@fontsource/ibm-plex-sans/latin-600.css";
import "@fontsource/ibm-plex-mono/latin-400.css";
import "@fontsource/ibm-plex-mono/latin-500.css";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { initNative } from "./lib/native";
import { initTheme } from "./lib/theme";
import "./styles/tokens.css";
import "./styles/app.css";

initTheme();
initNative();

// Dev-only UI self-test (src/dev/selftest.ts); the branch is removed from production bundles.
if (import.meta.env.DEV && import.meta.env.VITE_COCKPIT_SELFTEST) {
  // A page that fails to load says so in the `tauri dev` output instead of leaving the test silent.
  const say = (line: string) => void import("@tauri-apps/api/core").then((t) => t.invoke("dev_log", { line: `SELFTEST page ${line}` }));
  window.addEventListener("error", (e) => say(`error ${e.message} ${e.filename}:${e.lineno}`));
  window.addEventListener("unhandledrejection", (e) => say(`rejection ${String(e.reason)}`));
  say("boot");
  void import("./dev/selftest").catch((e) => say(`selftest import failed ${String(e)}`));
}

// Memory-measurement driver (src/dev/memtest.ts): only in a build made with VITE_COCKPIT_MEMTEST=1.
if (import.meta.env.VITE_COCKPIT_MEMTEST) void import("./dev/memtest");

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
