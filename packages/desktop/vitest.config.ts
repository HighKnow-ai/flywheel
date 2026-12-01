import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import { testTimeScale } from "./src/test/time-scale";

// https://vitest.dev/config/
export default defineConfig({
  plugins: [react()],
  // The `@/` import alias shadcn/ui's generated components use (ADR 0004); `vite.config.ts` declares the same.
  resolve: { alias: { "@": decodeURIComponent(new URL("./src", import.meta.url).pathname) } },
  // The flywheel root. The public repository has no workspace file, so Vite would allow only this
  // package there and refuse a test's `?raw` read of the core's source.
  server: { fs: { allow: [decodeURIComponent(new URL("../..", import.meta.url).pathname)] } },
  test: {
    environment: "jsdom",
    // The real-browser arm (`vitest.browser.config.ts`) owns these. They import `vitest/browser`,
    // which throws outside browser mode, and they measure layout, `color-mix()` resolution and
    // native button activation — none of which jsdom has.
    exclude: ["**/node_modules/**", "**/dist/**", "src/**/*.browser.test.tsx", "e2e/**/*.spec.ts"],
    setupFiles: ["./src/test/setup.ts"],
    globals: false,
    // Above the 5 s a Testing Library wait may take (src/test/setup.ts), so a slow wait fails as that wait,
    // naming what it waited for, rather than as an anonymous test timeout.
    // Times FLYWHEEL_TEST_TIME_SCALE, which only a runner that knows it is slow sets (src/test/time-scale.ts).
    testTimeout: 15000 * testTimeScale(),
  },
});
