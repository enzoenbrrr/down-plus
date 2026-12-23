import { defineConfig, type Plugin } from "vite";
import react from "@vitejs/plugin-react";

const host = process.env.TAURI_DEV_HOST;

/** Strips legacy .woff/.eot fallbacks from @flaticon/flaticon-uicons so WebView2 only bundles .woff2. */
function flaticonWoff2Only(): Plugin {
  return {
    name: "flaticon-woff2-only",
    enforce: "pre",
    transform(code, id) {
      if (id.replace(/\\/g, "/").includes("@flaticon/flaticon-uicons/css/")) {
        return {
          code: code.replace(
            /,url\([^)]+\.woff\)\s*format\("woff"\)(?:,url\([^)]+\.eot[^)]*\)\s*format\("embedded-opentype"\))?/g,
            ""
          ),
          map: null,
        };
      }
      return null;
    },
  };
}

export default defineConfig({
  plugins: [flaticonWoff2Only(), react()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      ignored: ["**/src-tauri/**"],
    },
  },
  build: {
    target: "esnext",
  },
});
