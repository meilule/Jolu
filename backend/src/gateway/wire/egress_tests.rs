use super::*;
use crate::gateway::budget;
use futures_util::StreamExt;
use std::sync::Mutex;

#[tokio::test]
async fn production_stream_settles_completion_error_and_cancellation_once() {
    for outcome in ["complete", "error", "cancel"] {
        let db = Arc::new(Mutex::new(
            crate::db::open(std::path::Path::new(":memory:")).unwrap(),
        ));
        db.lock()
            .unwrap()
            .execute(
                "INSERT INTO gateway_client_keys(name,protected,created_ms) VALUES(?1,'p',1)",
                [outcome],
            )
            .unwrap();
        let reservation = budget::reserve(
            &db.lock().unwrap(),
            outcome,
            b"{}",
            chrono::Local::now(),
            Default::default(),
        )
        .unwrap()
        .unwrap();
        let duplicate = reservation.clone();
        let day = reservation.day.clone();
        let slot = Arc::new(tokio::sync::Semaphore::new(1));
        let chunks: Vec<Result<axum::body::Bytes, std::io::Error>> = vec![
            Ok(axum::body::Bytes::from_static(
                b"data: {\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":3}}\n\n",
            )),
            Err(std::io::Error::other("synthetic stream failure")),
        ];
        let body = if outcome == "complete" {
            axum::body::Body::from(chunks[0].as_ref().unwrap().clone())
        } else {
            axum::body::Body::from_stream(futures_util::stream::iter(chunks))
        };
        let response = wrap_fused(
            Response::new(body),
            None,
            None,
            None,
            None,
            Some((reservation, db.clone())),
            Some(slot.clone().acquire_owned().await.unwrap()),
        );
        let mut stream = response.into_body().into_data_stream();
        assert!(stream.next().await.unwrap().is_ok());
        if outcome == "complete" {
            assert!(stream.next().await.is_none());
        }
        if outcome == "error" {
            assert!(stream.next().await.unwrap().is_err());
        }
        drop(stream);
        budget::settle_from_meter(
            duplicate,
            db.clone(),
            &mut budget::UsageMeter::default(),
            false,
        );
        crate::gateway::settlement::flush();
        assert_eq!(
            budget::spent(&db.lock().unwrap(), outcome, &day).unwrap(),
            13
        );
        assert_eq!(
            budget::pending_spend(outcome, budget::Window::Day, chrono::Local::now()).0,
            0
        );
        assert_eq!(slot.available_permits(), 1);
    }
}
