import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { loadEnv } from "vite";
import { defineConfig } from "vitest/config";

const loopback = "127.0.0.1";
const devPort = 5173;
const devAuthority = `${loopback}:${devPort}`;
const devOrigin = `http://${devAuthority}`;

// The host's content security policy allows no inline script or data: URL.
export default defineConfig(({ mode }) => {
  const { GRIDDLE_DEV_HOST_PORT = "17345" } = loadEnv(mode, ".", "GRIDDLE_DEV_");
  const hostPort = Number(GRIDDLE_DEV_HOST_PORT);
  if (!Number.isInteger(hostPort) || hostPort < 1 || hostPort > 65_535 || hostPort === devPort) {
    throw new Error("GRIDDLE_DEV_HOST_PORT must be a valid port different from 5173");
  }
  const hostOrigin = `http://${loopback}:${hostPort}`;

  return {
    plugins: [react(), tailwindcss()],
    server: {
      host: loopback,
      port: devPort,
      strictPort: true,
      cors: false,
      proxy: {
        "^/v1(?:/|\\?|$)": {
          target: hostOrigin,
          changeOrigin: true,
          // Verify the incoming authority and origin before translating them for the host.
          bypass(request) {
            const { host, origin } = request.headers;
            if (host !== devAuthority || (origin !== undefined && origin !== devOrigin)) return false;
            if (origin === devOrigin) request.headers.origin = hostOrigin;
          },
        },
      },
    },
    preview: { proxy: {} },
    build: {
      assetsInlineLimit: 0,
      modulePreload: { polyfill: false },
    },
    // Vitest reads a stylesheet as empty unless it is named here.
    test: { css: { include: [/themes\.css/] } },
  };
});
