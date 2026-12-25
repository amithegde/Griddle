import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vitest/config";

// The host's content security policy allows no inline script or data: URL.
export default defineConfig({
  plugins: [tailwindcss()],
  build: {
    assetsInlineLimit: 0,
    modulePreload: { polyfill: false },
  },
  // Vitest reads a stylesheet as empty unless it is named here.
  test: { css: { include: [/themes\.css/] } },
});
