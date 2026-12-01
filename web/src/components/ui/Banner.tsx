import type { ReactNode } from "react";
import { IconButton } from "./IconButton";

export type BannerTone = "info" | "success" | "warning" | "error";

export interface BannerProps {
  tone?: BannerTone;
  children: ReactNode;
  onDismiss?: () => void;
  dismissLabel?: string;
  action?: ReactNode;
  className?: string;
}

/** 设计系统提示条：复用 .banner 容器，按 tone 切换语义色。 */
export function Banner({
  tone = "info",
  children,
  onDismiss,
  dismissLabel = "关闭",
  action,
  className,
}: BannerProps) {
  return (
    <div
      className={["banner", `banner-${tone}`, className ?? ""]
        .filter(Boolean)
        .join(" ")}
      role={tone === "error" ? "alert" : "status"}
    >
      <span className="banner-content">{children}</span>
      {action !== undefined && <span className="banner-action">{action}</span>}
      {onDismiss !== undefined && (
        <span className="banner-dismiss">
          <IconButton label={dismissLabel} onClick={onDismiss}>
            ×
          </IconButton>
        </span>
      )}
    </div>
  );
}
