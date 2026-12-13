use super::*;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};

fn operation(db: &Db, calls: &Arc<AtomicUsize>, sql: &'static str) -> BatchItem {
    let calls = calls.clone();
    BatchItem::DbOp {
        db: db.clone(),
        op: Box::new(move |conn| {
            conn.execute_batch(sql)?;
            Ok(Some(Box::new(move || {
                calls.fetch_add(1, Ordering::SeqCst);
            })))
        }),
    }
}

#[test]
fn sql_error_rolls_back_all_writes_and_callbacks() {
    let db = Arc::new(Mutex::new(Connection::open_in_memory().unwrap()));
    db.lock()
        .unwrap()
        .execute_batch("CREATE TABLE example(value INTEGER);")
        .unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    assert!(!execute_db_group(
        &db,
        vec![
            operation(&db, &calls, "INSERT INTO example VALUES(1);"),
            operation(&db, &calls, "INSERT INTO missing VALUES(1);")
        ]
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        db.lock()
            .unwrap()
            .query_row("SELECT count(*) FROM example", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert!(execute_db_group(
        &db,
        vec![operation(&db, &calls, "INSERT INTO example VALUES(2);")]
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn commit_error_does_not_publish_success() {
    let db = Arc::new(Mutex::new(Connection::open_in_memory().unwrap()));
    db.lock().unwrap().execute_batch("PRAGMA foreign_keys=ON; CREATE TABLE parent(id INTEGER PRIMARY KEY); CREATE TABLE child(id INTEGER REFERENCES parent(id) DEFERRABLE INITIALLY DEFERRED);").unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    assert!(!execute_db_group(
        &db,
        vec![operation(&db, &calls, "INSERT INTO child VALUES(1);")]
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        db.lock()
            .unwrap()
            .query_row("SELECT count(*) FROM child", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn settlement_completes_while_route_log_queue_is_full() {
    const CHILD: &str = "JOLU_TEST_SATURATED_ROUTE_QUEUE";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "gateway::route_log::transaction_tests::settlement_completes_while_route_log_queue_is_full", "--nocapture"])
            .env(CHILD, "1").output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let writer = writer_sender().unwrap();
    writer
        .send(BatchItem::Custom(Box::new(move || {
            entered_tx.send(()).unwrap();
            let _ = release_rx.recv_timeout(std::time::Duration::from_secs(10));
        })))
        .ok()
        .unwrap();
    entered_rx
        .recv_timeout(std::time::Duration::from_secs(3))
        .unwrap();
    let mut filled = 0;
    while writer.try_send(BatchItem::Custom(Box::new(|| {}))).is_ok() {
        filled += 1;
    }
    assert_eq!(filled, WRITER_QUEUE_CAP);
    let db = Arc::new(Mutex::new(
        crate::db::open(std::path::Path::new(":memory:")).unwrap(),
    ));
    db.lock()
        .unwrap()
        .execute(
            "INSERT INTO gateway_client_keys(name,protected,created_ms) VALUES('saturated','p',1)",
            [],
        )
        .unwrap();
    let reservation = crate::gateway::budget::reserve(
        &db.lock().unwrap(),
        "saturated",
        b"{}",
        chrono::Local::now(),
        Default::default(),
    )
    .unwrap()
    .unwrap();
    let day = reservation.day.clone();
    let mut meter = crate::gateway::budget::UsageMeter::default();
    meter.feed(br#"{"usage":{"prompt_tokens":10,"completion_tokens":3}}"#);
    crate::gateway::budget::settle_from_meter(reservation, db.clone(), &mut meter, true);
    crate::gateway::settlement::flush();
    let spent = crate::gateway::budget::spent(&db.lock().unwrap(), "saturated", &day).unwrap();
    release_tx.send(()).unwrap();
    assert_eq!(spent, 13);
}

#[test]
fn failed_commit_keeps_inserted_row_id_private() {
    let db = Arc::new(Mutex::new(
        crate::db::open(std::path::Path::new(":memory:")).unwrap(),
    ));
    db.lock().unwrap().execute_batch("PRAGMA foreign_keys=ON; CREATE TABLE parent(id INTEGER PRIMARY KEY); CREATE TABLE child(id INTEGER REFERENCES parent(id) DEFERRABLE INITIALLY DEFERRED);").unwrap();
    let slot = RowSlot::default();
    let calls = Arc::new(AtomicUsize::new(0));
    let entry = OwnedEntry {
        agent: None,
        requested_model: "fixture/model".into(),
        source: None,
        upstream_model: None,
        status_code: Some(200),
        result: "ok".into(),
        duration_ms: None,
        connection_id: None,
        session_platform: None,
        session_id: None,
        client_key: None,
        request_id: None,
        request_uid: None,
        resolved_from: None,
        profile: None,
        decision: None,
        masked_count: 0,
        warned_count: 0,
        mask_record_id: None,
    };
    let insert = BatchItem::RouteInsert {
        db: db.clone(),
        ts: 1,
        entry,
        slot: slot.clone(),
        seq: 0,
        tracked_client_key: None,
    };
    assert!(!execute_db_group(
        &db,
        vec![
            insert,
            operation(&db, &calls, "INSERT INTO child VALUES(1);")
        ]
    ));
    assert_eq!(slot.get(), None);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        db.lock()
            .unwrap()
            .query_row("SELECT count(*) FROM gateway_route_log", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}
