import { useEffect, useMemo, useRef, useState } from "react";
import type {
  RichAnswerChartBlock,
  RichAnswerChecklistBlock,
  RichAnswerChecklistItem,
  RichAnswerDocument,
  RichAnswerStatBlock,
  RichAnswerTableBlock,
  RichAnswerTone,
} from "@moon/shared";
import { MarkdownCodeBlock } from "./MarkdownCodeBlock";
import {
  RICH_ANSWER_LANGUAGE,
  parseRichAnswer,
} from "../features/chat/richAnswer";

const TONE_CLASS: Record<RichAnswerTone, string> = {
  neutral: "is-neutral",
  positive: "is-positive",
  warning: "is-warning",
  danger: "is-danger",
  primary: "is-primary",
};

/** `moon-answer` 围栏的渲染入口：解析失败时回退原始代码块。 */
export function RichAnswerFence({ code }: { code: string }) {
  const result = useMemo(() => parseRichAnswer(code), [code]);
  if (!result.ok) {
    return <MarkdownCodeBlock code={code} language={RICH_ANSWER_LANGUAGE} />;
  }
  return <RichAnswerView document={result.document} />;
}

/** 已解析富回答文档的纯展示组件；行式操作只维护本地状态。 */
export function RichAnswerView({
  document,
}: {
  document: RichAnswerDocument;
}) {
  return (
    <div className="rich-answer">
      {document.blocks.map((block, index) => (
        <RichAnswerBlockView block={block} key={`${block.type}-${index}`} />
      ))}
    </div>
  );
}

function RichAnswerBlockView({
  block,
}: {
  block: RichAnswerDocument["blocks"][number];
}) {
  switch (block.type) {
    case "stat":
      return <RichAnswerStatView block={block} />;
    case "chart":
      return <RichAnswerChartView block={block} />;
    case "checklist":
      return <RichAnswerChecklistView block={block} />;
    case "table":
      return <RichAnswerTableView block={block} />;
  }
}

function RichAnswerStatView({ block }: { block: RichAnswerStatBlock }) {
  return (
    <section
      className="rich-answer-block rich-answer-stat"
      aria-label="指标"
    >
      <div className="rich-answer-stat-grid">
        {block.items.map((item, index) => (
          <div
            className={`rich-answer-stat-item ${TONE_CLASS[item.tone ?? "neutral"]}`}
            key={`${item.label}-${index}`}
          >
            <span className="rich-answer-stat-label">{item.label}</span>
            <span className="rich-answer-stat-value">{item.value}</span>
            {item.hint === undefined ? null : (
              <span className="rich-answer-stat-hint">{item.hint}</span>
            )}
          </div>
        ))}
      </div>
    </section>
  );
}

function RichAnswerChartView({ block }: { block: RichAnswerChartBlock }) {
  const max = block.items.reduce(
    (current, item) => Math.max(current, item.value),
    0,
  );
  const unit = block.unit ?? "";
  return (
    <figure
      className="rich-answer-block rich-answer-chart"
      aria-label={block.title ?? "条形图"}
    >
      {block.title === undefined ? null : (
        <figcaption className="rich-answer-title">{block.title}</figcaption>
      )}
      <div className="rich-answer-chart-rows">
        {block.items.map((item, index) => {
          const width =
            max === 0
              ? "0%"
              : `${Math.round((item.value / max) * 1000) / 10}%`;
          return (
            <div
              className="rich-answer-chart-row"
              key={`${item.label}-${index}`}
            >
              <span className="rich-answer-chart-label">{item.label}</span>
              <span className="rich-answer-chart-track" aria-hidden="true">
                <span
                  className="rich-answer-chart-bar"
                  style={{ width }}
                />
              </span>
              <span className="rich-answer-chart-value">
                {item.value}
                {unit}
              </span>
            </div>
          );
        })}
      </div>
    </figure>
  );
}

function RichAnswerChecklistView({
  block,
}: {
  block: RichAnswerChecklistBlock;
}) {
  return (
    <section
      className="rich-answer-block rich-answer-checklist"
      aria-label={block.title ?? "清单"}
    >
      {block.title === undefined ? null : (
        <div className="rich-answer-title">{block.title}</div>
      )}
      <ul className="rich-answer-checklist-list">
        {block.items.map((item, index) => (
          <RichAnswerChecklistItemView
            item={item}
            key={`${item.text}-${index}`}
          />
        ))}
      </ul>
    </section>
  );
}

function RichAnswerChecklistItemView({
  item,
}: {
  item: RichAnswerChecklistItem;
}) {
  const [checked, setChecked] = useState(item.done === true);
  return (
    <li
      className={
        checked
          ? "rich-answer-checklist-item is-done"
          : "rich-answer-checklist-item"
      }
    >
      <label className="rich-answer-checklist-label">
        <input
          type="checkbox"
          checked={checked}
          onChange={(event) => {
            setChecked(event.target.checked);
          }}
        />
        <span>{item.text}</span>
      </label>
    </li>
  );
}

function RichAnswerTableView({ block }: { block: RichAnswerTableBlock }) {
  const [feedback, setFeedback] = useState<{
    row: number;
    state: "copied" | "failed";
  } | null>(null);
  const timerRef = useRef<number | null>(null);

  useEffect(
    () => () => {
      if (timerRef.current !== null) {
        window.clearTimeout(timerRef.current);
      }
    },
    [],
  );

  const copyRow = async (row: string[], rowIndex: number): Promise<void> => {
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
    }
    try {
      await navigator.clipboard.writeText(row.join("\t"));
      setFeedback({ row: rowIndex, state: "copied" });
    } catch {
      setFeedback({ row: rowIndex, state: "failed" });
    }
    timerRef.current = window.setTimeout(() => {
      setFeedback(null);
    }, 1500);
  };

  return (
    <div className="rich-answer-block rich-answer-table-wrap">
      <table className="rich-answer-table">
        <thead>
          <tr>
            {block.columns.map((column, index) => (
              <th scope="col" key={`${column}-${index}`}>
                {column}
              </th>
            ))}
            <th className="rich-answer-row-action" scope="col">
              <span className="sr-only">操作</span>
            </th>
          </tr>
        </thead>
        <tbody>
          {block.rows.map((row, rowIndex) => (
            <tr key={rowIndex}>
              {row.map((cell, cellIndex) => (
                <td key={cellIndex}>{cell}</td>
              ))}
              <td className="rich-answer-row-action">
                <button
                  type="button"
                  className="rich-answer-row-copy"
                  aria-label={`复制第 ${rowIndex + 1} 行`}
                  onClick={() => {
                    void copyRow(row, rowIndex);
                  }}
                >
                  {feedback?.row === rowIndex
                    ? feedback.state === "copied"
                      ? "已复制"
                      : "复制失败"
                    : "复制"}
                </button>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
