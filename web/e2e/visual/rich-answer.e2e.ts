import { expect, test } from "@playwright/test";
import type { Message } from "@moon/shared";
import { installApiMocks } from "./apiMocks";
import { FIXTURES } from "./fixtures";
import { FIXED_NOW } from "./matrix";

const answer = JSON.stringify(
  {
    version: 1,
    blocks: [
      {
        type: "stat",
        items: [
          { label: "在线成员", value: "12", hint: "本周", tone: "positive" },
          { label: "待处理", value: "3", tone: "warning" },
        ],
      },
      {
        type: "chart",
        kind: "bar",
        title: "请求分布",
        unit: "次",
        items: [
          { label: "直聊", value: 42 },
          { label: "房间", value: 18 },
          { label: "运行详情", value: 7 },
        ],
      },
      {
        type: "checklist",
        title: "发布步骤",
        items: [
          { text: "构建 shared", done: true },
          { text: "运行 Web 全量测试" },
          { text: "核对 320px 布局" },
        ],
      },
      {
        type: "table",
        columns: ["名称", "数量", "状态"],
        rows: [
          ["指标卡", "2", "完成"],
          ["条形图", "3", "完成"],
          ["表格", "1", "完成"],
        ],
      },
    ],
  },
  null,
  2,
);

const richMessage: Message = {
  id: 9901,
  roomId: 1,
  seq: 901,
  senderType: "agent",
  senderAgentId: 2,
  status: "final",
  kind: "reply",
  runId: null,
  taskId: null,
  content: "```moon-answer\n" + answer + "\n```",
  createdAt: FIXED_NOW - 60_000,
};

test("320px 房间页富回答不横向溢出，表格内部滚动", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 800 });
  await installApiMocks(page);
  await page.route("**/api/rooms/1/messages", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify([
        ...FIXTURES.messagesByRoom[1],
        richMessage,
      ]),
    });
  });
  await page.routeWebSocket(/\/ws(\?|$)/, (socket) => {
    socket.onMessage(() => {});
  });

  await page.goto("/rooms/1");
  await page.locator(".room-page .message-list").waitFor({ state: "visible" });
  await page.locator(".rich-answer").waitFor({ state: "visible" });

  const layout = await page.evaluate(() => {
    const messageList = document.querySelector(".room-page .message-list");
    const richAnswer = document.querySelector(".rich-answer");
    const tableWrap = document.querySelector(".rich-answer-table-wrap");
    if (messageList === null || richAnswer === null || tableWrap === null) {
      throw new Error("富回答未渲染");
    }
    return {
      scrollWidth: document.documentElement.scrollWidth,
      innerWidth: window.innerWidth,
      richRight: richAnswer.getBoundingClientRect().right,
      listRight: messageList.getBoundingClientRect().right,
      tableScrollWidth: tableWrap.scrollWidth,
      tableClientWidth: tableWrap.clientWidth,
    };
  });

  expect(layout.scrollWidth).toBeLessThanOrEqual(layout.innerWidth);
  expect(layout.richRight).toBeLessThanOrEqual(layout.listRight + 1);
  expect(layout.tableScrollWidth).toBeGreaterThan(layout.tableClientWidth);
});
