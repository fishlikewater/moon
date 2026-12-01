import { defineConfig } from "@playwright/test";

/**
 * 视觉基线只在显式 `test:visual` 下运行：默认 Vitest、构建与 CI 都不启动浏览器。
 *
 * Windows 优先用系统 Edge，避免下载浏览器；其他平台使用 Playwright Chromium
 *（需先 `npx playwright install chromium`）。可用 MOON_VISUAL_CHANNEL 覆盖。
 */
const browserChannel =
  process.env.MOON_VISUAL_CHANNEL ??
  (process.platform === "win32" ? "msedge" : undefined);

export default defineConfig({
  testDir: "./e2e/visual",
  testMatch: "**/*.e2e.ts",
  outputDir: "./test-results/visual",
  snapshotPathTemplate: "{testDir}/baseline/{arg}{ext}",
  fullyParallel: false,
  workers: 1,
  timeout: 30_000,
  expect: { timeout: 10_000 },
  reporter: [["list"]],
  use: {
    baseURL: "http://127.0.0.1:5173",
    ...(browserChannel === undefined ? {} : { channel: browserChannel }),
    locale: "zh-CN",
    timezoneId: "Asia/Shanghai",
    reducedMotion: "reduce",
    trace: "off",
    video: "off",
    screenshot: "off",
  },
  webServer: {
    command: "npm run dev -- --host 127.0.0.1 --strictPort",
    url: "http://127.0.0.1:5173",
    reuseExistingServer: true,
    timeout: 120_000,
    stdout: "ignore",
    stderr: "pipe",
  },
});
