//! 华为云码道（CodeArts Agent IDE / CodeArts Desktop）本机只读登录探测、导入与凭据续读。
//!
//! 协议参考 MIT 开源插件 `magpie-community/plugins`（`packages/codearts/index.mjs`）：
//! - **CodeArts Agent IDE**：`%APPDATA%\codearts-agent\User\globalStorage\state.vscdb`（SQLite `ItemTable`
//!   键 `huaweicloud.codearts-snap` → `userInfoKey.originData`）；读取前把文件及 `-wal`/`-journal`
//!   复制到临时目录再只读打开，绝不锁住或修改 IDE 原库；
//! - **CodeArts Desktop（Windows）**：`%APPDATA%\codearts\Local State`（`os_crypt.encrypted_key` 经
//!   DPAPI 解封 32 字节 AES Key）+ `secretStorage\*.enc`（`v10` + 12 字节 nonce + AES-256-GCM 密文）；
//!   绝不消耗桌面端的 Refresh Token，凭据过期时仅重新读取本机文件获取桌面端续期后的新凭据。

use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit, Nonce};
use base64::{engine::general_purpose::STANDARD, Engine};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::codearts::{
    display_name_of, edition_from_station_str, parse_expiry_ms, random_hex, sha256_hex,
    sign_for_station, station_for, Session, SOURCE_DESKTOP, SOURCE_IDE,
};
use crate::login_detect::LoginDetection;

const IDE_STATE_KEY: &str = "huaweicloud.codearts-snap";
const IDE_DB_MAX_BYTES: u64 = 256 * 1024 * 1024;
const DESKTOP_FILE_MAX_BYTES: u64 = 8 * 1024 * 1024;

pub(crate) struct ImportedLocal {
    pub(crate) session: Session,
    pub(crate) detection: LoginDetection,
    pub(crate) models: Vec<String>,
}

fn appdata_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| crate::creds::home().map(|h| h.join("AppData").join("Roaming")))
    }
    #[cfg(target_os = "macos")]
    {
        crate::creds::home().map(|h| h.join("Library").join("Application Support"))
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| crate::creds::home().map(|h| h.join(".config")))
    }
}

fn ide_state_path() -> Option<PathBuf> {
    if let Some(custom) = std::env::var_os("JOLU_CODEARTS_IDE_STATE").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(custom));
    }
    Some(
        appdata_dir()?
            .join("codearts-agent")
            .join("User")
            .join("globalStorage")
            .join("state.vscdb"),
    )
}

