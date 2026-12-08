#![allow(unused_imports)]
use std::collections::BTreeMap;

use super::config::{is_local_or_lan_url, MaskConfig, Policy, PrivacyConfigInput};
use super::response::prepare_request;
use super::restore::{restore_body_bytes, SseRestorer};
use super::*;
use crate::settings::PrivacyCustomRule;

#[cfg(test)]
mod tests {
    use super::*;

    fn first_placeholder(text: &str) -> String {
        let at = text.find("{{").expect("应有占位符");
        let close = text[at..].find("}}").unwrap() + at + 2;
        text[at..close].to_string()
    }

    fn body_of(text: &str) -> Vec<u8> {
        format!(r#"{{"content":{}}}"#, serde_json::to_string(text).unwrap()).into_bytes()
    }

    fn mask_string_cfg(masker: &Masker, text: &str, cfg: &MaskConfig) -> String {
        let body = body_of(text);
        let (Some(masked), _) = masker.mask_body_with_config(&body, cfg).unwrap() else {
            panic!("应命中：{text}");
        };
        let value: serde_json::Value = serde_json::from_slice(&masked).unwrap();
        value["content"].as_str().unwrap().to_string()
    }

    fn mask_string(masker: &Masker, text: &str) -> String {
        let cfg = MaskConfig { secrets: true, personal: true, ..MaskConfig::default() };
        mask_string_cfg(masker, text, &cfg)
    }

    #[test]
    fn prefixed_keys_and_relay_keys_are_masked_and_slugs_ignored() {
        let masker = Masker::with_key([7u8; 32]);
        for secret in [
            "sk-ant-api03-ABCDEFGHIJKLMNOPQRST",
            "ghp_ABCDEFGHIJKLMNOPQRSTUV",
            "AKIAABCDEFGHIJKLMNOP",
            "ya29.a0AfH6SMBxLongToken123",
            "xai-ABCDEFGHIJKLMNOPQRST1234",
            "pypi-ABCDEFGHIJKLMNOPQRST1234",
            "oc_sk_AbCdEfGhIjKlMnOpQr",
        ] {
            let masked = mask_string(&masker, &format!("key {secret} end"));
            assert!(!masked.contains(secret), "{secret} 不能原样出现：{masked}");
            let ph = first_placeholder(&masked);
            assert!(ph.starts_with("{{API_KEY_") && ph.ends_with("}}"), "{ph}");
            // 同一原值跨调用占位符稳定
            let again = mask_string(&masker, &format!("另一个 {secret}"));
            assert!(again.contains(&ph), "占位符必须稳定：{ph} vs {again}");
            assert_eq!(masker.unmark_text(&masked), format!("key {secret} end"));
        }
        // 文章 slug 不误杀
        let slug = body_of("news sk-hynix-third-quarter-profit report");
        assert!(masker.mask_body(&slug).unwrap().is_none(), "文章 slug 不应误杀");
        // 短前缀不算 Key
        let plain = body_of("普通 sk-短 文本");
        assert!(masker.mask_body(&plain).unwrap().is_none());
    }

    #[test]
    fn jwt_url_password_cjk_secret_and_pem_are_masked() {
        let masker = Masker::with_key([9u8; 32]);
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";
        let m_jwt = mask_string(&masker, &format!("jwt {jwt}"));
        assert!(m_jwt.contains("{{TOKEN_") && !m_jwt.contains("eyJhbG"));
        assert_eq!(masker.unmark_text(&m_jwt), format!("jwt {jwt}"));

        let url = "postgres://admin:S3cr3tPass!@db.internal:5432/app";
        let m_url = mask_string(&masker, url);
        assert!(m_url.contains("{{PASSWORD_") && !m_url.contains("S3cr3tPass!"));
        assert_eq!(masker.unmark_text(&m_url), url);

        let cjk = "测试密码：MyP@ss9988 请妥善保管，apikey 为 AbCdEf12345678";
        let m_cjk = mask_string(&masker, cjk);
        assert!(!m_cjk.contains("MyP@ss9988") && !m_cjk.contains("AbCdEf12345678"));
        assert_eq!(masker.unmark_text(&m_cjk), cjk);

        let pem = "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA1x\nab/cd==\n-----END RSA PRIVATE KEY-----";
        let m_pem = mask_string(&masker, pem);
        assert!(m_pem.starts_with("-----BEGIN RSA PRIVATE KEY-----"));
        assert!(m_pem.ends_with("-----END RSA PRIVATE KEY-----"));
        assert!(m_pem.contains("{{PRIVATE_KEY_"));
        assert_eq!(masker.unmark_text(&m_pem), pem);
    }

    #[test]
    fn json_semantic_protection_keeps_protocol_ids_defs_and_signed_thinking() {
        let masker = Masker::with_key([11u8; 32]);
        let secret = "sk-ant-api03-ABCDEFGHIJKLMNOPQRST";
        let req = serde_json::json!({
            "model": "claude/claude-sonnet-4-5",
            "prompt_cache_key": "user@example.com",
            "tools": [
                {
                    "name": "sk-ant-api03-ABCDEFGHIJKLMNOPQRST",
                    "description": "联系 ops@acme.cn 获取权限",
                    "input_schema": {
                        "type": "object",
                        "properties": {
                            "email": {"type": "string", "description": "填写 admin@acme.cn"}
                        }
                    }
                }
            ],
            "messages": [
                {
                    "role": "assistant",
                    "content": [
                        {
                            "type": "thinking",
                            "signature": "sig_must_not_change_sk-ant-api03-ABCDEFGHIJKLMNOPQRST",
                            "thinking": format!("我记下了 {secret} 和手机号 13800138000")
                        },
                        {
                            "type": "tool_use",
                            "id": "call_4111111111111111",
                            "name": "write_env",
                            "input": {
                                "name": "alice@acme.cn",
                                "api_key": secret
                            }
                        }
                    ]
                },
                {
                    "role": "user",
                    "content": [
                        {"type": "text", "text": format!("真实密钥 {secret}")},
                        {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "data:image/png;base64,sk-ant-api03-ABCDEFGHIJKLMNOPQRST"}}
                    ]
                }
            ]
        });
        let cfg = MaskConfig { secrets: true, personal: true, ..MaskConfig::default() };
        let (masked, report) = masker
            .mask_body_with_config(req.to_string().as_bytes(), &cfg)
            .unwrap();
        let val: serde_json::Value = serde_json::from_slice(&masked.unwrap()).unwrap();
        assert!(report.masked >= 4);

        // 1. 协议字段保持原样
        assert_eq!(val["model"], "claude/claude-sonnet-4-5");
        assert_eq!(val["prompt_cache_key"], "user@example.com");
        assert_eq!(val["messages"][0]["content"][1]["id"], "call_4111111111111111");
        assert_eq!(
            val["messages"][1]["content"][1]["source"]["data"],
            "data:image/png;base64,sk-ant-api03-ABCDEFGHIJKLMNOPQRST"
        );

        // 2. tools 定义区仅脱敏 description，工具名保留
        assert_eq!(val["tools"][0]["name"], secret);
        assert!(!val["tools"][0]["description"].as_str().unwrap().contains("ops@acme.cn"));
        assert!(!val["tools"][0]["input_schema"]["properties"]["email"]["description"]
            .as_str()
            .unwrap()
            .contains("admin@acme.cn"));

        // 3. tool_use.input 解除键名豁免，name 字段里的邮箱也会被脱敏
        assert!(!val["messages"][0]["content"][1]["input"]["name"]
            .as_str()
            .unwrap()
            .contains("alice@acme.cn"));
        assert!(!val["messages"][0]["content"][1]["input"]["api_key"]
            .as_str()
            .unwrap()
            .contains("ABCDEFGHIJKLMNOPQRST"));

        // 4. 带签名 thinking 块：signature 绝对不动；本轮已脱敏的密钥回填为占位符，但未在别处脱敏的手机号不动
        assert_eq!(
            val["messages"][0]["content"][0]["signature"],
            "sig_must_not_change_sk-ant-api03-ABCDEFGHIJKLMNOPQRST"
        );
        let thinking = val["messages"][0]["content"][0]["thinking"].as_str().unwrap();
        assert!(!thinking.contains("ABCDEFGHIJKLMNOPQRST"), "thinking 中已脱敏密钥应同步替换：{thinking}");
        assert!(thinking.contains("13800138000"), "thinking 中新个人数据不应触发规则破坏签名：{thinking}");
    }

