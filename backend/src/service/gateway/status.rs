//! 网关总览的组装（从 `lib.rs::gateway_status` 抽出）。
//!
//! 这里只做「把设置与接线记录拼成一份快照」，不读全局状态、不发事件：
//! 设置由调用方取好传进来，接线记录用传入的连接读取。

use rusqlite::Connection;

pub use crate::gateway::wiring::WiringStatus;
use crate::gateway::wiring;
use crate::settings::Settings;

/// 网关总览：模式、端口、模型池与接线状态。凭证不外泄（只给掩码与 slug）。
#[derive(Debug, Clone, serde::Serialize)]
pub struct GatewayStatus {
    pub mode: String,
    pub enabled: bool,
    pub port: u16,
    pub circuit_threshold: u32,
    pub auto_escape: bool,
    pub default_connection: Option<String>,
    pub bridge_active: bool,
    pub bridge_port: Option<u16>,
    pub bridge_agents: Vec<String>,
    pub wiring: Vec<WiringStatus>,
}

/// 组装总览快照。
///
/// 接线状态按配置文件里实际写入的值判断（`wiring::status_with`），所以每条都要读一次
/// 接线记录；读不到记录不当错误——那只是「没接过线」，与读库失败在界面上不同，
/// 但这里无法区分两者（`wiring_store::load` 对两者都返回 None），因此按「未接线」处理，
/// 与既有命令的行为保持一致。
pub fn status(settings: &Settings, conn: &Connection) -> GatewayStatus {
    let bridge_port = crate::proxy::active_bridge_port();
    let bridge_active = bridge_port.is_some();
    let bridge_agents = crate::proxy::bridge_host::active_bridge_agents(conn);
    let records: std::collections::HashMap<String, crate::gateway::wiring_store::WiringRecord> =
        crate::gateway::wiring_store::all(conn)
            .into_iter()
            .map(|r| (r.agent.clone(), r))
            .collect();
    let has_direct = records.values().any(|r| r.is_direct() && r.state != "idle");
    let direct_sources: std::collections::HashMap<String, crate::agents::wiring::direct::ConnectionSource> =
        if has_direct {
            crate::agents::wiring::direct::load_source_list(conn)
                .into_iter()
                .map(|s| (s.id.clone(), s))
                .collect()
        } else {
            std::collections::HashMap::new()
        };
    let raw_base_urls: std::collections::HashMap<String, Option<String>> = if has_direct {
        conn.prepare("SELECT id, base_url FROM connections")
            .ok()
            .and_then(|mut stmt| {
                stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))
                    .ok()
                    .map(|rows| rows.filter_map(Result::ok).collect())
            })
            .unwrap_or_default()
    } else {
        std::collections::HashMap::new()
    };
    GatewayStatus {
        mode: settings.proxy_mode.clone(),
        enabled: settings.proxy_enabled,
        port: settings.proxy_port,
        circuit_threshold: settings.gateway_circuit_threshold,
        auto_escape: settings.gateway_auto_escape,
        default_connection: settings.gateway_default_connection.clone(),
        bridge_active,
        bridge_port,
        bridge_agents,
        wiring: wiring::agents()
            .iter()
            .map(|agent| {
                let record = records.get(*agent);
                let check_port = if record.is_some_and(|r| r.is_direct_bridge()) {
                    bridge_port.unwrap_or(settings.proxy_port)
                } else {
                    settings.proxy_port
                };
                let st = wiring::status_with(agent, check_port, record);
                let st = enrich_direct_status_with(&direct_sources, &raw_base_urls, st, record);
                unreachable_when_stopped_with(settings, bridge_active, st)
            })
            .collect(),
    }
}

fn expected_direct_base(
    agent: &str,
    platform: &str,
    kind: &str,
    protocol: Option<&str>,
    base_url: Option<&str>,
) -> String {
    let norm = crate::connections::normalized_base(platform, kind, base_url.map(str::to_string));
    let eff = crate::connections::auth_protocol(platform, protocol);
    match agent {
        "gemini" => crate::agents::wiring::gemini_opencode::normalize_gemini_direct_base(norm.as_deref())
            .unwrap_or_default(),
        "opencode" => {
            crate::agents::wiring::gemini_opencode::normalize_opencode_direct_base(eff, norm.as_deref())
        }
        "openclaw" | "kimi" | "pi" | "dsh" | "qwen" => {
            crate::agents::wiring::direct_extra::normalize_direct_base(eff, platform, norm.as_deref())
                .unwrap_or_default()
        }
        _ => norm.unwrap_or_default(),
    }
}

