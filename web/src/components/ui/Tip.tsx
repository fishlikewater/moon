import {
  cloneElement,
  useId,
  useState,
  type ReactElement,
} from "react";

export interface TipProps {
  label: string;
  children: ReactElement<{ "aria-describedby"?: string }>;
  placement?: "top" | "bottom";
}

/**
 * 轻量 tooltip：hover/focus 打开，blur/mouseleave/Escape 关闭。
 *
 * 定位跟随锚点上方/下方；不引入 floating-ui，复杂碰撞场景由调用方
 * 选择 placement 或改用其他呈现。
 */
export function Tip({ label, children, placement = "top" }: TipProps) {
  const tooltipId = useId();
  const [open, setOpen] = useState(false);
  const trigger = cloneElement(children, {
    "aria-describedby": open ? tooltipId : undefined,
  });

  return (
    <span
      className="tip-anchor"
      onMouseEnter={() => setOpen(true)}
      onMouseLeave={() => setOpen(false)}
      onFocus={() => setOpen(true)}
      onBlur={() => setOpen(false)}
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.stopPropagation();
          setOpen(false);
        }
      }}
    >
      {trigger}
      {open && (
        <span
          role="tooltip"
          id={tooltipId}
          className={`tip-bubble tip-${placement}`}
        >
          {label}
        </span>
      )}
    </span>
  );
}
