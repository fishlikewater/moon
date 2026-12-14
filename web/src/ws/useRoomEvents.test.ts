// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { RoomEvent } from "@moon/shared";
import { api } from "../api/client";
import {
  isDuplicateFrame,
  isResyncRequiredFrame,
  isRoomEvent,
  isRoomEventFrame,
  roomSocketPath,
  shouldResyncOnFrame,
  useRoomEvents,
} from "./useRoomEvents";

/** 只记录 URL 的 WebSocket 替身；由用例决定何时触发事件。 */
class FakeWebSocket {
  static instances: FakeWebSocket[] = [];
  onopen: ((event: Event) => void) | null = null;
  onmessage: ((event: MessageEvent) => void) | null = null;
  onerror: ((event: Event) => void) | null = null;
  onclose: ((event: CloseEvent) => void) | null = null;

  constructor(readonly url: string) {
    FakeWebSocket.instances.push(this);
  }

  close(): void {}
}

/**
 * 契约守卫必须覆盖 shared 中全部 RoomEvent 类型。
 *
 * 用 `Record<RoomEvent["type"], true>` 而不是手写数组：shared 新增事件变体时
 * tsc 会因缺少键直接失败，守卫白名单漏项不会等到线上才发现。
 */
const EVENT_TYPE_COVERAGE: Record<RoomEvent["type"], true> = {
  run_started: true,
  message_started: true,
  message_delta: true,
  message_final: true,
  message_deleted: true,
  message_reactions_changed: true,
  interaction_requested: true,
  interaction_resolved: true,
  state_changed: true,
  run_activity: true,
  run_report: true,
  history_cleared: true,
  suggestion_updated: true,
};

const EVENT_TYPES = Object.keys(EVENT_TYPE_COVERAGE) as RoomEvent["type"][];

describe("isRoomEvent", () => {
  it("接受 shared 契约中的全部事件类型", () => {
    for (const type of EVENT_TYPES) {
      expect(isRoomEvent({ type }), type).toBe(true);
    }
  });

  it("拒绝未知类型与非对象值", () => {
    expect(isRoomEvent({ type: "unknown_event" })).toBe(false);
    expect(isRoomEvent({})).toBe(false);
    expect(isRoomEvent(null)).toBe(false);
    expect(isRoomEvent("run_started")).toBe(false);
  });

  it("拒绝已合并进 state_changed 的旧事件名", () => {
    expect(isRoomEvent({ type: "task_changed" })).toBe(false);
    expect(isRoomEvent({ type: "discussion_changed" })).toBe(false);
    expect(isRoomEvent({ type: "collaboration_changed" })).toBe(false);
  });
});

describe("isRoomEventFrame", () => {
  it("接受带安全整数 epoch/seq 的领域事件", () => {
    expect(
      isRoomEventFrame({ type: "message_delta", epoch: 11, seq: 1 }),
    ).toBe(true);
    expect(isRoomEventFrame({ type: "history_cleared", epoch: 0, seq: 0 })).toBe(
      true,
    );
  });

  it("拒绝缺少 epoch/seq 或取值非安全整数的帧", () => {
    expect(isRoomEventFrame({ type: "message_delta", seq: 1 })).toBe(false);
    expect(isRoomEventFrame({ type: "message_delta", epoch: 1 })).toBe(false);
    expect(
      isRoomEventFrame({ type: "message_delta", epoch: 1, seq: "1" }),
    ).toBe(false);
    expect(
      isRoomEventFrame({ type: "message_delta", epoch: 1, seq: 1.5 }),
    ).toBe(false);
    expect(
      isRoomEventFrame({ type: "message_delta", epoch: 1, seq: -1 }),
    ).toBe(false);
    expect(
      isRoomEventFrame({
        type: "message_delta",
        epoch: Number.MAX_SAFE_INTEGER + 1,
        seq: 1,
      }),
    ).toBe(false);
    expect(
      isRoomEventFrame({ type: "unknown_event", epoch: 1, seq: 1 }),
    ).toBe(false);
  });
});

