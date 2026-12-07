// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Message } from "@moon/shared";
import { MessageRail } from "./MessageRail";

afterEach(() => {
  cleanup();
});

function message(overrides: Partial<Message> = {}): Message {
  return {
    id: 1,
    roomId: 1,
    seq: 1,
    senderType: "agent",
    senderAgentId: 2,
    status: "final",
    kind: "reply",
    runId: null,
    content: "回复",
    taskId: null,
    createdAt: 1,
    ...overrides,
  };
}

function userMessage(id: number, content = `用户消息 ${id}`): Message {
  return message({
    id,
    seq: id,
    senderType: "user",
    senderAgentId: null,
    content,
  });
}

function fillers(count: number): Message[] {
  return Array.from({ length: count }, (_, index) =>
    message({ id: 1000 + index, seq: 1000 + index }),
  );
}

describe("MessageRail", () => {
  it("达到阈值时渲染用户消息刻度与摘要", () => {
    const onJump = vi.fn();
    render(
      <MessageRail
        messages={[...fillers(10), userMessage(1), userMessage(2)]}
        flashMessageId={null}
        onJump={onJump}
      />,
    );

    const rail = screen.getByRole("navigation", { name: "消息导航" });
    expect(rail.querySelectorAll(".message-rail-dot")).toHaveLength(2);
    const first = screen.getByRole("button", {
      name: "跳到消息：用户消息 1",
    });
    expect(first.getAttribute("title")).toBe("用户消息 1");

    fireEvent.click(first);
    expect(onJump).toHaveBeenCalledWith(1);
  });

  it("不足阈值或锚点不足两个时不渲染", () => {
    const { container } = render(
      <MessageRail
        messages={[...fillers(9), userMessage(1), userMessage(2)]}
        flashMessageId={null}
        onJump={() => {}}
      />,
    );
    expect(container.querySelector(".message-rail")).toBeNull();

    const single = render(
      <MessageRail
        messages={[...fillers(11), userMessage(1)]}
        flashMessageId={null}
        onJump={() => {}}
      />,
    );
    expect(single.container.querySelector(".message-rail")).toBeNull();
  });

  it("闪烁消息对应刻度高亮", () => {
    const { container } = render(
      <MessageRail
        messages={[...fillers(10), userMessage(1), userMessage(2)]}
        flashMessageId={2}
        onJump={() => {}}
      />,
    );

    const dots = container.querySelectorAll(".message-rail-dot");
    expect(dots[0]?.classList.contains("is-active")).toBe(false);
    expect(dots[1]?.classList.contains("is-active")).toBe(true);
  });
});
