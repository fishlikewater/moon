// @vitest-environment jsdom
import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  downloadAuthorized,
  useAuthorizedObjectUrl,
  useAuthorizedText,
} from "./useAuthorizedResource";

vi.mock("../api/client", () => {
  class ApiError extends Error {
    readonly code: string;
    readonly status: number;

    constructor(status: number, code: string, message: string) {
      super(message);
      this.name = "ApiError";
      this.code = code;
      this.status = status;
    }
  }
  return { ApiError, fetchAuthorized: vi.fn() };
});

import { fetchAuthorized } from "../api/client";

const fetchMock = vi.mocked(fetchAuthorized);
const createObjectURL = vi.fn();
const revokeObjectURL = vi.fn();

function blobResponse(status = 200): Response {
  return new Response("asset", { status, headers: { "content-type": "image/png" } });
}

beforeEach(() => {
  fetchMock.mockReset();
  createObjectURL.mockReset();
  revokeObjectURL.mockReset();
  Object.assign(URL, { createObjectURL, revokeObjectURL });
});

afterEach(() => {
  Reflect.deleteProperty(URL, "createObjectURL");
  Reflect.deleteProperty(URL, "revokeObjectURL");
  vi.restoreAllMocks();
});

describe("useAuthorizedObjectUrl", () => {
  it("成功时按给定地址取数一次并返回对象地址", async () => {
    createObjectURL.mockReturnValue("blob:one");
    fetchMock.mockImplementation(async () => blobResponse());

    const { result } = renderHook(() =>
      useAuthorizedObjectUrl("/api/attachments/1"),
    );

    expect(result.current.loading).toBe(true);
    await waitFor(() => expect(result.current.url).toBe("blob:one"));
    expect(result.current.failed).toBe(false);
    expect(result.current.loading).toBe(false);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(fetchMock).toHaveBeenCalledWith("/api/attachments/1");
  });

  it("取数失败或返回 401 时 failed 为真且没有地址", async () => {
    fetchMock.mockResolvedValue(blobResponse(401));

    const unauthorized = renderHook(() =>
      useAuthorizedObjectUrl("/api/attachments/2"),
    );
    await waitFor(() => expect(unauthorized.result.current.failed).toBe(true));
    expect(unauthorized.result.current.url).toBeNull();
    expect(unauthorized.result.current.loading).toBe(false);

    fetchMock.mockRejectedValueOnce(new Error("网络错误"));
    const offline = renderHook(() => useAuthorizedObjectUrl("/api/attachments/3"));
    await waitFor(() => expect(offline.result.current.failed).toBe(true));
    expect(offline.result.current.url).toBeNull();
  });

  it("retry 重新请求并清除失败状态", async () => {
    createObjectURL.mockReturnValue("blob:retry");
    fetchMock
      .mockRejectedValueOnce(new Error("offline"))
      .mockResolvedValueOnce(blobResponse());

    const { result } = renderHook(() =>
      useAuthorizedObjectUrl("/api/attachments/4"),
    );

    await waitFor(() => expect(result.current.failed).toBe(true));
    act(() => {
      result.current.retry();
    });
    await waitFor(() => expect(result.current.url).toBe("blob:retry"));
    expect(result.current.failed).toBe(false);
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });

  it("地址变化与卸载时撤销旧对象地址", async () => {
    createObjectURL
      .mockReturnValueOnce("blob:one")
      .mockReturnValueOnce("blob:two");
    fetchMock.mockImplementation(async () => blobResponse());

    const { result, rerender, unmount } = renderHook(
      ({ url }: { url: string }) => useAuthorizedObjectUrl(url),
      { initialProps: { url: "/api/attachments/10" } },
    );

    await waitFor(() => expect(result.current.url).toBe("blob:one"));

    rerender({ url: "/api/attachments/11" });
    await waitFor(() => expect(result.current.url).toBe("blob:two"));
    expect(revokeObjectURL).toHaveBeenCalledTimes(1);
    expect(revokeObjectURL).toHaveBeenCalledWith("blob:one");

    unmount();
    expect(revokeObjectURL).toHaveBeenCalledTimes(2);
    expect(revokeObjectURL).toHaveBeenLastCalledWith("blob:two");
  });

  it("按预期 MIME 重设对象地址类型", async () => {
    createObjectURL.mockReturnValue("blob:typed");
    fetchMock.mockImplementation(
      async () =>
        new Response("asset", {
          status: 200,
          headers: { "content-type": "application/octet-stream" },
        }),
    );

    const { result } = renderHook(() =>
      useAuthorizedObjectUrl(
        "/api/rooms/1/runs/77/outputs/download?path=a.pdf",
        "application/pdf",
      ),
    );

    await waitFor(() => expect(result.current.url).toBe("blob:typed"));
    const blob = createObjectURL.mock.calls[0]?.[0] as Blob;
    expect(blob.type).toBe("application/pdf");
  });

  it("未指定预期 MIME 时保留响应类型", async () => {
    createObjectURL.mockReturnValue("blob:plain");
    fetchMock.mockImplementation(async () => blobResponse());

    const { result } = renderHook(() =>
      useAuthorizedObjectUrl("/api/attachments/12"),
    );

    await waitFor(() => expect(result.current.url).toBe("blob:plain"));
    const blob = createObjectURL.mock.calls[0]?.[0] as Blob;
    expect(blob.type).toBe("image/png");
  });
});

