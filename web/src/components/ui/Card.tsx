import type { ReactNode } from "react";

export interface CardProps {
  title?: string;
  actions?: ReactNode;
  children: ReactNode;
  className?: string;
}

/** 设计系统卡片：复用 .card 容器，可选标题与操作区。 */
export function Card({ title, actions, children, className }: CardProps) {
  return (
    <section className={["card", className ?? ""].filter(Boolean).join(" ")}>
      {(title !== undefined || actions !== undefined) && (
        <div className="card-header">
          {title !== undefined && <h3 className="card-title">{title}</h3>}
          {actions !== undefined && (
            <div className="card-actions">{actions}</div>
          )}
        </div>
      )}
      {children}
    </section>
  );
}
