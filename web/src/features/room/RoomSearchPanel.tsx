import { useEffect, useRef, useState } from "react";
import type { SearchMessageHit } from "@moon/shared";
import { api, errorMessage } from "../../api/client";
import {
  formatSearchTime,
  parseHighlightedSnippet,
} from "../../components/commandPalette";
import { buildRoomSearchItems, nextResultIndex } from "./roomSearch";

export interface RoomSearchPanelProps {
  roomId: number;
  /** 命中消息交给页面滚动并高亮；面板保持打开以便继续跳转。 */
  onJump: (messageId: number) => void;
  onClose: () => void;
}

/** 房间内独立搜索：只检索本房间消息，不改变主时间线筛选。 */
export function RoomSearchPanel({
  roomId,
  onJump,
  onClose,
}: RoomSearchPanelProps) {
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<SearchMessageHit[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [activeIndex, setActiveIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    inputRef.current?.focus();
  }, []);

  useEffect(() => {
    const trimmed = query.trim();
    if (trimmed === "") {
      setHits([]);
      setError(null);
      setLoading(false);
      return;
    }
    const controller = new AbortController();
    setLoading(true);
    setError(null);
    const timer = window.setTimeout(() => {
      void api.search
        .query(trimmed, {
          kind: "messages",
          roomId,
          limit: 20,
          signal: controller.signal,
        })
        .then((response) => {
          if (controller.signal.aborted) {
            return;
          }
          setHits(response.messages);
          setActiveIndex(0);
          setLoading(false);
        })
        .catch((cause: unknown) => {
          if (controller.signal.aborted) {
            return;
          }
          setError(errorMessage(cause));
          setHits([]);
          setLoading(false);
        });
    }, 200);
    return () => {
      window.clearTimeout(timer);
      controller.abort();
    };
  }, [query, roomId]);

  const items = buildRoomSearchItems(hits);

  const handleKeyDown = (event: React.KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Escape") {
      event.preventDefault();
      onClose();
      return;
    }
    if (event.key === "ArrowDown") {
      event.preventDefault();
      setActiveIndex((current) => nextResultIndex(current, items.length, 1));
      return;
    }
    if (event.key === "ArrowUp") {
      event.preventDefault();
      setActiveIndex((current) => nextResultIndex(current, items.length, -1));
      return;
    }
    if (event.key === "Enter") {
      event.preventDefault();
      const item = items[activeIndex];
      if (item !== undefined) {
        onJump(item.messageId);
      }
    }
  };

  return (
    <div className="room-search" role="search">
      <div className="room-search-bar">
        <input
          ref={inputRef}
          type="search"
          className="input room-search-input"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          onKeyDown={handleKeyDown}
          placeholder="搜索房间消息"
          aria-label="搜索房间消息"
        />
        {loading && <span className="room-search-status">搜索中…</span>}
        {!loading && query.trim() !== "" && error === null && (
          <span className="room-search-status">{items.length} 条</span>
        )}
        <button
          type="button"
          className="btn btn-ghost btn-sm"
          onClick={onClose}
          aria-label="关闭搜索"
        >
          关闭
        </button>
      </div>

      {error !== null && (
        <p className="banner error" role="alert">
          搜索暂不可用
        </p>
      )}

      {items.length > 0 && (
        <ul className="room-search-results" role="listbox" aria-label="搜索结果">
          {items.map((item, index) => (
            <li key={item.id} role="presentation">
              <button
                type="button"
                role="option"
                aria-selected={index === activeIndex}
                className={
                  index === activeIndex
                    ? "room-search-option is-active"
                    : "room-search-option"
                }
                onMouseEnter={() => setActiveIndex(index)}
                onClick={() => onJump(item.messageId)}
              >
                <span className="room-search-snippet">
                  {parseHighlightedSnippet(item.snippet).map((part, partIndex) =>
                    part.match ? (
                      <mark key={partIndex}>{part.text}</mark>
                    ) : (
                      <span key={partIndex}>{part.text}</span>
                    ),
                  )}
                </span>
                <span className="room-search-meta">
                  {item.senderName ?? "我"} ·{" "}
                  {formatSearchTime(item.createdAt)}
                </span>
              </button>
            </li>
          ))}
        </ul>
      )}

      {!loading &&
        error === null &&
        query.trim() !== "" &&
        items.length === 0 && (
          <p className="room-search-empty">没有匹配消息</p>
        )}
    </div>
  );
}
