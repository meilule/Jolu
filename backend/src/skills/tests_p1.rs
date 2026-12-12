//! 深测 2026-12-12 组 2（Skills）P1 回归：D2 共享目录按平台定位、D3 skills.json 串行写入、
//! D4 目录被占用时不走「复制再删除」、D5 超过预览上限的 SKILL.md 不能截断保存。

use std::fs;
use std::path::{Path, PathBuf};

use super::*;

fn temp(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("jolu-skills-p1-{tag}-{}-{}", std::process::id(), stamp()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn homes_at(base: &Path) -> Homes {
    homes_from(base.to_path_buf(), |_| None)
}

fn skill(root: &Path, name: &str) -> PathBuf {
    let dir = root.join(name);
    fs::create_dir_all(dir.join("scripts")).unwrap();
    fs::write(dir.join(SKILL_FILE), format!("---\nname: {name}\ndescription: {name} 描述\n---\n")).unwrap();
    fs::write(dir.join("scripts").join("run.py"), "print(1)").unwrap();
    dir
}

fn codex_toml(h: &Homes) -> PathBuf {
    codex_config_path(h, spec("codex").unwrap())
}

fn toggle(h: &Homes, cfg: &mut Config, platform: &str, dir: &Path, enabled: bool, data: &Path) -> Result<String, String> {
    let (root, located) = locate_for(h, cfg, platform, &dir.display().to_string())?;
    set_enabled_impl(h, cfg, &root, &located, &skill_name(&located), enabled, data)
}

/* ───────────────────────── D2 ───────────────────────── */

/// OpenCode 页启停 `~/.claude/skills` 里的 Skill：只写 opencode.json，不能把目录移进 Claude 停用区
#[test]
fn d2_opencode_toggle_in_shared_claude_dir_only_writes_opencode_json() {
    let base = temp("d2-oc-claude");
    let h = homes_at(&base);
    let data = base.join("data");
    let mut cfg = load_config(&data);
    let dir = skill(&base.join(".claude").join("skills"), "demo");

    let (root, _) = locate_for(&h, &cfg, "opencode", &dir.display().to_string()).unwrap();
    assert_eq!(root.platform, "opencode", "OpenCode 页必须按 OpenCode 的根目录定位");
    toggle(&h, &mut cfg, "opencode", &dir, false, &data).unwrap();
    assert!(dir.join(SKILL_FILE).is_file(), "目录仍在原位，没有被移进停用区");
    assert!(load_config(&data).disabled.is_empty(), "没有 Claude 停用登记");
    let oc = spec("opencode").unwrap();
    assert!(json_skill_off(&h, oc, &root, "demo").unwrap(), "opencode.json 里写了 deny");
    toggle(&h, &mut cfg, "opencode", &dir, true, &data).unwrap();
    assert!(!json_skill_off(&h, oc, &root, "demo").unwrap());
    fs::remove_dir_all(&base).ok();
}

/// OpenCode / Gemini 页启停 `~/.agents/skills` 里的 Skill：不能改 Codex 的 config.toml
#[test]
fn d2_opencode_and_gemini_toggle_in_agents_dir_never_touch_codex_toml() {
    let base = temp("d2-agents");
    let h = homes_at(&base);
    let data = base.join("data");
    let mut cfg = load_config(&data);
    let dir = skill(&base.join(".agents").join("skills"), "demo");

    toggle(&h, &mut cfg, "opencode", &dir, false, &data).unwrap();
    assert!(!codex_toml(&h).exists(), "OpenCode 停用不写 Codex config.toml");
    toggle(&h, &mut cfg, "gemini", &dir, false, &data).unwrap();
    assert!(!codex_toml(&h).exists(), "Gemini 停用不写 Codex config.toml");
    let (groot, _) = locate_for(&h, &cfg, "gemini", &dir.display().to_string()).unwrap();
    assert!(json_skill_off(&h, spec("gemini").unwrap(), &groot, "demo").unwrap(), "Gemini settings.json 里停用");
    assert!(dir.join(SKILL_FILE).is_file());
    fs::remove_dir_all(&base).ok();
}

/// Claude 页、Codex 页行为不变；停用区登记按平台过滤；不属于该平台的路径报错
#[test]
fn d2_claude_and_codex_pages_keep_their_behaviour() {
    let base = temp("d2-keep");
    let h = homes_at(&base);
    let data = base.join("data");
    let mut cfg = load_config(&data);
    let claude_dir = skill(&base.join(".claude").join("skills"), "cl");
    let codex_dir = skill(&base.join(".agents").join("skills"), "cx");

    let stored = toggle(&h, &mut cfg, "claude", &claude_dir, false, &data).unwrap();
    assert!(!claude_dir.exists() && Path::new(&stored).join(SKILL_FILE).is_file(), "Claude 仍是移进停用区");
    assert!(locate_for(&h, &cfg, "opencode", &stored).is_err(), "Claude 的停用区登记不归 OpenCode");
    let (root, _) = locate_for(&h, &cfg, "claude", &stored).unwrap();
    assert!(root.parked);
    toggle(&h, &mut cfg, "claude", Path::new(&stored), true, &data).unwrap();
    assert!(claude_dir.join(SKILL_FILE).is_file(), "Claude 启用移回原位");

    toggle(&h, &mut cfg, "codex", &codex_dir, false, &data).unwrap();
    let (_, names) = codex_disabled(&codex_toml(&h));
    assert!(names.is_empty());
    assert!(fs::read_to_string(codex_toml(&h)).unwrap().contains("enabled = false"), "Codex 仍按路径写 config.toml");
    assert!(codex_dir.join(SKILL_FILE).is_file());

    assert!(locate_for(&h, &cfg, "zcode", &claude_dir.display().to_string()).is_err(), "不在该平台根目录里的路径报错");
    fs::remove_dir_all(&base).ok();
}

/// OpenCode 页删除 / 查看共享目录里的 Skill：共享目录对 OpenCode 只读，不能删掉 Claude 的目录；详情按 OpenCode 返回
#[test]
fn d2_remove_and_detail_follow_platform() {
    let base = temp("d2-remove");
    let h = homes_at(&base);
    let data = base.join("data");
    let mut cfg = load_config(&data);
    let dir = skill(&base.join(".claude").join("skills"), "demo");
    let path = dir.display().to_string();

    assert_eq!(detail_with(&h, &cfg, "opencode", &path).unwrap().item.platform, "opencode");
    assert_eq!(detail_with(&h, &cfg, "claude", &path).unwrap().item.platform, "claude");
    assert!(remove_with(&h, &mut cfg, "opencode", &path, &data).is_err(), "OpenCode 下共享目录只读");
    assert!(dir.join(SKILL_FILE).is_file(), "目录没有被删");
    assert!(file_with(&h, &cfg, "opencode", &path, "SKILL.md").unwrap().text.is_some());
    fs::remove_dir_all(&base).ok();
}

/* ───────────────────────── D3 ───────────────────────── */

/// 两条命令几乎同时开始：都在开头读到同一份旧的 skills.json；串行后两条停用登记都要保留
#[test]
fn d3_two_commands_with_stale_config_keep_both_entries() {
    let base = temp("d3-stale");
    let h = homes_at(&base);
    let data = base.join("data");
    let root = write_root(&h, &Config::default(), "claude", Scope::Global, None).unwrap();
    let a = skill(&root.path, "a");
    let b = skill(&root.path, "b");
    let stale_a = load_config(&data);
    let stale_b = load_config(&data);

    with_config(&data, stale_a, |cfg| toggle(&h, cfg, "claude", &a, false, &data)).unwrap();
    with_config(&data, stale_b, |cfg| toggle(&h, cfg, "claude", &b, false, &data)).unwrap();
    let disabled = load_config(&data).disabled;
    assert_eq!(disabled.len(), 2, "两条停用登记都在：{disabled:?}");
    for entry in &disabled {
        assert!(Path::new(&entry.stored).join(SKILL_FILE).is_file());
    }
    fs::remove_dir_all(&base).ok();
}

/// 多线程同时停用：登记数量与停用区目录一一对应，不丢
#[test]
fn d3_concurrent_toggles_never_lose_entries() {
    let base = temp("d3-threads");
    let h = homes_at(&base);
    let data = base.join("data");
    let root = write_root(&h, &Config::default(), "claude", Scope::Global, None).unwrap();
    let names: Vec<String> = (0..8).map(|i| format!("s{i}")).collect();
    let dirs: Vec<PathBuf> = names.iter().map(|n| skill(&root.path, n)).collect();
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(dirs.len()));
    let handles: Vec<_> = dirs
        .into_iter()
        .map(|dir| {
            let (h, data, barrier) = (h.clone(), data.clone(), barrier.clone());
            std::thread::spawn(move || {
                let stale = load_config(&data);
                barrier.wait();
                with_config(&data, stale, |cfg| toggle(&h, cfg, "claude", &dir, false, &data)).unwrap();
            })
        })
        .collect();
    for handle in handles {
        handle.join().unwrap();
    }
    assert_eq!(load_config(&data).disabled.len(), names.len());
    fs::remove_dir_all(&base).ok();
}

/// 锁内重新读取时保留调用方带来的会话项目（只在运行时使用，不落盘）
#[test]
fn d3_with_config_keeps_session_projects_and_rejects_broken_config() {
    let base = temp("d3-session");
    let data = base.join("data");
    fs::create_dir_all(&data).unwrap();
    let stale = Config { session_projects: vec!["C:/proj".into()], ..Config::default() };
    let seen = with_config(&data, stale, |cfg| Ok(cfg.session_projects.clone())).unwrap();
    assert_eq!(seen, vec!["C:/proj".to_string()]);
    fs::write(data.join("skills.json"), "{ broken").unwrap();
    let ran = std::cell::Cell::new(false);
    assert!(with_config(&data, Config::default(), |_| { ran.set(true); Ok(()) }).is_err(), "skills.json 损坏时拒绝");
    assert!(!ran.get(), "损坏时不执行修改");
    fs::remove_dir_all(&base).ok();
}

/* ───────────────────────── D4 ───────────────────────── */

#[test]
fn d4_only_cross_device_errors_fall_back_to_copy() {
    let cross = if cfg!(windows) { 17 } else { 18 };
    assert!(is_cross_device(&std::io::Error::from_raw_os_error(cross)));
    for code in [5, 32, 2] {
        assert!(!is_cross_device(&std::io::Error::from_raw_os_error(code)), "错误码 {code} 不是跨盘");
    }
}

/// 其他进程把原目录当作工作目录（终端 cd 进去）时，rename 失败：必须原样保留、不建副本
#[cfg(windows)]
fn hold_cwd(dir: &Path) -> std::process::Child {
    let child = std::process::Command::new("cmd").args(["/c", "ping -n 30 127.0.0.1 >nul"]).current_dir(dir).spawn().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(800));
    child
}

