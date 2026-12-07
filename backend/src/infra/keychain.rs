//! macOS 钥匙串只读访问（另有删除本程序授权时临时产生的条目）。
//!
//! 一律调用系统自带的 `/usr/bin/security`（绝对路径，不依赖 PATH），不引入额外依赖（2026-12-07 鼠鼠确认）。
//! - 读口令：`find-generic-password -w`。读其他应用建的条目时，系统会弹窗请用户「允许」。
//! - 列条目：`dump-keychain` 不带 `-d`，只输出元数据，不弹窗、不含口令。
//! - 删条目：只给浏览器授权清理它自己隔离目录产生的条目用，调用方负责确认条目是本次新建的。
//!
//! 口令与命令输出不进日志和错误信息。解析函数跨平台编译，便于在 Windows 上单测；
//! 非 macOS 平台的实际调用一律返回 `Unsupported`。
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeychainError {
    /// 当前平台没有 macOS 钥匙串。
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Unsupported,
    /// 没有这个条目（`security` 退出码 44）。
    NotFound,
    /// 用户在系统弹窗点了拒绝、钥匙串被锁定，或其他拒绝访问的情况。
    Denied,
    /// 无法启动 `security`、超时或输出超限。
    Failed,
}

impl KeychainError {
    /// 给用户看的原因说明，不含条目内容。
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Self::Unsupported => "当前系统没有 macOS 钥匙串",
            Self::NotFound => "钥匙串里没有找到对应登录",
            Self::Denied => "钥匙串拒绝读取；请在系统弹窗点「允许」，或改用浏览器授权",
            Self::Failed => "读取钥匙串失败，请重试",
        }
    }
}

const PASSWORD_LIMIT: usize = 1024 * 1024;
const DUMP_LIMIT: usize = 16 * 1024 * 1024;

/// 读通用口令。`account` 为 None 时按 service 取第一条。
pub(crate) fn read_password(service: &str, account: Option<&str>) -> Result<Vec<u8>, KeychainError> {
    let mut args = vec!["find-generic-password", "-s", service];
    if let Some(account) = account { args.extend(["-a", account]); }
    args.push("-w");
    let stdout = run(&args, PASSWORD_LIMIT)?;
    let password = decode_password_output(&stdout);
    if password.is_empty() { return Err(KeychainError::NotFound); }
    Ok(password)
}

/// 列出 service 名以 `prefix` 开头的通用口令条目（service, account）。只读元数据。
pub(crate) fn list_services(prefix: &str) -> Result<Vec<(String, Option<String>)>, KeychainError> {
    let stdout = run(&["dump-keychain"], DUMP_LIMIT)?;
    Ok(parse_dump(&String::from_utf8_lossy(&stdout), prefix))
}

/// 删除一个通用口令条目。
pub(crate) fn delete(service: &str, account: Option<&str>) -> Result<(), KeychainError> {
    let mut args = vec!["delete-generic-password", "-s", service];
    if let Some(account) = account { args.extend(["-a", account]); }
    run(&args, PASSWORD_LIMIT).map(|_| ())
}

#[cfg(target_os = "macos")]
fn run(args: &[&str], limit: usize) -> Result<Vec<u8>, KeychainError> {
    use std::{io::Read, process::{Command, Stdio}, time::Duration};
    let mut child = Command::new("/usr/bin/security").args(args)
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn().map_err(|_| KeychainError::Failed)?;
    let stdout = child.stdout.take().ok_or(KeychainError::Failed)?;
    // 边等边读：dump-keychain 的输出可能远超管道缓冲区，不读完子进程会卡住。
    let reader = std::thread::spawn(move || {
        let mut output = Vec::new();
        stdout.take(limit as u64 + 1).read_to_end(&mut output).map(|_| output)
    });
    // 读取其他应用的条目时用户要在弹窗里点选，给足时间。
    let status = crate::proc::wait_or_kill_tree(&mut child, Duration::from_secs(60), Duration::from_millis(20))
        .ok_or(KeychainError::Failed)?;
    let mut output = reader.join().map_err(|_| KeychainError::Failed)?.map_err(|_| KeychainError::Failed)?;
    if output.len() > limit { output.fill(0); return Err(KeychainError::Failed); }
    match status.code() {
        Some(0) => Ok(output),
        Some(44) => Err(KeychainError::NotFound),
        _ => { output.fill(0); Err(KeychainError::Denied) }
    }
}

#[cfg(not(target_os = "macos"))]
fn run(_: &[&str], _: usize) -> Result<Vec<u8>, KeychainError> {
    Err(KeychainError::Unsupported)
}

