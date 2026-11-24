import { useEffect, useState } from "react";
import { ApiError, fetchAuthorized } from "../api/client";

/** 带凭据取资源的结果：对象地址或失败标记。 */
export interface AuthorizedResource {
  /** 本地对象地址；未就绪或失败时为 null。 */
  url: string | null;
  /** 取数失败（网络错误或非 2xx）。 */
  failed: boolean;
}

/**
 * 带令牌取二进制资源并转成本地对象地址。
 *
 * 用于图片这类浏览器原生请求无法附加请求头的场景：先经 `fetchAuthorized`
 * 取回 blob，再交给 `<img>` 使用。地址变化或卸载时撤销旧对象地址。
 */
export function useAuthorizedObjectUrl(url: string | null): AuthorizedResource {
  const [resource, setResource] = useState<AuthorizedResource>({
    url: null,
    failed: false,
  });
  const [activeUrl, setActiveUrl] = useState<string | null>(url);

  // 地址变化时在渲染期清空旧结果：effect 里清空会与取数回调竞争，
  // 导致新对象地址被晚到的重置覆盖。
  if (activeUrl !== url) {
    setActiveUrl(url);
    setResource({ url: null, failed: false });
  }

  useEffect(() => {
    if (url === null) {
      return;
    }

    let disposed = false;
    let objectUrl: string | null = null;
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
        objectUrl = URL.createObjectURL(blob);
        setResource({ url: objectUrl, failed: false });
      })
      .catch(() => {
        if (disposed) {
          return;
        }
        setResource({ url: null, failed: true });
      });

    return () => {
      disposed = true;
      if (objectUrl !== null) {
        URL.revokeObjectURL(objectUrl);
      }
    };
  }, [url]);

  return resource;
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
