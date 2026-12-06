import "@fontsource/ibm-plex-sans/latin-400.css";
import "@fontsource/ibm-plex-sans/latin-500.css";
import "@fontsource/ibm-plex-sans/latin-600.css";
import "@fontsource/ibm-plex-mono/latin-400.css";
import "@fontsource/ibm-plex-mono/latin-500.css";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { initTheme } from "./lib/theme";
import "./styles/tokens.css";
import "./styles/app.css";

initTheme();

// Dev-only UI self-test (src/dev/selftest.ts); the branch is removed from production bundles.
if (import.meta.env.DEV && import.meta.env.VITE_COCKPIT_SELFTEST) void import("./dev/selftest");

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
