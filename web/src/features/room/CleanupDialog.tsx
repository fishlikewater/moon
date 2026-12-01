import type { RefObject } from "react";

export interface CleanupPreview {
  deleting: number;
  keeping: number;
  eligible: number;
  hidden: number;
}

export interface CleanupDialogProps {
  keepRecentInput: string;
  cleaning: boolean;
  preview: CleanupPreview;
  error: string | null;
  inputRef: RefObject<HTMLInputElement | null>;
  onKeepRecentChange: (value: string) => void;
  onClose: () => void;
  onSubmit: () => void;
}

/** 清理历史消息弹层；预览与提交由页面负责。 */
export function CleanupDialog({
  keepRecentInput,
  cleaning,
  preview,
  error,
  inputRef,
  onKeepRecentChange,
  onClose,
  onSubmit,
}: CleanupDialogProps) {
  return (
    <div className="modal-layer" role="presentation">
      <div
        className="modal-card clean-modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby="cleanup-title"
      >
        <header className="modal-head">
          <h2 id="cleanup-title">清理历史消息</h2>
          <button
            type="button"
            className="btn btn-ghost btn-sm"
            onClick={onClose}
            disabled={cleaning}
          >
            关闭
          </button>
        </header>
        <div className="clean-body">
          <label className="field">
            <span className="field-label">保留最近 N 条纯聊天消息</span>
            <input
              ref={inputRef}
              type="number"
              min={0}
              max={5000}
              step={1}
              value={keepRecentInput}
              onChange={(event) => onKeepRecentChange(event.target.value)}
              disabled={cleaning}
            />
          </label>
          <p className="clean-hint">
            0 表示清理全部聊天窗口历史。纯聊天消息会被删除；讨论、任务、委派记录本身保留，它们的旧消息会从聊天窗口隐藏。房间有运行中的任务、讨论或委派时无法清理。
          </p>
          <p className="clean-preview" aria-live="polite">
            预计清理 <strong>{preview.deleting}</strong> 条，保留{" "}
            <strong>{preview.keeping}</strong> 条（共 {preview.eligible}{" "}
            条纯聊天消息）
            {preview.hidden > 0
              ? `；另将隐藏 ${preview.hidden} 条讨论/任务/委派记录`
              : ""}
          </p>
          {error !== null && (
            <p className="banner error" role="alert">
              {error}
            </p>
          )}
        </div>
        <footer className="modal-actions">
          <button
            type="button"
            className="btn btn-secondary"
            onClick={onClose}
            disabled={cleaning}
          >
            取消
          </button>
          <button
            type="button"
            className="btn btn-danger"
            onClick={onSubmit}
            disabled={cleaning || (preview.deleting === 0 && preview.hidden === 0)}
          >
            {cleaning ? "清理中…" : "确认清理"}
          </button>
        </footer>
      </div>
    </div>
  );
}
