import type { RoomSuggestion } from "@moon/shared";

export interface SuggestedPromptChipProps {
  suggestion: RoomSuggestion;
  /** 运行中或讨论中禁止填入，避免打断当前输入状态。 */
  disabled?: boolean;
  onUse: (text: string) => void;
  onDismiss: () => void;
}

/** 输入框上方的「建议下一提示」：点击填入、× 关闭。 */
export function SuggestedPromptChip({
  suggestion,
  disabled = false,
  onUse,
  onDismiss,
}: SuggestedPromptChipProps) {
  return (
    <div className="suggested-prompt" role="status" aria-label="建议下一提示">
      <button
        type="button"
        className="suggested-prompt-text"
        title="填入输入框"
        disabled={disabled}
        onClick={() => onUse(suggestion.text)}
      >
        <span className="suggested-prompt-label">建议</span>
        <span className="suggested-prompt-content">{suggestion.text}</span>
      </button>
      <button
        type="button"
        className="suggested-prompt-dismiss"
        aria-label="关闭建议"
        disabled={disabled}
        onClick={onDismiss}
      >
        ×
      </button>
    </div>
  );
}
