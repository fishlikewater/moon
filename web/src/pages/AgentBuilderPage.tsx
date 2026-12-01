import { Link } from "react-router-dom";
import { PageHeader } from "../components/layout/PageHeader";
import { AgentBuilderChat, AgentBuilderDraftPanel } from "../features/agents";
import { useAgentBuilder } from "../hooks/useAgentBuilder";

/**
 * 智能体创建助手：对话生成草稿，确认后调用现有智能体创建接口。
 *
 * 状态、目录加载、派生与提交都在 useAgentBuilder；聊天区与草稿区
 * 分别由 features/agents 下的组件承接，页面只保留头部、banner 与布局。
 */
export default function AgentBuilderPage() {
  const controller = useAgentBuilder();

  return (
    <section className="page builder-page page-fixed">
      <PageHeader
        className="builder-head"
        backTo="/agents"
        backLabel="智能体"
        title="智能体创建助手"
        subtitle="像聊天一样描述你要的智能体。助手会整理名称、人设与模型，确认草稿后一键创建。"
      />

      {controller.successAgent !== null && (
        <div className="banner success" role="status">
          <span>已创建智能体「{controller.successAgent.name}」。</span>
          <Link className="link-button" to="/agents">
            查看智能体列表 →
          </Link>
        </div>
      )}

      {controller.chatError !== null && (
        <p className="banner error" role="alert">
          {controller.chatError}
        </p>
      )}

      <div className="builder-layout">
        <AgentBuilderChat controller={controller} />
        <AgentBuilderDraftPanel controller={controller} />
      </div>
    </section>
  );
}
