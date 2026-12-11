import { defineConfig } from "vite";

// Tauri expects the dev server on a fixed port (see tauri.conf.json
// build.devUrl) and HMR over ws://localhost on that same port.
export default defineConfig({
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: "localhost",
    hmr: { protocol: "ws", host: "localhost", port: 1421 },
  },
  envPrefix: ["VITE_", "TAURI_ENV_*"],
  build: {
    target: "es2022",
    outDir: "dist",
    emptyOutDir: true,
  },
});
