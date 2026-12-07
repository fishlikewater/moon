import { useEffect, useRef, useState } from "react";
import type { RunChanges } from "@moon/shared";
import { api } from "../../api/client";
import { formatFileSize } from "../../components/attachmentView";
import { AttachmentPreview } from "./AttachmentPreview";
import {
  runOutputAttachments,
  runOutputName,
  runOutputView,
} from "./runOutputs";

/**
 * 完成回复下方的本轮产出。
 *
 * 历史消息可能很多，因此滚动到附近才请求 changes；空、不可用或读取失败
 * 都不渲染。文件行打开复用的附件预览浮层，资源地址指向运行产出接口。
 */
export function RunOutputFiles({
  roomId,
  runId,
}: {
  roomId: number;
  runId: number;
}) {
  const [visible, setVisible] = useState(false);
  const [changes, setChanges] = useState<RunChanges | null>(null);
  const [previewIndex, setPreviewIndex] = useState<number | null>(null);
  const sentinelRef = useRef<HTMLDivElement | null>(null);

  // 无 IntersectionObserver 时不请求，测试显式注入相交回调。
  useEffect(() => {
    if (visible) {
      return;
    }
    const sentinel = sentinelRef.current;
    if (sentinel === null || typeof IntersectionObserver === "undefined") {
      return;
    }
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) {
          setVisible(true);
        }
      },
      { rootMargin: "200px" },
    );
    observer.observe(sentinel);
    return () => {
      observer.disconnect();
    };
  }, [visible]);

  useEffect(() => {
    if (!visible) {
      return;
    }
    let cancelled = false;
    setChanges(null);
    void api.runs
      .changes(roomId, runId)
      .then((next) => {
        if (!cancelled) {
          setChanges(next);
        }
      })
      .catch(() => {
        if (!cancelled) {
          setChanges(null);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [roomId, runId, visible]);

  if (!visible) {
    return (
      <div className="run-outputs-sentinel" ref={sentinelRef} aria-hidden="true" />
    );
  }

  const view = runOutputView(changes);
  if (view.files.length === 0) {
    return null;
  }

  return (
    <>
      <section className="run-outputs" aria-label="本轮产出">
        <header className="run-outputs-head">
          <h3 className="run-outputs-title">本轮产出</h3>
          <span className="run-outputs-count">{`${view.total} 个文件`}</span>
        </header>
        <ul className="run-outputs-list">
          {view.files.map((file, index) => (
            <li key={`${file.status}:${file.path}`} className="run-outputs-item">
              <button
                type="button"
                className="run-outputs-file"
                title={file.path}
                onClick={() => {
                  setPreviewIndex(index);
                }}
              >
                <span
                  className={
                    file.status === "A"
                      ? "run-outputs-status is-A"
                      : "run-outputs-status"
                  }
                >
                  {file.status === "A" ? "新增" : "修改"}
                </span>
                <span className="run-outputs-name">
                  {runOutputName(file.path)}
                </span>
                <span className="run-outputs-size">
                  {formatFileSize(file.size ?? 0)}
                </span>
              </button>
            </li>
          ))}
        </ul>
        {view.total > view.files.length && (
          <p className="run-outputs-more">
            {`仅显示前 ${view.files.length} 个`}
          </p>
        )}
      </section>
      <AttachmentPreview
        attachments={runOutputAttachments(view.files)}
        index={previewIndex ?? -1}
        onIndexChange={setPreviewIndex}
        onClose={() => {
          setPreviewIndex(null);
        }}
        urlOf={(attachment) => {
          const file = view.files[attachment.id - 1];
          return file === undefined
            ? ""
            : api.runs.outputUrl(roomId, runId, file.path);
        }}
      />
    </>
  );
}
