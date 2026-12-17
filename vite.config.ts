import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  server: { port: 1420, strictPort: true, watch: { ignored: ["**/src-tauri/**", "**/proctor/**"] } },
  build: {
    target: "es2022",
    rollupOptions: { input: { workspace: "index.html", overlay: "overlay.html" } },
  },
  test: { environment: "node" },
});