    #[test]
    fn nested_json_arguments_escape_safety_and_double_escape_restore() {
        let masker = Masker::with_key([13u8; 32]);
        let cfg = MaskConfig { secrets: true, personal: true, ..MaskConfig::default() };

        // \n@mcp.tool 在 arguments 嵌套 JSON 字符串中不应误报邮箱并切坏 \n
        let safe_req = serde_json::json!({
            "messages": [{
                "role": "assistant",
                "tool_calls": [{
                    "id": "call_1",
                    "type": "function",
                    "function": {
                        "name": "run",
                        "arguments": "{\"note\":\"line1\\n@mcp.tool\"}"
                    }
                }]
            }]
        });
        assert!(
            masker
                .mask_body_with_config(safe_req.to_string().as_bytes(), &cfg)
                .unwrap()
                .0
                .is_none(),
            "\\n@mcp.tool 不应误报为邮箱"
        );

        // 原值包含引号与换行（如多行 PEM 私钥）在 arguments 中往返后外层和内层 JSON 均合法
        let pem = "-----BEGIN RSA PRIVATE KEY-----\nMIIE\"quote\\slash\n-----END RSA PRIVATE KEY-----";
        let inner = serde_json::json!({ "pem": pem }).to_string();
        let req = serde_json::json!({
            "messages": [{
                "role": "assistant",
                "tool_calls": [{
                    "id": "call_2",
                    "type": "function",
                    "function": { "name": "save", "arguments": inner }
                }]
            }]
        });
        let (masked, _) = masker
            .mask_body_with_config(req.to_string().as_bytes(), &cfg)
            .unwrap();
        let masked_bytes = masked.expect("PEM 应被脱敏");
        let masked_val: serde_json::Value = serde_json::from_slice(&masked_bytes).unwrap();
        let masked_args = masked_val["messages"][0]["tool_calls"][0]["function"]["arguments"]
            .as_str()
            .unwrap();
        // 脱敏后的内层 arguments 也必须是合法 JSON！
        let parsed_masked_inner: serde_json::Value =
            serde_json::from_str(masked_args).expect("脱敏后的 arguments 仍是合法 JSON");
        assert!(parsed_masked_inner["pem"].as_str().unwrap().contains("{{PRIVATE_KEY_"));

        // 响应侧把嵌套 arguments 还原回真值（双层转义不破坏 JSON）
        let resp = serde_json::json!({
            "choices": [{
                "message": {
                    "tool_calls": [{
                        "function": { "name": "save", "arguments": masked_args }
                    }]
                }
            }]
        });
        let (restored_bytes, restored_n) = restore_body_bytes(&masker.store, resp.to_string().as_bytes());
        assert_eq!(restored_n, 1);
        let restored_val: serde_json::Value =
            serde_json::from_slice(&restored_bytes).expect("还原后的外层响应是合法 JSON");
        let restored_args = restored_val["choices"][0]["message"]["tool_calls"][0]["function"]["arguments"]
            .as_str()
            .unwrap();
        let parsed_restored_inner: serde_json::Value =
            serde_json::from_str(restored_args).expect("还原后的内层 arguments 是合法 JSON");
        assert_eq!(parsed_restored_inner["pem"].as_str().unwrap(), pem);
    }

