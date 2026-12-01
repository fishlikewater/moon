import type { ButtonHTMLAttributes } from "react";

export type ButtonVariant = "primary" | "secondary" | "ghost" | "danger";
export type ButtonSize = "md" | "sm";

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: ButtonVariant;
  size?: ButtonSize;
}

/** 设计系统按钮：复用 .btn 视觉，默认 type="button" 避免表单误提交。 */
export function Button({
  variant,
  size = "md",
  className,
  type = "button",
  ...props
}: ButtonProps) {
  const classes = [
    "btn",
    variant === undefined ? "" : `btn-${variant}`,
    size === "sm" ? "btn-sm" : "",
    className ?? "",
  ]
    .filter(Boolean)
    .join(" ");

  return <button type={type} className={classes} {...props} />;
}
