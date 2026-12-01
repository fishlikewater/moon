/**
 * 删除对话确认弹层：运行中禁用确认，删除进行中与失败原因都留在弹层内。
 *
 * 只负责展示；API 调用与跳转由页面持有。
 */
export function DirectDeleteDialog({
  agentName,
  runningCount,
  deleting,
  error,
  onCancel,
  onConfirm,
}: {
  agentName: string;
  runningCount: number;
  deleting: boolean;
  error: string | null;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const blocked = runningCount > 0;
  return (
    <div className="modal-layer">
      <div
        className="modal-card"
        role="dialog"
        aria-modal="true"
        aria-labelledby="direct-delete-title"
      >
        <header className="modal-head">
          <h2 id="direct-delete-title" className="card-title">
            删除对话
          </h2>
          <button
            type="button"
            className="btn btn-ghost btn-sm"
            aria-label="关闭删除对话框"
            onClick={onCancel}
            disabled={deleting}
          >
            关闭
          </button>
        </header>
        <p className="muted">
          删除与 {agentName}{" "}
          的对话后，消息、运行记录与会话都会删除，无法恢复；工作区文件保留。
        </p>
        {blocked && (
          <p className="field-hint">有运行中的回复，等待完成或停止后再删除。</p>
        )}
        {error !== null && (
          <p className="banner error" role="alert">
            {error}
          </p>
        )}
        <div className="modal-actions">
          <button
            type="button"
            className="btn btn-secondary"
            onClick={onCancel}
            disabled={deleting}
          >
            取消
          </button>
          <button
            type="button"
            className="btn btn-danger"
            onClick={onConfirm}
            disabled={deleting || blocked}
          >
            {deleting ? "删除中…" : "确认删除"}
          </button>
        </div>
      </div>
    </div>
  );
}