    #[test]
    fn shape_preserving_mode_and_tolerant_restore() {
        let masker = Masker::with_key([17u8; 32]);
        let cfg = MaskConfig { secrets: true, shape: true, personal: true, ..MaskConfig::default() };
        let key = "sk-proj-8fK2mQx7Lp4Rt9Vw3Yz6Ab1Cd";
        let email = "li.wei@acme-corp.cn";
        let masked = mask_string_cfg(&masker, &format!("k={key} mail={email}"), &cfg);

        // 密钥保形：仍以 sk-proj- 开头、等长、不是原值
        assert!(!masked.contains(key));
        let fake_key = masked.split_whitespace().next().unwrap().strip_prefix("k=").unwrap();
        assert!(fake_key.starts_with("sk-proj-"), "应保留前缀：{fake_key}");
        assert_eq!(fake_key.len(), key.len(), "应保持等长：{fake_key}");

        // 邮箱不做保形，使用标准占位符
        let email_ph = first_placeholder(&masked);
        assert!(email_ph.starts_with("{{EMAIL_"));

        // 原样还原
        assert_eq!(masker.unmark_text(&masked), format!("k={key} mail={email}"));

        // 容忍模型改写占位符（空格、大小写、单括号、裸体）
        let inner = &email_ph[2..email_ph.len() - 2];
        for variant in [
            format!("{{{{ {} }}}}", inner.to_lowercase()),
            format!("{{{inner}}}"),
            format!("{{{{{inner}}}"),
            inner.to_string(),
        ] {
            assert_eq!(
                masker.unmark_text(&format!("回复 {variant} 收到")),
                format!("回复 {email} 收到"),
                "应容忍改写变体：{variant}"
            );
        }
    }