/// `security -w` 对含不可打印字节的口令输出纯十六进制串（无 `0x`），其余原样输出并带换行。
/// 只在整串是偶数长度十六进制、且解码后含不可打印 ASCII 时才解码，避免把普通口令误当十六进制。
pub(crate) fn decode_password_output(stdout: &[u8]) -> Vec<u8> {
    let mut end = stdout.len();
    while end > 0 && matches!(stdout[end - 1], b'\n' | b'\r') { end -= 1; }
    let text = &stdout[..end];
    if !text.is_empty() && text.len() % 2 == 0 && text.iter().all(u8::is_ascii_hexdigit) {
        let decoded: Vec<u8> = text.chunks(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap_or("00"), 16).unwrap_or(0))
            .collect();
        if decoded.iter().any(|byte| !(0x20..0x7f).contains(byte)) { return decoded; }
    }
    text.to_vec()
}

/// 解析 `security dump-keychain` 的元数据输出，只取 `genp`（通用口令）条目。
pub(crate) fn parse_dump(text: &str, prefix: &str) -> Vec<(String, Option<String>)> {
    let mut found = Vec::new();
    let (mut generic, mut service, mut account) = (false, None::<String>, None::<String>);
    let mut flush = |generic: bool, service: &mut Option<String>, account: &mut Option<String>| {
        if let Some(name) = service.take().filter(|name| generic && name.starts_with(prefix)) {
            let entry = (name, account.take());
            if !found.contains(&entry) { found.push(entry); }
        }
        *account = None;
    };
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("keychain:") || line.starts_with("class:") {
            flush(generic, &mut service, &mut account);
            if let Some(class) = line.strip_prefix("class:") { generic = class.trim().trim_matches('"') == "genp"; }
        } else if let Some(value) = line.strip_prefix("\"svce\"<blob>=") {
            service = blob_text(value);
        } else if let Some(value) = line.strip_prefix("\"acct\"<blob>=") {
            account = blob_text(value);
        }
    }
    flush(generic, &mut service, &mut account);
    found
}

/// `"text"` → text；`0x4142...  "AB"` → 引号里的可读形式；`<NULL>` → None。
fn blob_text(value: &str) -> Option<String> {
    let value = value.trim();
    let quoted = if value.starts_with("0x") { &value[value.find('"')?..] } else { value };
    let inner = quoted.strip_prefix('"')?.strip_suffix('"')?;
    (!inner.is_empty()).then(|| inner.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DUMP: &str = r#"keychain: "/Users/synthetic/Library/Keychains/login.keychain-db"
version: 512
class: "genp"
attributes:
    0x00000007 <blob>="Claude Code-credentials"
    "acct"<blob>="synthetic"
    "svce"<blob>="Claude Code-credentials"
keychain: "/Users/synthetic/Library/Keychains/login.keychain-db"
class: "genp"
attributes:
    "acct"<blob>=<NULL>
    "svce"<blob>=0x436C6175646520436F64652D63726564656E7469616C732D31613262  "Claude Code-credentials-1a2b"
keychain: "/Users/synthetic/Library/Keychains/login.keychain-db"
class: "inet"
attributes:
    "acct"<blob>="synthetic"
    "svce"<blob>="Claude Code-credentials-web"
keychain: "/Users/synthetic/Library/Keychains/login.keychain-db"
class: "genp"
attributes:
    "acct"<blob>="Qoder"
    "svce"<blob>="Qoder Safe Storage"
class: "genp"
attributes:
    "svce"<blob>=<NULL>
"#;

    #[test]
    fn parse_dump_reads_generic_password_service_and_account() {
        assert_eq!(parse_dump(DUMP, "Claude Code-credentials"), vec![
            ("Claude Code-credentials".to_string(), Some("synthetic".to_string())),
            ("Claude Code-credentials-1a2b".to_string(), None),
        ]);
        assert_eq!(parse_dump(DUMP, "Qoder"), vec![("Qoder Safe Storage".to_string(), Some("Qoder".to_string()))]);
        assert!(parse_dump(DUMP, "Nothing").is_empty());
        assert!(parse_dump("", "").is_empty());
    }

    #[test]
    fn password_output_strips_newline_and_decodes_hex() {
        assert_eq!(decode_password_output(b"abc\n"), b"abc");
        assert_eq!(decode_password_output(b"c3a9\n"), vec![0xc3, 0xa9]);
        assert_eq!(decode_password_output(b"hello1\n"), b"hello1");
        assert_eq!(decode_password_output(b"4142\n"), b"4142", "解码后可打印的不当十六进制");
        assert_eq!(decode_password_output(b"{\"a\":1}\r\n"), b"{\"a\":1}");
        assert!(decode_password_output(b"\n").is_empty());
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn other_platforms_report_unsupported() {
        assert_eq!(read_password("x", None), Err(KeychainError::Unsupported));
        assert_eq!(list_services("x"), Err(KeychainError::Unsupported));
    }
}