fn desktop_state_dir() -> Option<PathBuf> {
    if let Some(custom) = std::env::var_os("JOLU_CODEARTS_DESKTOP_STATE").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(custom));
    }
    #[cfg(windows)]
    {
        Some(appdata_dir()?.join("codearts"))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

fn str_val(obj: &Value, key: &str) -> Option<String> {
    obj.get(key)
        .and_then(|v| match v {
            Value::String(s) => Some(s.trim().to_string()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .filter(|s| !s.is_empty())
}

pub(crate) fn parse_ide_value(raw: &str) -> Result<Session, String> {
    let stored: Value = serde_json::from_str(raw)
        .map_err(|_| "无法解析 CodeArts Agent IDE 存储的登录信息".to_string())?;
    let user = match stored.get("userInfoKey") {
        Some(Value::String(s)) => serde_json::from_str::<Value>(s).unwrap_or(Value::Null),
        Some(v) => v.clone(),
        None => Value::Null,
    };
    let origin = match user.get("originData") {
        Some(Value::String(s)) => serde_json::from_str::<Value>(s).unwrap_or(Value::Null),
        Some(v) => v.clone(),
        None => Value::Null,
    };
    session_from_origin(&origin, SOURCE_IDE, "CodeArts Agent IDE")
}

pub(crate) fn parse_desktop_session(stored: &Value) -> Result<Session, String> {
    let session = stored.get("session").unwrap_or(&Value::Null);
    session_from_origin(session, SOURCE_DESKTOP, "CodeArts Desktop")
}

fn session_from_origin(origin: &Value, source: &str, app_label: &str) -> Result<Session, String> {
    let ak = str_val(origin, "accessKey")
        .ok_or_else(|| format!("本机 {app_label} 未登录或缺少 accessKey"))?;
    let sk = str_val(origin, "secretKey")
        .ok_or_else(|| format!("本机 {app_label} 未登录或缺少 secretKey"))?;
    let st = str_val(origin, "securityToken")
        .ok_or_else(|| format!("本机 {app_label} 未登录或缺少 securityToken"))?;
    let domain_id = str_val(origin, "domainId")
        .ok_or_else(|| format!("本机 {app_label} 登录信息缺少 domainId"))?;
    let raw_station = str_val(origin, "stationType").unwrap_or_default();
    let edition = edition_from_station_str(&raw_station)
        .ok_or_else(|| format!("本机 {app_label} 登录站点不受支持"))?;
    let expires_raw = origin.get("expiresAt").and_then(|v| match v {
        Value::Number(n) => n.as_i64().map(|x| x.to_string()),
        Value::String(s) => Some(s.clone()),
        _ => None,
    });
    let expires_at_ms = parse_expiry_ms(expires_raw.as_deref());
    let session_id = random_hex(16).unwrap_or_else(|_| sha256_hex(domain_id.as_bytes())[..32].to_string());
    Ok(Session {
        edition: edition.to_string(),
        access_key_id: ak,
        secret_access_key: sk,
        security_token: st,
        expires_at_ms,
        refresh_token: None,
        code_verifier: None,
        dpop_pkcs8_b64: None,
        session_id,
        account_id: domain_id.clone(),
        domain_id: Some(domain_id),
        user_id: None,
        account: None,
        source: source.to_string(),
    })
}

pub(crate) fn read_ide_credential_at(file: &Path) -> Result<Session, String> {
    let meta = std::fs::metadata(file).map_err(|_| "本机未找到 CodeArts Agent IDE 登录数据库".to_string())?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > IDE_DB_MAX_BYTES {
        return Err("CodeArts Agent IDE 登录数据库体积异常或不可读".into());
    }
    let tmp_name = format!("jolu-codearts-ide-{}", random_hex(8).unwrap_or_else(|_| "tmp".into()));
    let tmp_dir = std::env::temp_dir().join(tmp_name);
    std::fs::create_dir_all(&tmp_dir).map_err(|_| "无法创建只读临时目录".to_string())?;
    let copy = tmp_dir.join("state.vscdb");
    let result = (|| {
        std::fs::copy(file, &copy).map_err(|_| "复制 CodeArts Agent IDE 数据库失败".to_string())?;
        for suffix in ["-wal", "-journal"] {
            let mut src = file.as_os_str().to_os_string();
            src.push(suffix);
            let src_path = PathBuf::from(src);
            if src_path.is_file() {
                let mut dst = copy.as_os_str().to_os_string();
                dst.push(suffix);
                let _ = std::fs::copy(&src_path, PathBuf::from(dst));
            }
        }
        let conn = Connection::open_with_flags(&copy, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|_| "打开 CodeArts Agent IDE 数据库副本失败".to_string())?;
        let raw: String = conn
            .query_row(
                "SELECT value FROM ItemTable WHERE key = ?1",
                [IDE_STATE_KEY],
                |r| r.get(0),
            )
            .map_err(|_| "CodeArts Agent IDE 尚未登录华为云码道".to_string())?;
        parse_ide_value(&raw)
    })();
    let _ = std::fs::remove_dir_all(&tmp_dir);
    result
}

#[cfg(windows)]
fn dpapi_unprotect(sealed: &[u8]) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB};
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: sealed.len() as u32,
        pbData: sealed.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    let ok = unsafe {
        CryptUnprotectData(
            &in_blob,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            0,
            &mut out_blob,
        )
    };
    if ok == 0 || out_blob.pbData.is_null() || out_blob.cbData == 0 {
        return Err("DPAPI 解封 CodeArts Desktop 密钥失败".into());
    }
    let slice = unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) };
    let out = slice.to_vec();
    unsafe {
        LocalFree(out_blob.pbData as _);
    }
    Ok(out)
}