    #[test]
    fn custom_words_date_variants_and_custom_rules() {
        let masker = Masker::with_key([23u8; 32]);
        let input = PrivacyConfigInput {
            secrets: true,
            personal: false,
            words: vec!["Nightjar".into(), "1990-05-12".into()],
            words_any_case: true,
            words_whole: true,
            rules: vec![
                PrivacyCustomRule { kind: "INTERNAL_KEY".into(), prefix: "jolu_live_".into(), regex: String::new() },
                PrivacyCustomRule { kind: "TICKET".into(), prefix: String::new(), regex: r"PROJ-(\d{5})".into() },
            ],
            ..PrivacyConfigInput::default()
        };
        let (cfg, _) = MaskConfig::from_input(&input).unwrap();

        let text = "用NIGHTJAR部署，MyNightjar不遮，日期 1990年5月12日 和 May 12, 1990 遮掉，版本 1990.5.12.1 保留，密钥 jolu_live_abcdefgh1234，单号 PROJ-98765";
        let masked = mask_string_cfg(&masker, text, &cfg);
        assert!(!masked.contains("NIGHTJAR"), "中文紧邻整词应命中：{masked}");
        assert!(masked.contains("MyNightjar"), "整词模式不应切中 MyNightjar：{masked}");
        assert!(!masked.contains("1990年5月12日") && !masked.contains("May 12, 1990"), "日期变体应命中：{masked}");
        assert!(masked.contains("1990.5.12.1"), "版本号不应误杀：{masked}");
        assert!(masked.contains("{{INTERNAL_KEY_") && !masked.contains("jolu_live_abcdefgh1234"));
        assert!(masked.contains("PROJ-{{TICKET_") && !masked.contains("98765"), "正则捕获组 1 仅遮组内：{masked}");
        assert_eq!(masker.unmark_text(&masked), text);
    }

