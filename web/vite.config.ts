import { defineConfig } from "vite";

// The host's content security policy allows no inline script or data: URL.
export default defineConfig({
  build: {
    assetsInlineLimit: 0,
    modulePreload: { polyfill: false },
  },
});
