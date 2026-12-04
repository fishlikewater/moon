import type { ReactNode } from "react";

export interface InboxSectionProps {
  title: string;
  count: number;
  expanded: boolean;
  empty: string;
  onToggle: () => void;
  children: ReactNode;
}

/** 收件箱分区：标题行可折叠，计数始终显示。 */
export function InboxSection({
  title,
  count,
  expanded,
  empty,
  onToggle,
  children,
}: InboxSectionProps) {
  return (
    <section className="inbox-section" aria-label={title}>
      <button
        type="button"
        className="inbox-section-head"
        aria-expanded={expanded}
        onClick={onToggle}
      >
        <span className="inbox-section-caret" aria-hidden="true">
          {expanded ? "▾" : "▸"}
        </span>
        <span className="inbox-section-title">{title}</span>
        <span className="inbox-section-count">{count}</span>
      </button>
      {expanded &&
        (count === 0 ? (
          <p className="inbox-empty">{empty}</p>
        ) : (
          <div className="inbox-rows">{children}</div>
        ))}
    </section>
  );
}
