import type {
  ChangeEvent,
  ClipboardEvent,
  DragEvent,
  FormEvent,
  KeyboardEvent,
  RefObject,
} from "react";
import type { Message, Room, RoomSuggestion } from "@moon/shared";
import { formatFileSize } from "../../components/attachmentView";
import { summarizeReply } from "../../components/messageInteractions";
import { SuggestedPromptChip } from "../../components/SuggestedPromptChip";
import { ArrowUpIcon, PaperclipIcon } from "../chat/icons";

export interface RoomPendingAttachment {
  key: string;
  file: File;
  previewUrl: string | null;
}

export interface RoomCompletionOption {
  key: string;
  label: string;
  description: string;
  insert: string;
  /** 置灰但保留可见；应用补全时由页面 hook 跳过。 */
  disabled?: boolean;
}

export interface RoomComposerProps {
  editingQueueJobId: number | null;
  queueEditSaving: boolean;
  onCancelQueueJobEdit: () => void;
  attachmentInputRef: RefObject<HTMLInputElement | null>;
  onFilesPicked: (files: FileList) => void;
  pendingAttachments: readonly RoomPendingAttachment[];
  onRemoveAttachment: (key: string) => void;
  sending: boolean;
  suggestion: RoomSuggestion | null;
  onUseSuggestion: (text: string) => void;
  onDismissSuggestion: () => void;
  discussionRunning: boolean;
  replyTo: Message | null;
  replyToName: string;
  onCancelReply: () => void;
  textareaRef: RefObject<HTMLTextAreaElement | null>;
  draft: string;
  onChange: (event: ChangeEvent<HTMLTextAreaElement>) => void;
  onKeyDown: (event: KeyboardEvent<HTMLTextAreaElement>) => void;
  onPaste: (event: ClipboardEvent<HTMLTextAreaElement>) => void;
  onCursorChange: (cursor: number) => void;
  onSubmit: (event: FormEvent<HTMLFormElement>) => void;
  onDrop: (event: DragEvent<HTMLFormElement>) => void;
  room: Room | null;
  completionOpen: boolean;
  completionKind: "mention" | "command" | null;
  completionOptions: readonly RoomCompletionOption[];
  activeCompletionIndex: number;
  onApplyCompletion: (option: RoomCompletionOption) => void;
  uploading: boolean;
  builtinModeratorName: string | null;
}

