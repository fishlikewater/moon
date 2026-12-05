// @vitest-environment jsdom
import { useState } from "react";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MessageAttachment } from "@moon/shared";
import { AttachmentPreview } from "./AttachmentPreview";
import { MAX_TEXT_PREVIEW_CHARS } from "./attachmentPreviewModel";

function attachment(
  overrides: Partial<MessageAttachment> = {},
): MessageAttachment {
  return {
    id: 5,
    name: "图纸.png",
    mimeType: "image/png",
    size: 2048,
    createdAt: 1,
    ...overrides,
  };
}

function imageResponse(): Response {
  return new Response(new Blob(["x"], { type: "image/png" }), { status: 200 });
}

const createObjectURL = vi.fn(() => "blob:mock");
const revokeObjectURL = vi.fn();

function renderPreview(items: MessageAttachment[], index = 0) {
  const onIndexChange = vi.fn();
  const onClose = vi.fn();
  const view = render(
    <AttachmentPreview
      attachments={items}
      index={index}
      onIndexChange={onIndexChange}
      onClose={onClose}
    />,
  );
  return { ...view, onIndexChange, onClose };
}

function positionText(): string | null {
  return (
    document.querySelector(".attachment-preview-position")?.textContent ?? null
  );
}

function zoomText(): string | null | undefined {
  return document.querySelector(".attachment-preview-zoom-value")?.textContent;
}

beforeEach(() => {
  createObjectURL.mockClear();
  revokeObjectURL.mockClear();
  Object.assign(URL, { createObjectURL, revokeObjectURL });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(URL, "createObjectURL");
  Reflect.deleteProperty(URL, "revokeObjectURL");
  Reflect.deleteProperty(window, "__MOON_API_TOKEN__");
  Reflect.deleteProperty(window, "__MOON_API_BASE__");
});

describe("AttachmentPreview 图片", () => {
  it("按 25% 步进缩放、夹取上下限并重置", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(imageResponse()));

    renderPreview([attachment()]);
    await screen.findByRole("img", { name: "图纸.png" });
    expect(zoomText()).toBe("100%");
    expect(screen.queryByLabelText("上一个附件")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "放大" }));
    fireEvent.click(screen.getByRole("button", { name: "放大" }));
    expect(zoomText()).toBe("150%");

    const zoomOut = screen.getByRole("button", { name: "缩小" });
    for (let step = 0; step < 5; step += 1) {
      fireEvent.click(zoomOut);
    }
    expect(zoomText()).toBe("50%");
    expect(zoomOut.hasAttribute("disabled")).toBe(true);

    fireEvent.click(screen.getByRole("button", { name: "重置" }));
    expect(zoomText()).toBe("100%");
  });

  it("取数失败后重试成功并显示图片", async () => {
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(new Response("missing", { status: 404 }))
      .mockResolvedValueOnce(imageResponse());
    vi.stubGlobal("fetch", fetchMock);

    renderPreview([attachment()]);

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("预览加载失败");
    fireEvent.click(screen.getByRole("button", { name: "重试" }));

    await screen.findByRole("img", { name: "图纸.png" });
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });

  it("图片解码失败后重试重新请求", async () => {
    const fetchMock = vi
      .fn()
      .mockImplementation(async () => imageResponse());
    vi.stubGlobal("fetch", fetchMock);

    renderPreview([attachment()]);
    const image = await screen.findByRole("img", { name: "图纸.png" });
    fireEvent.error(image);

    await screen.findByRole("alert");
    fireEvent.click(screen.getByRole("button", { name: "重试" }));

    await screen.findByRole("img", { name: "图纸.png" });
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });
});

