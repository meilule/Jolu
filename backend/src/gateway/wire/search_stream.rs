//! Responses 调用方替身联网搜索的转发驱动（纯逻辑见 [`crate::gateway::responses_search`]）。
//!
//! 第一轮同步等上游回复头：失败照常交回故障转移；成功后——
//! - 客户端要流式：立即回 200 事件流，后台任务边读上游边转发，需要时执行搜索、续问下一轮，接在同一条流里；
//! - 客户端要非流式：在这里把各轮跑完，回一条完整 JSON。
//!
//! 每轮回复先套上它自己的出口结算（[`super::egress::pre_restore_fused`]：路由流水结束状态、API 用量、
//! 调用方计时），再被读取——每次上游调用照原有逻辑各记各的，不因合并而丢账。

use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::http::StatusCode;
use axum::response::Response;
use futures_util::StreamExt;
use serde_json::Value;

use super::body::ParsedBody;
use super::dispatch::DispatchOutcome;
use super::error_response;
use crate::gateway::responses_search::{self as search, Merger, Usage};
use crate::gateway::tool_loop;

/// 一轮上游调用（自带全部上下文，可在后台任务里调用）。
pub(super) type RoundFuture = futures_util::future::BoxFuture<'static, DispatchOutcome>;

fn plain(response: Response) -> DispatchOutcome {
    DispatchOutcome { response, watch: None, api_usage: None, caller_timing: None }
}

fn to_parsed(value: &Value) -> ParsedBody {
    ParsedBody::from_value(Bytes::from(value.to_string()), value.clone())
}

/// 给这一轮回复套上它自己的出口结算。
fn settled(outcome: DispatchOutcome) -> Response {
    super::egress::pre_restore_fused(outcome.response, outcome.watch, outcome.api_usage, outcome.caller_timing)
}

/// 入口：请求没有要接管的 `web_search` 时原样转发一次，行为与没有这一层完全相同。
pub(super) async fn run<S>(parsed: &ParsedBody, budget: Duration, capture: Option<crate::gateway::context::capture::Capture>, send: S) -> DispatchOutcome
where
    S: Fn(ParsedBody) -> RoundFuture + Send + Sync + 'static,
{
    let Some(shared) = parsed.dom().filter(|value| search::wants_takeover(value)) else {
        return send(parsed.clone()).await;
    };
    let mut value = (**shared).clone();
    let streaming = value.get("stream").and_then(Value::as_bool).unwrap_or(false);
    search::rewrite_request(&mut value);
    let first = send(to_parsed(&value)).await;
    if !first.response.status().is_success() {
        return first;
    }
    let first = settled(first);
    if !streaming {
        let response = match drive(first, value, &send, budget, capture.as_ref(), None).await {
            Ok(done) => Response::builder()
                .status(StatusCode::OK)
                .header("content-type", "application/json")
                .body(axum::body::Body::from(done.to_string()))
                .unwrap_or_else(|_| error_response(StatusCode::BAD_GATEWAY, "构造回复失败")),
            Err(reason) => error_response(StatusCode::BAD_GATEWAY, &reason),
        };
        return plain(response);
    }
    let (tx, rx) = tokio::sync::mpsc::channel::<String>(64);
    tokio::spawn(async move {
        if let Err(reason) = drive(first, value, &send, budget, capture.as_ref(), Some(&tx)).await {
            eprintln!("[替身工具] Responses 代搜结束：{reason}");
        }
    });
    let body = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|chunk| (Ok::<_, std::io::Error>(Bytes::from(chunk)), rx))
    });
    plain(
        Response::builder()
            .status(StatusCode::OK)
            .header("content-type", "text/event-stream")
            .header("cache-control", "no-cache")
            .body(axum::body::Body::from_stream(body))
            .unwrap_or_else(|_| error_response(StatusCode::BAD_GATEWAY, "构造回复失败")),
    )
}

/// 发给客户端；客户端已断开时返回错误，后台任务随之停止，不再白打上游。
async fn emit(tx: Option<&tokio::sync::mpsc::Sender<String>>, chunk: String) -> Result<(), String> {
    match tx {
        Some(tx) if !chunk.is_empty() => tx.send(chunk).await.map_err(|_| "客户端已断开".to_string()),
        _ => Ok(()),
    }
}

