import { Fragment, useState } from "react";
import type { MessageAttachment } from "@moon/shared";
import { api } from "../../api/client";
import {
  formatFileSize,
  isImageAttachment,
} from "../../components/attachmentView";
import {
  downloadAuthorized,
  useAuthorizedObjectUrl,
} from "../../hooks/useAuthorizedResource";

/** 单个附件：图片先经带令牌请求取回，其余给可聚焦的下载链接。 */
function AuthorizedAttachment({
  attachment,
}: {
  attachment: MessageAttachment;
}) {
  const isImage = isImageAttachment(attachment.mimeType);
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
      <a
        className="msg-attachment-image"
        href={image.url}
        target="_blank"
        rel="noreferrer"
        title={`${attachment.name}（${formatFileSize(attachment.size)}）`}
      >
        <img
          src={image.url}
          alt={attachment.name}
          loading="lazy"
          onError={() => setDecodeFailed(true)}
        />
      </a>
    );
  }

  return downloadLink;
}

/** 消息附件：图片给缩略预览，其余给下载链接。 */
export function MessageAttachments({
  attachments,
}: {
  attachments: readonly MessageAttachment[];
}) {
  if (attachments.length === 0) {
    return null;
  }
  return (
    <div className="msg-attachments" aria-label="附件">
      {attachments.map((attachment) => (
        <AuthorizedAttachment key={attachment.id} attachment={attachment} />
      ))}
    </div>
  );
}