#[cfg(test)]
fn enrich_direct_status(
    conn: &Connection,
    status: WiringStatus,
    record: Option<&crate::gateway::wiring_store::WiringRecord>,
) -> WiringStatus {
    let sources: std::collections::HashMap<String, crate::agents::wiring::direct::ConnectionSource> =
        crate::agents::wiring::direct::load_source_list(conn)
            .into_iter()
            .map(|s| (s.id.clone(), s))
            .collect();
    let raw_base_urls: std::collections::HashMap<String, Option<String>> = conn
        .prepare("SELECT id, base_url FROM connections")
        .ok()
        .and_then(|mut stmt| {
            stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))
                .ok()
                .map(|rows| rows.filter_map(Result::ok).collect())
        })
        .unwrap_or_default();
    enrich_direct_status_with(&sources, &raw_base_urls, status, record)
}

fn enrich_direct_status_with(
    sources: &std::collections::HashMap<String, crate::agents::wiring::direct::ConnectionSource>,
    raw_base_urls: &std::collections::HashMap<String, Option<String>>,
    mut status: WiringStatus,
    record: Option<&crate::gateway::wiring_store::WiringRecord>,
) -> WiringStatus {
    let Some(rec) = record.filter(|r| r.is_direct() && r.state != "idle") else {
        return status;
    };
    let Some(applied) = rec.applied() else {
        return status;
    };
    let Some(conn_id) = applied.connection_id.as_deref() else {
        return status;
    };
    let Some(src) = sources.get(conn_id) else {
        if status.drift.is_none() {
            status.drift = Some("credential_outdated".into());
            status.reason = Some("关联连接已删除，请重新选择直连来源或断开还原".into());
        }
        return status;
    };
    let secret = src.secret.as_deref();
    let base_url_raw = raw_base_urls.get(conn_id).and_then(|v| v.as_deref());

    status.direct_connection_name = Some(src.name.clone());
    if src.status == "paused" {
        if status.drift.is_none() {
            status.drift = Some("credential_outdated".into());
        }
        status.reason = Some("关联连接已暂停，请恢复连接或重新直连".into());
    } else if rec.is_direct_bridge() && status.drift.is_none() {
        let has_secret = secret
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());
        if src.kind == "api" && !has_secret {
            status.drift = Some("credential_outdated".into());
            status.reason = Some("关联连接缺少密钥，请补充密钥或重新选择直连来源".into());
        } else if let Some(flavor) = crate::agents::wiring::specs::spec(&rec.agent).and_then(|s| s.direct).map(|d| d.flavor) {
            match crate::agents::wiring::direct_bridge::resolve_candidate_match(flavor, src) {
                Some(matched) if matched.compatible => {
                    let norm = |u: Option<&str>| {
                        u.map(str::trim)
                            .map(|s| s.trim_end_matches('/'))
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                    };
                    let expected_url = norm(matched.resolved_base_url.as_deref());
                    let recorded_url = norm(applied.direct_base_url.as_deref());
                    let expected_proto = matched.upstream_protocol.as_deref();
                    let recorded_proto = applied.direct_upstream_protocol.as_deref();
                    if expected_url != recorded_url || expected_proto != recorded_proto {
                        status.drift = Some("credential_outdated".into());
                        status.reason = Some("关联连接的地址或协议已更新，请重新直连以同步配置".into());
                    }
                }
                Some(matched) => {
                    status.drift = Some("credential_outdated".into());
                    status.reason = matched
                        .reason
                        .or_else(|| Some("关联连接的协议已不再兼容当前单连接桥接，请重新直连".into()));
                }
                None => {
                    status.drift = Some("credential_outdated".into());
                    status.reason = Some("关联连接已不再适用于当前工具，请重新选择直连来源".into());
                }
            }
        }
    } else if src.kind == "api" && status.drift.is_none() {
        let hash_matches = applied.token_hash.as_deref().is_none_or(|h| {
            secret
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .is_some_and(|s| crate::gateway::wiring_store::token_fingerprint(s) == h)
        });
        let effective_proto = applied
            .direct_upstream_protocol
            .as_deref()
            .unwrap_or_else(|| crate::connections::auth_protocol(&src.platform, src.protocol.as_deref()));
        let effective_url = crate::connections::resolve_protocol_url(
            effective_proto,
            base_url_raw,
            &src.protocol_urls,
        );
        let expected_base = expected_direct_base(
            &rec.agent,
            &src.platform,
            &src.kind,
            Some(effective_proto),
            effective_url.as_deref(),
        );
        let base_matches = applied.base.trim().trim_end_matches('/')
            == expected_base.trim().trim_end_matches('/');
        if !hash_matches || !base_matches {
            status.drift = Some("credential_outdated".into());
            status.reason = Some("关联连接的密钥或地址已更新，请重新直连以同步配置".into());
        }
    }
    status
}

