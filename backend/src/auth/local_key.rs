//! 非 Windows 平台的本机凭证保护，替代 Windows DPAPI（`auth_snapshot::protect` 在 macOS / Linux 走这里）。
//!
//! - 主密钥：Jolu 数据目录下的 `local-key.bin`，32 字节随机数；Unix 上权限固定为 0600，仅当前系统用户可读写。
//! - 密文：版本 1 字节 + 12 字节随机 nonce + AES-256-GCM 密文与标签。
//! - 调用方的 entropy（连接 ID、用途标签等）作为附加认证数据，与 DPAPI 的 entropy 一样把密文绑定到用途，
//!   换一个连接 ID 无法解开。
//!
//! 取舍（2026-12-07 鼠鼠确认）：不使用 macOS 钥匙串，避免未签名包每次更新都弹授权框；
//! 代价是拿到整个数据目录副本的人可以解密，这一点弱于 DPAPI。
//! 模块在所有平台编译，使 Windows 上的单元测试也能覆盖 macOS 实际使用的加解密与建钥逻辑。
#![cfg_attr(windows, allow(dead_code))]

use aes_gcm::{aead::{Aead, KeyInit, Payload}, Aes256Gcm, Nonce};
use std::{io::{ErrorKind, Read, Write}, path::Path};

pub(crate) const FILE_NAME: &str = "local-key.bin";
const VERSION: u8 = 1;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;
const AAD_PREFIX: &[u8] = b"jolu-local-key-v1\0";
const MAX_INPUT: usize = 4 * 1024 * 1024;
const UNLOCK_FAILED: &str = "无法解锁已保存的授权；请重新同步或重新授权";

/// 主密钥只在内存里短暂存在，用完清零。
pub(crate) struct Key([u8; 32]);
impl Drop for Key {
    fn drop(&mut self) { self.0.fill(0); }
}

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut output = [0u8; N];
    getrandom::getrandom(&mut output).map_err(|_| "无法生成本机密钥随机数".to_string())?;
    Ok(output)
}

/// 已有密钥返回 Some；文件不存在返回 None；内容不是 32 字节一律报错，绝不覆盖（覆盖会让已保存授权全部失效）。
pub(crate) fn load(path: &Path) -> Result<Option<Key>, String> {
    let mut file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("无法读取 Jolu 本机密钥".into()),
    };
    #[cfg(unix)] {
        use std::os::unix::fs::PermissionsExt;
        // 被外部放宽过权限时收紧回仅本人可读写，失败不阻断读取。
        if file.metadata().is_ok_and(|meta| meta.permissions().mode() & 0o077 != 0) {
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
    }
    let mut bytes = Vec::with_capacity(33);
    (&mut file).take(33).read_to_end(&mut bytes).map_err(|_| "无法读取 Jolu 本机密钥".to_string())?;
    let key = <[u8; 32]>::try_from(bytes.as_slice()).map_err(|_| "Jolu 本机密钥文件无效，无法解锁已保存的授权".to_string());
    bytes.fill(0);
    key.map(|key| Some(Key(key)))
}

