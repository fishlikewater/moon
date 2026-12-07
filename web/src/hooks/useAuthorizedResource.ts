import { useCallback, useEffect, useState } from "react";
import { ApiError, fetchAuthorized } from "../api/client";

/** 带凭据取资源的结果：对象地址或失败标记。 */
export interface AuthorizedResource {
  /** 本地对象地址；未就绪或失败时为 null。 */
  url: string | null;
  /** 取数失败（网络错误或非 2xx）。 */
  failed: boolean;
  /** 请求进行中。 */
  loading: boolean;
  /** 重新请求当前地址；地址未变化时也可用。 */
  retry: () => void;
}

interface ResourceState {
  url: string | null;
  failed: boolean;
  loading: boolean;
}

const IDLE_RESOURCE: ResourceState = { url: null, failed: false, loading: false };

function idleResource(url: string | null): ResourceState {
  return url === null ? IDLE_RESOURCE : { url: null, failed: false, loading: true };
}

/**
 * 带令牌取二进制资源并转成本地对象地址。
 *
 * 用于图片这类浏览器原生请求无法附加请求头的场景：先经 `fetchAuthorized`
 * 取回 blob，再交给 `<img>` 使用。运行产出下载统一返回 octet-stream，
 * `expectedMimeType` 让调用方按附件类型重设对象地址的 MIME，PDF 与 SVG
 * 才能被浏览器内联渲染。地址变化或卸载时撤销旧对象地址；
 * `retry()` 重新发起当前地址的请求。
 */
export function useAuthorizedObjectUrl(
  url: string | null,
  expectedMimeType?: string,
): AuthorizedResource {
  const [resource, setResource] = useState<ResourceState>(() =>
    idleResource(url),
  );
  const [activeUrl, setActiveUrl] = useState<string | null>(url);
  const [attempt, setAttempt] = useState(0);

  // 地址变化时在渲染期清空旧结果：effect 里清空会与取数回调竞争，
  // 导致新对象地址被晚到的重置覆盖。
  if (activeUrl !== url) {
    setActiveUrl(url);
    setAttempt(0);
    setResource(idleResource(url));
  }

  useEffect(() => {
    if (url === null) {
      return;
    }

    let disposed = false;
    let objectUrl: string | null = null;
    setResource({ url: null, failed: false, loading: true });
    fetchAuthorized(url)
      .then((response) => {
        if (!response.ok) {
          throw new ApiError(
            response.status,
            "HTTP_ERROR",
            `读取资源失败（HTTP ${response.status}）`,
          );
        }
        return response.blob();
      })
      .then((blob) => {
        if (disposed) {
          return;
        }
        const typedBlob =
          expectedMimeType === undefined
            ? blob
            : blob.slice(0, blob.size, expectedMimeType);
        objectUrl = URL.createObjectURL(typedBlob);
        setResource({ url: objectUrl, failed: false, loading: false });
      })
      .catch(() => {
        if (disposed) {
          return;
        }
        setResource({ url: null, failed: true, loading: false });
      });

    return () => {
      disposed = true;
      if (objectUrl !== null) {
        URL.revokeObjectURL(objectUrl);
      }
    };
  }, [url, attempt, expectedMimeType]);

  const retry = useCallback(() => {
    setAttempt((value) => value + 1);
  }, []);

  return { ...resource, retry };
}

/** 带凭据取文本的结果。 */
export interface AuthorizedText {
  /** 读取到的文本；未就绪或失败时为 null。 */
  text: string | null;
  /** 取数失败（网络错误或非 2xx）。 */
  failed: boolean;
  /** 请求进行中。 */
  loading: boolean;
  /** 重新请求当前地址。 */
  retry: () => void;
}

interface TextState {
  text: string | null;
  failed: boolean;
  loading: boolean;
}

const IDLE_TEXT: TextState = { text: null, failed: false, loading: false };

/**
 * 带令牌读取文本资源。
 *
 * 文本预览需要按 UTF-8 解码，不能直接把接口地址交给 `<iframe>`；
 * 与对象地址 hook 一样在地址变化时丢弃旧结果，并支持失败重试。
 */
export function useAuthorizedText(url: string | null): AuthorizedText {
  const [resource, setResource] = useState<TextState>(() =>
    url === null ? IDLE_TEXT : { text: null, failed: false, loading: true },
  );
  const [activeUrl, setActiveUrl] = useState<string | null>(url);
  const [attempt, setAttempt] = useState(0);

  if (activeUrl !== url) {
    setActiveUrl(url);
    setAttempt(0);
    setResource(
      url === null ? IDLE_TEXT : { text: null, failed: false, loading: true },
    );
  }

  useEffect(() => {
    if (url === null) {
      return;
    }

    let disposed = false;
    const loadingState: TextState = { text: null, failed: false, loading: true };
    setResource(loadingState);
    fetchAuthorized(url)
      .then((response) => {
        if (!response.ok) {
          throw new ApiError(
            response.status,
            "HTTP_ERROR",
            `读取文本失败（HTTP ${response.status}）`,
          );
        }
        return response.text();
      })
      .then((text) => {
        if (!disposed) {
          setResource({ text, failed: false, loading: false });
        }
      })
      .catch(() => {
        if (!disposed) {
          setResource({ text: null, failed: true, loading: false });
        }
      });

    return () => {
      disposed = true;
    };
  }, [url, attempt]);

  const retry = useCallback(() => {
    setAttempt((value) => value + 1);
  }, []);

  return { ...resource, retry };
}

/**
 * 带令牌下载资源：取回 blob 后用临时链接触发保存。
 *
 * 不依赖浏览器对接口地址的原生请求，因此守卫开启时依然可用；
 * 非 2xx 抛 `ApiError`，由调用方决定提示方式。
 */
export async function downloadAuthorized(
  url: string,
  fileName: string,
): Promise<void> {
  const response = await fetchAuthorized(url);
  if (!response.ok) {
    throw new ApiError(
      response.status,
      "HTTP_ERROR",
      `下载失败（HTTP ${response.status}）`,
    );
  }
  const blob = await response.blob();
  const objectUrl = URL.createObjectURL(blob);
  try {
    const anchor = document.createElement("a");
    anchor.href = objectUrl;
    anchor.download = fileName;
    document.body.appendChild(anchor);
    anchor.click();
    anchor.remove();
  } finally {
    URL.revokeObjectURL(objectUrl);
  }
}