/** 房间输入区：附件、建议、回复、补全与发送按钮；状态与请求由 useRoomComposer 持有。 */
export function RoomComposer({
  editingQueueJobId,
  queueEditSaving,
  onCancelQueueJobEdit,
  attachmentInputRef,
  onFilesPicked,
  pendingAttachments,
  onRemoveAttachment,
  sending,
  suggestion,
  onUseSuggestion,
  onDismissSuggestion,
  discussionRunning,
  replyTo,
  replyToName,
  onCancelReply,
  textareaRef,
  draft,
  onChange,
  onKeyDown,
  onPaste,
  onCursorChange,
  onSubmit,
  onDrop,
  room,
  completionOpen,
  completionKind,
  completionOptions,
  activeCompletionIndex,
  onApplyCompletion,
  uploading,
  builtinModeratorName,
}: RoomComposerProps) {
  return (
  <form
    className="composer"
    onSubmit={onSubmit}
    onDragOver={(event) => event.preventDefault()}
    onDrop={onDrop}
  >
    {editingQueueJobId !== null && (
      <div className="composer-editing" role="status">
        <span>
          正在编辑排队消息 #{editingQueueJobId}；保存后下一条运行使用新内容。
        </span>
        <button
          type="button"
          className="btn btn-ghost btn-sm"
          onClick={onCancelQueueJobEdit}
          disabled={queueEditSaving}
        >
          取消编辑
        </button>
      </div>
    )}
    <input
      ref={attachmentInputRef}
      type="file"
      multiple
      hidden
      aria-label="选择附件"
      onChange={(event) => {
        if (event.target.files !== null) {
          onFilesPicked(event.target.files);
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
        disabled={sending || queueEditSaving || discussionRunning}
        onUse={onUseSuggestion}
        onDismiss={onDismissSuggestion}
      />
    )}
    {replyTo !== null && (
      <div className="composer-reply" role="status">
        <span className="composer-reply-text">
          回复 {replyToName}：{summarizeReply(replyTo.content)}
        </span>
        <button
          type="button"
          className="composer-reply-cancel"
          aria-label="取消回复"
          onClick={onCancelReply}
          disabled={sending}
        >
          ×
        </button>
      </div>
    )}
    <div className="composer-input">
      <button
        type="button"
        className="composer-attach"
        title="添加附件"
        aria-label="添加附件"
        onClick={() => attachmentInputRef.current?.click()}
        disabled={
          sending ||
          queueEditSaving ||
          discussionRunning ||
          editingQueueJobId !== null
        }
      >
        <PaperclipIcon />
      </button>
      <textarea
        ref={textareaRef}
        value={draft}
        onChange={onChange}
        onKeyDown={onKeyDown}
        onPaste={onPaste}
        onSelect={(event) =>
          onCursorChange(event.currentTarget.selectionStart)
        }
        onClick={(event) =>
          onCursorChange(event.currentTarget.selectionStart)
        }
        placeholder={
          discussionRunning
            ? "讨论进行中，请等待结束或先停止讨论"
            : room?.noMentionMode === "moderator"
              ? "直接发送，内置主持人会接管；输入 @ 指定成员，输入 / 打开主持人命令"
              : room?.noMentionMode === "all"
                ? "直接发送，所有伙伴会依次回复；输入 @ 指定成员，输入 / 打开主持人命令"
                : "输入消息并用 @ 指定成员；输入 / 打开主持人命令"
        }
        rows={1}
        disabled={sending || queueEditSaving || discussionRunning}
        aria-autocomplete="list"
        aria-expanded={completionOpen}
        aria-controls={
          completionOpen ? "composer-completion" : undefined
        }
      />
      {completionOpen && (
        <ul
          id="composer-completion"
          className="completion-menu"
          role="listbox"
          aria-label={
            completionKind === "mention" ? "提及对象" : "主持人命令"
          }
        >
          {completionOptions.map((option, index) => (
            <li key={option.key} role="presentation">
              <button
                type="button"
                role="option"
                aria-selected={index === activeCompletionIndex}
                className={[
                  "completion-option",
                  index === activeCompletionIndex ? "is-active" : "",
                  option.disabled ? "is-disabled" : "",
                ]
                  .filter((name) => name !== "")
                  .join(" ")}
                aria-disabled={option.disabled ? "true" : undefined}
                onMouseDown={(event) => event.preventDefault()}
                onClick={() => onApplyCompletion(option)}
              >
                <span className="completion-label">{option.label}</span>
                <span className="completion-desc">
                  {option.description}
                </span>
              </button>
            </li>
          ))}
        </ul>
      )}
      <button
        type="submit"
        className="composer-send"
        title={
          editingQueueJobId !== null
            ? queueEditSaving
              ? "保存中…"
              : "保存"
            : uploading
              ? "上传中…"
              : sending
                ? "发送中…"
                : "发送"
        }
        aria-label={
          editingQueueJobId !== null
            ? queueEditSaving
              ? "保存中"
              : "保存"
            : uploading
              ? "上传中"
              : sending
                ? "发送中"
                : "发送"
        }
        disabled={
          sending ||
          queueEditSaving ||
          discussionRunning ||
          (editingQueueJobId !== null
            ? draft.trim() === ""
            : draft.trim() === "" &&
              pendingAttachments.length === 0)
        }
      >
        {editingQueueJobId !== null ? "保存" : <ArrowUpIcon />}
      </button>
    </div>
    <div className="composer-actions">
      <span className="composer-hint">
        Enter 发送、Shift+Enter 换行；输入 @ 选择成员、/ 打开主持人命令；
        补全时 ↑↓ 选择、Enter 确认、Esc 关闭。支持拖放或粘贴图片。
        {room?.noMentionMode !== "moderator" && builtinModeratorName !== null
          ? `需要讨论时请 @${builtinModeratorName} 说明主题。`
          : ""}
      </span>
    </div>
  </form>
  );
}