#[cfg(not(windows))]
fn dpapi_unprotect(_sealed: &[u8]) -> Result<Vec<u8>, String> {
    Err("CodeArts Desktop 本机导入仅支持 Windows".into())
}

pub(crate) fn decrypt_desktop_blob(key: &[u8], encoded: &str) -> Result<Value, String> {
    if key.len() != 32 {
        return Err("CodeArts Desktop 解密密钥长度无效".into());
    }
    let blob = STANDARD
        .decode(encoded.trim())
        .map_err(|_| "CodeArts Desktop 密文解码失败".to_string())?;
    if blob.len() < 3 + 12 + 16 || &blob[..3] != b"v10" {
        return Err("CodeArts Desktop 密文格式不是 v10".into());
    }
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| "初始化 AES-256-GCM 失败".to_string())?;
    let nonce = Nonce::from_slice(&blob[3..15]);
    let plain = cipher
        .decrypt(nonce, &blob[15..])
        .map_err(|_| "解密 CodeArts Desktop 会话失败".to_string())?;
    serde_json::from_slice(&plain).map_err(|_| "解析 CodeArts Desktop 会话 JSON 失败".to_string())
}

pub(crate) fn read_desktop_credential_at(dir: &Path) -> Result<Session, String> {
    read_desktop_credential_with(dir, dpapi_unprotect)
}

fn read_desktop_credential_with<F>(dir: &Path, unprotect: F) -> Result<Session, String>
where
    F: Fn(&[u8]) -> Result<Vec<u8>, String>,
{
    let state_path = dir.join("Local State");
    let meta = std::fs::metadata(&state_path).map_err(|_| "本机未找到 CodeArts Desktop 配置".to_string())?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > DESKTOP_FILE_MAX_BYTES {
        return Err("CodeArts Desktop Local State 不可读".into());
    }
    let state_raw = std::fs::read_to_string(&state_path).map_err(|_| "读取 Local State 失败".to_string())?;
    let state: Value = serde_json::from_str(&state_raw).map_err(|_| "解析 Local State 失败".to_string())?;
    let enc_b64 = state
        .pointer("/os_crypt/encrypted_key")
        .and_then(Value::as_str)
        .ok_or("CodeArts Desktop 缺少 os_crypt.encrypted_key")?;
    let sealed = STANDARD.decode(enc_b64.trim()).map_err(|_| "解码 encrypted_key 失败")?;
    if sealed.len() <= 5 || &sealed[..5] != b"DPAPI" {
        return Err("CodeArts Desktop 密钥不是 Windows DPAPI 格式".into());
    }
    let key = unprotect(&sealed[5..])?;
    if key.len() != 32 {
        return Err("CodeArts Desktop 解封密钥长度无效".into());
    }
    let secret_dir = dir.join("secretStorage");
    let mut entries: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(&secret_dir)
        .map_err(|_| "本机未找到 CodeArts Desktop 登录存储".to_string())?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("enc"))
        .map(|p| {
            let mt = std::fs::metadata(&p)
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            (mt, p)
        })
        .collect();
    entries.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    for (_, path) in entries {
        let Ok(m) = std::fs::metadata(&path) else { continue };
        if !m.is_file() || m.len() == 0 || m.len() > DESKTOP_FILE_MAX_BYTES {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&path) else { continue };
        if let Ok(val) = decrypt_desktop_blob(&key, &raw) {
            if let Ok(sess) = parse_desktop_session(&val) {
                return Ok(sess);
            }
        }
    }
    Err("本机 CodeArts Desktop 尚未登录华为云码道".into())
}

