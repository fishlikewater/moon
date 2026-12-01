import {
  Fragment,
  cloneElement,
  isValidElement,
  type ReactElement,
  type ReactNode,
} from "react";

export interface FieldProps {
  label: string;
  htmlFor: string;
  hint?: string;
  error?: string;
  children: ReactNode;
  className?: string;
}

/**
 * 表单字段：label + 控件 + hint/error。
 *
 * children 是单个元素时，自动注入 aria-describedby / aria-invalid；
 * Fragment 或多子节点保持原样，调用方需自行关联。
 */
export function Field({
  label,
  htmlFor,
  hint,
  error,
  children,
  className,
}: FieldProps) {
  const hintId = hint === undefined ? undefined : `${htmlFor}-hint`;
  const errorId = error === undefined ? undefined : `${htmlFor}-error`;
  const describedBy =
    [hintId, errorId].filter(Boolean).join(" ") || undefined;
  const control =
    isValidElement(children) && children.type !== Fragment
      ? cloneElement(children as ReactElement<Record<string, unknown>>, {
          "aria-describedby": describedBy,
          "aria-invalid": error === undefined ? undefined : true,
        })
      : children;

  return (
    <div className={["field", className ?? ""].filter(Boolean).join(" ")}>
      <label className="field-label" htmlFor={htmlFor}>
        {label}
      </label>
      {control}
      {hintId !== undefined && (
        <p className="field-hint" id={hintId}>
          {hint}
        </p>
      )}
      {errorId !== undefined && (
        <p className="field-error" id={errorId} role="alert">
          {error}
        </p>
      )}
    </div>
  );
}