describe("AttachmentPreview 文本", () => {
  it("先显示载入胶囊，完成后显示预格式文本", async () => {
    let resolveFetch: ((value: Response) => void) | null = null;
    vi.stubGlobal(
      "fetch",
      vi.fn().mockImplementation(
        () =>
          new Promise<Response>((resolve) => {
            resolveFetch = resolve;
          }),
      ),
    );

    renderPreview([
      attachment({ name: "笔记.txt", mimeType: "text/plain" }),
    ]);

    expect(screen.getByRole("status").textContent).toContain("正在载入预览");

    act(() => {
      resolveFetch?.(new Response("第一行\n第二行", { status: 200 }));
    });

    const text = await screen.findByText(/第一行\s*第二行/);
    expect(text.tagName).toBe("PRE");
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("超过 200,000 字符时截断并提示", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(
        new Response("x".repeat(MAX_TEXT_PREVIEW_CHARS + 1), { status: 200 }),
      ),
    );

    renderPreview([
      attachment({ name: "大日志.txt", mimeType: "text/plain" }),
    ]);

    await screen.findByText("文件较大，预览已截断。");
    expect(
      document.querySelector(".attachment-preview-text")?.textContent,
    ).toHaveLength(MAX_TEXT_PREVIEW_CHARS);
  });

  it("失败后重试成功", async () => {
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(new Response("missing", { status: 404 }))
      .mockResolvedValueOnce(new Response("恢复了", { status: 200 }));
    vi.stubGlobal("fetch", fetchMock);

    renderPreview([
      attachment({ name: "笔记.txt", mimeType: "text/plain" }),
    ]);

    await screen.findByRole("alert");
    fireEvent.click(screen.getByRole("button", { name: "重试" }));

    await screen.findByText("恢复了");
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });
});

describe("AttachmentPreview PDF 与多附件", () => {
  it("PDF 使用鉴权后的对象地址渲染 iframe", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(imageResponse()));

    renderPreview([
      attachment({ name: "报告.pdf", mimeType: "application/pdf" }),
    ]);

    const frame = await screen.findByTitle("报告.pdf");
    expect(frame.tagName).toBe("IFRAME");
    expect(frame.getAttribute("src")).toBe("blob:mock");
  });

  it("按钮与左右键循环翻页并更新位置", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn().mockImplementation(async (url: string) => {
        if (url.endsWith("/10")) {
          return new Response("文本内容", { status: 200 });
        }
        return imageResponse();
      }),
    );

    const items = [
      attachment({ id: 5, name: "图纸.png", mimeType: "image/png" }),
      attachment({ id: 10, name: "笔记.txt", mimeType: "text/plain" }),
      attachment({ id: 11, name: "报告.pdf", mimeType: "application/pdf" }),
    ];

    function Harness() {
      const [index, setIndex] = useState(0);
      return (
        <AttachmentPreview
          attachments={items}
          index={index}
          onIndexChange={setIndex}
          onClose={() => {}}
        />
      );
    }

    render(<Harness />);
    await screen.findByRole("img", { name: "图纸.png" });
    expect(positionText()).toContain("第 1 / 共 3 个");

    fireEvent.click(screen.getByRole("button", { name: "下一个附件" }));
    await screen.findByText("文本内容");
    expect(positionText()).toContain("第 2 / 共 3 个");

    fireEvent.keyDown(window, { key: "ArrowRight" });
    await screen.findByTitle("报告.pdf");
    expect(positionText()).toContain("第 3 / 共 3 个");

    fireEvent.keyDown(window, { key: "ArrowRight" });
    await screen.findByRole("img", { name: "图纸.png" });
    expect(positionText()).toContain("第 1 / 共 3 个");

    fireEvent.click(screen.getByRole("button", { name: "上一个附件" }));
    await screen.findByTitle("报告.pdf");
    expect(positionText()).toContain("第 3 / 共 3 个");
  });

  it("未知类型提示不支持预览且不取数", () => {
    const fetchMock = vi.fn();
    vi.stubGlobal("fetch", fetchMock);

    renderPreview([attachment({ name: "包.zip", mimeType: "application/zip" })]);

    expect(
      screen.getByText("此类型暂不支持预览，请下载查看。").textContent,
    ).toBe("此类型暂不支持预览，请下载查看。");
    expect(fetchMock).not.toHaveBeenCalled();
  });
});
