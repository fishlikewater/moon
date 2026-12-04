// @vitest-environment jsdom
import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ReadState } from "@moon/shared";
import { api } from "../api/client";
import { READ_STATE_DWELL_MS, useRoomReadState } from "./useRoomReadState";

vi.mock("../api/client", () => ({
  api: {
    rooms: {
      readState: vi.fn(),
      markRead: vi.fn(),
    },
  },
  errorMessage: (error: unknown) => String(error),
}));

const readState = vi.mocked(api.rooms.readState);
const markRead = vi.mocked(api.rooms.markRead);

const INITIAL: ReadState = {
  lastReadSeq: 0,
  lastReadMessageId: 0,
  unreadCount: 2,
};

const READ: ReadState = {
  lastReadSeq: 2,
  lastReadMessageId: 20,
  unreadCount: 0,
};

function createList(scrollTop = 600): HTMLDivElement {
  const list = document.createElement("div");
  Object.defineProperty(list, "scrollHeight", {
    configurable: true,
    value: 1000,
  });
  Object.defineProperty(list, "clientHeight", {
    configurable: true,
    value: 400,
  });
  list.scrollTop = scrollTop;
  return list;
}

let visibility: DocumentVisibilityState = "visible";
let focused = true;

async function flush(): Promise<void> {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
}

describe("useRoomReadState", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    visibility = "visible";
    focused = true;
    readState.mockReset().mockResolvedValue(INITIAL);
    markRead.mockReset().mockResolvedValue(READ);
    Object.defineProperty(document, "visibilityState", {
      configurable: true,
      get: () => visibility,
    });
    vi.spyOn(document, "hasFocus").mockImplementation(() => focused);
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it("前台 + 焦点 + 贴底持续 1 秒后推进读位", async () => {
    const list = createList();
    const listRef = { current: list };
    const onServerState = vi.fn();
    const onRead = vi.fn();
    renderHook(() =>
      useRoomReadState(1, {
        listRef,
        latestMessageId: 20,
        onServerState,
        onRead,
      }),
    );
    await flush();
    expect(readState).toHaveBeenCalledWith(1);
    expect(onServerState).toHaveBeenCalledWith(INITIAL);

    await act(async () => {
      vi.advanceTimersByTime(READ_STATE_DWELL_MS - 1);
    });
    expect(markRead).not.toHaveBeenCalled();

    await act(async () => {
      vi.advanceTimersByTime(1);
    });
    await flush();
    expect(markRead).toHaveBeenCalledWith(1, 20);
    expect(onRead).toHaveBeenCalledWith(READ);
  });

  it("未贴底不推进", async () => {
    const list = createList(0);
    renderHook(() =>
      useRoomReadState(1, {
        listRef: { current: list },
        latestMessageId: 20,
      }),
    );
    await flush();
    await act(async () => {
      vi.advanceTimersByTime(READ_STATE_DWELL_MS * 2);
    });
    expect(markRead).not.toHaveBeenCalled();
  });

  it("切后台或失焦不推进", async () => {
    const list = createList();
    const listRef = { current: list };
    const { rerender } = renderHook(() =>
      useRoomReadState(1, { listRef, latestMessageId: 20 }),
    );
    await flush();

    visibility = "hidden";
    document.dispatchEvent(new Event("visibilitychange"));
    await act(async () => {
      vi.advanceTimersByTime(READ_STATE_DWELL_MS * 2);
    });
    expect(markRead).not.toHaveBeenCalled();

    visibility = "visible";
    focused = false;
    window.dispatchEvent(new Event("blur"));
    rerender();
    await act(async () => {
      vi.advanceTimersByTime(READ_STATE_DWELL_MS * 2);
    });
    expect(markRead).not.toHaveBeenCalled();
  });

  it("计时期间上滚会取消推进", async () => {
    const list = createList();
    renderHook(() =>
      useRoomReadState(1, {
        listRef: { current: list },
        latestMessageId: 20,
      }),
    );
    await flush();

    await act(async () => {
      vi.advanceTimersByTime(400);
    });
    list.scrollTop = 0;
    list.dispatchEvent(new Event("scroll"));
    await act(async () => {
      vi.advanceTimersByTime(READ_STATE_DWELL_MS);
    });
    expect(markRead).not.toHaveBeenCalled();
  });

  it("悬停消息时不推进，移出后重新计时", async () => {
    const list = createList();
    renderHook(() =>
      useRoomReadState(1, {
        listRef: { current: list },
        latestMessageId: 20,
      }),
    );
    await flush();

    list.dispatchEvent(new Event("mouseenter"));
    await act(async () => {
      vi.advanceTimersByTime(READ_STATE_DWELL_MS * 2);
    });
    expect(markRead).not.toHaveBeenCalled();

    list.dispatchEvent(new Event("mouseleave"));
    await act(async () => {
      vi.advanceTimersByTime(READ_STATE_DWELL_MS);
    });
    await flush();
    expect(markRead).toHaveBeenCalledWith(1, 20);
  });

  it("重连后用服务端 unreadCount 重新初始化", async () => {
    const list = createList();
    const listRef = { current: list };
    const onServerState = vi.fn();
    const { rerender } = renderHook(
      ({ enabled }: { enabled: boolean }) =>
        useRoomReadState(1, {
          listRef,
          latestMessageId: 20,
          enabled,
          onServerState,
        }),
      { initialProps: { enabled: true } },
    );
    await flush();
    expect(onServerState).toHaveBeenLastCalledWith(INITIAL);

    // 断线期间服务端未读增加；重连后必须重新拉取并覆盖本地值。
    readState.mockResolvedValue({ ...INITIAL, unreadCount: 5 });
    rerender({ enabled: false });
    rerender({ enabled: true });
    await flush();
    expect(readState).toHaveBeenCalledTimes(2);
    expect(onServerState).toHaveBeenLastCalledWith({
      ...INITIAL,
      unreadCount: 5,
    });
  });

  it("没有可推进消息时不请求", async () => {
    const list = createList();
    renderHook(() =>
      useRoomReadState(1, { listRef: { current: list }, latestMessageId: null }),
    );
    await flush();
    await act(async () => {
      vi.advanceTimersByTime(READ_STATE_DWELL_MS * 2);
    });
    expect(markRead).not.toHaveBeenCalled();
    expect(readState).toHaveBeenCalledWith(1);
  });
});