#[cfg(windows)]
fn assert_intact(dir: &Path) {
    assert!(dir.join(SKILL_FILE).is_file(), "原 SKILL.md 还在");
    assert!(dir.join("scripts").join("run.py").is_file(), "原目录里的其他文件还在");
}

#[cfg(windows)]
#[test]
fn d4_busy_dir_is_left_untouched_by_move_and_park() {
    let base = temp("d4-busy");
    let h = homes_at(&base);
    let data = base.join("data");
    let mut cfg = load_config(&data);
    let root = write_root(&h, &cfg, "claude", Scope::Global, None).unwrap();
    let dir = skill(&root.path, "busy");
    let mut child = hold_cwd(&dir);

    let target = base.join("elsewhere").join("busy");
    let moved = move_dir(&dir, &target);
    let parked = toggle(&h, &mut cfg, "claude", &dir, false, &data);
    let _ = child.kill();
    let _ = child.wait();

    assert!(moved.is_err(), "被占用时移动失败");
    assert!(!target.exists(), "没有留下副本");
    assert!(parked.is_err(), "被占用时停用失败：{parked:?}");
    assert_intact(&dir);
    assert!(load_config(&data).disabled.is_empty(), "没有停用登记");
    let leftovers: Vec<_> = fs::read_dir(data.join("skills-disabled")).into_iter().flatten().flatten().flat_map(|b| fs::read_dir(b.path()).into_iter().flatten().flatten()).collect();
    assert!(leftovers.is_empty(), "停用区里没有未登记的副本：{leftovers:?}");
    fs::remove_dir_all(&base).ok();
}