describe("isResyncRequiredFrame", () => {
  it("只接受带合法 roomId 的重同步信号", () => {
    expect(isResyncRequiredFrame({ type: "resync_required", roomId: 3 })).toBe(
      true,
    );
    expect(isResyncRequiredFrame({ type: "resync_required" })).toBe(false);
    expect(
      isResyncRequiredFrame({ type: "resync_required", roomId: "3" }),
    ).toBe(false);
    expect(isResyncRequiredFrame({ type: "message_delta", roomId: 3 })).toBe(
      false,
    );
    expect(isResyncRequiredFrame(null)).toBe(false);
  });
});

describe("roomSocketPath", () => {
  it("首次连接不带水位", () => {
    expect(roomSocketPath(7, null)).toBe("/ws?roomId=7");
  });

  it("已知水位时同时带上 epoch 与 seq", () => {
    expect(roomSocketPath(7, { epoch: 99, seq: 0 })).toBe(
      "/ws?roomId=7&afterEpoch=99&afterSeq=0",
    );
    expect(roomSocketPath(7, { epoch: 99, seq: 42 })).toBe(
      "/ws?roomId=7&afterEpoch=99&afterSeq=42",
    );
  });

  it("有票据时追加编码后的 ticket 参数", () => {
    expect(roomSocketPath(7, null, "t1")).toBe("/ws?roomId=7&ticket=t1");
    expect(roomSocketPath(7, { epoch: 1, seq: 2 }, "a b")).toBe(
      "/ws?roomId=7&afterEpoch=1&afterSeq=2&ticket=a%20b",
    );
  });
});

describe("useRoomEvents", () => {
  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    FakeWebSocket.instances = [];
  });

  it("取票失败不建连，退避后取票成功并以票据建连一次", async () => {
    vi.useFakeTimers();
    vi.stubGlobal("WebSocket", FakeWebSocket);
    const wsTicket = vi
      .spyOn(api.access, "wsTicket")
      .mockRejectedValueOnce(new Error("取票失败"))
      .mockResolvedValueOnce({ ticket: "t1" });

    renderHook(() => useRoomEvents(1, () => {}));
    await act(async () => {});

    expect(wsTicket).toHaveBeenCalledTimes(1);
    expect(FakeWebSocket.instances).toHaveLength(0);

    // 既有退避：首次重连延迟 500ms。
    await act(async () => {
      vi.advanceTimersByTime(500);
    });
    await act(async () => {});

    expect(wsTicket).toHaveBeenCalledTimes(2);
    expect(FakeWebSocket.instances).toHaveLength(1);
    expect(FakeWebSocket.instances[0].url).toContain("roomId=1");
    expect(FakeWebSocket.instances[0].url).toContain("ticket=t1");
  });
});

describe("shouldResyncOnFrame", () => {
  it("无水位时不做判定", () => {
    expect(shouldResyncOnFrame({ epoch: 1, seq: 1 }, null)).toBe(false);
  });

  it("epoch 不同说明服务端进程已更换", () => {
    expect(shouldResyncOnFrame({ epoch: 2, seq: 9 }, { epoch: 1, seq: 9 })).toBe(
      true,
    );
  });

  it("epoch 相同继续按 seq 判断", () => {
    expect(shouldResyncOnFrame({ epoch: 1, seq: 10 }, { epoch: 1, seq: 9 })).toBe(
      false,
    );
  });
});

describe("isDuplicateFrame", () => {
  it("无水位时不视为重复", () => {
    expect(isDuplicateFrame({ epoch: 1, seq: 1 }, null)).toBe(false);
  });

  it("同一 epoch 内不超过水位的帧视为重复", () => {
    expect(isDuplicateFrame({ epoch: 1, seq: 9 }, { epoch: 1, seq: 9 })).toBe(
      true,
    );
    expect(isDuplicateFrame({ epoch: 1, seq: 8 }, { epoch: 1, seq: 9 })).toBe(
      true,
    );
    expect(isDuplicateFrame({ epoch: 1, seq: 10 }, { epoch: 1, seq: 9 })).toBe(
      false,
    );
  });

  it("epoch 不同不属于重复，交由重同步判定", () => {
    expect(isDuplicateFrame({ epoch: 2, seq: 9 }, { epoch: 1, seq: 9 })).toBe(
      false,
    );
  });
});
