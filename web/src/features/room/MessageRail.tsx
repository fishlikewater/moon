import type { Message } from "@moon/shared";
import { messageRailAnchors } from "./messageRailModel";

/**
 * 消息导航轨：右缘用户消息刻度，悬停显示摘要，点击交给页面定位。
 *
 * 滚动与闪烁高亮由 `jumpToMessage` 负责；本组件不持有请求或滚动状态。
 */
export function MessageRail({
  messages,
  flashMessageId,
  onJump,
}: {
  messages: readonly Message[];
  flashMessageId: number | null;
  onJump: (messageId: number) => void;
}) {
  const anchors = messageRailAnchors(messages);
  if (anchors.length === 0) {
    return null;
  }

  return (
    <nav className="message-rail" aria-label="消息导航">
      {anchors.map((anchor) => (
        <button
          key={anchor.id}
          type="button"
          className={
            anchor.id === flashMessageId
              ? "message-rail-dot is-active"
              : "message-rail-dot"
          }
          title={anchor.summary}
          aria-label={`跳到消息：${anchor.summary}`}
          onClick={() => {
            onJump(anchor.id);
          }}
        />
      ))}
    </nav>
  );
}
