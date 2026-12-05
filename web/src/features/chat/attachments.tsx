import { Fragment, useState } from "react";
import type { MessageAttachment } from "@moon/shared";
import { api } from "../../api/client";
import { formatFileSize } from "../../components/attachmentView";
import {
  downloadAuthorized,
  useAuthorizedObjectUrl,
} from "../../hooks/useAuthorizedResource";
import { AttachmentPreview } from "./AttachmentPreview";
import { previewKindOf } from "./attachmentPreviewModel";

/** 单个附件：图片缩略图与文本/PDF 预览入口，其余给可聚焦的下载链接。 */
function AuthorizedAttachment({
  attachment,
  index,
  onPreview,
}: {
  attachment: MessageAttachment;
  index: number;
  onPreview: (index: number) => void;
}) {
  const kind = previewKindOf(attachment.mimeType);
  const isImage = kind === "image";
  const href = api.attachments.url(attachment.id);
  const image = useAuthorizedObjectUrl(isImage ? href : null);
  const [decodeFailed, setDecodeFailed] = useState(false);
  const [downloadFailed, setDownloadFailed] = useState(false);

  const download = (): void => {
    setDownloadFailed(false);
    void downloadAuthorized(href, attachment.name).catch(() => {
      setDownloadFailed(true);
    });
  };

  const downloadHint = downloadFailed ? (
    <span className="field-hint" role="alert">
      下载失败，请重试
    </span>
  ) : null;

  const downloadLink = (
    <Fragment>
      <a
        className="msg-attachment-file"
        href={href}
        download={attachment.name}
        title={attachment.name}
        onClick={(event) => {
          event.preventDefault();
          download();
        }}
      >
        <span className="msg-attachment-name">{attachment.name}</span>
        <span className="msg-attachment-size">
          {formatFileSize(attachment.size)}
        </span>
      </a>
      {downloadHint}
    </Fragment>
  );

  if (isImage) {
    // 对象地址就绪前不渲染图片；取数或解码失败都退回下载链接。
    if (image.url === null || decodeFailed) {
      return image.failed || decodeFailed ? downloadLink : null;
    }
    return (
      <button
        type="button"
        className="msg-attachment-image"
        title={`${attachment.name}（${formatFileSize(attachment.size)}）`}
        aria-label="预览附件"
        onClick={() => {
          onPreview(index);
        }}
      >
        <img
          src={image.url}
          alt={attachment.name}
          loading="lazy"
          onError={() => setDecodeFailed(true)}
        />
      </button>
    );
  }

  return (
    <span className="msg-attachment-item">
      {downloadLink}
      {kind !== "unsupported" && (
        <button
          type="button"
          className="msg-attachment-preview"
          aria-label="预览附件"
          onClick={() => {
            onPreview(index);
          }}
        >
          预览
        </button>
      )}
    </span>
  );
}

/** 消息附件：缩略图与预览入口，失败退回下载。 */
export function MessageAttachments({
  attachments,
}: {
  attachments: readonly MessageAttachment[];
}) {
  const [previewIndex, setPreviewIndex] = useState<number | null>(null);

  if (attachments.length === 0) {
    return null;
  }

  return (
    <Fragment>
      <div className="msg-attachments" aria-label="附件">
        {attachments.map((attachment, index) => (
          <AuthorizedAttachment
            key={attachment.id}
            attachment={attachment}
            index={index}
            onPreview={setPreviewIndex}
          />
        ))}
      </div>
      <AttachmentPreview
        attachments={attachments}
        index={previewIndex ?? -1}
        onIndexChange={setPreviewIndex}
        onClose={() => {
          setPreviewIndex(null);
        }}
      />
    </Fragment>
  );
}
