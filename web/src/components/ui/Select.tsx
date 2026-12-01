import type { ComponentPropsWithRef } from "react";

export type SelectProps = ComponentPropsWithRef<"select">;

/** 设计系统下拉框：复用 .input 视觉，保留原生 select 属性与 ref。 */
export function Select({ className, ...props }: SelectProps) {
  return (
    <select
      className={["input", className ?? ""].filter(Boolean).join(" ")}
      {...props}
    />
  );
}
