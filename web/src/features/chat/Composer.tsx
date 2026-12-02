import {
  useRef,
  type ChangeEvent,
  type ClipboardEvent,
  type DragEvent,
  type FormEvent,
  type KeyboardEvent,
  type RefObject,
} from "react";
import type { RoomSuggestion } from "@moon/shared";
import { formatFileSize } from "../../components/attachmentView";
import { composerKeyAction } from "../../components/composerKeys";
import { SuggestedPromptChip } from "../../components/SuggestedPromptChip";
import { ArrowUpIcon, PaperclipIcon, StopIcon } from "./icons";

export interface PendingAttachment {
  key: string;
  file: File;
  previewUrl: string | null;
}

export interface ComposerProps {
  agentName: string;
  draft: string;
  onChange: (event: ChangeEvent<HTMLTextAreaElement>) => void;
  onKeyDown: (event: KeyboardEvent<HTMLTextAreaElement>) => void;
  onPaste: (event: ClipboardEvent<HTMLTextAreaElement>) => void;
  onSubmit: (event: FormEvent<HTMLFormElement>) => void;
  onDrop: (event: DragEvent<HTMLFormElement>) => void;
  pendingAttachments: readonly PendingAttachment[];
  onPickFiles: (files: FileList | File[]) => void;
  onRemoveAttachment: (key: string) => void;
  suggestion: RoomSuggestion | null;
  onUseSuggestion: (text: string) => void;
  onDismissSuggestion: () => void;
  sending: boolean;
  uploading: boolean;
  canSend: boolean;
  /** 当前智能体有运行中的运行；空输入时发送槽显示停止。 */
  running: boolean;
  /** 智能体暂停时禁用输入与附件入口；已运行中的停止按钮仍可用。 */
  disabled?: boolean;
  stopping: boolean;
  onStop: () => void;
  textareaRef: RefObject<HTMLTextAreaElement | null>;
}

/**
 * 直聊输入区：附件托盘、建议条、Enter 发送与发送参数都留在页面。
 *
 * 组件只把表单事件转发给页面；唯一例外是 Enter 提交，因为它与 IME/Shift
 * 的判定必须和 textarea 的 keydown 绑定，页面历史键先处理并 preventDefault。
 */
export function Composer({
  agentName,
  draft,
  onChange,
  onKeyDown,
  onPaste,
  onSubmit,
  onDrop,
  pendingAttachments,
  onPickFiles,
  onRemoveAttachment,
  suggestion,
  onUseSuggestion,
  onDismissSuggestion,
  sending,
  uploading,
  canSend,
  running,
  disabled = false,
  stopping,
  onStop,
  textareaRef,
}: ComposerProps) {
  const attachmentInputRef = useRef<HTMLInputElement | null>(null);
  // 有草稿或附件时优先发送；空输入才把同一槽位让给停止。
  const showStop =
    running && draft.trim() === "" && pendingAttachments.length === 0;

  const handleKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>): void => {
    onKeyDown(event);
    if (event.defaultPrevented) {
      return;
    }
    const action = composerKeyAction({
      key: event.key,
      shiftKey: event.shiftKey,
      isComposing: event.nativeEvent.isComposing,
      completionOpen: false,
    });
    if (action === "send") {
      event.preventDefault();
      event.currentTarget.form?.requestSubmit();
    }
  };

  return (
    <form
      className="composer"
      onSubmit={onSubmit}
      onDragOver={(event) => event.preventDefault()}
      onDrop={onDrop}
    >
      <input
        ref={attachmentInputRef}
        type="file"
        multiple
        hidden
        aria-label="选择附件"
        onChange={(event) => {
          if (event.target.files !== null) {
            onPickFiles(event.target.files);
          }
          event.target.value = "";
        }}
      />
      {pendingAttachments.length > 0 && (
        <div className="composer-attachments" aria-label="待发送附件">
          {pendingAttachments.map((attachment) => (
            <div key={attachment.key} className="attachment-chip">
              {attachment.previewUrl !== null ? (
                <img
                  className="attachment-chip-thumb"
                  src={attachment.previewUrl}
                  alt=""
                />
              ) : (
                <span className="attachment-chip-icon" aria-hidden="true">
                  文件
                </span>
              )}
              <span
                className="attachment-chip-name"
                title={attachment.file.name}
              >
                {attachment.file.name}
              </span>
              <span className="attachment-chip-size">
                {formatFileSize(attachment.file.size)}
              </span>
              <button
                type="button"
                className="attachment-chip-remove"
                aria-label={`移除附件 ${attachment.file.name}`}
                onClick={() => onRemoveAttachment(attachment.key)}
                disabled={sending}
              >
                ×
              </button>
            </div>
          ))}
        </div>
      )}
      {suggestion !== null && (
        <SuggestedPromptChip
          suggestion={suggestion}
          disabled={sending || disabled}
          onUse={onUseSuggestion}
          onDismiss={onDismissSuggestion}
        />
      )}
      <div className="composer-input">
        <button
          type="button"
          className="composer-attach"
          title="添加附件"
          aria-label="添加附件"
          onClick={() => attachmentInputRef.current?.click()}
          disabled={sending || disabled}
        >
          <PaperclipIcon />
        </button>
        <textarea
          ref={textareaRef}
          value={draft}
          onChange={onChange}
          onKeyDown={handleKeyDown}
          onPaste={onPaste}
          placeholder={`给 ${agentName} 发消息；Enter 发送，Shift+Enter 换行`}
          rows={1}
          disabled={sending || disabled}
        />
        {showStop ? (
          <button
            type="button"
            className="composer-send composer-stop"
            title={stopping ? "停止中…" : "停止运行"}
            aria-label={stopping ? "停止中…" : "停止运行"}
            onClick={onStop}
            disabled={stopping}
          >
            <StopIcon />
          </button>
        ) : (
          <button
            type="submit"
            className="composer-send"
            title={uploading ? "上传中…" : sending ? "发送中…" : "发送"}
            aria-label={uploading ? "上传中" : sending ? "发送中" : "发送"}
            disabled={!canSend}
          >
            <ArrowUpIcon />
          </button>
        )}
      </div>
      <div className="composer-actions">
        <span className="composer-hint">
          Enter 发送、Shift+Enter 换行；支持拖放或粘贴图片；无需 @ 成员。
        </span>
      </div>
    </form>
  );
}
