import type { Page } from "@playwright/test";
import { FIXTURES } from "./fixtures";

/** 未模拟请求列表；用例在截图前断言为空。 */
export interface ApiMockTracker {
  unhandled: string[];
}

/**
 * 用固定响应替换全部 `/api/**` 请求，让页面不依赖 Rust 后端。
 *
 * 未命中路径返回 404 并记录，避免页面静默落入某个空态却仍产出基线。
 */
export async function installApiMocks(page: Page): Promise<ApiMockTracker> {
  const unhandled: string[] = [];

  await page.route(
    (url) => url.pathname.startsWith("/api/"),
    async (route) => {
      const request = route.request();
      const url = new URL(request.url());
      const key = `${request.method()} ${url.pathname}`;
      const body = resolveMock(key, url.searchParams);

      if (body === undefined) {
        unhandled.push(`${key}${url.search}`);
        await route.fulfill({
          status: 404,
          contentType: "application/json",
          body: JSON.stringify({
            error: { code: "MOCK_MISS", message: `未模拟的接口：${key}` },
          }),
        });
        return;
      }

      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify(body),
      });
    },
  );

  return { unhandled };
}

function resolveMock(
  key: string,
  params: URLSearchParams,
): unknown | undefined {
  switch (key) {
    case "GET /api/rooms":
      return params.get("kind") === "direct"
        ? FIXTURES.directRooms
        : FIXTURES.groupRooms;
    case "GET /api/rooms/overview":
      return [];
    case "GET /api/inbox":
      return FIXTURES.inbox;
    case "GET /api/inbox/counts":
      return { needsYou: 0, running: 0, snoozed: 0, done: 0 };
    case "GET /api/onboarding/status":
      return {
        providers: FIXTURES.providers.length,
        agents: FIXTURES.agents.filter((agent) => agent.builtinRole === null)
          .length,
        rooms: FIXTURES.groupRooms.length,
        userMessages: 1,
        firstRoomId: FIXTURES.groupRooms[0]?.id ?? null,
      };
    case "GET /api/notifications":
      return {
        items: [],
        latestAt: Number(params.get("since") ?? 0),
      };
    case "GET /api/agents":
      return FIXTURES.agents;
    case "GET /api/api-providers":
      return FIXTURES.providers;
    case "GET /api/custom-harnesses":
      return [];
    case "GET /api/acp-registry":
      return FIXTURES.acpRegistry;
    case "GET /api/harnesses/capabilities":
      return FIXTURES.capabilities;
    case "GET /api/harnesses/binaries":
      return FIXTURES.binaries;
    case "GET /api/harnesses/zcode/models":
      return FIXTURES.zcodeModels;
    case "GET /api/harnesses/codex/models":
      return FIXTURES.codexModels;
    case "GET /api/settings":
      return { settings: FIXTURES.settings };
    case "GET /api/usage":
      return FIXTURES.usage;
    case "GET /api/usage/prices":
      return FIXTURES.prices;
    case "GET /api/remote/server":
      return FIXTURES.remoteServer;
    case "GET /api/remote/devices":
      return FIXTURES.remoteDevices;
    case "POST /api/ws-ticket":
      return { ticket: "visual-baseline-ticket" };
    case "GET /api/rooms/1/messages":
      return FIXTURES.messagesByRoom[1];
    case "GET /api/rooms/20/messages":
      return FIXTURES.messagesByRoom[20];
    case "GET /api/rooms/1/run-activities":
    case "GET /api/rooms/20/run-activities":
    case "GET /api/rooms/1/runs":
    case "GET /api/rooms/20/runs":
      return [];
    case "GET /api/runs/active":
      return [];
    case "GET /api/rooms/1/suggestion":
    case "GET /api/rooms/20/suggestion":
      return FIXTURES.suggestion;
    case "GET /api/rooms/1/queue":
      return FIXTURES.queue;
    case "GET /api/rooms/1/files":
      return FIXTURES.files;
    case "GET /api/rooms/1/context":
      return FIXTURES.contextPreview;
    case "GET /api/rooms/1/discussions/latest":
    case "GET /api/rooms/1/collaborations/latest":
      return null;
    case "GET /api/rooms/1/tasks":
      return FIXTURES.tasks;
    case "GET /api/rooms/1/orchestration":
      return FIXTURES.orchestration;
    case "GET /api/rooms/1/interactions":
    case "GET /api/rooms/20/interactions":
      return [];
    case "GET /api/rooms/1/read-state":
    case "GET /api/rooms/20/read-state":
    case "PATCH /api/rooms/1/read-state":
    case "PATCH /api/rooms/20/read-state":
      return { lastReadSeq: 0, lastReadMessageId: 0, unreadCount: 0 };
    default:
      return undefined;
  }
}
