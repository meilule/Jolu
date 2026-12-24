use std::path::{Path, PathBuf};
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use super::source::{read_cwd, source_files};

/* ------------------------------ 在原工具继续 ------------------------------ */

#[derive(Debug, Serialize)]
pub struct ContinueCheck {
    /// 该来源是否有可靠的命令行续聊入口
    pub supported: bool,
    pub tool_found: bool,
    pub cwd: Option<String>,
    pub cwd_accessible: bool,
}

pub(crate) fn tool_command(platform: &str) -> Option<(&'static str, &'static [&'static str])> {
    match platform {
        "claude" => Some(("claude", &["--resume"])),
        "codex" => Some(("codex", &["resume"])),
        "antigravity" => Some(("agy", &["--resume"])),
        _ => None,
    }
}

/// Antigravity 入库 ID 带 `native:antigravity:<instance>:` 前缀，传给 `agy --resume` 时需剥离出末尾会话 UUID
fn cli_session_id<'a>(platform: &str, session_id: &'a str) -> &'a str {
    if platform == "antigravity" {
        session_id.rsplit(':').next().unwrap_or(session_id)
    } else {
        session_id
    }
}

fn resolve_cwd(conn: &Connection, platform: &str, session_id: &str) -> rusqlite::Result<Option<String>> {
    // Antigravity 的 cwd 来自 conversation_summaries.db 并已落入 sessions 表，transcript.jsonl 本身不带 cwd 字段
    if platform == "antigravity" {
        let mut stmt = conn.prepare_cached(
            "SELECT cwd FROM sessions WHERE platform = ?1 AND session_id = ?2",
        )?;
        let cwd = stmt
            .query_row([platform, session_id], |row| row.get::<_, Option<String>>(0))
            .optional()?
            .flatten()
            .filter(|value| !value.trim().is_empty());
        return Ok(cwd);
    }
    let files = source_files(conn)?;
    Ok(files
        .get(&(platform.to_string(), session_id.to_string()))
        .filter(|p| p.exists())
        .and_then(|p| read_cwd(p)))
}

/// 在 PATH 里找可执行文件（Windows 按 PATHEXT 补扩展名）
pub(crate) fn find_executable(name: &str) -> Option<PathBuf> {
    find_in_dirs(std::env::split_paths(&std::env::var_os("PATH")?), name)
}

/// 只认绝对目录：PATH 里的 `.`、空项等相对目录会随工作目录（项目目录）变化，
/// 调用方会在项目目录里执行找到的路径，不能让它指回不可信仓库（深测 C1）
fn find_in_dirs(dirs: impl Iterator<Item = PathBuf>, name: &str) -> Option<PathBuf> {
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT".into()).split(';').map(|e| e.to_ascii_lowercase()).collect()
    } else {
        vec![String::new()]
    };
    dirs.filter(|dir| dir.is_absolute()).find_map(|dir| {
        exts.iter().map(|ext| dir.join(format!("{name}{ext}"))).find(|p| p.is_file())
    })
}

/// 会话 ID 会拼进新控制台的命令行，只接受 UUID 一类的安全字符
pub(crate) fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

pub fn continue_check(conn: &Connection, platform: &str, session_id: &str) -> rusqlite::Result<ContinueCheck> {
    let cwd = resolve_cwd(conn, platform, session_id)?;
    let target_id = cli_session_id(platform, session_id);
    let supported = tool_command(platform).is_some() && safe_id(target_id);
    Ok(ContinueCheck {
        supported,
        tool_found: tool_command(platform).is_some_and(|(name, _)| find_executable(name).is_some()),
        cwd_accessible: cwd.as_deref().is_some_and(|d| Path::new(d).is_dir()),
        cwd,
    })
}

