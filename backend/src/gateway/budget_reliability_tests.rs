use super::*;
use std::sync::{Arc, Barrier};

#[test]
fn simultaneous_last_reservation_drops_release_inflight_once() {
    let db = crate::db::open(std::path::Path::new(":memory:")).unwrap();
    db.execute("INSERT INTO gateway_client_keys(name,protected,created_ms,tokens_per_day) VALUES('drop-race','p',1,5000)", []).unwrap();
    for _ in 0..16 {
        let reservation = reserve(
            &db,
            "drop-race",
            b"{}",
            chrono::Local::now(),
            Default::default(),
        )
        .unwrap()
        .unwrap();
        let day = reservation.day.clone();
        let barrier = Arc::new(Barrier::new(9));
        let mut threads = Vec::new();
        for _ in 0..8 {
            let reservation = reservation.clone();
            let barrier = barrier.clone();
            threads.push(std::thread::spawn(move || {
                barrier.wait();
                drop(reservation);
            }));
        }
        drop(reservation);
        barrier.wait();
        for thread in threads {
            thread.join().unwrap();
        }
        assert_eq!(inflight("drop-race", &day), 0);
    }
}

#[test]
fn stale_initialized_snapshot_returns_retryable_503() {
    let mut snapshot = crate::gateway::runtime_state::GatewaySnapshot::default();
    snapshot.initialized = true;
    snapshot.global_gen = 0;
    snapshot.client_keys.insert(
        "stale".into(),
        crate::gateway::runtime_state::CachedClientKey {
            name: "stale".into(),
            key_sha256: [0; 32],
            requests_per_day: None,
            expires_ms: None,
            models: None,
            read_only: false,
            max_concurrency: None,
            accounts: None,
            budget: KeyBudget::default(),
            today_requests: 0,
            day_start_ms: 0,
            spend_day: (0, 0),
            spend_week: (0, 0),
            spend_month: (0, 0),
        },
    );
    let refusal = reserve_from_snapshot(
        &snapshot,
        "stale",
        10,
        chrono::Local::now(),
        Default::default(),
    )
    .unwrap_err();
    assert_eq!(refusal.status, 503);
    assert_eq!(refusal.retry_after(), Some(1));
}
