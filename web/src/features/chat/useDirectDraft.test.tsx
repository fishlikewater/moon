// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import {
  directDraftKey,
  useDirectDraft,
  type DraftStorage,
} from "./useDirectDraft";

class MemoryStorage implements DraftStorage {
  private readonly values = new Map<string, string>();

  getItem(key: string): string | null {
    return this.values.get(key) ?? null;
  }

  setItem(key: string, value: string): void {
    this.values.set(key, value);
  }

  removeItem(key: string): void {
    this.values.delete(key);
  }
}

afterEach(() => {
  cleanup();
});

describe("useDirectDraft", () => {
  it("按房间恢复草稿，切换房间互不覆盖", () => {
    const storage = new MemoryStorage();
    storage.setItem(directDraftKey(20), "房间二十的旧草稿");

    const { result, rerender } = renderHook(
      ({ roomId }: { roomId: number }) => useDirectDraft(roomId, storage),
      { initialProps: { roomId: 20 } },
    );
    expect(result.current.draft).toBe("房间二十的旧草稿");

    act(() => result.current.setDraft("房间二十的新草稿"));
    expect(storage.getItem(directDraftKey(20))).toBe("房间二十的新草稿");

    rerender({ roomId: 21 });
    expect(result.current.draft).toBe("");
    act(() => result.current.setDraft("房间二十一"));
    expect(storage.getItem(directDraftKey(20))).toBe("房间二十的新草稿");
    expect(storage.getItem(directDraftKey(21))).toBe("房间二十一");

    rerender({ roomId: 20 });
    expect(result.current.draft).toBe("房间二十的新草稿");
  });

  it("清空草稿会删除对应存储键", () => {
    const storage = new MemoryStorage();
    const { result } = renderHook(() => useDirectDraft(20, storage));

    act(() => result.current.setDraft("待发送"));
    expect(storage.getItem(directDraftKey(20))).toBe("待发送");

    act(() => result.current.clearDraft());
    expect(result.current.draft).toBe("");
    expect(storage.getItem(directDraftKey(20))).toBeNull();
  });

  it("存储读写抛错时仍可输入与清空", () => {
    const storage: DraftStorage = {
      getItem: () => {
        throw new Error("storage disabled");
      },
      setItem: () => {
        throw new Error("quota exceeded");
      },
      removeItem: () => {
        throw new Error("storage disabled");
      },
    };

    const { result } = renderHook(() => useDirectDraft(20, storage));
    expect(result.current.draft).toBe("");

    act(() => result.current.setDraft("离线草稿"));
    expect(result.current.draft).toBe("离线草稿");

    act(() => result.current.clearDraft());
    expect(result.current.draft).toBe("");
  });
});
