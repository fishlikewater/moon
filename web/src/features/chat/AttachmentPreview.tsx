import { useEffect, useState } from "react";
import type { MessageAttachment } from "@moon/shared";
import { api } from "../../api/client";
import { formatFileSize } from "../../components/attachmentView";
import { Dialog } from "../../components/ui/Dialog";
import {
  downloadAuthorized,
  useAuthorizedObjectUrl,
  useAuthorizedText,
} from "../../hooks/useAuthorizedResource";
import {
  IMAGE_ZOOM_MAX,
  IMAGE_ZOOM_MIN,
  IMAGE_ZOOM_STEP,
  clampImageZoom,
  imageZoomPercent,
  nextPreviewIndex,
  previewKindOf,
  truncatePreviewText,
} from "./attachmentPreviewModel";

export interface AttachmentPreviewProps {
  attachments: readonly MessageAttachment[];
  /** 当前附件索引；负数表示关闭。 */
  index: number;
  onIndexChange: (index: number) => void;
  onClose: () => void;
}

/** 下载按钮：失败时就地提示，重试由用户再次点击完成。 */
function DownloadButton({
  attachment,
  className,
}: {
  attachment: MessageAttachment;
  className: string;
}) {
  const [failed, setFailed] = useState(false);

  return (
    <span className="attachment-preview-download">
      <button
        type="button"
        className={className}
        onClick={() => {
          setFailed(false);
          void downloadAuthorized(
            api.attachments.url(attachment.id),
            attachment.name,
          ).catch(() => {
            setFailed(true);
          });
        }}
      >
        下载
      </button>
      {failed && (
        <span className="field-hint" role="alert">
          下载失败，请重试
        </span>
      )}
    </span>
  );
}

/** 载入胶囊：三类预览共用。 */
function PreviewLoading() {
  return (
    <div className="attachment-preview-loading" role="status">
      <span className="attachment-preview-loading-dot" aria-hidden="true" />
      正在载入预览…
    </div>
  );
}

function PreviewError({
  attachment,
  onRetry,
}: {
  attachment: MessageAttachment;
  onRetry: () => void;
}) {
  return (
    <div className="attachment-preview-error" role="alert">
      <span>预览加载失败，请重试。</span>
      <span className="attachment-preview-error-actions">
        <button
          type="button"
          className="btn btn-secondary btn-sm"
          onClick={onRetry}
        >
          重试
        </button>
        <DownloadButton attachment={attachment} className="btn btn-ghost btn-sm" />
      </span>
    </div>
  );
}

function ImagePreview({ attachment }: { attachment: MessageAttachment }) {
  const image = useAuthorizedObjectUrl(api.attachments.url(attachment.id));
  const [zoom, setZoom] = useState(1);
  const [decodeFailed, setDecodeFailed] = useState(false);

  if (image.loading) {
    return <PreviewLoading />;
  }

  if (image.failed || decodeFailed || image.url === null) {
    return (
      <PreviewError
        attachment={attachment}
        onRetry={() => {
          setDecodeFailed(false);
          image.retry();
        }}
      />
    );
  }

  return (
    <div className="attachment-preview-image">
      <div className="attachment-preview-zoom" role="group" aria-label="图片缩放">
        <button
          type="button"
          className="btn btn-ghost btn-sm"
          aria-label="缩小"
          disabled={zoom <= IMAGE_ZOOM_MIN}
          onClick={() => {
            setZoom((value) => clampImageZoom(value - IMAGE_ZOOM_STEP));
          }}
        >
          −
        </button>
        <span className="attachment-preview-zoom-value" aria-live="polite">
          {imageZoomPercent(zoom)}
        </span>
        <button
          type="button"
          className="btn btn-ghost btn-sm"
          aria-label="放大"
          disabled={zoom >= IMAGE_ZOOM_MAX}
          onClick={() => {
            setZoom((value) => clampImageZoom(value + IMAGE_ZOOM_STEP));
          }}
        >
          +
        </button>
        <button
          type="button"
          className="btn btn-ghost btn-sm"
          onClick={() => {
            setZoom(1);
          }}
        >
          重置
        </button>
      </div>
      <div className="attachment-preview-media">
        <img
          src={image.url}
          alt={attachment.name}
          style={{ transform: `scale(${zoom})` }}
          onError={() => {
            setDecodeFailed(true);
          }}
        />
      </div>
    </div>
  );
}

