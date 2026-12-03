//! 房间技能索引注入提示词与上下文预览预算的集成测试。

mod common;

use std::path::Path;
use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use common::{create_agent, get, post, setup_with_adapter, wait_for_runs, TestApp};
use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::domain::agent::{Agent, BuiltinAgentRole, HarnessKind};
use moon_server::domain::run_event::{RunEvent, RunInput};
use moon_server::services::skills::SKILL_INDEX_HEADER;
use serde_json::{json, Value};

struct RecordingAdapter {
    inputs: Arc<Mutex<Vec<RunInput>>>,
}

impl HarnessAdapter for RecordingAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, input: RunInput) -> EventStream {
        self.inputs.lock().unwrap().push(input);
        Box::pin(tokio_stream::iter(vec![Ok(RunEvent::Final(
            "完成".to_string(),
        ))]))
    }
}

fn recording_factory() -> (AdapterFactory, Arc<Mutex<Vec<RunInput>>>) {
    let inputs = Arc::new(Mutex::new(Vec::new()));
    let captured = inputs.clone();
    let factory: AdapterFactory = Arc::new(move |_agent: &Agent| {
        Ok(Arc::new(RecordingAdapter {
            inputs: captured.clone(),
        }))
    });
    (factory, inputs)
}

/// 写入技能并返回 canonical 的 `SKILL.md` 绝对路径。
fn write_skill(workspace: &Path, name: &str, description: &str) -> String {
    let path = workspace.join(format!(".agents/skills/{name}/SKILL.md"));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        format!("---\nname: {name}\ndescription: \"{description}\"\n---\n# {name}\n"),
    )
    .unwrap();
    std::fs::canonicalize(&path)
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

async fn create_workspace_room(
    app: &TestApp,
    workspace: &Path,
    member_ids: &[i64],
    no_mention_mode: &str,
) -> i64 {
    let response = post(
        app,
        "/api/rooms",
        json!({
            "name": "技能提示词房间",
            "workspaceDirs": [workspace.to_string_lossy()],
            "memberIds": member_ids,
            "permissionMode": "auto",
            "noMentionMode": no_mention_mode,
        }),
    )
    .await;
    assert_eq!(response.status, StatusCode::CREATED, "{:?}", response.body);
    response.body["id"].as_i64().unwrap()
}

