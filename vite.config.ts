import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [
    react(),
    {
      // The pinned client accepts any URL at runtime. Constrain its layout
      // spawn to Vite's bundled same-origin worker in the shipped artifact.
      // Fail closed on a package change instead of relaxing check-csp-blob.
      name: "maru-graph-layout-worker",
      apply: "build",
      enforce: "pre",
      transform(source, id) {
        if (!id.endsWith("/@staix/vault-mem-ui/src/graph/layout/client.ts")) return;
        const spawn = "new Worker(url, o)";
        if (source.split(spawn).length !== 2) this.error("Review the updated graph worker binding.");
        return 'import LayoutWorker from "/src/lib/graph/layout.worker.ts?worker";\n' +
          source.replace(spawn, "new LayoutWorker(o)");
      },
    },
  ],
  clearScreen: false,
  server: {
    port: 5307,
    strictPort: true,
    host: "127.0.0.1",
    // Cargo locks executing build scripts on Windows. Watching those generated
    // binaries raises EBUSY and terminates Vite during native dev or E2E.
    watch: {
      ignored: ["**/src-tauri/target/**", "**/.context/**"],
    },
  },
  envPrefix: ["VITE_", "TAURI_"],
});
