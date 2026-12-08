//! 子进程创建统一入口。
//!
//! 桌面端是 GUI 进程，直接 spawn 控制台程序（codex、git、taskkill 等）会让
//! Windows 新建可见控制台窗口。所有生产子进程必须经 [`command`] 创建；
//! 唯一例外是用户主动触发的终端登录（[`spawn_visible`]）。

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::Path;
#[cfg(any(unix, test))]
use std::path::PathBuf;
#[cfg(any(unix, test))]
use std::time::Duration;
#[cfg(unix)]
use std::sync::OnceLock;

use tokio::process::{Child, Command};

/// Windows `CREATE_NO_WINDOW`：GUI 进程 spawn 控制台程序时不创建可见窗口。
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Windows `CREATE_NEW_CONSOLE`：登录命令必须让用户看到交互提示。
#[cfg(windows)]
const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

/// 创建 tokio 子进程命令；Windows 上隐藏控制台窗口，Unix 上建立独立进程组。
///
/// Unix 的 `process_group(0)` 让子进程成为新进程组组长，终止时可用
/// `killpg` 回收它派生的 MCP/插件子进程；不设时 `-pid` 会误伤 Moon 自己。
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    #[cfg(unix)]
    command.process_group(0);
    command
}

/// 用户主动登录专用的可见控制台命令；其他任何路径不得使用。
fn command_visible(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    command.creation_flags(CREATE_NEW_CONSOLE);
    command
}

/// 以可见终端启动登录命令：立即返回终端宿主进程，由调用方后台回收。
///
/// - Windows：`CREATE_NEW_CONSOLE` 直接启动命令。
/// - macOS：写临时 `.command` 脚本交给 Terminal.app，避免 AppleScript
///   Automation 权限弹窗；脚本一天后由下次登录清理。
/// - Linux：依次探测 x-terminal-emulator/gnome-terminal/konsole/
///   xfce4-terminal/xterm，按各自参数（`-e`/`--`/`-x`）执行 `sh -c <script>`。
pub fn spawn_visible(
    program: impl AsRef<OsStr>,
    args: &[String],
    env: &BTreeMap<String, String>,
    cwd: &Path,
) -> std::io::Result<Child> {
    let program = program.as_ref();
    #[cfg(windows)]
    {
        let mut command = command_visible(program);
        command.args(args).current_dir(cwd);
        for (key, value) in env {
            command.env(key, value);
        }
        command.spawn()
    }
    #[cfg(target_os = "macos")]
    {
        spawn_macos_terminal(program, args, env, cwd)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        spawn_linux_terminal(program, args, env, cwd)
    }
}

/// 结束子进程及其派生进程树：Unix 按独立进程组 `killpg`，Windows 按树 `taskkill`。
///
/// 只杀父进程会留下 MCP/插件孤儿子进程；Unix 侧依赖 [`command`] 的
/// `process_group(0)`，因此这里 `kill(-pid)` 只命中该子进程组。
pub async fn terminate_tree(child: &mut Child) {
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        // SAFETY: 子进程由 command() 以 process_group(0) 创建为组长，
        // 负 pid 表示该进程组，不会命中 Moon 自身。
        unsafe {
            libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
        }
    }
    #[cfg(windows)]
    if let Some(pid) = child.id() {
        let _ = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            command("taskkill")
                .args(["/PID", &pid.to_string(), "/T", "/F"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status(),
        )
        .await;
    }
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), child.kill()).await;
}

/// 生成终端登录脚本：`cd` → `export` env → `exec` 命令，参数全部单引号转义。
pub fn login_shell_script(
    program: &str,
    args: &[String],
    env: &BTreeMap<String, String>,
    cwd: &Path,
) -> String {
    let mut parts = vec![format!("cd {}", crate::domain::harness::quote_posix_arg(&cwd.to_string_lossy()))];
    for (key, value) in env {
        if is_valid_env_key(key) {
            parts.push(format!(
                "export {}={}",
                key,
                crate::domain::harness::quote_posix_arg(value)
            ));
        }
    }
    let mut command = format!("exec {}", crate::domain::harness::quote_posix_arg(program));
    for arg in args {
        command.push(' ');
        command.push_str(&crate::domain::harness::quote_posix_arg(arg));
    }
    parts.push(command);
    parts.join(" && ")
}