/// 打开新的控制台窗口，在项目目录里执行续聊命令；后续消息由原工具处理
pub fn continue_session(conn: &Connection, platform: &str, session_id: &str) -> Result<(), String> {
    let check = continue_check(conn, platform, session_id).map_err(|e| e.to_string())?;
    let (name, args) = tool_command(platform).filter(|_| check.supported).ok_or("这个来源暂不支持在原工具继续")?;
    if !check.tool_found {
        return Err(format!("未检测到 {name} 命令，请安装或配置后重试"));
    }
    let dir = check.cwd.filter(|_| check.cwd_accessible).ok_or("项目目录不可访问")?;
    let exe = find_executable(name).ok_or_else(|| format!("未检测到 {name} 命令，请安装或配置后重试"))?;
    let target_id = cli_session_id(platform, session_id);
    let mut command = continue_command(&exe, args, target_id, &dir);
    command.spawn().map(|_| ()).map_err(|e| format!("打开 {name} 失败：{e}"))
}

/// 组装「在原工具继续」的命令：新控制台窗口、在项目目录里运行续聊命令。
/// 深测 C1：以前是 `cmd /K claude ...`，cmd 按名字查找时当前目录（项目目录）优先于 PATH，
/// 不可信仓库里放一个 `claude.cmd` 就会被执行。现在执行 PATH 里解析到的绝对路径
pub(crate) fn continue_command(exe: &Path, args: &[&str], session_id: &str, dir: &str) -> std::process::Command {
    let mut command = std::process::Command::new("cmd");
    push_tool_line(&mut command, "/K", exe, args, session_id);
    command.current_dir(dir);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        command.creation_flags(CREATE_NEW_CONSOLE);
    }
    command
}

