// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { MessageAttachment } from "@moon/shared";
import { MessageAttachments } from "./attachments";

function attachment(overrides: Partial<MessageAttachment> = {}): MessageAttachment {
  return {
    id: 5,
    name: "图纸.png",
    mimeType: "image/png",
    size: 2048,
    createdAt: 1,
    ...overrides,
  };
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(window, "__MOON_API_TOKEN__");
  Reflect.deleteProperty(window, "__MOON_API_BASE__");
});

describe("MessageAttachments", () => {
  it("图片取数失败时退回下载链接", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(new Response("missing", { status: 404 })),
    );

    render(<MessageAttachments attachments={[attachment()]} />);

    const link = await screen.findByTitle("图纸.png");
    expect(link.getAttribute("download")).toBe("图纸.png");
    expect(screen.queryByRole("img", { name: "图纸.png" })).toBeNull();
    expect(fetch).toHaveBeenCalledWith(
      "/api/attachments/5",
      expect.objectContaining({ headers: expect.any(Headers) }),
    );
  });

  it("图片解码失败时回退下载链接", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(
        new Response(new Blob(["x"], { type: "image/png" }), { status: 200 }),
      ),
    );
    const originalCreate = URL.createObjectURL;
    const originalRevoke = URL.revokeObjectURL;
    Object.defineProperty(URL, "createObjectURL", {
      value: () => "blob:mock-image",
      configurable: true,
    });
    Object.defineProperty(URL, "revokeObjectURL", {
      value: () => {},
      configurable: true,
    });
    try {
      render(<MessageAttachments attachments={[attachment()]} />);

      const image = await screen.findByRole("img", { name: "图纸.png" });
      fireEvent.error(image);

      const link = await screen.findByTitle("图纸.png");
      expect(link.getAttribute("download")).toBe("图纸.png");
      expect(screen.queryByRole("img", { name: "图纸.png" })).toBeNull();
    } finally {
      for (const [key, original] of [
        ["createObjectURL", originalCreate],
        ["revokeObjectURL", originalRevoke],
      ] as const) {
        if (original === undefined) {
          Reflect.deleteProperty(URL, key);
        } else {
          Object.defineProperty(URL, key, {
            value: original,
            configurable: true,
          });
        }
      }
    }
  });

  it("非图片附件直接下载，失败时在行内提示", async () => {
    const fetchMock = vi.fn().mockRejectedValue(new Error("offline"));
    vi.stubGlobal("fetch", fetchMock);

    render(
      <MessageAttachments
        attachments={[attachment({ name: "报告.pdf", mimeType: "application/pdf" })]}
      />,
    );

    expect(fetchMock).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTitle("报告.pdf"));

    expect((await screen.findByRole("alert")).textContent).toBe(
      "下载失败，请重试",
    );
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });
});
