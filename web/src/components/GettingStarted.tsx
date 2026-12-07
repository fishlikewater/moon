import { useEffect, useState } from "react";
import { Link, useNavigate } from "react-router-dom";
import type { OnboardingStatus } from "@moon/shared";
import { api, errorMessage } from "../api/client";

/** 隐藏标记只存在本机；完成度始终以服务端计数为准。 */
export const GETTING_STARTED_DISMISSED_KEY = "moon.gettingStarted.dismissed";

function readDismissed(): boolean {
  try {
    return window.localStorage.getItem(GETTING_STARTED_DISMISSED_KEY) === "1";
  } catch {
    return false;
  }
}

function persistDismissed(): void {
  try {
    window.localStorage.setItem(GETTING_STARTED_DISMISSED_KEY, "1");
  } catch {
    // 隐私模式等写入失败时，本次仍按已隐藏渲染。
  }
}

/**
 * 首次使用四步清单：配模型 → 建智能体 → 建房间 → 发第一条。
 *
 * 只负责展示、导航与示例房间入口；每一步是否完成由服务端快照决定。
 * 全部完成或用户手动隐藏后不再渲染，不做全屏 tour。
 */
export function GettingStarted() {
  const navigate = useNavigate();
  const [status, setStatus] = useState<OnboardingStatus | null>(null);
  const [dismissed, setDismissed] = useState(readDismissed);
  const [creating, setCreating] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    void api.onboarding
      .status()
      .then((next) => {
        if (!cancelled) {
          setStatus(next);
        }
      })
      .catch(() => {
        // 引导是降级能力：读取失败时静默隐藏，不阻塞首页。
      });
    return () => {
      cancelled = true;
    };
  }, []);

  if (dismissed || status === null) {
    return null;
  }

  const hide = () => {
    persistDismissed();
    setDismissed(true);
  };

  const createSampleRoom = async () => {
    setCreating(true);
    setError(null);
    try {
      const room = await api.onboarding.createSampleRoom();
      navigate(`/rooms/${room.id}`);
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setCreating(false);
    }
  };

  const steps = [
    {
      key: "providers",
      title: "配置模型",
      description: "连接 OpenAI / Anthropic 兼容的模型供应商。",
      done: status.providers > 0,
      action: (
        <Link className="btn btn-secondary btn-sm" to="/models">
          配置模型
        </Link>
      ),
    },
    {
      key: "agents",
      title: "创建智能体",
      description: "描述职责与风格，创建你的第一个成员。",
      done: status.agents > 0,
      action: (
        <Link className="btn btn-secondary btn-sm" to="/agents/builder">
          创建智能体
        </Link>
      ),
    },
    {
      key: "rooms",
      title: "创建房间",
      description: "把成员拉进同一个工作空间；示例房间可随时删除。",
      done: status.rooms > 0,
      action: (
        <>
          <Link className="btn btn-secondary btn-sm" to="/rooms?new=1">
            新建房间
          </Link>
          <button
            type="button"
            className="btn btn-ghost btn-sm"
            onClick={() => void createSampleRoom()}
            disabled={creating}
          >
            {creating ? "创建中…" : "创建示例房间"}
          </button>
        </>
      ),
    },
    {
      key: "message",
      title: "发出第一条消息",
      description: "在房间里分配一个任务，看看协作如何开始。",
      done: status.userMessages > 0,
      action:
        status.firstRoomId === null ? (
          <Link className="btn btn-secondary btn-sm" to="/rooms">
            去房间
          </Link>
        ) : (
          <Link
            className="btn btn-secondary btn-sm"
            to={`/rooms/${status.firstRoomId}`}
          >
            去发消息
          </Link>
        ),
    },
  ];

  const doneCount = steps.filter((step) => step.done).length;
  if (doneCount === steps.length) {
    return null;
  }

  return (
    <section className="getting-started" aria-labelledby="getting-started-title">
      <header className="getting-started-head">
        <div>
          <h2 className="getting-started-title" id="getting-started-title">
            开始使用 Moon
          </h2>
          <p className="field-hint">
            四步完成基本配置，全部完成后自动隐藏。
          </p>
        </div>
        <div className="getting-started-meta">
          <span className="getting-started-progress">
            {doneCount}/{steps.length}
          </span>
          <button type="button" className="btn btn-ghost btn-sm" onClick={hide}>
            隐藏引导
          </button>
        </div>
      </header>

      <ol className="getting-started-steps">
        {steps.map((step, index) => (
          <li
            key={step.key}
            className={
              step.done ? "getting-started-step is-done" : "getting-started-step"
            }
          >
            <span className="getting-started-marker" aria-hidden="true">
              {step.done ? "✓" : index + 1}
            </span>
            <div className="getting-started-body">
              <p className="getting-started-step-title">
                {step.title}
                {step.done && <span className="visually-hidden">（已完成）</span>}
              </p>
              <p className="field-hint">{step.description}</p>
            </div>
            {!step.done && (
              <div className="getting-started-actions">{step.action}</div>
            )}
          </li>
        ))}
      </ol>

      {error !== null && (
        <p className="banner error" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
