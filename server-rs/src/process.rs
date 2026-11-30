//! 子进程创建统一入口。
//!
//! 桌面端是 GUI 进程，直接 spawn 控制台程序（codex、git、taskkill 等）会让
//! Windows 新建可见控制台窗口。所有生产子进程必须经 [`command`] 创建；
//! 唯一例外是用户主动触发的终端登录（[`spawn_visible`]）。

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::Path;

use tokio::process::{Child, Command};

/// Windows `CREATE_NO_WINDOW`：GUI 进程 spawn 控制台程序时不创建可见窗口。
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Windows `CREATE_NEW_CONSOLE`：登录命令必须让用户看到交互提示。
#[cfg(windows)]
const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

/// 创建 tokio 子进程命令；Windows 上隐藏控制台窗口。
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

/// 用户主动登录专用的可见控制台命令；其他任何路径不得使用。
fn command_visible(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    command.creation_flags(CREATE_NEW_CONSOLE);
    command
}

/// 以可见控制台启动登录命令：继承 stdio、使用条目自身 cwd/env，立即返回子进程。
pub fn spawn_visible(
    program: impl AsRef<OsStr>,
    args: &[String],
    env: &BTreeMap<String, String>,
    cwd: &Path,
) -> std::io::Result<Child> {
    let mut command = command_visible(program);
    command.args(args).current_dir(cwd);
    for (key, value) in env {
        command.env(key, value);
    }
    command.spawn()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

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