    #[test]
    fn personal_10_categories_and_toggle_controls() {
        let masker = Masker::with_key([29u8; 32]);
        // 默认个人数据开启：手机号 / SSN / IBAN / 生日 / MAC / 序列号命中；家目录 / 公网 IP / 桶 默认关闭
        let default_personal = MaskConfig { secrets: false, personal: true, ..MaskConfig::default() };
        let sample = "手机 13800138000，SSN 123-45-6780，IBAN DE89370400440532013000，生日 1995-08-20，MAC aa:bb:cc:dd:ee:01，序列号 SN123456，家 /Users/alice/app，IP 203.0.114.9，桶 s3://corp-prod-data/a";
        let masked = mask_string_cfg(&masker, sample, &default_personal);
        assert!(masked.contains("{{PHONE_"));
        assert!(masked.contains("{{SSN_"));
        assert!(masked.contains("{{IBAN_"));
        assert!(masked.contains("{{BIRTHDAY_"));
        assert!(masked.contains("{{MAC_"));
        assert!(masked.contains("{{SERIAL_"));
        // 默认关闭的 4 项原样保留
        assert!(masked.contains("/Users/alice/app"));
        assert!(masked.contains("203.0.114.9"));
        assert!(masked.contains("corp-prod-data"));

        // 显式开启 home / ip / bucket，同时关闭 ssn
        let mut kinds = BTreeMap::new();
        kinds.insert("home".into(), true);
        kinds.insert("ip".into(), true);
        kinds.insert("bucket".into(), true);
        kinds.insert("ssn".into(), false);
        let custom_personal = MaskConfig { secrets: false, personal: true, kinds, ..MaskConfig::default() };
        let masked2 = mask_string_cfg(&masker, sample, &custom_personal);
        assert!(masked2.contains("123-45-6780"), "显式关闭 ssn 后应放行");
        assert!(masked2.contains("{{USERNAME_"));
        assert!(masked2.contains("{{IP_"));
        assert!(masked2.contains("{{BUCKET_"));
        // 私网 IP 与公共 DNS 永远不遮
        let private = body_of("ip 192.168.1.10 and 127.0.0.1 and 8.8.8.8 and version 12.34.56.78");
        assert!(masker.mask_body_with_config(&private, &custom_personal).unwrap().0.is_none());
    }

    #[test]
    fn prompt_cache_freeze_prevents_retroactive_known_rewrite() {
        let masker = Masker::with_key([31u8; 32]);
        let cfg = MaskConfig { secrets: true, personal: false, ..MaskConfig::default() };
        let secret = "Z9x8C7v6B5n4M3k2";

        // 第 1 轮：早期 system 文本里只有裸串（当时还不是已知密钥），未命中
        let turn1 = serde_json::json!({
            "system": format!("参考标识 {secret}"),
            "messages": [{"role": "user", "content": "hello"}]
        });
        assert!(masker.mask_body_with_config(turn1.to_string().as_bytes(), &cfg).unwrap().0.is_none());

        // 第 2 轮：新消息里以 token=... 形式引入了这个密钥，被学进 known 表；
        // 但旧 system 文本在 sent_known 中已冻结为「无 known 命中」，绝不回溯改写以保住 Prompt Cache，
        // 而新消息里无前缀的裸串会被 known 正常找回！
        let turn2 = serde_json::json!({
            "system": format!("参考标识 {secret}"),
            "messages": [
                {"role": "user", "content": format!("token={secret}")},
                {"role": "user", "content": format!("再次提到裸值 {secret}")}
            ]
        });
        let (masked2, _) = masker
            .mask_body_with_config(turn2.to_string().as_bytes(), &cfg)
            .unwrap();
        let val2: serde_json::Value = serde_json::from_slice(&masked2.unwrap()).unwrap();
        assert_eq!(val2["system"], format!("参考标识 {secret}"), "历史文本必须冻结以保住 Prompt Cache");
        assert!(!val2["messages"][0]["content"].as_str().unwrap().contains(secret));
        assert!(!val2["messages"][1]["content"].as_str().unwrap().contains(secret), "新文本中的裸密钥应由 known 层找回");
    }