function TextPreview({ attachment }: { attachment: MessageAttachment }) {
  const text = useAuthorizedText(api.attachments.url(attachment.id));

  if (text.loading) {
    return <PreviewLoading />;
  }
  if (text.failed || text.text === null) {
    return <PreviewError attachment={attachment} onRetry={text.retry} />;
  }

  const preview = truncatePreviewText(text.text);
  return (
    <div className="attachment-preview-text-wrap">
      {preview.truncated && (
        <p className="attachment-preview-truncated">文件较大，预览已截断。</p>
      )}
      <pre className="attachment-preview-text">{preview.text}</pre>
    </div>
  );
}

function PdfPreview({ attachment }: { attachment: MessageAttachment }) {
  const pdf = useAuthorizedObjectUrl(api.attachments.url(attachment.id));

  if (pdf.loading) {
    return <PreviewLoading />;
  }
  if (pdf.failed || pdf.url === null) {
    return <PreviewError attachment={attachment} onRetry={pdf.retry} />;
  }

  return (
    <iframe
      className="attachment-preview-pdf"
      title={attachment.name}
      src={pdf.url}
    />
  );
}

function UnsupportedPreview({ attachment }: { attachment: MessageAttachment }) {
  return (
    <div className="attachment-preview-unsupported">
      <p>此类型暂不支持预览，请下载查看。</p>
      <DownloadButton
        attachment={attachment}
        className="btn btn-secondary btn-sm"
      />
    </div>
  );
}

/** 附件预览浮层：按类型渲染图片/文本/PDF；多附件可循环翻页。 */
export function AttachmentPreview({
  attachments,
  index,
  onIndexChange,
  onClose,
}: AttachmentPreviewProps) {
  const attachment =
    index >= 0 && index < attachments.length ? attachments[index] : null;
  const count = attachments.length;

  useEffect(() => {
    if (attachment === null || count <= 1) {
      return;
    }
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") {
        return;
      }
      event.preventDefault();
      onIndexChange(
        nextPreviewIndex(index, event.key === "ArrowRight" ? 1 : -1, count),
      );
    };
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [attachment, count, index, onIndexChange]);

  if (attachment === null) {
    return null;
  }

  const kind = previewKindOf(attachment.mimeType);
  const body =
    kind === "image" ? (
      <ImagePreview key={attachment.id} attachment={attachment} />
    ) : kind === "text" ? (
      <TextPreview key={attachment.id} attachment={attachment} />
    ) : kind === "pdf" ? (
      <PdfPreview key={attachment.id} attachment={attachment} />
    ) : (
      <UnsupportedPreview key={attachment.id} attachment={attachment} />
    );

  return (
    <Dialog
      open
      title={attachment.name}
      onClose={onClose}
      panelClassName="attachment-preview-card"
      closeLabel="关闭预览"
      footer={
        <div className="attachment-preview-footer">
          {count > 1 && (
            <div className="attachment-preview-nav">
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                aria-label="上一个附件"
                onClick={() => {
                  onIndexChange(nextPreviewIndex(index, -1, count));
                }}
              >
                上一个
              </button>
              <span className="attachment-preview-position">
                第 {index + 1} / 共 {count} 个
              </span>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                aria-label="下一个附件"
                onClick={() => {
                  onIndexChange(nextPreviewIndex(index, 1, count));
                }}
              >
                下一个
              </button>
            </div>
          )}
          <DownloadButton
            attachment={attachment}
            className="btn btn-secondary btn-sm"
          />
        </div>
      }
    >
      <div className="attachment-preview-body">
        {body}
        <p className="attachment-preview-meta">
          {formatFileSize(attachment.size)} · {attachment.mimeType || "未知类型"}
        </p>
      </div>
    </Dialog>
  );
}