/// 跨盘分支：复制后原目录删不掉（被占用）时，原目录必须完整、副本清掉；任何时候都不会两边都没有
#[cfg(windows)]
#[test]
fn d4_cross_device_branch_keeps_source_when_it_cannot_be_removed() {
    let base = temp("d4-across");
    let dir = skill(&base.join("skills"), "busy");
    let target = base.join("other").join("busy");
    let mut child = hold_cwd(&dir);
    let result = move_across(&dir, &target);
    let _ = child.kill();
    let _ = child.wait();
    assert!(result.is_err(), "{result:?}");
    assert_intact(&dir);
    assert!(!target.exists(), "副本已回滚");
    let siblings: Vec<_> = fs::read_dir(base.join("skills")).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(siblings.len(), 1, "没有遗留临时目录：{siblings:?}");
    fs::remove_dir_all(&base).ok();
}

#[test]
fn d4_cross_device_branch_moves_everything() {
    let base = temp("d4-across-ok");
    let dir = skill(&base.join("skills"), "free");
    let target = base.join("other").join("free");
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    move_across(&dir, &target).unwrap();
    assert!(!dir.exists(), "原目录已移走");
    assert!(target.join(SKILL_FILE).is_file() && target.join("scripts").join("run.py").is_file());
    assert_eq!(fs::read_dir(base.join("skills")).unwrap().count(), 0, "没有遗留临时目录");
    fs::remove_dir_all(&base).ok();
}