async fn send_message(app: &TestApp, room_id: i64, content: &str) {
    let response = post(
        app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": content }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED, "{:?}", response.body);
}

async fn create_agent_with_skills(
    app: &TestApp,
    name: &str,
    skills: serde_json::Value,
) -> i64 {
    let response = post(
        app,
        "/api/agents",
        json!({
            "name": name,
            "persona": format!("{name} 的人设"),
            "harness": "fake",
            "skills": skills,
        }),
    )
    .await;
    assert_eq!(response.status, StatusCode::CREATED, "{:?}", response.body);
    response.body["id"].as_i64().unwrap()
}

#[tokio::test]
async fn room_chat_prompt_contains_skill_index() {
    let (factory, inputs) = recording_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "技能助手").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let workspace = app.dir.path().join("skills-workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let skill_path = write_skill(&workspace, "alpha", "Alpha desc");
    let room_id = create_workspace_room(&app, &workspace, &[agent_id], "mentioned").await;

    send_message(&app, room_id, "@技能助手 你好").await;
    wait_for_runs(&app, room_id, 1).await;

    let captured = inputs.lock().unwrap();
    assert_eq!(captured.len(), 1, "应只产生一次成员运行");
    let input = &captured[0];
    assert_eq!(
        input.prompt.matches(SKILL_INDEX_HEADER).count(),
        1,
        "索引段应只出现一次：{}",
        input.prompt
    );
    assert!(
        input
            .prompt
            .contains(&format!("- alpha: Alpha desc ({skill_path})")),
        "索引行缺失：{}",
        input.prompt
    );
    let index_pos = input.prompt.find(SKILL_INDEX_HEADER).unwrap();
    let history_pos = input.prompt.find("房间最近对话").unwrap();
    assert!(
        index_pos < history_pos,
        "索引必须位于「房间最近对话」之前：{}",
        input.prompt
    );
    assert!(
        input.prompt[index_pos..].contains("你好"),
        "当前指令应位于索引段之后：{}",
        input.prompt
    );

    let system_prompt = input.system_prompt.as_deref().unwrap();
    assert!(
        system_prompt.contains("技能助手 的人设"),
        "系统提示词应保留人设：{system_prompt}"
    );
    assert!(!system_prompt.contains(SKILL_INDEX_HEADER));
    assert!(!system_prompt.contains(&skill_path));
}

#[tokio::test]
async fn no_skills_keeps_prompt_without_index() {
    let (factory, inputs) = recording_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "无技能助手").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let workspace = app.dir.path().join("plain-workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let room_id = create_workspace_room(&app, &workspace, &[agent_id], "mentioned").await;

    send_message(&app, room_id, "@无技能助手 你好").await;
    wait_for_runs(&app, room_id, 1).await;

    let captured = inputs.lock().unwrap();
    assert!(
        !captured[0].prompt.contains(SKILL_INDEX_HEADER),
        "无技能时不得出现索引：{}",
        captured[0].prompt
    );
}

#[tokio::test]
async fn moderator_chat_prompt_contains_skill_index() {
    let (factory, inputs) = recording_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "普通成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let workspace = app.dir.path().join("moderator-skills-workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let skill_path = write_skill(&workspace, "alpha", "Alpha desc");
    let room_id = create_workspace_room(&app, &workspace, &[agent_id], "moderator").await;

    // 无 @ 消息由内置主持人接管，走主持人专用提示词。
    send_message(&app, room_id, "帮我看看有什么技能").await;
    wait_for_runs(&app, room_id, 1).await;

    let captured = inputs.lock().unwrap();
    assert_eq!(captured.len(), 1, "应只产生一次主持人运行");
    let prompt = &captured[0].prompt;
    assert_eq!(
        prompt.matches(SKILL_INDEX_HEADER).count(),
        1,
        "主持人提示词索引段应只出现一次：{prompt}"
    );
    assert!(
        prompt.contains(&format!("- alpha: Alpha desc ({skill_path})")),
        "主持人提示词缺少索引行：{prompt}"
    );
    let index_pos = prompt.find(SKILL_INDEX_HEADER).unwrap();
    let member_pos = prompt.find("房间其他成员").unwrap();
    let history_pos = prompt.find("最近对话").unwrap();
    assert!(
        member_pos < index_pos && index_pos < history_pos,
        "主持人索引必须位于成员列表之后、「最近对话」之前：{prompt}"
    );
}

#[tokio::test]
async fn context_preview_counts_skill_index() {
    let app = setup_with_adapter(None).await;
    let agent = create_agent(&app, "预览助手").await;
    let agent_id = agent["id"].as_i64().unwrap();

    let workspace = app.dir.path().join("preview-skills-workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let skill_path = write_skill(&workspace, "alpha", "Alpha desc");
    let with_skills = create_workspace_room(&app, &workspace, &[agent_id], "mentioned").await;

    let empty_workspace = app.dir.path().join("preview-empty-workspace");
    std::fs::create_dir_all(&empty_workspace).unwrap();
    let without_skills =
        create_workspace_room(&app, &empty_workspace, &[agent_id], "mentioned").await;

    let with_preview = get(
        &app,
        &format!("/api/rooms/{with_skills}/context?agentId={agent_id}&instruction=hi"),
    )
    .await;
    assert_eq!(with_preview.status, StatusCode::OK, "{:?}", with_preview.body);
    let without_preview = get(
        &app,
        &format!("/api/rooms/{without_skills}/context?agentId={agent_id}&instruction=hi"),
    )
    .await;
    assert_eq!(
        without_preview.status,
        StatusCode::OK,
        "{:?}",
        without_preview.body
    );

    let section = format!("{SKILL_INDEX_HEADER}\n- alpha: Alpha desc ({skill_path})");
    let section_chars = section.chars().count() as u64;
    let with_effective = with_preview.body["effectiveChars"].as_u64().unwrap();
    let without_effective = without_preview.body["effectiveChars"].as_u64().unwrap();
    assert!(
        without_effective > 0,
        "空历史仍包含每轮注入的房间信封：{}",
        without_preview.body
    );
    assert_eq!(
        with_effective - without_effective,
        section_chars,
        "技能索引与信封的增量应等于索引段"
    );
}

#[tokio::test]
async fn agent_binding_limits_skill_index_to_bound_skill() {
    let (factory, inputs) = recording_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let agent_id = create_agent_with_skills(&app, "绑定助手", json!(["beta"])).await;
    let workspace = app.dir.path().join("binding-prompt-workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    write_skill(&workspace, "alpha", "Alpha desc");
    let beta_path = write_skill(&workspace, "beta", "Beta desc");
    let room_id = create_workspace_room(&app, &workspace, &[agent_id], "mentioned").await;

    send_message(&app, room_id, "@绑定助手 你好").await;
    wait_for_runs(&app, room_id, 1).await;

    let captured = inputs.lock().unwrap();
    let prompt = &captured[0].prompt;
    assert_eq!(
        prompt.matches(SKILL_INDEX_HEADER).count(),
        1,
        "绑定索引段应只出现一次：{prompt}"
    );
    assert!(
        prompt.contains(&format!("- beta: Beta desc ({beta_path})")),
        "绑定技能应出现在索引中：{prompt}"
    );
    assert!(
        !prompt.contains("- alpha:"),
        "未绑定技能不得进入索引：{prompt}"
    );
}

#[tokio::test]
async fn empty_binding_injects_no_skill_index() {
    let (factory, inputs) = recording_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let agent_id = create_agent_with_skills(&app, "空绑定助手", json!([])).await;
    let workspace = app.dir.path().join("empty-binding-workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    write_skill(&workspace, "alpha", "Alpha desc");
    let room_id = create_workspace_room(&app, &workspace, &[agent_id], "mentioned").await;

    send_message(&app, room_id, "@空绑定助手 你好").await;
    wait_for_runs(&app, room_id, 1).await;

    let captured = inputs.lock().unwrap();
    let prompt = &captured[0].prompt;
    assert!(
        !prompt.contains(SKILL_INDEX_HEADER),
        "[] 绑定不得注入索引：{prompt}"
    );
    assert!(!prompt.contains("- alpha:"), "[] 绑定不得注入技能：{prompt}");
}

#[tokio::test]
async fn context_preview_counts_only_bound_skill() {
    let app = setup_with_adapter(None).await;
    let agent_id = create_agent_with_skills(&app, "绑定预览助手", json!(["beta"])).await;

    let workspace = app.dir.path().join("binding-preview-workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    write_skill(&workspace, "alpha", "Alpha desc");
    let beta_path = write_skill(&workspace, "beta", "Beta desc");
    let room_id = create_workspace_room(&app, &workspace, &[agent_id], "mentioned").await;

    let empty_workspace = app.dir.path().join("binding-preview-empty-workspace");
    std::fs::create_dir_all(&empty_workspace).unwrap();
    let empty_room = create_workspace_room(&app, &empty_workspace, &[agent_id], "mentioned").await;

    let preview = get(
        &app,
        &format!("/api/rooms/{room_id}/context?agentId={agent_id}&instruction=hi"),
    )
    .await;
    assert_eq!(preview.status, StatusCode::OK, "{:?}", preview.body);
    let empty_preview = get(
        &app,
        &format!("/api/rooms/{empty_room}/context?agentId={agent_id}&instruction=hi"),
    )
    .await;
    assert_eq!(
        empty_preview.status,
        StatusCode::OK,
        "{:?}",
        empty_preview.body
    );

    let beta_section = format!("{SKILL_INDEX_HEADER}\n- beta: Beta desc ({beta_path})");
    let beta_chars = beta_section.chars().count() as u64;
    let effective = preview.body["effectiveChars"].as_u64().unwrap();
    let empty_effective = empty_preview.body["effectiveChars"].as_u64().unwrap();
    assert_eq!(
        effective - empty_effective,
        beta_chars,
        "预览 effectiveChars 的增量只含绑定技能段：{}",
        preview.body
    );
}

/// 覆盖 skip_room_context 路径：轮次评审这类自带完整上下文的指令也要前置索引。
struct DelegationAdapter {
    agent_id: i64,
    is_moderator: bool,
    member_id: Arc<Mutex<i64>>,
    runs: Arc<Mutex<Vec<(i64, String)>>>,
}

impl HarnessAdapter for DelegationAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, input: RunInput) -> EventStream {
        self.runs
            .lock()
            .unwrap()
            .push((self.agent_id, input.prompt.clone()));
        let text = if !self.is_moderator {
            "完成".to_string()
        } else if input.prompt.contains("moon-round-review") {
            "```moon-round-review\n{\"decision\":\"stop\",\"reason\":\"完成\",\"summary\":\"完成\"}\n```"
                .to_string()
        } else {
            let member_id = *self.member_id.lock().unwrap();
            format!(
                "```moon-delegation\n{}\n```",
                json!({
                    "summary": "安排工作",
                    "assignments": [{"agentId": member_id, "instruction": "检查技能"}],
                })
            )
        };
        Box::pin(tokio_stream::iter(vec![Ok(RunEvent::Final(text))]))
    }
}

#[tokio::test]
async fn round_review_instruction_prepends_skill_index() {
    let member_id = Arc::new(Mutex::new(0_i64));
    let runs = Arc::new(Mutex::new(Vec::new()));
    let captured_runs = runs.clone();
    let captured_member = member_id.clone();
    let factory: AdapterFactory = Arc::new(move |agent: &Agent| {
        Ok(Arc::new(DelegationAdapter {
            agent_id: agent.id,
            is_moderator: agent.builtin_role == Some(BuiltinAgentRole::Moderator),
            member_id: captured_member.clone(),
            runs: captured_runs.clone(),
        }) as Arc<dyn HarnessAdapter>)
    });
    let app = setup_with_adapter(Some(factory)).await;
    let member = create_agent(&app, "执行成员").await;
    let member_agent_id = member["id"].as_i64().unwrap();
    *member_id.lock().unwrap() = member_agent_id;
    let workspace = app.dir.path().join("delegation-skills-workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let skill_path = write_skill(&workspace, "alpha", "Alpha desc");
    let room_id = create_workspace_room(&app, &workspace, &[member_agent_id], "moderator").await;

    send_message(&app, room_id, "安排成员检查技能").await;
    wait_for_runs(&app, room_id, 2).await;
    let mut awaiting = false;
    for _ in 0..400 {
        let latest = get(&app, &format!("/api/rooms/{room_id}/collaborations/latest")).await;
        if !latest.body.is_null() && latest.body["awaitingStep"] == true {
            let batch_id = latest.body["id"].as_i64().unwrap();
            let continued = post(
                &app,
                &format!("/api/rooms/{room_id}/collaborations/{batch_id}/continue"),
                Value::Null,
            )
            .await;
            assert_eq!(continued.status, StatusCode::OK, "{:?}", continued.body);
            awaiting = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(15)).await;
    }
    assert!(awaiting, "成员完成后批次应等待用户继续复核");
    wait_for_runs(&app, room_id, 3).await;

    let captured = runs.lock().unwrap();
    let review_prompt = captured
        .iter()
        .find(|(_, prompt)| prompt.contains("moon-round-review"))
        .map(|(_, prompt)| prompt.clone())
        .expect("轮次评审运行应被捕获");
    let section = format!("{SKILL_INDEX_HEADER}\n- alpha: Alpha desc ({skill_path})");
    assert!(
        review_prompt.starts_with(&format!("{section}\n\n")),
        "轮次评审指令应前置索引段：{review_prompt}"
    );
    assert!(review_prompt.contains("第 1/3 轮"));
}