/// 首次使用时生成主密钥：先写临时文件，再用硬链接原子落位；并发建钥时以先落位者为准。
pub(crate) fn load_or_create(path: &Path) -> Result<Key, String> {
    if let Some(key) = load(path)? { return Ok(key); }
    let dir = path.parent().ok_or("Jolu 本机密钥路径无效")?;
    std::fs::create_dir_all(dir).map_err(|_| "无法创建 Jolu 数据目录".to_string())?;
    let key = Key(random::<32>()?);
    let suffix: String = random::<8>()?.iter().map(|byte| format!("{byte:02x}")).collect();
    let tmp = dir.join(format!("{FILE_NAME}.{suffix}.tmp"));
    let linked = write_private(&tmp, &key.0).and_then(|()| std::fs::hard_link(&tmp, path));
    let _ = std::fs::remove_file(&tmp);
    match linked {
        Ok(()) => Ok(key),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => load(path)?.ok_or_else(|| "无法读取 Jolu 本机密钥".into()),
        Err(_) => Err("无法保存 Jolu 本机密钥".into()),
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)] {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// 与 Windows 版 `protect` 同语义：encrypt=true 加密，false 解密；entropy 不同则解密失败。
pub(crate) fn protect(key: &Key, bytes: &[u8], entropy: &[u8], encrypt: bool) -> Result<Vec<u8>, String> {
    if bytes.len() > MAX_INPUT + 1 + NONCE_LEN + TAG_LEN { return Err("完整授权超过大小限制".into()); }
    let cipher = Aes256Gcm::new_from_slice(&key.0).map_err(|_| "Jolu 本机密钥无效".to_string())?;
    let mut aad = AAD_PREFIX.to_vec();
    aad.extend_from_slice(entropy);
    if encrypt {
        if bytes.len() > MAX_INPUT { return Err("完整授权超过大小限制".into()); }
        let nonce = random::<NONCE_LEN>()?;
        let sealed = cipher.encrypt(Nonce::from_slice(&nonce), Payload { msg: bytes, aad: &aad })
            .map_err(|_| "无法加密保存授权".to_string())?;
        let mut output = Vec::with_capacity(1 + NONCE_LEN + sealed.len());
        output.push(VERSION);
        output.extend_from_slice(&nonce);
        output.extend_from_slice(&sealed);
        Ok(output)
    } else {
        if bytes.len() < 1 + NONCE_LEN + TAG_LEN || bytes[0] != VERSION { return Err(UNLOCK_FAILED.into()); }
        let (nonce, sealed) = bytes[1..].split_at(NONCE_LEN);
        cipher.decrypt(Nonce::from_slice(nonce), Payload { msg: sealed, aad: &aad }).map_err(|_| UNLOCK_FAILED.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("jolu-local-key-{name}-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn round_trip_is_bound_to_entropy_and_tamper_evident() {
        let key = Key(random::<32>().unwrap());
        let sealed = protect(&key, b"synthetic-secret", b"connection-a", true).unwrap();
        assert!(!sealed.windows(16).any(|window| window == b"synthetic-secret"));
        assert_eq!(protect(&key, &sealed, b"connection-a", false).unwrap(), b"synthetic-secret");
        assert!(protect(&key, &sealed, b"connection-b", false).is_err(), "换连接 ID 不能解密");
        let mut tampered = sealed.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert!(protect(&key, &tampered, b"connection-a", false).is_err());
        let other = Key(random::<32>().unwrap());
        assert!(protect(&other, &sealed, b"connection-a", false).is_err(), "换主密钥不能解密");
        assert!(protect(&key, &sealed[..10], b"connection-a", false).is_err());
        let empty = protect(&key, &[], b"config.toml", true).unwrap();
        assert_eq!(protect(&key, &empty, b"config.toml", false).unwrap(), Vec::<u8>::new());
        assert_ne!(protect(&key, b"same", b"x", true).unwrap(), protect(&key, b"same", b"x", true).unwrap(), "每次加密使用新 nonce");
    }

    #[test]
    fn key_file_is_created_once_reused_and_never_overwritten() {
        let dir = temp_dir("create");
        let path = dir.join(FILE_NAME);
        assert!(load(&path).unwrap().is_none());
        let first = load_or_create(&path).unwrap();
        let sealed = protect(&first, b"persisted", b"id", true).unwrap();
        let second = load_or_create(&path).unwrap();
        assert_eq!(first.0, second.0, "已有密钥必须复用");
        assert_eq!(protect(&second, &sealed, b"id", false).unwrap(), b"persisted");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "临时文件要清理");
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::write(&path, b"short").unwrap();
        assert!(load_or_create(&path).is_err(), "损坏的密钥文件不能被静默覆盖");
        assert_eq!(std::fs::read(&path).unwrap(), b"short");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_first_use_agrees_on_one_key() {
        let dir = temp_dir("race");
        let path = dir.join(FILE_NAME);
        let handles: Vec<_> = (0..8).map(|_| { let path = path.clone(); std::thread::spawn(move || load_or_create(&path).unwrap().0) }).collect();
        let keys: Vec<[u8; 32]> = handles.into_iter().map(|handle| handle.join().unwrap()).collect();
        assert!(keys.iter().all(|key| *key == keys[0]));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