    #[test]
    fn sse_restorer_handles_split_across_events_and_keepalive_passthrough() {
        let masker = Masker::with_key([37u8; 32]);
        let secret = "abcdefgh12345";
        let masked_body = mask_string(&masker, &format!("token={secret}"));
        let ph = first_placeholder(&masked_body);
        let mid = ph.len() / 2;
        let (p1, p2) = ph.split_at(mid);

        let mut restorer = SseRestorer::new(&masker.store);
        // keepalive 注释行应立即透传，不受阻塞
        let ka = restorer.feed(b": keepalive\n");
        assert_eq!(ka, b": keepalive\n");

        // 占位符被跨两个 SSE delta 事件切开
        let ev1 = format!("event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"拿到 {p1}\"}}}}\n\n");
        let ev2 = format!("event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"{p2} 完成\"}}}}\n\n");
        let out1 = restorer.feed(ev1.as_bytes());
        assert!(out1.is_empty(), "尾部疑似未完占位符应暂存等下一事件");
        // 中途插一条 keepalive 注释仍应立即透传且不破坏 pending
        assert_eq!(restorer.feed(b": keepalive\n"), b": keepalive\n");

        let mut out2 = restorer.feed(ev2.as_bytes());
        out2.extend(restorer.finish());
        let text = String::from_utf8(out2).unwrap();
        assert!(text.contains(secret), "跨事件拼回并还原真值：{text}");
        assert!(!text.contains(&ph));
        assert_eq!(restorer.restored_count(), 1);
    }

    #[test]
    fn stream_unmarker_restores_placeholders_split_at_every_offset() {
        let masker = Masker::with_key([41u8; 32]);
        let secret = "abcdefgh12345";
        let (masked, _) = masker
            .mask_body(format!(r#"{{"messages":[{{"content":"token={secret}"}}]}}"#).as_bytes())
            .unwrap()
            .unwrap();
        let ph = first_placeholder(&String::from_utf8(masked.to_vec()).unwrap());
        let full = format!(
            "event: content_block_delta\r\ndata: {{\"delta\":{{\"text\":\"拿到 {ph} 完成\"}}}}\r\n\r\ndata: [DONE]\r\n\r\n"
        );
        let expect = full.replace(&ph, secret);
        let bytes = full.as_bytes();
        for split in 0..=bytes.len() {
            let mut unmarker = StreamUnmarker::new(&masker);
            let mut out = unmarker.feed(&bytes[..split]);
            out.extend(unmarker.feed(&bytes[split..]));
            out.extend(unmarker.finish());
            assert_eq!(String::from_utf8_lossy(&out), expect, "在第 {split} 字节切分");
        }
    }

    #[test]
    fn preview_is_side_effect_free_and_uses_demo_mode_when_off() {
        let _guard = test_support::GATE.lock().unwrap();
        set_enabled(false);
        clear_records();
        let before_count = MASKER.hit_count();
        let res = preview_text("key sk-ant-api03-ZZYYXXWWVVUUTTSSRRQQ mail test@acme.cn", None).unwrap();
        assert!(res.demo_mode, "关闭状态应自动按演示模式预览");
        assert_eq!(res.masked, 2);
        assert!(!res.masked_text.contains("ZZYYXXWWVVUUTTSSRRQQ"));
        assert_eq!(MASKER.hit_count(), before_count, "预览绝不能污染进程映射表");
        assert!(records().is_empty(), "预览绝不能写脱敏记录");
    }

    #[test]
    fn local_or_lan_url_check_matches_only_local_and_private_hosts() {
        for ok in [
            "http://localhost:11434/v1",
            "http://127.0.0.1:1234/v1",
            "http://[::1]:11434/v1",
            "http://192.168.1.50:8000/v1",
            "http://10.0.0.5:8080/v1",
            "http://172.16.0.9:8080/v1",
            "http://mac-studio.local:11434/v1",
        ] {
            assert!(is_local_or_lan_url(ok), "应判定为本地/局域网：{ok}");
        }
        for no in [
            "",
            "https://api.openai.com/v1",
            "https://api.anthropic.com",
            "https://8.8.8.8/v1",
            "http://172.32.0.1/v1",
        ] {
            assert!(!is_local_or_lan_url(no), "公网或无效地址不得免脱敏：{no}");
        }
    }

    #[test]
    fn poisoned_table_fails_closed() {
        let masker = Masker::with_key([43u8; 32]);
        assert!(masker.available());
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = masker.store.inner.lock().unwrap();
            std::panic::panic_any("poison");
        }));
        assert!(result.is_err());
        assert!(!masker.available(), "毒化后必须判定引擎不可用");
        let body = axum::body::Bytes::from(r#"{"content":"token=abcdefgh12345"}"#);
        assert!(masker.mask_body(&body).is_err(), "表不可写时不能放行改写结果");
    }

