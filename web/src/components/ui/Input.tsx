import type { ComponentPropsWithRef } from "react";

export type InputProps = ComponentPropsWithRef<"input">;

/** 设计系统输入框：复用 .input 视觉，保留原生 input 属性与 ref。 */
export function Input({ className, ...props }: InputProps) {
  return (
    <input
      className={["input", className ?? ""].filter(Boolean).join(" ")}
      {...props}
    />
  );
}
