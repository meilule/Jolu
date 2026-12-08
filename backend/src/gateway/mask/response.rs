//! 网关请求/响应接入点（含本地供应商豁免支持、搜索脱敏与回填计数归账）。

use axum::body::Body;
use axum::response::Response;

use super::config::kind_label;
use super::records::{note_restored, remember, Report};
use super::restore::{restore_body_bytes, SseRestorer};
use super::*;

/// 响应侧缓冲上限（与 translate.rs 的上游缓冲同量级）。
const RESPONSE_BUFFER_LIMIT: usize = 64 * 1024 * 1024;

/// 一次请求脱敏预处理的结果：保留原文以供「全部候选均为本地免脱敏供应商」时切回。
pub(crate) struct MaskOutcome {
    pub plain: axum::body::Bytes,
    pub masked: axum::body::Bytes,
    pub report: Report,
}

/// 基于共享 `ParsedBody` 的脱敏预处理结果：未命中的请求零额外反序列化 / 拷贝。
pub(crate) struct MaskOutcomeParsed {
    pub plain: crate::gateway::wire::body::ParsedBody,
    pub masked: crate::gateway::wire::body::ParsedBody,
    pub report: Report,
}

pub(crate) fn needs_response_restore() -> bool {
    request_masker().is_some_and(|m| m.hit_count() > 0)
}

pub(crate) fn prepare_outcome_parsed(
    parsed: crate::gateway::wire::body::ParsedBody,
    entry: &str,
    agent: Option<&str>,
    model: Option<&str>,
) -> Result<MaskOutcomeParsed, Response> {
    let Some(masker) = request_masker() else {
        return Ok(MaskOutcomeParsed {
            masked: parsed.clone(),
            plain: parsed,
            report: Report::default(),
        });
    };
    let cfg = config();
    let started = std::time::Instant::now();
    let result = if !masker.available() {
        Err(())
    } else if let Some(dom) = parsed.dom() {
        let mut cloned = (**dom).clone();
        masker
            .mask_value_with_config(&mut cloned, &cfg)
            .map(|(changed, report)| (changed.then_some(cloned), report))
    } else {
        Ok((None, Report::default()))
    };
    match result {
        Ok((masked_val_opt, mut report)) => {
            report.took_us = started.elapsed().as_micros() as u64;
            if !report.blocked.is_empty() {
                remember(
                    entry,
                    agent.map(str::to_string),
                    None,
                    model.map(str::to_string),
                    &report,
                );
                let kinds: Vec<String> = report.blocked.iter().map(|k| kind_label(k)).collect();
                return Err(crate::gateway::wire::error_response(
                    axum::http::StatusCode::BAD_REQUEST,
                    &format!(
                        "请求里带有设为「拦下」的{}，Jolu 没有把它发出；可在设置 › 隐私脱敏里改成「遮住」",
                        kinds.join("、")
                    ),
                ));
            }
            let masked = match masked_val_opt {
                Some(val) => {
                    eprintln!("[网关] 隐私脱敏：请求体遮蔽 {} 处", report.masked);
                    let bytes = axum::body::Bytes::from(val.to_string());
                    crate::gateway::wire::body::ParsedBody::from_value(bytes, val)
                }
                None => parsed.clone(),
            };
            Ok(MaskOutcomeParsed { plain: parsed, masked, report })
        }
        Err(()) => Err(crate::gateway::wire::error_response(
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "隐私脱敏已开启但引擎暂不可用，为避免原文离开本机已拒绝本次请求",
        )),
    }
}

/// 请求侧预处理（供测试与外部字节流入口调用）。
/// 引擎不可用时 503 拒发，命中 `block` 时立刻写拦截记录并 400 拒发。
pub(crate) fn prepare_outcome(
    body: axum::body::Bytes,
    entry: &str,
    agent: Option<&str>,
    model: Option<&str>,
) -> Result<MaskOutcome, Response> {
    let out = prepare_outcome_parsed(
        crate::gateway::wire::body::ParsedBody::from_bytes(body),
        entry,
        agent,
        model,
    )?;
    Ok(MaskOutcome {
        plain: out.plain.clone_bytes(),
        masked: out.masked.clone_bytes(),
        report: out.report,
    })
}

/// 兼容单步入口（测试与直接调用方用）。
#[cfg(test)]
pub(crate) fn prepare_request(body: axum::body::Bytes, entry: &str) -> Result<axum::body::Bytes, Response> {
    let outcome = prepare_outcome(body, entry, None, None)?;
    if !outcome.report.hits.is_empty() {
        remember(entry, None, None, None, &outcome.report);
    }
    Ok(outcome.masked)
}

/// 内置联网搜索 Query 脱敏（`tool_loop::execute` 调用）。
pub(crate) fn mask_search_query(query: &str) -> Result<(String, Option<u64>), String> {
    let Some(masker) = request_masker() else {
        return Ok((query.to_string(), None));
    };
    let cfg = config();
    if !masker.available() {
        return Err("隐私脱敏已开启但引擎暂不可用，已阻止本次联网搜索".into());
    }
    let started = std::time::Instant::now();
    let mut report = Report::default();
    let masked = super::json::mask_text_internal(&masker.store, query, &cfg, &mut report, false, false, None)
        .map_err(|_| "隐私脱敏引擎暂不可用，已阻止本次联网搜索".to_string())?;
    report.took_us = started.elapsed().as_micros() as u64;
    let rec_id = remember("search", None, None, None, &report);
    if !report.blocked.is_empty() {
        let kinds: Vec<String> = report.blocked.iter().map(|k| kind_label(k)).collect();
        return Err(format!("搜索词包含设为「拦下」的{}，已阻止外发", kinds.join("、")));
    }
    Ok((masked.unwrap_or_else(|| query.to_string()), rec_id))
}