/// 工具已接到网关、但网关没在中转模式运行（或单连接桥接监听器未运行）：配置看起来是对的，
/// 工具的请求却全部会失败。单独标成漂移「网关不可达」，别让「已接入」掩盖它（2.7）。
#[allow(dead_code)]
pub(crate) fn unreachable_when_stopped(settings: &Settings, status: wiring::WiringStatus) -> wiring::WiringStatus {
    unreachable_when_stopped_with(settings, crate::proxy::active_bridge_port().is_some(), status)
}

pub(crate) fn unreachable_when_stopped_with(
    settings: &Settings,
    bridge_active: bool,
    mut status: wiring::WiringStatus,
) -> wiring::WiringStatus {
    let (mode, _) = crate::gateway::mode_from(settings);
    let relay_running = settings.proxy_enabled && mode == crate::gateway::Mode::Relay;
    if status.is_relay_wired && !relay_running {
        status.drift = Some("unreachable".into());
        status.reason = Some("统一网关没有在中转模式运行：这个工具的请求会全部失败。请开启网关，或断开接线恢复直连".into());
    } else if status.is_direct_bridge && !bridge_active {
        status.drift = Some("unreachable".into());
        status.reason = Some("单连接本地桥接监听未运行：该工具发往本地桥接端口的请求会全部失败。请重启监听或重新选择来源".into());
    }
    status
}

/// 读不到数据库时的降级快照：设置照给，接线一律按「未接线」报。
///
/// 这不是「静默回退到示例数据」——接线状态本来就是从配置文件实测出来的，
/// 拿不到记录时「未接线」与实际情况一致，界面上也能看出没有接线。
pub fn status_without_db(settings: &Settings) -> GatewayStatus {
    let bridge_port = crate::proxy::active_bridge_port();
    GatewayStatus {
        mode: settings.proxy_mode.clone(),
        enabled: settings.proxy_enabled,
        port: settings.proxy_port,
        circuit_threshold: settings.gateway_circuit_threshold,
        auto_escape: settings.gateway_auto_escape,
        default_connection: settings.gateway_default_connection.clone(),
        bridge_active: bridge_port.is_some(),
        bridge_port,
        bridge_agents: Vec::new(),
        wiring: wiring::agents()
            .iter()
            .map(|agent| wiring::status_with(agent, settings.proxy_port, None))
            .collect(),
    }
}

