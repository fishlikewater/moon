import {
  Children,
  isValidElement,
  memo,
  useLayoutEffect,
  type ReactNode,
} from "react";
import Markdown from "react-markdown";
import rehypeSanitize, { defaultSchema } from "rehype-sanitize";
import remarkGfm from "remark-gfm";
import { MarkdownCodeBlock } from "./MarkdownCodeBlock";
import { MarkdownImage } from "./MarkdownImage";
import { MermaidDiagram } from "./MermaidDiagram";
import { RichAnswerFence } from "./RichAnswer";
import { RICH_ANSWER_LANGUAGE } from "../features/chat/richAnswer";

export interface MarkdownContentProps {
  text: string;
  className?: string;
  /** 内容完成布局后通知父级，用于懒加载完成后重新贴底。 */
  onRendered?: () => void;
}

/**
 * 保留 rehype-sanitize 默认白名单：脚本、javascript/data 协议与原始 HTML
 * 均被过滤；图片由 MarkdownImage 追加 lazy/no-referrer 与折叠行为。
 */
const sanitizeSchema = defaultSchema;

interface CodeBlock {
  code: string;
  language: string;
}

/**
 * 从 react-markdown 的 `<pre>` children 中提取代码与语言。
 *
 * 找不到单个 `code` 元素时返回 null，调用方保留原始 `<pre>`；
 * 代码末尾的换行由 markdown 生成，复制与高亮前统一去掉。
 */
export function extractCodeBlock(children: ReactNode): CodeBlock | null {
  for (const child of Children.toArray(children)) {
    if (!isValidElement(child)) {
      continue;
    }
    if (child.type !== "code") {
      return null;
    }
    const props = child.props as {
      className?: string;
      children?: ReactNode;
    };
    const match = /language-([\w-]+)/.exec(props.className ?? "");
    return {
      code: String(props.children ?? "").replace(/\n$/, ""),
      language: match?.[1] ?? "",
    };
  }
  return null;
}

/**
 * 智能体长报告的 Markdown 渲染。
 *
 * 只启用 GFM 与 sanitize，不解析原始 HTML；链接统一在新标签打开。
 * 表格包一层可横向滚动的容器，避免窄屏撑破消息气泡。
 */
function MarkdownContent({
  text,
  className,
  onRendered,
}: MarkdownContentProps) {
  useLayoutEffect(() => {
    onRendered?.();
  }, [onRendered, text]);

  const classes =
    className === undefined ? "markdown-body" : `markdown-body ${className}`;
  return (
    <div className={classes}>
      <Markdown
        remarkPlugins={[remarkGfm]}
        rehypePlugins={[[rehypeSanitize, sanitizeSchema]]}
        components={{
          a: ({ node: _node, ...props }) => (
            <a {...props} target="_blank" rel="noopener noreferrer" />
          ),
          table: ({ node: _node, ...props }) => (
            <div className="markdown-table-wrap">
              <table {...props} />
            </div>
          ),
          img: ({ node: _node, ...props }) => <MarkdownImage {...props} />,
          pre: ({ node: _node, children, ...props }) => {
            const block = extractCodeBlock(children);
            if (block === null) {
              return <pre {...props}>{children}</pre>;
            }
            if (block.language.trim().toLowerCase() === "mermaid") {
              return <MermaidDiagram code={block.code} />;
            }
            if (
              block.language.trim().toLowerCase() === RICH_ANSWER_LANGUAGE
            ) {
              return <RichAnswerFence code={block.code} />;
            }
            return (
              <MarkdownCodeBlock
                code={block.code}
                language={block.language}
              />
            );
          },
        }}
      >
        {text}
      </Markdown>
    </div>
  );
}

// 父页面在流式增量时会频繁重渲染；终态消息内容不变时跳过 Markdown 重解析。
export default memo(MarkdownContent);