/* ───────────────────────── D5 ───────────────────────── */

/// 原文件超过预览上限：编辑器只拿到前 512 KB，保存必须拒绝，原文件一字不改
#[test]
fn d5_saving_over_a_file_larger_than_preview_is_rejected() {
    let base = temp("d5-large");
    let h = homes_at(&base);
    let data = base.join("data");
    let mut cfg = load_config(&data);
    let root = write_root(&h, &cfg, "claude", Scope::Global, None).unwrap();
    let dir = skill(&root.path, "big");
    let file = dir.join(SKILL_FILE);
    let original = format!("---\nname: big\ndescription: d\n---\n{}\nTAIL", "x".repeat(MAX_PREVIEW_BYTES as usize));
    fs::write(&file, &original).unwrap();

    let detail = detail_with(&h, &cfg, "claude", &dir.display().to_string()).unwrap();
    assert!(detail.truncated, "详情标记截断");
    let input = SaveInput {
        platform: "claude".into(),
        scope: Scope::Global,
        project: None,
        name: "big".into(),
        content: detail.content.clone(),
        original_path: Some(dir.display().to_string()),
        expected_modified_ms: detail.item.modified_ms,
        enable: true,
    };
    assert!(save_with(&h, &mut cfg, input, &data).is_err(), "超过上限的文件拒绝保存");
    assert_eq!(fs::read_to_string(&file).unwrap(), original, "原文件不变");

    // 上限以内的文件照常编辑
    let small = skill(&root.path, "small");
    let content = "---\nname: small\ndescription: 改过\n---\n".to_string();
    let input = SaveInput {
        platform: "claude".into(),
        scope: Scope::Global,
        project: None,
        name: "small".into(),
        content: content.clone(),
        original_path: Some(small.display().to_string()),
        expected_modified_ms: None,
        enable: true,
    };
    save_with(&h, &mut cfg, input, &data).unwrap();
    assert_eq!(fs::read_to_string(small.join(SKILL_FILE)).unwrap(), content);
    fs::remove_dir_all(&base).ok();
}