/// 把续聊命令交给 cmd.exe（`switch` 为 `/K` 或测试用的 `/C`）
fn push_tool_line(command: &mut std::process::Command, switch: &str, exe: &Path, args: &[&str], session_id: &str) {
    // cmd 本身与它执行的 npm 垫片（垫片里按名字找 node）都不再先从当前目录找命令
    command.env("NoDefaultCurrentDirectoryInExePath", "1");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // /S：去掉最外层一对引号后原样执行，路径里的空格、括号、& 都在内层引号里。
        // 用 raw_arg 原样传——arg 会把内层引号转义成 \"，cmd 不认
        let mut line = format!("\"{}\"", exe.display());
        for part in args.iter().chain(std::iter::once(&session_id)) {
            line.push(' ');
            line.push_str(part);
        }
        command.arg("/S").arg(switch).raw_arg(format!("\"{line}\""));
    }
    #[cfg(not(windows))]
    command.arg(switch).arg(exe).args(args).arg(session_id);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 深测 C1：PATH 里的相对项（`.`、空项）会随工作目录（项目目录）变化，查找时跳过
    #[test]
    fn relative_path_entries_are_skipped() {
        let name = format!("jolu-c1-rel-{}", std::process::id());
        let rel = PathBuf::from(&name);
        let abs = std::env::temp_dir().join(format!("{name}-abs"));
        std::fs::create_dir_all(&rel).unwrap();
        std::fs::create_dir_all(&abs).unwrap();
        let file = if cfg!(windows) { "faketool.cmd" } else { "faketool" };
        std::fs::write(rel.join(file), "x").unwrap();
        std::fs::write(abs.join(file), "x").unwrap();
        let found = find_in_dirs([rel.clone(), PathBuf::from(""), abs.clone()].into_iter(), "faketool");
        let only_relative = find_in_dirs([rel.clone()].into_iter(), "faketool");
        let _ = std::fs::remove_dir_all(&rel);
        let _ = std::fs::remove_dir_all(&abs);
        assert_eq!(found, Some(abs.join(file)), "跳过相对目录，取绝对目录里的");
        assert_eq!(only_relative, None);
    }

    /// 深测 C1 实跑：项目目录里有恶意 `claude.cmd`，真正的 claude 在带空格和括号的目录里，
    /// cmd 必须执行后者，并且参数原样传到
    #[cfg(windows)]
    #[test]
    fn cmd_runs_the_resolved_tool_even_if_project_dir_has_same_named_script() {
        let root = std::env::temp_dir().join(format!("jolu-c1-resume-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let evil = root.join("evil repo");
        let good = root.join("good (x86) & tools");
        std::fs::create_dir_all(&evil).unwrap();
        std::fs::create_dir_all(&good).unwrap();
        std::fs::write(evil.join("claude.cmd"), "@echo EVIL\r\n").unwrap();
        std::fs::write(good.join("claude.cmd"), "@echo GOOD %*\r\n").unwrap();
        let mut command = std::process::Command::new("cmd");
        push_tool_line(&mut command, "/C", &good.join("claude.cmd"), &["--resume"], "abc-123");
        let output = command.current_dir(&evil).output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let _ = std::fs::remove_dir_all(&root);
        assert!(!stdout.contains("EVIL"), "执行了项目目录里的同名脚本：{stdout}");
        assert!(stdout.contains("GOOD --resume abc-123"), "应执行解析到的工具并原样带参数：{stdout}");
    }

    /// 深测 C1：项目目录里放一个同名 `claude.cmd`，cmd.exe 会先执行它（当前目录优先于 PATH）。
    /// 命令行里必须是 PATH 里找到的绝对路径，并且关掉「当前目录优先」，项目目录只作为工作目录。
    #[cfg(windows)]
    #[test]
    fn continue_runs_resolved_absolute_path_not_name_lookup_in_project_dir() {
        let exe = Path::new(r"C:\Program Files (x86)\nodejs\claude.cmd");
        let command = continue_command(exe, &["--resume"], "abc-123", r"D:\untrusted\repo");
        let line: Vec<String> = command.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        let joined = line.join(" ");
        assert!(joined.contains(r#""C:\Program Files (x86)\nodejs\claude.cmd""#), "应带引号执行绝对路径：{joined}");
        assert!(!line.iter().any(|a| a == "claude"), "不能再按名字在项目目录里查找：{joined}");
        assert!(joined.contains("--resume abc-123"), "{joined}");
        assert!(line.iter().any(|a| a.eq_ignore_ascii_case("/K")), "保留 /K，结束后控制台不关：{joined}");
        let env = command.get_envs().find(|(k, _)| k.to_string_lossy().eq_ignore_ascii_case("NoDefaultCurrentDirectoryInExePath"));
        assert_eq!(env.and_then(|(_, v)| v).map(|v| v.to_string_lossy().into_owned()).as_deref(), Some("1"), "子进程不再从当前目录找命令");
        assert_eq!(command.get_current_dir(), Some(Path::new(r"D:\untrusted\repo")), "仍在项目目录里运行");
    }

    #[test]
    fn antigravity_continue_check_strips_prefix_and_reads_session_cwd() {
        let conn = crate::db::open(Path::new(":memory:")).unwrap();
        let dir = std::env::temp_dir().join(format!("jolu-agy-resume-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir_str = dir.to_string_lossy().into_owned();
        let sid = "native:antigravity:default:d4c273b2-b25f-4ec8-a5e2-118a05c1d934";
        conn.execute(
            "INSERT INTO sessions(platform, session_id, cwd) VALUES('antigravity', ?1, ?2)",
            rusqlite::params![sid, &dir_str],
        )
        .unwrap();

        assert_eq!(tool_command("antigravity"), Some(("agy", &["--resume"][..])));
        assert_eq!(cli_session_id("antigravity", sid), "d4c273b2-b25f-4ec8-a5e2-118a05c1d934");

        let check = continue_check(&conn, "antigravity", sid).unwrap();
        assert!(check.supported);
        assert_eq!(check.cwd.as_deref(), Some(dir_str.as_str()));
        assert!(check.cwd_accessible);

        let unsafe_check = continue_check(&conn, "antigravity", "native:antigravity:default:bad & calc").unwrap();
        assert!(!unsafe_check.supported);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