describe("useAuthorizedText", () => {
  it("成功时返回文本并结束载入", async () => {
    fetchMock.mockResolvedValue(
      new Response("第一行\n第二行", { status: 200 }),
    );

    const { result } = renderHook(() =>
      useAuthorizedText("/api/attachments/5"),
    );

    expect(result.current.loading).toBe(true);
    await waitFor(() => expect(result.current.text).toBe("第一行\n第二行"));
    expect(result.current.failed).toBe(false);
    expect(result.current.loading).toBe(false);
    expect(fetchMock).toHaveBeenCalledWith("/api/attachments/5");
  });

  it("非 2xx 时 failed 为真且没有文本", async () => {
    fetchMock.mockResolvedValue(new Response("missing", { status: 404 }));

    const { result } = renderHook(() =>
      useAuthorizedText("/api/attachments/6"),
    );

    await waitFor(() => expect(result.current.failed).toBe(true));
    expect(result.current.text).toBeNull();
    expect(result.current.loading).toBe(false);
  });

  it("retry 重新请求并返回文本", async () => {
    fetchMock
      .mockRejectedValueOnce(new Error("offline"))
      .mockResolvedValueOnce(new Response("恢复了", { status: 200 }));

    const { result } = renderHook(() =>
      useAuthorizedText("/api/attachments/7"),
    );

    await waitFor(() => expect(result.current.failed).toBe(true));
    act(() => {
      result.current.retry();
    });
    await waitFor(() => expect(result.current.text).toBe("恢复了"));
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });
});

describe("downloadAuthorized", () => {
  it("带指定文件名触发下载并在之后撤销对象地址", async () => {
    createObjectURL.mockReturnValue("blob:download");
    fetchMock.mockImplementation(async () => blobResponse());

    const click = vi
      .spyOn(HTMLAnchorElement.prototype, "click")
      .mockImplementation(() => {});
    const realCreateElement = document.createElement.bind(document);
    let anchor: HTMLAnchorElement | null = null;
    const createElement = vi
      .spyOn(document, "createElement")
      .mockImplementation(((tagName: string) => {
        const element = realCreateElement(tagName);
        if (tagName === "a") {
          anchor = element as HTMLAnchorElement;
        }
        return element;
      }) as typeof document.createElement);

    await downloadAuthorized("/api/attachments/3", "报告.pdf");

    expect(fetchMock).toHaveBeenCalledWith("/api/attachments/3");
    expect(click).toHaveBeenCalledTimes(1);
    const captured = anchor as unknown as HTMLAnchorElement | null;
    expect(captured).not.toBeNull();
    expect(captured?.download).toBe("报告.pdf");
    expect(captured?.href).toContain("blob:download");
    expect(captured?.isConnected).toBe(false);
    expect(revokeObjectURL).toHaveBeenCalledWith("blob:download");

    createElement.mockRestore();
  });
});