    #[test]
    fn enabled_gate_and_legacy_actions_work() {
        let _guard = test_support::GATE.lock().unwrap();
        set_config(MaskConfig::default());
        clear_records();
        let body = axum::body::Bytes::from(r#"{"content":"token=abcdefgh12345"}"#);
        assert_eq!(prepare_request(body.clone(), "chat").unwrap(), body);
        set_enabled(true);
        let masked = prepare_request(body.clone(), "chat").unwrap();
        assert_ne!(masked, body);
        assert!(!String::from_utf8_lossy(&masked).contains("abcdefgh12345"));
        let record = records().into_iter().next().expect("命中要留记录");
        assert_eq!(record.hits[0].kind, "TOKEN");
        assert!(!serde_json::to_string(&record).unwrap().contains("abcdefgh12345"));
        // 拦下返回 400
        set_policy(Policy::new(&BTreeMap::from([("TOKEN".into(), "block".into())]), &[]).unwrap());
        let refused = prepare_request(body.clone(), "chat").unwrap_err();
        assert_eq!(refused.status(), axum::http::StatusCode::BAD_REQUEST);
        set_config(MaskConfig::default());
    }

    #[test]
    fn chinese_bodies_and_non_json_pass_cleanly() {
        let masker = Masker::with_key([47u8; 32]);
        assert!(masker.mask_body(b"this is not json").unwrap().is_none());
        let body = r#"{"model":"zcode/glm-5","messages":[{"role":"user","content":"你好，邮箱 a.b@example.com，没别的"}]}"#;
        let (masked, report) = masker.mask_body_with(body.as_bytes(), &Policy::default()).unwrap();
        let masked = masked.expect("邮箱应被遮住");
        assert_eq!(report.masked, 1);
        let value: serde_json::Value = serde_json::from_slice(&masked).expect("改写后仍是合法 JSON");
        assert_eq!(value["model"], "zcode/glm-5");
        assert!(value["messages"][0]["content"].as_str().unwrap().starts_with("你好，邮箱 "));
    }

    #[test]
    fn freeze_block_lru_caches_ge_512b_respects_gens_and_preserves_unfrozen_and_preview() {
        let masker = Masker::with_key([53u8; 32]);
        let mut cfg = MaskConfig {
            secrets: true,
            personal: false,
            words: vec!["ProjectOrion".into(), "2025-07-04".into()],
            words_any_case: true,
            words_whole: true,
            ..MaskConfig::default()
        };
        cfg.compile_words_for_test();

        let bare = "A9b8C7d6E5f4G3h2";
        // < 512 B：不进块缓存
        let short_block = format!("prefix sk-ant-api03-1122334455667788 bare={bare}");
        assert!(short_block.len() < 512);
        let mut r_short = Report::default();
        let _ = json::mask_text_with_freeze(&masker.store, &short_block, &cfg, &mut r_short, false, false, true, None).unwrap();
        assert_eq!(masker.store.block_cache_len(), 0);

        // >= 512 B 且 freeze == true：首次缓存，随后学习 bare 为 known，
        // 再次脱敏同块应命中冻结 LRU 并保持 Prompt Cache 稳定性，同时保留 hits 摘要与 seen
        let pad = " padding sentence to exceed five hundred twelve bytes cleanly;".repeat(9);
        let long_block = format!("projectOrion on July 4, 2025 sk-proj-AABBCCDDEEFFGGHH {bare}{pad}");
        assert!(long_block.len() >= 512);
        let mut r1 = Report::default();
        let mut seen1 = Vec::new();
        let out1 = json::mask_text_with_freeze(
            &masker.store,
            &long_block,
            &cfg,
            &mut r1,
            false,
            false,
            true,
            Some(&mut seen1),
        )
        .unwrap()
        .expect("应产生脱敏输出");
        assert_eq!(masker.store.block_cache_len(), 1);
        assert_eq!(r1.masked, 3);
        assert_eq!(r1.hits.len(), 3);
        assert_eq!(seen1.len(), 3);
        assert!(out1.contains(bare), "首次尚未知晓 bare，应保持原样");

        // 新轮次引入 bare，加入 store.known
        let mut r_learn = Report::default();
        let _ = json::mask_text_with_freeze(
            &masker.store,
            &format!("token={bare}"),
            &cfg,
            &mut r_learn,
            false,
            false,
            true,
            None,
        )
        .unwrap();

        // preview_only == true：不读写 LRU 缓存，也不写入 store.values
        let before_values = masker.hit_count();
        let mut r_preview = Report::default();
        let p_out = json::mask_text_with_freeze(
            &masker.store,
            &long_block,
            &cfg,
            &mut r_preview,
            false,
            true,
            true,
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(p_out, out1);
        assert_eq!(masker.hit_count(), before_values);
        assert_eq!(masker.store.block_cache_len(), 1);

        // freeze == true 重放历史 >= 512B 块：命中 LRU，返回完全一致的结果与摘要，不被后学到的 bare 破坏前缀
        let mut r2 = Report::default();
        let mut seen2 = Vec::new();
        let out2 = json::mask_text_with_freeze(
            &masker.store,
            &long_block,
            &cfg,
            &mut r2,
            false,
            false,
            true,
            Some(&mut seen2),
        )
        .unwrap()
        .unwrap();
        assert_eq!(out2, out1);
        assert_eq!(r2.masked, r1.masked);
        assert_eq!(r2.hits.len(), r1.hits.len());
        assert_eq!(seen2, seen1);

        // freeze == false：绕过冻结缓存，直接命中新学到的 bare
        let mut r_unfrozen = Report::default();
        let out_unfrozen = json::mask_text_with_freeze(
            &masker.store,
            &long_block,
            &cfg,
            &mut r_unfrozen,
            false,
            false,
            false,
            None,
        )
        .unwrap()
        .unwrap();
        assert!(!out_unfrozen.contains(bare), "freeze=false 必须绕过块缓存并找回新已知密钥");
        assert_eq!(r_unfrozen.masked, 4);
        assert_eq!(masker.store.block_cache_len(), 1);

        // escaped 维度、config_gen 与 key_gen 维度各自隔离失效
        let mut r_esc = Report::default();
        let _ = json::mask_text_with_freeze(&masker.store, &long_block, &cfg, &mut r_esc, true, false, true, None).unwrap();
        assert_eq!(masker.store.block_cache_len(), 2);

        let mut cfg_warn = cfg.clone();
        cfg_warn.actions.insert("API_KEY".into(), super::config::Action::Warn);
        let mut r_warn = Report::default();
        let out_warn = json::mask_text_with_freeze(&masker.store, &long_block, &cfg_warn, &mut r_warn, false, false, true, None)
            .unwrap()
            .unwrap();
        assert!(out_warn.contains("sk-proj-AABBCCDDEEFFGGHH"));
        assert_eq!(r_warn.warned, 1);
        assert_eq!(masker.store.block_cache_len(), 3);

        masker.store.bump_key_gen();
        let mut r_key = Report::default();
        let _ = json::mask_text_with_freeze(&masker.store, &long_block, &cfg, &mut r_key, false, false, true, None).unwrap();
        assert_eq!(masker.store.block_cache_len(), 4);

        // 有界容量验证：超过 BLOCK_LRU_CAP 时上限严格受控
        let mut r_cap = Report::default();
        for idx in 0..(super::store::BLOCK_LRU_CAP + 32) {
            let text = format!("idx={idx:04} token=abcd1234efgh{pad}");
            let _ = json::mask_text_with_freeze(&masker.store, &text, &cfg, &mut r_cap, false, false, true, None).unwrap();
        }
        assert!(masker.store.block_cache_len() <= super::store::BLOCK_LRU_CAP);
    }
}
