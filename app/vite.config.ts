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
    // Rust build artifacts under src-tauri/target cannot be watched
    // (EBUSY on Windows) and crash the dev server during cargo builds.
    watch: { ignored: ["**/src-tauri/**"] },
  },
  envPrefix: ["VITE_", "TAURI_ENV_*"],
  build: {
    target: "es2022",
    outDir: "dist",
    emptyOutDir: true,
  },
});