fn read_any_local(edition: Option<&str>) -> Result<Session, String> {
    let want = edition.map(|e| station_for(e).edition);
    let mut errors = Vec::new();
    if let Some(dir) = desktop_state_dir() {
        match read_desktop_credential_at(&dir) {
            Ok(s) if want.is_none() || want == Some(s.edition.as_str()) => return Ok(s),
            Ok(s) => errors.push(format!("CodeArts Desktop 当前登录为 {} 站", s.edition)),
            Err(e) => errors.push(e),
        }
    }
    if let Some(file) = ide_state_path() {
        match read_ide_credential_at(&file) {
            Ok(s) if want.is_none() || want == Some(s.edition.as_str()) => return Ok(s),
            Ok(s) => errors.push(format!("CodeArts Agent IDE 当前登录为 {} 站", s.edition)),
            Err(e) => errors.push(e),
        }
    }
    Err(errors.into_iter().next().unwrap_or_else(|| {
        "未检测到本机 CodeArts 客户端登录，请直接点击「浏览器授权」完成华为云 OAuth 登录".into()
    }))
}

fn enrich_local_user_info(session: &mut Session) -> Result<(), String> {
    let station = station_for(&session.edition);
    let url = format!("{}/snap-manager/v1/current/user", station.snap);
    let signed = sign_for_station(session, "GET", &url, &[], &[])?;
    let client = crate::net::blocking_builder()
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "无法创建华为云验证客户端".to_string())?;
    let mut req = client
        .get(&url)
        .header("Agent-Type", "PromptCenter")
        .header("X-Language", "zh-cn");
    for (k, v) in signed {
        req = req.header(&k, &v);
    }
    let resp = req
        .send()
        .map_err(|_| format!("无法连接 {}，请检查网络后重试", station.name))?;
    let status = resp.status().as_u16();
    if status == 401 || status == 403 {
        return Err("本机 CodeArts 登录凭据已过期，请先打开 CodeArts 客户端刷新登录，或使用浏览器授权".into());
    }
    if let Ok(body) = resp.json::<Value>() {
        let user = body.get("data").unwrap_or(&body);
        let uname = str_val(user, "user_name").or_else(|| str_val(user, "userName"));
        let uid = str_val(user, "user_id").or_else(|| str_val(user, "userId"));
        if session.user_id.is_none() {
            session.user_id = uid;
        }
        if session.account.is_none() {
            session.account = display_name_of(&[uname.as_deref()]);
        }
    }
    Ok(())
}

/// 供连接弹窗「检测本机登录」调用：只读检测本机 CodeArts Desktop / Agent IDE 登录。
pub(crate) fn detect(edition: Option<&str>) -> LoginDetection {
    if crate::validation::isolated() {
        return LoginDetection {
            message: Some("隔离验收环境不读取本机 CodeArts 登录".into()),
            ..Default::default()
        };
    }
    match read_any_local(edition) {
        Ok(sess) => {
            let src = if sess.source == SOURCE_DESKTOP {
                "本机 CodeArts Desktop"
            } else {
                "本机 CodeArts Agent IDE"
            };
            let label = sess
                .account
                .clone()
                .unwrap_or_else(|| format!("账号 · {}", &sha256_hex(sess.account_id.as_bytes())[..12]));
            LoginDetection {
                found: true,
                account: Some(label),
                sources: vec![src.into()],
                masked: Some("本机只读导入（不修改客户端文件）".into()),
                ..Default::default()
            }
        }
        Err(_) => LoginDetection {
            message: Some("未检测到本机 CodeArts Desktop / Agent IDE 登录，可直接点击「浏览器授权」用华为云账号登录。".into()),
            ..Default::default()
        },
    }
}