/// 环境变量名必须是合法 POSIX 标识符；非法键跳过，避免脚本注入。
fn is_valid_env_key(key: &str) -> bool {
    let mut characters = key.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

/// macOS：写临时 `.command` 脚本并交给 Terminal.app。
#[cfg(target_os = "macos")]
fn spawn_macos_terminal(
    program: &OsStr,
    args: &[String],
    env: &BTreeMap<String, String>,
    cwd: &Path,
) -> std::io::Result<Child> {
    use std::os::unix::fs::PermissionsExt;

    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = std::env::temp_dir();
    cleanup_stale_login_scripts(&dir);
    let sequence = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = dir.join(format!(
        "moon-login-{}-{sequence}.command",
        std::process::id()
    ));
    let script = login_shell_script(&program.to_string_lossy(), args, env, cwd);
    std::fs::write(&path, format!("#!/bin/sh\n{script}\n"))?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))?;
    let mut command = command_visible("open");
    command.args(["-a", "Terminal"]).arg(&path);
    command.spawn()
}

#[cfg(target_os = "macos")]
fn cleanup_stale_login_scripts(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let cutoff = std::time::SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(24 * 60 * 60));
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !name.to_string_lossy().starts_with("moon-login-") {
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .map(|modified| cutoff.map(|cutoff| modified < cutoff).unwrap_or(false))
            .unwrap_or(false);
        if stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Linux 终端模拟器探测顺序：发行版默认 helper 优先，最后 xterm 兜底。
#[cfg(unix)]
const LINUX_TERMINALS: &[(&str, &[&str])] = &[
    ("x-terminal-emulator", &["-e"]),
    ("gnome-terminal", &["--"]),
    ("konsole", &["-e"]),
    ("xfce4-terminal", &["-x"]),
    ("xterm", &["-e"]),
];

/// 按探测函数选择终端；返回 (命令, 前置参数)。
#[cfg(unix)]
pub fn pick_linux_terminal_with(
    available: impl Fn(&str) -> bool,
) -> (&'static str, &'static [&'static str]) {
    LINUX_TERMINALS
        .iter()
        .find(|(program, _)| available(program))
        .copied()
        .unwrap_or(("xterm", &["-e"]))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn spawn_linux_terminal(
    program: &OsStr,
    args: &[String],
    env: &BTreeMap<String, String>,
    cwd: &Path,
) -> std::io::Result<Child> {
    let script = login_shell_script(&program.to_string_lossy(), args, env, cwd);
    let (terminal, terminal_args) =
        pick_linux_terminal_with(|name| crate::adapters::locate::resolve_bare_command(name).is_some());
    let mut command = command_visible(terminal);
    command
        .args(terminal_args)
        .args(["sh", "-c", script.as_str()]);
    command.spawn().map_err(|error| {
        std::io::Error::new(
            error.kind(),
            format!("无法启动终端 {terminal}：{error}"),
        )
    })
}

/// Unix 登录 shell 的 PATH 只探测一次；Windows 上没有该静态。
#[cfg(unix)]
static LOGIN_SHELL_PATH: OnceLock<Option<String>> = OnceLock::new();

/// 启动时调用一次：Unix 上把登录 shell 与常见安装目录并入进程 PATH。
///
/// macOS 从 Finder、Linux 从桌面入口启动时，进程 PATH 通常只有
/// `/usr/bin:/bin:`，Homebrew（`/opt/homebrew/bin`）、nvm 与用户级
/// bin 都不可见；合并后 `locate` 才能找到 node/npx/codex 等命令。
/// Windows 上为空操作，注册表 PATH 解析路径不变。
pub fn augment_process_path() {
    #[cfg(unix)]
    {
        let current = std::env::var("PATH").unwrap_or_default();
        let shell = LOGIN_SHELL_PATH.get_or_init(login_shell_path);
        let merged = platform_path_from(&current, shell.as_deref());
        if merged != current {
            std::env::set_var("PATH", &merged);
        }
    }
}

/// 读取合并后的 PATH，不修改进程环境；Windows 原样返回环境 PATH。
///
/// `locate` 用它兜底，保证即使调用方忘了先执行 [`augment_process_path`]
/// （测试、嵌入场景），Unix 命令解析仍能命中登录 shell 与标准安装目录。
pub fn platform_path() -> String {
    let current = std::env::var("PATH").unwrap_or_default();
    #[cfg(unix)]
    {
        let shell = LOGIN_SHELL_PATH.get_or_init(login_shell_path);
        platform_path_from(&current, shell.as_deref())
    }
    #[cfg(not(unix))]
    {
        current
    }
}

/// 合并顺序：登录 shell PATH → 当前 PATH → 平台固定目录；去重保序。
#[cfg(any(unix, test))]
fn platform_path_from(current: &str, shell: Option<&str>) -> String {
    let mut ordered: Vec<PathBuf> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut push = |value: &str| {
        for dir in std::env::split_paths(value) {
            let key = normalize_path_key(&dir);
            if !key.is_empty() && !seen.contains(&key) {
                seen.push(key);
                ordered.push(dir);
            }
        }
    };
    if let Some(shell) = shell {
        push(shell);
    }
    push(current);
    #[cfg(unix)]
    for extra in unix_extra_paths() {
        push(&extra.to_string_lossy());
    }
    std::env::join_paths(ordered)
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|_| current.to_string())
}

/// Windows 路径大小写不敏感且允许尾部反斜杠；Unix 保持原样。
#[cfg(any(unix, test))]
fn normalize_path_key(path: &Path) -> String {
    #[cfg(windows)]
    {
        path.to_string_lossy()
            .to_lowercase()
            .trim_end_matches('\\')
            .to_string()
    }
    #[cfg(not(windows))]
    {
        path.to_string_lossy().into_owned()
    }
}

/// Unix 标准安装目录；顺序即查找优先级。
#[cfg(unix)]
fn unix_extra_paths() -> Vec<PathBuf> {
    let mut dirs = vec![
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
        PathBuf::from("/bin"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        for relative in [
            ".local/bin",
            ".cargo/bin",
            ".bun/bin",
            ".volta/bin",
            ".npm-global/bin",
            ".local/share/pnpm",
        ] {
            dirs.push(relative.split('/').fold(home.clone(), |path, segment| path.join(segment)));
        }
    }
    dirs
}

/// shell 输出标记：rc 脚本可能打印提示或加载日志，只取标记之间的 PATH。
#[cfg(any(unix, test))]
const SHELL_PATH_BEGIN: &str = "__MOON_PATH_BEGIN__";
#[cfg(any(unix, test))]
const SHELL_PATH_END: &str = "__MOON_PATH_END__";

/// 登录 shell 读取 PATH 的超时；macOS 交互 shell 初始化较慢，留足余量。
#[cfg(any(unix, test))]
const SHELL_PATH_TIMEOUT: Duration = Duration::from_secs(5);

/// 读取登录 shell 导出的 PATH；5 秒超时，失败静默。
///
/// 直接 `output()` 在 rc 脚本卡住时会拖住启动，因此轮询 `try_wait`
/// 并按超时终止。
#[cfg(unix)]
fn read_shell_path(shell: &str, flag: &str) -> Option<String> {
    use std::io::Read;
    use std::time::{Duration, Instant};

    let script = format!("printf '{SHELL_PATH_BEGIN}%s{SHELL_PATH_END}' \"$PATH\"");
    let mut child = std::process::Command::new(shell)
        .arg(flag)
        .arg(&script)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;

    let deadline = Instant::now() + SHELL_PATH_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => return None,
        }
    }

    let mut output = String::new();
    child.stdout.take()?.read_to_string(&mut output).ok()?;
    parse_shell_path_output(&output)
}

/// 提取标记之间的 PATH；缺失标记或非法内容返回 `None`。
#[cfg(any(unix, test))]
fn parse_shell_path_output(output: &str) -> Option<String> {
    let begin = output.find(SHELL_PATH_BEGIN)?;
    let rest = &output[begin + SHELL_PATH_BEGIN.len()..];
    let end = rest.find(SHELL_PATH_END)?;
    let value = rest[..end].trim();
    (!value.is_empty() && value.contains('/')).then(|| value.to_string())
}

/// PATH 中是否已有给定命令文件；只检查文件存在，不执行命令。
#[cfg(any(unix, test))]
fn path_has_command(value: &str, names: &[&str]) -> bool {
    std::env::split_paths(value).any(|directory| {
        names
            .iter()
            .any(|name| directory.join(name).is_file())
    })
}

/// 合并多次 shell 读取结果：按出现顺序去重。
#[cfg(any(unix, test))]
fn merge_shell_paths(values: impl IntoIterator<Item = Option<String>>) -> Option<String> {
    let mut ordered: Vec<PathBuf> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for value in values.into_iter().flatten() {
        for directory in std::env::split_paths(&value) {
            let key = normalize_path_key(&directory);
            if !key.is_empty() && !seen.contains(&key) {
                seen.push(key);
                ordered.push(directory);
            }
        }
    }
    if ordered.is_empty() {
        return None;
    }
    std::env::join_paths(ordered)
        .ok()
        .map(|value| value.to_string_lossy().into_owned())
}

/// 读取登录 shell PATH：`-lc` 缺 node/npx 时再读 `-ilc`，覆盖 nvm/volta
/// 等写在交互 rc 中的目录。
#[cfg(unix)]
fn login_shell_path() -> Option<String> {
    let shell = std::env::var("SHELL").ok()?;
    if shell.trim().is_empty() {
        return None;
    }
    login_shell_path_with(|flag| read_shell_path(&shell, flag))
}

/// 注入式编排：测试用假读取器覆盖真实 shell。
#[cfg(any(unix, test))]
fn login_shell_path_with(mut read: impl FnMut(&str) -> Option<String>) -> Option<String> {
    let login = read("-lc");
    let needs_interactive = login
        .as_deref()
        .is_none_or(|path| !path_has_command(path, &["node", "npx"]));
    let interactive = if needs_interactive {
        read("-ilc")
    } else {
        None
    };
    merge_shell_paths([login, interactive])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn shell_path_timeout_leaves_room_for_slow_macos_shells() {
        assert_eq!(SHELL_PATH_TIMEOUT, Duration::from_secs(5));
    }

    #[test]
    fn platform_path_prefers_shell_then_current_and_dedupes() {
        let shell = std::env::join_paths(["/shell/bin", "/dup/bin"]).unwrap();
        let current = std::env::join_paths(["/dup/bin", "/current/bin"]).unwrap();
        let merged = platform_path_from(
            &current.to_string_lossy(),
            Some(&shell.to_string_lossy()),
        );
        let dirs: Vec<String> = std::env::split_paths(&merged)
            .map(|dir| dir.to_string_lossy().into_owned())
            .collect();
        assert_eq!(dirs[0], "/shell/bin");
        assert_eq!(dirs[1], "/dup/bin");
        assert_eq!(dirs[2], "/current/bin");
        assert_eq!(dirs.iter().filter(|dir| *dir == "/dup/bin").count(), 1);
    }

    #[test]
    fn platform_path_handles_empty_inputs() {
        let merged = platform_path_from("", None);
        #[cfg(windows)]
        assert_eq!(merged, "");
        #[cfg(unix)]
        {
            let dirs: Vec<PathBuf> = std::env::split_paths(&merged).collect();
            assert!(dirs.contains(&PathBuf::from("/usr/bin")));
        }
    }

    #[cfg(windows)]
    #[test]
    fn platform_path_dedupes_windows_path_case() {
        let merged = platform_path_from("C:\\Tools\\bin;c:\\TOOLS\\BIN", None);
        let dirs: Vec<PathBuf> = std::env::split_paths(&merged).collect();
        assert_eq!(dirs.len(), 1, "Windows 路径去重应忽略大小写：{merged}");
    }

    #[cfg(unix)]
    #[test]
    fn platform_path_includes_standard_unix_directories() {
        let merged = platform_path_from("/custom/bin", None);
        let dirs: Vec<PathBuf> = std::env::split_paths(&merged).collect();
        assert!(dirs.contains(&PathBuf::from("/opt/homebrew/bin")));
        assert!(dirs.contains(&PathBuf::from("/usr/local/bin")));
        assert!(dirs.contains(&PathBuf::from("/usr/bin")));
    }

    #[cfg(unix)]
    #[test]
    fn unix_extra_paths_include_package_manager_bins() {
        let dirs = unix_extra_paths();
        for expected in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
            assert!(
                dirs.contains(&PathBuf::from(expected)),
                "缺少 {expected}：{dirs:?}"
            );
        }
        if let Some(home) = std::env::var_os("HOME") {
            let home = PathBuf::from(home);
            for relative in [
                ".local/bin",
                ".cargo/bin",
                ".bun/bin",
                ".volta/bin",
                ".npm-global/bin",
                ".local/share/pnpm",
            ] {
                let expected = relative
                    .split('/')
                    .fold(home.clone(), |path, segment| path.join(segment));
                assert!(dirs.contains(&expected), "缺少 {expected:?}：{dirs:?}");
            }
        }
    }

    #[test]
    fn parse_shell_path_output_ignores_rc_noise() {
        let output =
            "welcome to zsh\n__MOON_PATH_BEGIN__/usr/local/bin:/usr/bin__MOON_PATH_END__\n";
        assert_eq!(
            parse_shell_path_output(output).as_deref(),
            Some("/usr/local/bin:/usr/bin")
        );
        assert_eq!(parse_shell_path_output("no markers"), None);
        assert_eq!(
            parse_shell_path_output("__MOON_PATH_BEGIN____MOON_PATH_END__"),
            None
        );
    }

    #[test]
    fn path_has_command_detects_node_and_npx() {
        let dir = std::env::temp_dir().join(format!("moon-path-command-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("node"), b"stub").unwrap();
        let value = dir.to_string_lossy().into_owned();
        assert!(path_has_command(&value, &["node"]));
        assert!(!path_has_command(&value, &["npx"]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn login_shell_path_falls_back_to_interactive_shell() {
        let root = std::env::temp_dir().join(format!("moon-login-fallback-{}", std::process::id()));
        let login_dir = root.join("login");
        let interactive_dir = root.join("interactive");
        std::fs::create_dir_all(&login_dir).unwrap();
        std::fs::create_dir_all(&interactive_dir).unwrap();
        let login = login_dir.to_string_lossy().into_owned();
        let interactive = interactive_dir.to_string_lossy().into_owned();

        let mut calls = Vec::new();
        let merged = login_shell_path_with(|flag| {
            calls.push(flag.to_string());
            match flag {
                "-lc" => Some(login.clone()),
                "-ilc" => Some(interactive.clone()),
                _ => None,
            }
        })
        .expect("两次读取应合并出 PATH");

        assert_eq!(calls, vec!["-lc".to_string(), "-ilc".to_string()]);
        let dirs: Vec<String> = std::env::split_paths(&merged)
            .map(|dir| dir.to_string_lossy().into_owned())
            .collect();
        assert_eq!(dirs, vec![login, interactive]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn login_shell_path_merges_without_duplicates() {
        let root = std::env::temp_dir().join(format!("moon-login-merge-{}", std::process::id()));
        let first = root.join("first");
        let second = root.join("second");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        let first = first.to_string_lossy().into_owned();
        let second = second.to_string_lossy().into_owned();
        let login = std::env::join_paths([first.as_str(), second.as_str()])
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let interactive = std::env::join_paths([second.as_str(), first.as_str()])
            .unwrap()
            .to_string_lossy()
            .into_owned();

        let merged = login_shell_path_with(|flag| match flag {
            "-lc" => Some(login.clone()),
            "-ilc" => Some(interactive.clone()),
            _ => None,
        })
        .expect("两个 shell 结果应合并出 PATH");

        let dirs: Vec<String> = std::env::split_paths(&merged)
            .map(|dir| dir.to_string_lossy().into_owned())
            .collect();
        assert_eq!(dirs, vec![first, second]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn login_shell_path_skips_interactive_when_node_present() {
        let dir = std::env::temp_dir().join(format!("moon-login-node-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("node"), b"stub").unwrap();
        let value = dir.to_string_lossy().into_owned();

        let mut calls = Vec::new();
        let merged = login_shell_path_with(|flag| {
            calls.push(flag.to_string());
            Some(value.clone())
        })
        .expect("登录 shell 结果应可用");

        assert_eq!(calls, vec!["-lc".to_string()]);
        assert_eq!(merged, value);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 生产代码必须经 `process::command` 创建子进程；测试模块允许直接构造。
    #[test]
    fn production_code_spawns_through_process_module() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        collect_rust_files(&src, &mut files);

        let mut offenders = Vec::new();
        for file in files {
            if file == src.join("process.rs") {
                continue;
            }
            let source = std::fs::read_to_string(&file).expect("应可读取 Rust 源文件");
            if bypasses_process_module(&production_source(&source)) {
                let relative = file.strip_prefix(&src).unwrap_or(&file);
                offenders.push(relative.display().to_string());
            }
        }
        assert!(
            offenders.is_empty(),
            "以下生产代码绕过 process::command 创建子进程：{offenders:?}"
        );
    }

    #[test]
    fn visible_console_is_reserved_for_login_service() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        collect_rust_files(&src, &mut files);

        let mut callers = Vec::new();
        for file in files {
            if file == src.join("process.rs") {
                continue;
            }
            let source = std::fs::read_to_string(&file).expect("应可读取 Rust 源文件");
            let production = production_source(&source);
            if production.contains("spawn_visible(") {
                let relative = file.strip_prefix(&src).unwrap_or(&file);
                callers.push(relative.display().to_string().replace('\\', "/"));
            }
        }
        assert_eq!(
            callers,
            vec!["services/custom_harnesses.rs".to_string()],
            "可见控制台只能由登录服务使用：{callers:?}"
        );
    }

    /// 去掉任意位置的 `#[cfg(test)] mod ...` 模块体；中段测试辅助函数保留扫描。
    fn production_source(source: &str) -> String {
        const MARKER: &str = "#[cfg(test)]";
        let mut masked = mask_non_code(source);
        let mut search_from = 0;
        while let Some(position) = masked[search_from..].find(MARKER) {
            let start = search_from + position;
            let mut cursor = start + MARKER.len();
            loop {
                let rest = masked[cursor..].trim_start();
                cursor += masked[cursor..].len() - rest.len();
                if !rest.starts_with("#[") {
                    break;
                }
                cursor += rest.find(']').map(|index| index + 1).unwrap_or(rest.len());
            }
            let rest = &masked[cursor..];
            if !(rest.starts_with("mod ") || rest.starts_with("pub mod ")) {
                blank_range(&mut masked, start, start + MARKER.len());
                search_from = start + MARKER.len();
                continue;
            }
            let Some(open) = rest.find('{').map(|offset| cursor + offset) else {
                break;
            };
            let Some(close) = matching_brace(&masked, open) else {
                break;
            };
            blank_range(&mut masked, start, close + 1);
            search_from = close + 1;
        }
        masked
    }

    /// 别名 `Cmd::new` 与完全限定路径都算绕过：比较去空白文本，并检查 Command 类型导入。
    fn bypasses_process_module(production: &str) -> bool {
        let compact: String = production
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect();
        if compact.contains("Command::new(")
            || compact.contains("process::Command")
            || production.contains("CommandExt")
        {
            return true;
        }
        production.lines().any(|line| {
            let trimmed = line.trim_start();
            trimmed.starts_with("use ") && trimmed.contains("Command")
        })
    }

    /// 把字符串、字符与注释内容替换为空格，保留换行；避免其中的括号干扰模块配平。
    fn mask_non_code(source: &str) -> String {
        let bytes = source.as_bytes();
        let mut masked = bytes.to_vec();
        let mut index = 0;
        while index < bytes.len() {
            let start = index;
            let end = if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'/') {
                index += 2;
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
                Some(index)
            } else if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'*') {
                index += 2;
                let mut depth = 1;
                while index < bytes.len() && depth > 0 {
                    if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'*') {
                        depth += 1;
                        index += 2;
                    } else if bytes[index] == b'*' && bytes.get(index + 1) == Some(&b'/') {
                        depth -= 1;
                        index += 2;
                    } else {
                        index += 1;
                    }
                }
                Some(index)
            } else {
                literal_end(bytes, index)
            };
            if let Some(end) = end {
                blank_bytes(&mut masked, start, end);
                index = end;
            } else {
                index += 1;
            }
        }
        String::from_utf8(masked).expect("源码应保持 UTF-8")
    }

    fn literal_end(bytes: &[u8], index: usize) -> Option<usize> {
        match *bytes.get(index)? {
            b'"' => Some(quoted_end(bytes, index)),
            b'\'' => char_end(bytes, index),
            b'r' => raw_end(bytes, index),
            b'b' => match bytes.get(index + 1) {
                Some(&b'"') => Some(quoted_end(bytes, index + 1)),
                Some(&b'\'') => char_end(bytes, index + 1),
                Some(&b'r') => raw_end(bytes, index),
                _ => None,
            },
            _ => None,
        }
    }

    fn quoted_end(bytes: &[u8], quote: usize) -> usize {
        let mut index = quote + 1;
        while index < bytes.len() {
            match bytes[index] {
                b'\\' => index = (index + 2).min(bytes.len()),
                b'"' => return index + 1,
                _ => index += 1,
            }
        }
        bytes.len()
    }

    fn raw_end(bytes: &[u8], prefix: usize) -> Option<usize> {
        let mut index = prefix;
        if bytes.get(index) == Some(&b'b') {
            index += 1;
        }
        if bytes.get(index) != Some(&b'r') {
            return None;
        }
        index += 1;
        let mut hashes = 0;
        while bytes.get(index) == Some(&b'#') {
            hashes += 1;
            index += 1;
        }
        if bytes.get(index) != Some(&b'"') {
            return None;
        }
        index += 1;
        while index < bytes.len() {
            if bytes[index] == b'"'
                && (0..hashes).all(|offset| bytes.get(index + 1 + offset) == Some(&b'#'))
            {
                return Some(index + 1 + hashes);
            }
            index += 1;
        }
        Some(bytes.len())
    }

    fn char_end(bytes: &[u8], quote: usize) -> Option<usize> {
        let mut index = quote + 1;
        if bytes.get(index) == Some(&b'\\') {
            if bytes.get(index + 1) == Some(&b'u') && bytes.get(index + 2) == Some(&b'{') {
                index += 3;
                while index < bytes.len() && bytes[index] != b'}' {
                    index += 1;
                }
                index += 1;
            } else {
                index += 2;
            }
        } else {
            let length = match *bytes.get(index)? {
                0x00..=0x7F => 1,
                0xC0..=0xDF => 2,
                0xE0..=0xEF => 3,
                0xF0..=0xF7 => 4,
                _ => return None,
            };
            index += length;
        }
        if bytes.get(index) == Some(&b'\'') {
            Some(index + 1)
        } else {
            None
        }
    }

    fn matching_brace(text: &str, open: usize) -> Option<usize> {
        let bytes = text.as_bytes();
        let mut depth = 0usize;
        for (offset, byte) in bytes[open..].iter().enumerate() {
            match byte {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(open + offset);
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn blank_bytes(bytes: &mut [u8], start: usize, end: usize) {
        for byte in &mut bytes[start..end] {
            if *byte != b'\n' && *byte != b'\r' {
                *byte = b' ';
            }
        }
    }

    fn blank_range(text: &mut String, start: usize, end: usize) {
        let mut bytes = std::mem::take(text).into_bytes();
        blank_bytes(&mut bytes, start, end);
        *text = String::from_utf8(bytes).expect("源码应保持 UTF-8");
    }

    #[test]
    fn production_source_removes_test_modules_anywhere() {
        let source = r##"
fn before() {}
#[cfg(test)]
mod tests {
    const JSON: &str = r#"{ "a": 1 }"#;
    fn helper() { let _ = std::process::Command::new("git"); }
}
fn after() {}
"##;
        let production = production_source(source);
        assert!(production.contains("fn after"));
        assert!(!bypasses_process_module(&production));
    }

    #[test]
    fn guard_detects_bypass_after_midfile_test_module() {
        let source = r#"
fn before() {}
#[cfg(test)]
mod plan_tests {
    fn helper() {}
}
fn after() { let _ = std::process::Command::new("git"); }
"#;
        assert!(bypasses_process_module(&production_source(source)));
    }

    #[test]
    fn guard_detects_alias_qualified_path_and_ignores_strings() {
        assert!(bypasses_process_module(
            "use tokio::process::Command as Cmd;\nfn f() { let _ = Cmd::new(\"git\"); }"
        ));
        assert!(bypasses_process_module(
            "fn f() { let _ = tokio::process::Command::new(\"git\"); }"
        ));
        assert!(bypasses_process_module(
            "use std::os::windows::process::CommandExt;"
        ));
        assert!(!bypasses_process_module(
            "fn f() { let _ = crate::process::command(\"git\"); }"
        ));
        assert!(!bypasses_process_module(
            "use tokio::process::{Child, ChildStdin};"
        ));
        assert!(!bypasses_process_module(&production_source(
            "const TEXT: &str = \"Command::new(\";"
        )));
    }

    fn collect_rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("应可读取源码目录") {
            let path = entry.expect("应可读取目录项").path();
            if path.is_dir() {
                collect_rust_files(&path, out);
            } else if path.extension() == Some(OsStr::new("rs")) {
                out.push(path);
            }
        }
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn hidden_command_runs_console_child() {
        let output = command("cmd")
            .args(["/C", "echo", "moon-hidden-console"])
            .output()
            .await
            .expect("应能启动控制台子进程");
        assert!(output.status.success(), "控制台子进程应正常退出");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            stdout.contains("moon-hidden-console"),
            "应取回子进程输出：{stdout}"
        );
    }
}