/// 校验拟设为默认来源的连接当前已在模型池中对外服务且拥有有效 slug。
pub fn validate_default_source(conn: &Connection, connection_id: &str) -> Result<(), String> {
    let serving: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT name, slug FROM connections WHERE id = ?1 AND serve_enabled = 1",
            [connection_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    match serving {
        None => Err("该来源不在模型池中：请先在「管理来源」里让它加入，再设为默认来源".into()),
        Some((name, slug)) if slug.as_deref().unwrap_or("").is_empty() => {
            Err(format!("来源「{name}」还没有 id，无法作为默认来源"))
        }
        Some(_) => Ok(()),
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn wired_tools_with_a_stopped_gateway_are_flagged_unreachable() {
        let status = crate::gateway::wiring::WiringStatus {
            agent: "claude-code".into(), wired: true, is_relay_wired: true, config_path: None, notice: None, reason: None,
            state: Some("wired".into()), drift: None, codex_mode: None, current_model: None, current_resolved: None,
            ..Default::default()
        };
        let mut settings = crate::settings::Settings::default();
        settings.proxy_enabled = false;
        let flagged = super::unreachable_when_stopped(&settings, status.clone());
        assert_eq!(flagged.drift.as_deref(), Some("unreachable"));
        let unwired = crate::gateway::wiring::WiringStatus { wired: false, is_relay_wired: false, ..status.clone() };
        assert_eq!(super::unreachable_when_stopped(&settings, unwired.clone()), unwired, "没接线的不标");
        let direct = crate::gateway::wiring::WiringStatus {
            wired: true,
            is_relay_wired: false,
            is_direct_wired: true,
            wiring_mode: Some("direct".into()),
            ..status
        };
        assert_eq!(super::unreachable_when_stopped(&settings, direct.clone()), direct, "直连模式不受网关停机影响");
    }

    #[test]
    fn enrich_direct_status_flags_credential_outdated_when_secret_changes_or_paused() {
        let (conn, dir) = memory();
        conn.execute(
            "INSERT INTO connections (id, platform, kind, name, label, secret, masked, base_url, status, created_ms)
             VALUES ('c1', 'claude', 'api', 'Renamed', 'Renamed', 'sk-new', 'sk-****new', NULL, 'connected', 100)",
            [],
        )
        .unwrap();
        let applied = crate::gateway::wiring_store::Applied {
            base: String::new(),
            token: None,
            wiring_mode: Some(crate::gateway::wiring_store::WiringMode::Direct),
            connection_id: Some("c1".into()),
            connection_name: Some("OldName".into()),
            direct_kind: Some("api".into()),
            token_hash: Some(crate::gateway::wiring_store::token_fingerprint("sk-old")),
            ..Default::default()
        };
        crate::gateway::wiring_store::mark_pending(&conn, "claude-code", "inst1", "direct", None, &applied, None).unwrap();
        crate::gateway::wiring_store::mark_wired(&conn, "claude-code", 200).unwrap();
        let rec = crate::gateway::wiring_store::load(&conn, "claude-code").unwrap();
        let base_st = crate::gateway::wiring::WiringStatus {
            agent: "claude-code".into(),
            wired: true,
            is_direct_wired: true,
            wiring_mode: Some("direct".into()),
            direct_connection_id: Some("c1".into()),
            direct_connection_name: Some("OldName".into()),
            direct_kind: Some("api".into()),
            ..Default::default()
        };
        let enriched = super::enrich_direct_status(&conn, base_st, Some(&rec));
        assert_eq!(enriched.direct_connection_name.as_deref(), Some("Renamed"));
        assert_eq!(enriched.drift.as_deref(), Some("credential_outdated"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn expected_direct_base_unifies_with_normalize_direct_base_for_5_tools() {
        let five_tools = ["openclaw", "kimi", "pi", "dsh", "qwen"];
        for agent in ["openclaw", "kimi", "pi", "dsh"] {
            for base in [None, Some("https://api.anthropic.com")] {
                let norm = crate::connections::normalized_base("claude", "api", base.map(str::to_string));
                let eff = crate::connections::auth_protocol("claude", None);
                let direct = crate::agents::wiring::direct_extra::normalize_direct_base(eff, "claude", norm.as_deref())
                    .unwrap_or_default();
                let actual = super::expected_direct_base(agent, "claude", "api", None, base);
                assert_eq!(actual, "https://api.anthropic.com", "{agent} claude base={base:?}");
                assert_eq!(actual, direct);
            }
        }
        for agent in five_tools {
            for base in [None, Some("https://api.openai.com/v1")] {
                let norm = crate::connections::normalized_base("codex", "api", base.map(str::to_string));
                let eff = crate::connections::auth_protocol("codex", None);
                let direct = crate::agents::wiring::direct_extra::normalize_direct_base(eff, "codex", norm.as_deref())
                    .unwrap_or_default();
                let actual = super::expected_direct_base(agent, "codex", "api", None, base);
                assert_eq!(actual, "https://api.openai.com/v1", "{agent} codex base={base:?}");
                assert_eq!(actual, direct);
            }
            let root_actual = super::expected_direct_base(
                agent,
                "custom",
                "api",
                Some("openai"),
                Some("https://api.example.com"),
            );
            assert_eq!(root_actual, "https://api.example.com/v1", "{agent} openai root /v1");
            let ver_actual = super::expected_direct_base(
                agent,
                "custom",
                "api",
                Some("openai"),
                Some("https://ark.cn-beijing.volces.com/api/v3"),
            );
            assert_eq!(
                ver_actual, "https://ark.cn-beijing.volces.com/api/v3",
                "{agent} preserves existing version path"
            );
        }
        for agent in ["openclaw", "pi"] {
            let gem_default = super::expected_direct_base(agent, "gemini", "api", Some("gemini"), None);
            assert_eq!(gem_default, "https://generativelanguage.googleapis.com", "{agent} gemini protocol default");
        }
        for agent in five_tools {
            let gem_v1beta_openai = super::expected_direct_base(
                agent,
                "gemini",
                "api",
                None,
                Some("https://generativelanguage.googleapis.com/v1beta/openai"),
            );
            let direct = crate::agents::wiring::direct_extra::normalize_direct_base(
                "openai",
                "gemini",
                Some("https://generativelanguage.googleapis.com/v1beta/openai"),
            )
            .unwrap_or_default();
            assert_eq!(gem_v1beta_openai, "https://generativelanguage.googleapis.com/v1beta/openai");
            assert_eq!(gem_v1beta_openai, direct);

            let gem_empty = super::expected_direct_base(agent, "gemini", "api", None, None);
            let direct_empty = crate::agents::wiring::direct_extra::normalize_direct_base("openai", "gemini", None)
                .unwrap_or_default();
            assert_eq!(gem_empty, "");
            assert_eq!(gem_empty, direct_empty);
        }
        assert_eq!(super::expected_direct_base("claude-code", "claude", "api", None, None), "");
        assert_eq!(super::expected_direct_base("codex", "codex", "api", None, None), "");
    }

    #[test]
    fn direct_wiring_status_has_no_drift_for_5_tools() {
        const ROOT: &str = "JOLU_STATUS_DIRECT_5_ROOT";
        let root = match std::env::var_os(ROOT) {
            Some(v) => std::path::PathBuf::from(v),
            None => {
                let root = std::env::temp_dir().join(format!(
                    "jolu-status-direct-5-{}-{}",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_nanos()
                ));
                let test_name = format!(
                    "{}::direct_wiring_status_has_no_drift_for_5_tools",
                    module_path!().trim_start_matches("jolu_lib::")
                );
                let output = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", &test_name, "--nocapture"])
                    .env(ROOT, &root)
                    .env("USERPROFILE", &root)
                    .env("HOME", &root)
                    .env("KIMI_CODE_HOME", root.join("kimi-code"))
                    .env("PI_CODING_AGENT_DIR", root.join("pi-agent"))
                    .env("DSH_HOME", root.join("dsh-home"))
                    .env("QWEN_HOME", root.join("qwen-home"))
                    .env("OPENCLAW_STATE_DIR", root.join("openclaw-state"))
                    .env_remove("OPENCLAW_CONFIG_PATH")
                    .output()
                    .unwrap();
                let _ = std::fs::remove_dir_all(&root);
                assert!(
                    output.status.success(),
                    "5 家直连状态漂移测试失败：\n{}\n{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
                return;
            }
        };

        std::fs::create_dir_all(&root).unwrap();
        let conn = crate::db::open(&root.join("jolu.db")).unwrap();
        for (id, platform, name, secret, base_url, protocol, model) in [
            ("c-claude-off", "claude", "Claude Official", "sk-ant-off", None, None, "claude-sonnet-4-6"),
            ("c-codex-off", "codex", "Codex Official", "sk-oai-off", None, None, "gpt-5.2"),
            ("c-gem-off", "gemini", "Gemini Official", "AIza-off", None, Some("gemini"), "gemini-2.5-pro"),
            ("c-oai-root", "custom", "Custom OAI Root", "sk-oai-root", Some("https://api.example.com"), Some("openai"), "gpt-5-mini"),
        ] {
            conn.execute(
                "INSERT INTO connections (id, platform, kind, name, label, secret, masked, base_url, model, protocol, status, created_ms)
                 VALUES (?1, ?2, 'api', ?3, ?3, ?4, 'sk-****', ?5, ?6, ?7, 'connected', 1000)",
                rusqlite::params![id, platform, name, secret, base_url, model, protocol],
            )
            .unwrap();
        }

        let cases = [
            ("kimi", "c-claude-off"),
            ("kimi", "c-oai-root"),
            ("pi", "c-gem-off"),
            ("pi", "c-oai-root"),
            ("dsh", "c-codex-off"),
            ("dsh", "c-oai-root"),
            ("qwen", "c-codex-off"),
            ("qwen", "c-oai-root"),
            ("openclaw", "c-gem-off"),
            ("openclaw", "c-oai-root"),
        ];

        for (agent, cid) in cases {
            let plan = crate::agents::wiring::direct::plan_wire_direct(
                &conn,
                agent,
                cid,
                None,
                None,
                None,
                None,
                None,
                None,
                &|_| None,
                false,
            )
            .unwrap();
            crate::agents::wiring::files::write_group_expected(&plan.files).unwrap();
            let enc_snap = plan
                .snapshot
                .as_ref()
                .map(|v| crate::agents::wiring::files::encrypt_snapshot_value(v).unwrap().to_string());
            crate::gateway::wiring_store::mark_pending(
                &conn,
                agent,
                "inst-1",
                "direct",
                enc_snap.as_deref(),
                &plan.applied,
                None,
            )
            .unwrap();
            crate::gateway::wiring_store::mark_wired(&conn, agent, 1000).unwrap();

            let snap = status(&Settings::default(), &conn);
            let st = snap
                .wiring
                .iter()
                .find(|w| w.agent == agent)
                .unwrap_or_else(|| panic!("缺少 {agent}"));
            assert!(st.wired, "{agent} ({cid}) should be wired: reason={:?}", st.reason);
            assert!(st.is_direct_wired, "{agent} ({cid}) should be direct wired");
            assert_eq!(
                st.drift, None,
                "{agent} ({cid}) should have no drift, got {:?} ({:?})",
                st.drift, st.reason
            );
        }
    }
    use super::*;
    use crate::settings::Settings;

    fn memory() -> (Connection, std::path::PathBuf) {
        // `db::open` 负责建表与迁移；用临时文件而不是内存库，保证与真实启动同一套 schema
        let path = std::env::temp_dir().join(format!(
            "jolu-status-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        (crate::db::open(&path).unwrap(), path)
    }

    #[test]
    fn status_carries_settings_values_verbatim() {
        let (conn, path) = memory();
        let mut settings = Settings::default();
        settings.proxy_mode = "relay".into();
        settings.proxy_enabled = true;
        settings.proxy_port = 12731;
        settings.gateway_circuit_threshold = 7;
        settings.gateway_auto_escape = false;
        settings.gateway_default_connection = Some("conn-1".into());

        let status = status(&settings, &conn);
        assert_eq!(status.mode, "relay");
        assert!(status.enabled);
        assert_eq!(status.port, 12731);
        assert_eq!(status.circuit_threshold, 7);
        assert!(!status.auto_escape);
        assert_eq!(status.default_connection.as_deref(), Some("conn-1"));
        drop(conn);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn wiring_covers_every_agent_once() {
        let (conn, path) = memory();
        let status = status(&Settings::default(), &conn);
        assert_eq!(
            status.wiring.len(),
            crate::gateway::wiring::agents().len(),
            "每个 agent 一条，不重不漏"
        );
        let agents: Vec<&str> = status.wiring.iter().map(|w| w.agent.as_str()).collect();
        for agent in crate::gateway::wiring::agents() {
            assert!(agents.contains(&agent), "缺少 {agent}");
        }
        drop(conn);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn status_is_read_only_and_repeatable() {
        let (conn, path) = memory();
        let settings = Settings::default();
        let first = status(&settings, &conn);
        let second = status(&settings, &conn);
        // 两次快照一致：这个函数不该改任何状态
        assert_eq!(first.wiring.len(), second.wiring.len());
        assert_eq!(
            first.wiring.iter().map(|w| w.wired).collect::<Vec<_>>(),
            second.wiring.iter().map(|w| w.wired).collect::<Vec<_>>()
        );
        drop(conn);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn unreachable_when_stopped_with_flags_direct_bridge_when_inactive() {
        let mut st = crate::gateway::wiring::status_with("claude-code", 18080, None);
        st.wired = true;
        st.is_direct_wired = true;
        st.is_direct_bridge = true;
        st.direct_transport = Some("bridge".into());

        let down = super::unreachable_when_stopped_with(&Settings::default(), false, st.clone());
        assert_eq!(down.drift.as_deref(), Some("unreachable"));
        assert!(down.reason.as_deref().unwrap_or("").contains("单连接本地桥接"));

        let up = super::unreachable_when_stopped_with(&Settings::default(), true, st);
        assert!(up.drift.is_none());
    }

    #[test]
    fn enrich_direct_status_accepts_direct_bridge_without_matching_upstream_secret() {
        let (conn, path) = memory();
        conn.execute(
            "INSERT INTO connections (id, name, platform, kind, protocol, supported_protocols_json, secret, base_url, status, created_ms)
             VALUES ('c1', 'OpenAI Bridge', 'custom', 'api', 'openai', '[\"openai\"]', 'sk-real-upstream', 'https://api.example.com/v1', 'connected', 1)",
            [],
        )
        .unwrap();
        let applied = crate::gateway::wiring_store::Applied {
            base: "http://127.0.0.1:18080/direct/claude-code".into(),
            token: Some("jolu-bridge-claude-code-0123456789abcdef".into()),
            token_hash: Some(crate::gateway::wiring_store::token_fingerprint("jolu-bridge-claude-code-0123456789abcdef")),
            wiring_mode: Some(crate::gateway::wiring_store::WiringMode::DirectBridge),
            connection_id: Some("c1".into()),
            connection_name: Some("OpenAI Bridge".into()),
            direct_kind: Some("api".into()),
            direct_upstream_protocol: Some("openai".into()),
            direct_caller_protocol: Some("anthropic".into()),
            direct_base_url: Some("https://api.example.com/v1".into()),
            ..Default::default()
        };
        crate::gateway::wiring_store::mark_pending(&conn, "claude-code", "inst", "direct", None, &applied, None).unwrap();
        crate::gateway::wiring_store::mark_wired(&conn, "claude-code", 2).unwrap();
        let record = crate::gateway::wiring_store::load(&conn, "claude-code").unwrap();

        let mut base_status = crate::gateway::wiring::status_with("claude-code", 18080, None);
        base_status.wired = true;
        base_status.is_direct_wired = true;
        base_status.is_direct_bridge = true;
        base_status.direct_transport = Some("bridge".into());
        let enriched = super::enrich_direct_status(&conn, base_status, Some(&record));
        assert!(enriched.drift.is_none(), "DirectBridge 不应用桥接 token_hash 比对上游明文 secret：{:?}", enriched.reason);
        assert_eq!(enriched.direct_connection_name.as_deref(), Some("OpenAI Bridge"));

        let bridge_agents = crate::proxy::bridge_host::active_bridge_agents(&conn);
        assert_eq!(bridge_agents, vec!["claude-code".to_string()]);

        // 修改连接的 base_url 但未同步（sync_direct = false）：DirectBridge 必须检出 credential_outdated
        conn.execute(
            "UPDATE connections SET base_url = 'https://changed.example.com/v1' WHERE id = 'c1'",
            [],
        )
        .unwrap();
        let mut drifted_base = crate::gateway::wiring::status_with("claude-code", 18080, None);
        drifted_base.wired = true;
        drifted_base.is_direct_wired = true;
        drifted_base.is_direct_bridge = true;
        let drifted = super::enrich_direct_status(&conn, drifted_base, Some(&record));
        assert_eq!(drifted.drift.as_deref(), Some("credential_outdated"));

        drop(conn);
        let _ = std::fs::remove_file(path);
    }
}
