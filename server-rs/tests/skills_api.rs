//! 房间主工作区技能发现与按名读取 API 的集成测试。

mod common;

use std::path::Path;

use axum::http::StatusCode;
use common::{delete, get, post, setup_with_adapter, TestApp};
use serde_json::json;

fn write_file(root: &Path, relative: &str, content: &[u8]) -> std::path::PathBuf {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(&path, content).unwrap();
    path
}

async fn create_workspace_room(
    app: &TestApp,
    name: &str,
    dirs: &[&Path],
    member_ids: &[i64],
) -> i64 {
    let response = post(
        app,
        "/api/rooms",
        json!({
            "name": name,
            "workspaceDirs": dirs.iter().map(|dir| dir.to_string_lossy()).collect::<Vec<_>>(),
            "memberIds": member_ids,
            "permissionMode": "auto",
        }),
    )
    .await;
    assert_eq!(response.status, StatusCode::CREATED, "{:?}", response.body);
    response.body["id"].as_i64().unwrap()
}

fn canonical_str(path: &Path) -> String {
    std::fs::canonicalize(path)
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn create_skill(workspace: &Path, name: &str, content: &str) -> std::path::PathBuf {
    write_file(
        workspace,
        &format!(".agents/skills/{name}/SKILL.md"),
        content.as_bytes(),
    )
}

#[tokio::test]
async fn lists_skills_sorted_with_metadata() {
    let app = setup_with_adapter(None).await;
    let workspace = app.dir.path().join("skills-workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let alpha_content =
        "---\nname: alpha-real\ndescription: \"Quoted desc\"\n---\n# Alpha\n\nAlpha body\n";
    let beta_content = "# Beta Skill\n\nBeta body\n";
    let alpha_path = create_skill(&workspace, "alpha", alpha_content);
    let beta_path = create_skill(&workspace, "beta", beta_content);
    let room_id = create_workspace_room(&app, "技能房间", &[&workspace], &[]).await;

    let response = get(&app, &format!("/api/rooms/{room_id}/skills")).await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    assert_eq!(response.body["roomId"], room_id);
    assert_eq!(
        response.body["workspaceDir"].as_str().unwrap(),
        workspace.to_string_lossy()
    );
    assert_eq!(response.body["available"], true);
    assert_eq!(response.body["exists"], true);

    let skills = response.body["skills"].as_array().unwrap();
    assert_eq!(skills.len(), 2, "{skills:?}");
    assert_eq!(skills[0]["name"], "alpha");
    assert_eq!(skills[0]["description"], "Quoted desc");
    assert_eq!(skills[0]["path"], canonical_str(&alpha_path));
    assert_eq!(skills[0]["chars"], alpha_content.chars().count());
    assert_eq!(skills[1]["name"], "beta");
    assert_eq!(skills[1]["description"], "Beta Skill");
    assert_eq!(skills[1]["path"], canonical_str(&beta_path));
    assert_eq!(skills[1]["chars"], beta_content.chars().count());
    assert_eq!(response.body["total"], 2);
    assert_eq!(response.body["truncated"], false);
    assert_eq!(response.body["limit"], 20);
    assert_eq!(response.body["maxSkillBytes"], 65536);

    let expected_index = format!(
        "- alpha: Quoted desc ({})\n- beta: Beta Skill ({})\n",
        canonical_str(&alpha_path),
        canonical_str(&beta_path)
    );
    assert_eq!(response.body["indexChars"], expected_index.chars().count());
}

#[tokio::test]
async fn missing_skills_dir_returns_empty_list() {
    let app = setup_with_adapter(None).await;
    let workspace = app.dir.path().join("no-skills-workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let room_id = create_workspace_room(&app, "空技能房间", &[&workspace], &[]).await;

    let response = get(&app, &format!("/api/rooms/{room_id}/skills")).await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    assert_eq!(response.body["available"], true);
    assert_eq!(response.body["exists"], false);
    assert_eq!(response.body["skills"], json!([]));
    assert_eq!(response.body["total"], 0);
    assert_eq!(response.body["truncated"], false);
    assert_eq!(response.body["indexChars"], 0);
}

#[tokio::test]
async fn deleted_workspace_reports_unavailable() {
    let app = setup_with_adapter(None).await;
    let workspace = app.dir.path().join("deleted-workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    create_skill(&workspace, "alpha", "# Alpha\n");
    let room_id = create_workspace_room(&app, "已删工作区", &[&workspace], &[]).await;
    std::fs::remove_dir_all(&workspace).unwrap();

    let response = get(&app, &format!("/api/rooms/{room_id}/skills")).await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    assert_eq!(response.body["available"], false);
    assert_eq!(response.body["exists"], false);
    assert_eq!(response.body["skills"], json!([]));
    assert_eq!(response.body["total"], 0);
}

#[tokio::test]
async fn caps_listing_at_twenty_skills() {
    let app = setup_with_adapter(None).await;
    let workspace = app.dir.path().join("many-skills-workspace");
    for index in 0..21 {
        create_skill(
            &workspace,
            &format!("skill{index:02}"),
            &format!("# Skill {index}\n"),
        );
    }
    let room_id = create_workspace_room(&app, "技能上限房间", &[&workspace], &[]).await;

    let response = get(&app, &format!("/api/rooms/{room_id}/skills")).await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    let skills = response.body["skills"].as_array().unwrap();
    assert_eq!(skills.len(), 20, "最多返回 20 条");
    assert_eq!(response.body["total"], 21);
    assert_eq!(response.body["truncated"], true);
    assert_eq!(skills[0]["name"], "skill00");
    assert_eq!(skills[19]["name"], "skill19");

    let mut expected_index = String::new();
    for index in 0..20 {
        let path =
            canonical_str(&workspace.join(format!(".agents/skills/skill{index:02}/SKILL.md")));
        expected_index.push_str(&format!("- skill{index:02}: Skill {index} ({path})\n"));
    }
    assert_eq!(response.body["indexChars"], expected_index.chars().count());
}

#[tokio::test]
async fn long_descriptions_truncate_index_at_4096_chars() {
    let app = setup_with_adapter(None).await;
    let workspace = app.dir.path().join("long-skills-workspace");
    let description = "d".repeat(200);
    for index in 0..20 {
        let content =
            format!("---\nname: skill{index:02}\ndescription: {description}\n---\n# Skill\n");
        create_skill(&workspace, &format!("skill{index:02}"), &content);
    }
    let room_id = create_workspace_room(&app, "长描述房间", &[&workspace], &[]).await;

    let response = get(&app, &format!("/api/rooms/{room_id}/skills")).await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    let skills = response.body["skills"].as_array().unwrap();
    assert!(skills.len() < 20, "索引超限后应截断：{skills:?}");
    assert_eq!(response.body["total"], 20);
    assert_eq!(response.body["truncated"], true);
    assert!(
        response.body["indexChars"].as_u64().unwrap() <= 4096,
        "indexChars 不得超过 4096：{}",
        response.body["indexChars"]
    );
    for skill in skills {
        assert_eq!(skill["description"].as_str().unwrap().chars().count(), 200);
    }
}

#[tokio::test]
async fn reads_skill_content_by_name() {
    let app = setup_with_adapter(None).await;
    let workspace = app.dir.path().join("read-skill-workspace");
    let content = "---\nname: alpha\ndescription: \"Quoted desc\"\n---\n# Alpha\n\nAlpha body\n";
    let alpha_path = create_skill(&workspace, "alpha", content);
    let room_id = create_workspace_room(&app, "读取技能房间", &[&workspace], &[]).await;

    let response = get(&app, &format!("/api/rooms/{room_id}/skills/alpha")).await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    assert_eq!(response.body["name"], "alpha");
    assert_eq!(response.body["path"], canonical_str(&alpha_path));
    assert_eq!(response.body["content"], content);
    assert_eq!(response.body["chars"], content.chars().count());
    assert_eq!(response.body["limit"], 65536);
}

#[tokio::test]
async fn rejects_invalid_skill_name() {
    let app = setup_with_adapter(None).await;
    let workspace = app.dir.path().join("invalid-name-workspace");
    create_skill(&workspace, "alpha", "# Alpha\n");
    let room_id = create_workspace_room(&app, "非法名房间", &[&workspace], &[]).await;

    let response = get(&app, &format!("/api/rooms/{room_id}/skills/bad%20name")).await;
    assert_eq!(
        response.status,
        StatusCode::BAD_REQUEST,
        "{:?}",
        response.body
    );
    assert_eq!(response.body["error"]["code"], "VALIDATION_FAILED");

    // 显式拒绝 `.`/`..`：字符集本身允许这两个名字，只能靠专用分支拦截。
    for name in ["%2e", "%2e%2e"] {
        let response = get(&app, &format!("/api/rooms/{room_id}/skills/{name}")).await;
        assert_eq!(
            response.status,
            StatusCode::BAD_REQUEST,
            "{name}: {:?}",
            response.body
        );
        assert_eq!(response.body["error"]["code"], "VALIDATION_FAILED");
    }
}

#[tokio::test]
async fn missing_skill_returns_404() {
    let app = setup_with_adapter(None).await;
    let workspace = app.dir.path().join("missing-skill-workspace");
    create_skill(&workspace, "alpha", "# Alpha\n");
    let room_id = create_workspace_room(&app, "缺失技能房间", &[&workspace], &[]).await;

    let response = get(&app, &format!("/api/rooms/{room_id}/skills/missing")).await;
    assert_eq!(
        response.status,
        StatusCode::NOT_FOUND,
        "{:?}",
        response.body
    );
    assert_eq!(response.body["error"]["code"], "NOT_FOUND");
}

#[tokio::test]
async fn rejects_skill_over_64_kib() {
    let app = setup_with_adapter(None).await;
    let workspace = app.dir.path().join("big-skill-workspace");
    let mut content = vec![b'a'; 64 * 1024 + 1];
    content.push(b'\n');
    write_file(&workspace, ".agents/skills/big/SKILL.md", &content);
    let room_id = create_workspace_room(&app, "超大技能房间", &[&workspace], &[]).await;

    let response = get(&app, &format!("/api/rooms/{room_id}/skills/big")).await;
    assert_eq!(
        response.status,
        StatusCode::BAD_REQUEST,
        "{:?}",
        response.body
    );
    assert_eq!(response.body["error"]["code"], "VALIDATION_FAILED");
    assert_eq!(response.body["error"]["message"], "技能文件超过 64 KiB");
}

#[tokio::test]
async fn oversized_skill_is_skipped_from_listing() {
    let app = setup_with_adapter(None).await;
    let workspace = app.dir.path().join("oversized-listing-workspace");
    create_skill(&workspace, "alpha", "# Alpha\n");
    write_file(
        &workspace,
        ".agents/skills/big/SKILL.md",
        &vec![b'a'; 64 * 1024 + 1],
    );
    let room_id = create_workspace_room(&app, "超大技能列表房间", &[&workspace], &[]).await;

    let response = get(&app, &format!("/api/rooms/{room_id}/skills")).await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    let skills = response.body["skills"].as_array().unwrap();
    assert_eq!(skills.len(), 1, "{skills:?}");
    assert_eq!(skills[0]["name"], "alpha");
    assert_eq!(response.body["total"], 1);
}

#[tokio::test]
async fn rejects_non_utf8_skill() {
    let app = setup_with_adapter(None).await;
    let workspace = app.dir.path().join("non-utf8-workspace");
    write_file(&workspace, ".agents/skills/broken/SKILL.md", &[0xff, 0xfe]);
    let room_id = create_workspace_room(&app, "非 UTF-8 房间", &[&workspace], &[]).await;

    let response = get(&app, &format!("/api/rooms/{room_id}/skills/broken")).await;
    assert_eq!(
        response.status,
        StatusCode::BAD_REQUEST,
        "{:?}",
        response.body
    );
    assert_eq!(response.body["error"]["code"], "VALIDATION_FAILED");
    assert_eq!(response.body["error"]["message"], "技能文件不是 UTF-8 文本");
}

#[tokio::test]
async fn unknown_room_returns_404() {
    let app = setup_with_adapter(None).await;

    let list = get(&app, "/api/rooms/999999/skills").await;
    assert_eq!(list.status, StatusCode::NOT_FOUND, "{:?}", list.body);
    assert_eq!(list.body["error"]["code"], "NOT_FOUND");

    let read = get(&app, "/api/rooms/999999/skills/alpha").await;
    assert_eq!(read.status, StatusCode::NOT_FOUND, "{:?}", read.body);
    assert_eq!(read.body["error"]["code"], "NOT_FOUND");
}

#[cfg(unix)]
#[tokio::test]
async fn skips_symlinked_skill_dirs_and_files() {
    use std::os::unix::fs::symlink;

    let app = setup_with_adapter(None).await;
    let workspace = app.dir.path().join("symlink-workspace");
    create_skill(&workspace, "real", "# Real\n");
    let skills_dir = workspace.join(".agents/skills");
    let real_dir = skills_dir.join("real");
    symlink(&real_dir, skills_dir.join("linkdir")).unwrap();
    let linkfile_dir = skills_dir.join("linkfile");
    std::fs::create_dir_all(&linkfile_dir).unwrap();
    symlink(real_dir.join("SKILL.md"), linkfile_dir.join("SKILL.md")).unwrap();
    let room_id = create_workspace_room(&app, "符号链接房间", &[&workspace], &[]).await;

    let response = get(&app, &format!("/api/rooms/{room_id}/skills")).await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    let skills = response.body["skills"].as_array().unwrap();
    assert_eq!(skills.len(), 1, "{skills:?}");
    assert_eq!(skills[0]["name"], "real");
    assert_eq!(response.body["total"], 1);

    let linked_dir = get(&app, &format!("/api/rooms/{room_id}/skills/linkdir")).await;
    assert_eq!(
        linked_dir.status,
        StatusCode::NOT_FOUND,
        "{:?}",
        linked_dir.body
    );
    let linked_file = get(&app, &format!("/api/rooms/{room_id}/skills/linkfile")).await;
    assert_eq!(
        linked_file.status,
        StatusCode::NOT_FOUND,
        "{:?}",
        linked_file.body
    );
}

#[tokio::test]
async fn deletes_skill_directory_and_updates_listing() {
    let app = setup_with_adapter(None).await;
    let workspace = app.dir.path().join("delete-workspace");
    create_skill(&workspace, "alpha", "# Alpha\n");
    let beta_path = create_skill(&workspace, "beta", "# Beta\n");
    write_file(&workspace, "notes.txt", b"keep me");
    let extra_workspace = app.dir.path().join("delete-extra-workspace");
    create_skill(&extra_workspace, "alpha", "# Alpha elsewhere\n");
    let room_id = create_workspace_room(
        &app,
        "删除技能房间",
        &[&workspace, &extra_workspace],
        &[],
    )
    .await;
    let alpha_dir = workspace.join(".agents/skills/alpha");

    let response = delete(&app, &format!("/api/rooms/{room_id}/skills/alpha")).await;
    assert_eq!(response.status, StatusCode::NO_CONTENT, "{:?}", response.body);
    assert!(
        std::fs::metadata(&alpha_dir).is_err(),
        "技能目录应当被删除"
    );

    let listing = get(&app, &format!("/api/rooms/{room_id}/skills")).await;
    assert_eq!(listing.status, StatusCode::OK, "{:?}", listing.body);
    let skills = listing.body["skills"].as_array().unwrap();
    assert_eq!(skills.len(), 1, "{skills:?}");
    assert_eq!(skills[0]["name"], "beta");
    assert_eq!(listing.body["total"], 1);
    // 兄弟技能、工作区其他文件与附加工作区的同名技能都不受影响。
    assert_eq!(canonical_str(&beta_path), skills[0]["path"]);
    assert!(workspace.join("notes.txt").is_file());
    assert!(extra_workspace.join(".agents/skills/alpha/SKILL.md").is_file());

    let missing = delete(&app, &format!("/api/rooms/{room_id}/skills/alpha")).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND, "{:?}", missing.body);
    assert_eq!(missing.body["error"]["code"], "NOT_FOUND");
}

#[tokio::test]
async fn delete_rejects_invalid_names_and_unknown_room() {
    let app = setup_with_adapter(None).await;
    let workspace = app.dir.path().join("delete-invalid-workspace");
    create_skill(&workspace, "alpha", "# Alpha\n");
    let room_id = create_workspace_room(&app, "删除非法名房间", &[&workspace], &[]).await;

    let response = delete(&app, &format!("/api/rooms/{room_id}/skills/bad%20name")).await;
    assert_eq!(
        response.status,
        StatusCode::BAD_REQUEST,
        "{:?}",
        response.body
    );
    assert_eq!(response.body["error"]["code"], "VALIDATION_FAILED");

    for name in ["%2e", "%2e%2e"] {
        let response = delete(&app, &format!("/api/rooms/{room_id}/skills/{name}")).await;
        assert_eq!(
            response.status,
            StatusCode::BAD_REQUEST,
            "{name}: {:?}",
            response.body
        );
        assert_eq!(response.body["error"]["code"], "VALIDATION_FAILED");
    }

    let unknown = delete(&app, "/api/rooms/999999/skills/alpha").await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND, "{:?}", unknown.body);
    assert_eq!(unknown.body["error"]["code"], "NOT_FOUND");
}

#[tokio::test]
async fn delete_requires_existing_skill_file() {
    let app = setup_with_adapter(None).await;
    let workspace = app.dir.path().join("delete-non-skill-workspace");
    create_skill(&workspace, "alpha", "# Alpha\n");
    write_file(
        &workspace,
        ".agents/skills/notaskill/keep.txt",
        b"not a skill",
    );
    let room_id =
        create_workspace_room(&app, "删除非技能目录", &[&workspace], &[]).await;

    let response = delete(&app, &format!("/api/rooms/{room_id}/skills/notaskill")).await;
    assert_eq!(
        response.status,
        StatusCode::NOT_FOUND,
        "{:?}",
        response.body
    );
    assert_eq!(response.body["error"]["code"], "NOT_FOUND");
    // 非技能目录必须保留，防止把技能根下任意直接子目录当成技能删除。
    assert!(workspace
        .join(".agents/skills/notaskill/keep.txt")
        .is_file());

    let listing = get(&app, &format!("/api/rooms/{room_id}/skills")).await;
    assert_eq!(listing.status, StatusCode::OK, "{:?}", listing.body);
    let skills = listing.body["skills"].as_array().unwrap();
    assert_eq!(skills.len(), 1, "{skills:?}");
    assert_eq!(skills[0]["name"], "alpha");
}

#[cfg(unix)]
#[tokio::test]
async fn delete_rejects_symlinked_skill_directory() {
    use std::os::unix::fs::symlink;

    let app = setup_with_adapter(None).await;
    let workspace = app.dir.path().join("delete-symlink-workspace");
    create_skill(&workspace, "real", "# Real\n");
    let skills_dir = workspace.join(".agents/skills");
    let real_dir = skills_dir.join("real");
    symlink(&real_dir, skills_dir.join("linkdir")).unwrap();
    let room_id = create_workspace_room(&app, "删除符号链接房间", &[&workspace], &[]).await;

    let response = delete(&app, &format!("/api/rooms/{room_id}/skills/linkdir")).await;
    assert_eq!(
        response.status,
        StatusCode::NOT_FOUND,
        "{:?}",
        response.body
    );
    assert!(real_dir.join("SKILL.md").is_file(), "链接目标必须保留");
}
