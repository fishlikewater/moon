import { expect, test } from "@playwright/test";
import { installApiMocks } from "./apiMocks";
import { FIXED_NOW, visualMatrix } from "./matrix";

test.describe.configure({ mode: "serial" });

for (const entry of visualMatrix()) {
  test(`${entry.page.name} / ${entry.theme} / ${entry.viewport.name}`, async ({
    page,
  }) => {
    await page.setViewportSize({
      width: entry.viewport.width,
      height: entry.viewport.height,
    });

    // 主题与时钟必须在页面脚本前注入：相对时间不随真实时间漂移。
    await page.addInitScript(
      ({ fixedNow, theme, storage }) => {
        const RealDate = Date;
        const FixedDate = new Proxy(RealDate, {
          construct(target, args) {
            return args.length === 0
              ? new target(fixedNow)
              : Reflect.construct(target, args);
          },
          get(target, property, receiver) {
            if (property === "now") {
              return () => fixedNow;
            }
            return Reflect.get(target, property, receiver);
          },
        });
        window.Date = FixedDate;
        try {
          window.localStorage.setItem("moon-theme", theme);
          for (const [key, value] of Object.entries(storage)) {
            window.localStorage.setItem(key, value);
          }
        } catch {
          // 隐私模式等场景下 localStorage 不可用时，仍按默认主题截图。
        }
      },
      {
        fixedNow: FIXED_NOW,
        theme: entry.theme,
        storage: entry.page.storage ?? {},
      },
    );

    const mocks = await installApiMocks(page);

    // 占位 WebSocket：页面进入「实时已连接」，不产生重连提示。
    await page.routeWebSocket(/\/ws(\?|$)/, (socket) => {
      socket.onMessage(() => {});
    });

    await page.goto(entry.path);

    await page
      .locator(entry.page.readySelector)
      .filter({ hasText: entry.page.readyText })
      .first()
      .waitFor({ state: "visible" });
    await page.evaluate(() => document.fonts.ready);
    // 等一次性布局落定；不使用长超时掩盖数据未就绪。
    await page.waitForTimeout(150);

    expect(mocks.unhandled).toEqual([]);
    await expect(page.locator("html")).toHaveAttribute("data-theme", entry.theme);

    await expect(page).toHaveScreenshot(entry.file, {
      animations: "disabled",
      caret: "hide",
      fullPage: false,
    });
  });
}
