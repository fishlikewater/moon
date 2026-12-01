import {
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
} from "react";

export interface TabItem {
  id: string;
  label: string;
  count?: number;
}

export interface TabsProps {
  items: readonly TabItem[];
  activeId: string;
  onChange: (id: string) => void;
  ariaLabel: string;
  children: ReactNode;
}

/**
 * 设计系统标签页：单一活动面板。
 *
 * 方向键/Home/End 切换并聚焦；只有活动标签引用已渲染的 panel。
 */
export function Tabs({
  items,
  activeId,
  onChange,
  ariaLabel,
  children,
}: TabsProps) {
  const active = items.find((item) => item.id === activeId) ?? items[0];
  if (active === undefined) {
    return null;
  }

  const onKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    const currentIndex = items.findIndex((item) => item.id === active.id);
    let nextIndex = currentIndex;
    switch (event.key) {
      case "ArrowRight":
        nextIndex = (currentIndex + 1) % items.length;
        break;
      case "ArrowLeft":
        nextIndex = (currentIndex - 1 + items.length) % items.length;
        break;
      case "Home":
        nextIndex = 0;
        break;
      case "End":
        nextIndex = items.length - 1;
        break;
      default:
        return;
    }

    event.preventDefault();
    const next = items[nextIndex];
    onChange(next.id);
    event.currentTarget
      .querySelectorAll<HTMLElement>('[role="tab"]')
      [nextIndex]?.focus();
  };

  return (
    <>
      <div
        className="tabs"
        role="tablist"
        aria-label={ariaLabel}
        onKeyDown={onKeyDown}
      >
        {items.map((item) => {
          const selected = item.id === active.id;
          return (
            <button
              key={item.id}
              id={item.id}
              type="button"
              role="tab"
              aria-selected={selected}
              aria-controls={selected ? `${item.id}-panel` : undefined}
              tabIndex={selected ? 0 : -1}
              className="tab"
              onClick={() => onChange(item.id)}
            >
              {item.label}
              {item.count !== undefined && (
                <span className="tab-count">{item.count}</span>
              )}
            </button>
          );
        })}
      </div>
      <div
        role="tabpanel"
        id={`${active.id}-panel`}
        aria-labelledby={active.id}
        className="tab-panel"
      >
        {children}
      </div>
    </>
  );
}