/// 还原搜索结果中的占位符并回填记录计数。
pub(crate) fn restore_search_text(text: &str, record_id: Option<u64>) -> String {
    let Some(masker) = request_masker() else {
        return text.to_string();
    };
    if masker.hit_count() == 0 {
        return text.to_string();
    }
    let (restored, count) = super::restore::restore_text_with_count(&masker.store, text, false);
    if let Some(id) = record_id {
        note_restored(id, count);
    }
    restored
}

/// 响应侧中间件的装饰层（think-tags）：非流式 JSON 整段处理；`text/event-stream` 逐事件处理。
pub(crate) async fn restore_middleware(
    response: Response,
    middlewares: &[crate::gateway::middleware::Middleware],
) -> Response {
    if !middlewares.iter().any(|m| m.enabled && m.kind == "think-tags") {
        return response;
    }
    let is_stream = response
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.contains("event-stream"));
    if is_stream {
        let Some(chain) = crate::gateway::middleware::EventChain::new(middlewares) else {
            return response;
        };
        let (mut parts, body) = response.into_parts();
        parts.headers.remove(axum::http::header::CONTENT_LENGTH);
        return Response::from_parts(
            parts,
            Body::from_stream(crate::gateway::middleware::transform_sse(
                body.into_data_stream(),
                chain,
            )),
        );
    }
    let (mut parts, body) = response.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, usize::MAX).await else {
        return Response::from_parts(parts, Body::empty());
    };
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return Response::from_parts(parts, Body::from(bytes));
    };
    let next = crate::gateway::middleware::restore_chain(middlewares, text);
    let next_bytes = next.into_bytes();
    parts.headers.remove(axum::http::header::CONTENT_LENGTH);
    if let Ok(value) = axum::http::HeaderValue::from_str(&next_bytes.len().to_string()) {
        parts.headers.insert(axum::http::header::CONTENT_LENGTH, value);
    }
    Response::from_parts(parts, Body::from(next_bytes))
}

/// 响应侧回填入口：支持非流式 JSON / 文本（含双层转义与改写容错）及 SSE 帧级流式还原。
pub(crate) async fn restore_response_with_record(
    response: Response,
    record_id: Option<u64>,
) -> Response {
    let Some(masker) = request_masker() else { return response };
    if masker.hit_count() == 0 {
        return response;
    }
    // 压缩响应原样透传，不破坏压缩流
    let encoded = response
        .headers()
        .get(axum::http::header::CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| !v.trim().is_empty() && !v.eq_ignore_ascii_case("identity"));
    if encoded {
        return response;
    }

    let (mut parts, body) = response.into_parts();
    let content_type = parts
        .headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();

    if content_type.contains("text/event-stream") {
        let restorer = SseRestorer::new(&masker.store);
        use futures_util::StreamExt as _;
        let stream = futures_util::stream::unfold(
            (body.into_data_stream(), restorer, false, record_id),
            |(mut upstream, mut restorer, ended, rec_id)| async move {
                if ended {
                    return None;
                }
                loop {
                    match upstream.next().await {
                        Some(Ok(chunk)) => {
                            let out = restorer.feed(&chunk);
                            if !out.is_empty() {
                                return Some((
                                    Ok::<axum::body::Bytes, std::convert::Infallible>(
                                        axum::body::Bytes::from(out),
                                    ),
                                    (upstream, restorer, false, rec_id),
                                ));
                            }
                        }
                        _ => {
                            let out = restorer.finish();
                            if let Some(id) = rec_id {
                                note_restored(id, restorer.restored_count());
                            }
                            return Some((
                                Ok(axum::body::Bytes::from(out)),
                                (upstream, restorer, true, rec_id),
                            ));
                        }
                    }
                }
            },
        );
        parts.headers.remove(axum::http::header::CONTENT_LENGTH);
        return Response::from_parts(parts, Body::from_stream(stream));
    }

    if !content_type.is_empty() && !content_type.contains("json") && !content_type.contains("text") {
        return Response::from_parts(parts, body);
    }

    let bytes = match axum::body::to_bytes(body, RESPONSE_BUFFER_LIMIT).await {
        Ok(bytes) => bytes,
        Err(error) => {
            return crate::gateway::wire::error_response(
                axum::http::StatusCode::BAD_GATEWAY,
                &format!("读取上游回复失败：{error}"),
            );
        }
    };
    let (restored, count) = restore_body_bytes(&masker.store, &bytes);
    if let Some(id) = record_id {
        note_restored(id, count);
    }
    parts.headers.remove(axum::http::header::CONTENT_LENGTH);
    Response::from_parts(parts, Body::from(restored))
}

#[allow(dead_code)]
pub(crate) async fn restore_response(response: Response) -> Response {
    restore_response_with_record(response, None).await
}