/// 读完一轮上游回复，事件经合并器转发。
async fn consume(response: Response, merger: &mut Merger, tx: Option<&tokio::sync::mpsc::Sender<String>>) -> Result<(), String> {
    let streamed = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.contains("event-stream"));
    if streamed {
        let mut stream = response.into_body().into_data_stream();
        while let Some(chunk) = stream.next().await {
            match chunk {
                Ok(bytes) => emit(tx, merger.feed(&bytes)).await?,
                Err(_) => {
                    emit(tx, merger.fail("上游连接中断")).await?;
                    return Err("上游连接中断".into());
                }
            }
        }
        return emit(tx, merger.flush()).await;
    }
    let bytes = axum::body::to_bytes(response.into_body(), 32 * 1024 * 1024).await.unwrap_or_default();
    match search::parse_round(&bytes) {
        Some(done) => emit(tx, merger.feed(search::response_to_sse(&done).as_bytes())).await,
        None => {
            emit(tx, merger.fail("上游回复无法解析")).await?;
            Err("上游回复无法解析".into())
        }
    }
}

/// 逐轮推进；返回整条回复（非流式调用方用）。
async fn drive<S>(
    first: Response,
    mut value: Value,
    send: &S,
    budget: Duration,
    capture: Option<&crate::gateway::context::capture::Capture>,
    tx: Option<&tokio::sync::mpsc::Sender<String>>,
) -> Result<Value, String>
where
    S: Fn(ParsedBody) -> RoundFuture,
{
    let mut merger = Merger::default();
    let mut usage = Usage::default();
    let started = Instant::now();
    let mut response = first;
    for round in 0..tool_loop::MAX_ROUNDS {
        consume(response, &mut merger, tx).await?;
        if merger.failed() {
            return Err("上游在流中报错".into());
        }
        let Some(done) = merger.take_round() else {
            emit(tx, merger.fail("上游回复不完整：缺少 response.completed")).await?;
            return Err("上游回复不完整".into());
        };
        search::add_usage(&mut usage, &done);
        if round == 0 {
            // 深测 E10：上下文按首轮实测输入校准（采集的请求体就是首轮提示词），合并后的各轮之和只用于计费
            if let Some(capture) = capture {
                capture.pin_first_round_input(
                    done.pointer("/usage/input_tokens").and_then(Value::as_i64),
                    done.pointer("/usage/input_tokens_details/cached_tokens").and_then(Value::as_i64),
                );
            }
        }
        let (calls, foreign) = search::calls_in(&done);
        if calls.is_empty() && round == 0 {
            emit(tx, merger.complete_untouched(&done)).await?;
            return Ok(done);
        }
        let stop = if calls.is_empty() {
            None
        } else if foreign {
            Some("模型同时调用了工具自己的功能，联网调用本轮未执行".to_string())
        } else if round + 1 == tool_loop::MAX_ROUNDS {
            Some(tool_loop::rounds_exhausted_note())
        } else if started.elapsed() >= budget {
            Some(tool_loop::budget_exhausted_note(budget))
        } else {
            None
        };
        if calls.is_empty() || stop.is_some() {
            if let Some(note) = stop {
                eprintln!("[替身工具] {note}");
            }
            let whole = merger.final_response(&done, usage);
            emit(tx, merger.complete(&done, usage)).await?;
            return Ok(whole);
        }
        let mut results = Vec::new();
        for call in &calls {
            let (index, added) = merger.search_started(call);
            emit(tx, added).await?;
            let (text, is_error, note) = tool_loop::execute(call).await;
            eprintln!("[替身工具] {note}");
            emit(tx, merger.search_done(index, call, !is_error)).await?;
            results.push((call.id.clone(), text, is_error));
        }
        search::append_round(&mut value, &done, &results);
        let next = send(to_parsed(&value)).await;
        if !next.response.status().is_success() {
            let reason = format!("联网搜索后续问上游失败：HTTP {}", next.response.status().as_u16());
            emit(tx, merger.fail(&reason)).await?;
            return Err(reason);
        }
        response = settled(next);
    }
    Err("联网工具循环异常结束".into())
}
