import type { ReactNode } from "react";
import { Button, type ButtonProps } from "./Button";

export interface IconButtonProps
  extends Omit<ButtonProps, "children" | "aria-label" | "title"> {
  label: string;
  children: ReactNode;
}

/** 图标按钮：label 同时作为可访问名称与原生 title。 */
export function IconButton({
  label,
  children,
  className,
  variant = "ghost",
  ...props
}: IconButtonProps) {
  const classes = ["btn-icon", className ?? ""].filter(Boolean).join(" ");

  return (
    <Button
      variant={variant}
      className={classes}
      aria-label={label}
      title={label}
      {...props}
    >
      {children}
    </Button>
  );
}
