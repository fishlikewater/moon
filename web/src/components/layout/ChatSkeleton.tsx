/**
 * 房间与直聊首次加载的骨架：三条左右交替气泡占位。
 *
 * 只呈现结构，不发起请求；动画在 `prefers-reduced-motion` 下由全局样式停用。
 */
export function ChatSkeleton() {
  return (
    <div className="skeleton-chat" role="status" aria-label="正在加载对话">
      <span className="visually-hidden">正在加载对话…</span>
      {[0, 1, 2].map((row) => (
        <span
          key={row}
          className={
            row % 2 === 0
              ? "skeleton-bubble is-left"
              : "skeleton-bubble is-right"
          }
          aria-hidden="true"
        />
      ))}
    </div>
  );
}
