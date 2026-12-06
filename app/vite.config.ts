import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Port is fixed because tauri.conf.json points devUrl at it.
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: { port: 1420, strictPort: true, watch: { ignored: ["**/src-tauri/**"] } },
  build: { target: "safari15", chunkSizeWarningLimit: 1600 },
});
