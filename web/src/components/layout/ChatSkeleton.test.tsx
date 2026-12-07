import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ChatSkeleton } from "./ChatSkeleton";

function bubbleSides(html: string): string[] {
  return [...html.matchAll(/class="skeleton-bubble (is-(?:left|right))"/g)].map(
    (match) => match[1],
  );
}

describe("ChatSkeleton", () => {
  it("渲染三条左右交替气泡并暴露加载状态", () => {
    const html = renderToStaticMarkup(<ChatSkeleton />);

    expect(html).toContain('role="status"');
    expect(html).toContain('aria-label="正在加载对话"');
    expect(html).toContain("skeleton-chat");
    expect(bubbleSides(html)).toEqual(["is-left", "is-right", "is-left"]);
  });
});
