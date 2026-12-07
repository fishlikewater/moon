import { useEffect, useRef, useState, type ComponentProps } from "react";

/** 超过该显示高度视为大图；折叠后高度固定为 320px。 */
export const LARGE_IMAGE_HEIGHT = 360;

/**
 * Markdown 图片：固定隐私属性，超过阈值的图片可折叠。
 *
 * sanitize 已限制图片协议；这里只负责展示行为，不额外信任 src。
 */
export function MarkdownImage({ src, alt, title }: ComponentProps<"img">) {
  const imgRef = useRef<HTMLImageElement | null>(null);
  const [large, setLarge] = useState(false);
  const [expanded, setExpanded] = useState(false);

  useEffect(() => {
    const image = imgRef.current;
    if (image?.complete && image.clientHeight > LARGE_IMAGE_HEIGHT) {
      setLarge(true);
    }
  }, []);

  if (!src) {
    return null;
  }

  const onLoad = (): void => {
    if ((imgRef.current?.clientHeight ?? 0) > LARGE_IMAGE_HEIGHT) {
      setLarge(true);
    }
  };

  return (
    <span className="markdown-image">
      <span
        className={
          large && !expanded
            ? "markdown-image-viewport is-collapsed"
            : "markdown-image-viewport"
        }
      >
        <img
          ref={imgRef}
          src={src}
          alt={alt}
          title={title}
          loading="lazy"
          referrerPolicy="no-referrer"
          onLoad={onLoad}
        />
      </span>
      {large && (
        <button
          type="button"
          className="markdown-image-toggle"
          aria-expanded={expanded}
          onClick={() => {
            setExpanded((value) => !value);
          }}
        >
          {expanded ? "收起大图" : "展开大图"}
        </button>
      )}
    </span>
  );
}
