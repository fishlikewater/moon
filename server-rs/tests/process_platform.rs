//! Unix 进程组与终端登录脚本的集成测试；其他平台编译为空。
#![cfg(unix)]

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use moon_server::process;
use tokio::io::{AsyncBufReadExt, BufReader};

/// 父进程被终止后，它派生的孙进程必须一同退出。
#[tokio::test]
async fn terminate_tree_kills_grandchildren() {
    let mut child = process::command("sh")
        .args(["-c", "sleep 60 & echo $!; wait"])
        .stdout(Stdio::piped())
        .spawn()
        .expect("应能启动测试 sh");
    let stdout = child.stdout.take().expect("stdout 应可读");
    let mut lines = BufReader::new(stdout).lines();
    let pid_line = lines
        .next_line()
        .await
        .expect("应能读取孙进程 pid")
        .expect("应输出孙进程 pid");
    let grandchild: i32 = pid_line.trim().parse().expect("孙进程 pid 应为整数");

    process::terminate_tree(&mut child).await;

    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        // SAFETY: 只查询测试自己启动的子进程是否存在。
        let alive = unsafe { libc::kill(grandchild, 0) } == 0;
        if !alive {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "孙进程 {grandchild} 在进程组终止后仍存活"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// 登录脚本必须包含 cd、合法 env 与单引号转义后的命令参数。
#[test]
fn login_script_contains_cwd_env_and_quoted_command() {
    let env = BTreeMap::from([
        ("TOKEN".to_string(), "a b".to_string()),
        ("BAD KEY".to_string(), "x".to_string()),
    ]);
    let script = process::login_shell_script(
        "node",
        &["agent.mjs".to_string(), "it's".to_string()],
        &env,
        Path::new("/tmp/work dir"),
    );

    assert!(
        script.starts_with("cd '/tmp/work dir' && "),
        "脚本应先进入工作目录：{script}"
    );
    assert!(script.contains("export TOKEN='a b'"), "env 应导出：{script}");
    assert!(!script.contains("BAD KEY"), "非法 env 键应跳过：{script}");
    assert!(
        script.contains("exec 'node' 'agent.mjs' 'it'\\''s'"),
        "命令与参数应单引号转义：{script}"
    );
}

/// 终端探测按固定顺序选择；发行版 helper 优先于 xterm。
#[test]
fn terminal_probe_prefers_distribution_helper() {
    let (program, args) = process::pick_linux_terminal_with(|name| {
        matches!(name, "gnome-terminal" | "xterm")
    });
    assert_eq!(program, "gnome-terminal");
    assert_eq!(args, &["--"][..]);
}

#[test]
fn terminal_probe_falls_back_to_xterm() {
    let (program, args) = process::pick_linux_terminal_with(|_| false);
    assert_eq!(program, "xterm");
    assert_eq!(args, &["-e"][..]);
}