/// 验证并导入本机 CodeArts 客户端凭据，同时拉取实时模型列表。
pub(crate) fn import_local(edition: Option<&str>) -> Result<ImportedLocal, String> {
    let mut session = read_any_local(edition)?;
    enrich_local_user_info(&mut session)?;
    let (models, _) = crate::codearts_quota::fetch_models_for_session(&session)
        .unwrap_or_else(|_| (crate::codearts_quota::builtin_model_ids(), Vec::new()));
    let src = if session.source == SOURCE_DESKTOP {
        "本机 CodeArts Desktop"
    } else {
        "本机 CodeArts Agent IDE"
    };
    let detection = LoginDetection {
        found: true,
        account: session.account.clone(),
        sources: vec![src.into()],
        masked: Some("已导入，保存后加密存储".into()),
        ..Default::default()
    };
    Ok(ImportedLocal { session, detection, models })
}

/// 本机导入会话续期：只重读原客户端文件，绝不通过 STS 消耗桌面端 Refresh Token。
pub(crate) fn renew_from_local(prev: &Session) -> Result<Session, String> {
    let next = match prev.source.as_str() {
        SOURCE_IDE => {
            let file = ide_state_path().ok_or("无法定位 CodeArts Agent IDE 配置目录")?;
            read_ide_credential_at(&file)?
        }
        SOURCE_DESKTOP => {
            let dir = desktop_state_dir().ok_or("无法定位 CodeArts Desktop 配置目录")?;
            read_desktop_credential_at(&dir)?
        }
        _ => return Err("非本机导入会话".into()),
    };
    if next.domain_id != prev.domain_id {
        return Err("本机 CodeArts 客户端已切换为其他账号，请重新导入或使用浏览器授权".into());
    }
    if next.edition != prev.edition {
        return Err("本机 CodeArts 客户端已切换站点，请重新导入".into());
    }
    if next.access_key_id == prev.access_key_id && next.security_token == prev.security_token {
        return Err("本机 CodeArts 客户端尚未刷新凭据，请打开客户端使其自动续期后再试".into());
    }
    Ok(Session {
        session_id: prev.session_id.clone(),
        user_id: prev.user_id.clone().or(next.user_id),
        account: prev.account.clone().or(next.account),
        ..next
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use aes_gcm::aead::Aead;

    #[test]
    fn desktop_v10_blob_decrypts_and_parses_hc_station() {
        let key = [0x42u8; 32];
        let nonce = [0x11u8; 12];
        let plain = serde_json::json!({
            "session": {
                "accessKey": "AK_DESK",
                "secretKey": "SK_DESK",
                "securityToken": "ST_DESK",
                "domainId": "dom-12345",
                "expiresAt": 1900000000000i64,
                "stationType": "HC"
            }
        });
        let cipher = Aes256Gcm::new_from_slice(&key).unwrap();
        let ct = cipher.encrypt(Nonce::from_slice(&nonce), plain.to_string().as_bytes()).unwrap();
        let mut blob = b"v10".to_vec();
        blob.extend_from_slice(&nonce);
        blob.extend_from_slice(&ct);
        let decoded = decrypt_desktop_blob(&key, &STANDARD.encode(blob)).unwrap();
        let sess = parse_desktop_session(&decoded).unwrap();
        assert_eq!(sess.edition, "cn");
        assert_eq!(sess.account_id, "dom-12345");
        assert_eq!(sess.source, SOURCE_DESKTOP);
    }

    #[test]
    fn ide_value_parses_international_station() {
        let raw = serde_json::json!({
            "userInfoKey": {
                "originData": {
                    "accessKey": "AK_IDE",
                    "secretKey": "SK_IDE",
                    "securityToken": "ST_IDE",
                    "domainId": "dom-intl",
                    "stationType": "international",
                    "expiresAt": "2026-12-31T00:00:00Z"
                }
            }
        });
        let sess = parse_ide_value(&raw.to_string()).unwrap();
        assert_eq!(sess.edition, "global");
        assert_eq!(sess.account_id, "dom-intl");
        assert_eq!(sess.source, SOURCE_IDE);
    }
}
