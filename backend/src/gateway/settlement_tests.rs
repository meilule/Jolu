use super::*;
use rusqlite::Connection;

fn task() -> Task {
    let ticket = ticket_from(Arc::new(Semaphore::new(1))).unwrap();
    ticket.submitted.store(true, Ordering::Release);
    let reservation = Reservation {
        name: format!(
            "settlement-test-{}",
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ),
        day: chrono::Local::now().format("%Y-%m-%d").to_string(),
        estimate: 20,
        routed: Arc::new(Mutex::new(None)),
        ticket,
    };
    budget::transfer_to_pending(&reservation, 13);
    Task {
        id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        reservation,
        db: Arc::new(Mutex::new(Connection::open_in_memory().unwrap())),
        tokens: 13,
        cost_micros: None,
        input: Some(10),
        output: Some(3),
        semantics: "includes_cache",
        cache_read: None,
        cache_write: None,
        cache_write_1h: 0,
        tool: 0,
        has_usage: true,
        at: chrono::Utc::now(),
        committed: false,
    }
}

fn pending(task: &Task) -> i64 {
    budget::pending_spend(
        &task.reservation.name,
        budget::Window::Day,
        chrono::Local::now(),
    )
    .0
}

#[test]
fn capacity_is_held_until_ticket_release() {
    let capacity = Arc::new(Semaphore::new(1));
    let first = ticket_from(capacity.clone()).unwrap();
    assert!(ticket_from(capacity.clone()).is_err());
    drop(first);
    assert!(ticket_from(capacity).is_ok());
}

#[test]
fn write_failure_keeps_pending_and_retry_is_idempotent() {
    let mut task = task();
    {
        let db = task.db.lock().unwrap();
        budget::init(&db).unwrap();
        db.execute_batch("CREATE TRIGGER fail_charge BEFORE INSERT ON gateway_key_tokens BEGIN SELECT RAISE(ABORT, 'retry'); END;").unwrap();
    }
    assert!(task.commit().is_err());
    assert_eq!(pending(&task), 13);
    assert!(task.reservation.ticket.permit.lock().unwrap().is_some());
    task.db
        .lock()
        .unwrap()
        .execute_batch("DROP TRIGGER fail_charge;")
        .unwrap();
    task.commit().unwrap();
    task.commit().unwrap();
    assert_eq!(pending(&task), 0);
    assert!(task.reservation.ticket.permit.lock().unwrap().is_none());
    assert_eq!(
        budget::spent(
            &task.db.lock().unwrap(),
            &task.reservation.name,
            &task.reservation.day
        )
        .unwrap(),
        13
    );
}

#[test]
fn commit_failure_rolls_back_and_preserves_pending() {
    let mut task = task();
    {
        let db = task.db.lock().unwrap();
        budget::init(&db).unwrap();
        db.execute_batch("PRAGMA foreign_keys=ON;
            CREATE TABLE parent(id INTEGER PRIMARY KEY);
            CREATE TABLE child(id INTEGER REFERENCES parent(id) DEFERRABLE INITIALLY DEFERRED);
            CREATE TRIGGER fail_commit AFTER INSERT ON gateway_key_tokens BEGIN INSERT INTO child VALUES(1); END;").unwrap();
    }
    assert!(task.commit().is_err());
    assert_eq!(pending(&task), 13);
    assert_eq!(
        budget::spent(
            &task.db.lock().unwrap(),
            &task.reservation.name,
            &task.reservation.day
        )
        .unwrap(),
        0
    );
    task.db
        .lock()
        .unwrap()
        .execute_batch("DROP TRIGGER fail_commit;")
        .unwrap();
    task.commit().unwrap();
    assert_eq!(pending(&task), 0);
}

#[test]
fn duplicate_cleanup_submits_only_once() {
    let task = task();
    budget::finish_pending_spend(&task.reservation.name, &task.reservation.day, 13, 0);
    task.reservation
        .ticket
        .submitted
        .store(false, Ordering::Release);
    let duplicate = task.reservation.clone();
    let db = task.db.clone();
    let name = task.reservation.name.clone();
    let day = task.reservation.day.clone();
    let mut meter = UsageMeter::default();
    meter.feed(br#"{"usage":{"prompt_tokens":10,"completion_tokens":3}}"#);
    submit(task.reservation, db.clone(), &mut meter, true);
    submit(duplicate, db.clone(), &mut meter, true);
    flush();
    assert_eq!(budget::spent(&db.lock().unwrap(), &name, &day).unwrap(), 13);
}

#[test]
fn concurrent_cleanup_submits_once() {
    let task = task();
    budget::finish_pending_spend(&task.reservation.name, &task.reservation.day, 13, 0);
    task.reservation
        .ticket
        .submitted
        .store(false, Ordering::Release);
    let name = task.reservation.name.clone();
    let day = task.reservation.day.clone();
    let db = task.db.clone();
    let barrier = Arc::new(std::sync::Barrier::new(9));
    let mut threads = Vec::new();
    for _ in 0..8 {
        let reservation = task.reservation.clone();
        let db = db.clone();
        let barrier = barrier.clone();
        threads.push(std::thread::spawn(move || {
            let mut meter = UsageMeter::default();
            meter.feed(br#"{"usage":{"prompt_tokens":10,"completion_tokens":3}}"#);
            barrier.wait();
            submit(reservation, db, &mut meter, true);
        }));
    }
    barrier.wait();
    for thread in threads {
        thread.join().unwrap();
    }
    drop(task);
    flush();
    assert_eq!(budget::spent(&db.lock().unwrap(), &name, &day).unwrap(), 13);
}

#[test]
fn worker_retries_sqlite_lock_without_losing_pending_spend() {
    let mut task = task();
    let file = std::env::temp_dir().join(format!(
        "jolu-settlement-{}-{}.sqlite",
        std::process::id(),
        task.id
    ));
    let writer = Connection::open(&file).unwrap();
    writer.busy_timeout(Duration::ZERO).unwrap();
    budget::init(&writer).unwrap();
    let blocker = Connection::open(&file).unwrap();
    blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
    task.db = Arc::new(Mutex::new(writer));
    let db = task.db.clone();
    let name = task.reservation.name.clone();
    let day = task.reservation.day.clone();
    let ticket = task.reservation.ticket.clone();
    EXECUTOR.as_ref().unwrap().send(Work::Task(task)).unwrap();
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(
        budget::pending_spend(&name, budget::Window::Day, chrono::Local::now()).0,
        13
    );
    assert!(ticket.permit.lock().unwrap().is_some());
    assert_eq!(budget::spent(&blocker, &name, &day).unwrap(), 0);
    blocker.execute_batch("COMMIT").unwrap();
    flush();
    assert_eq!(budget::spent(&db.lock().unwrap(), &name, &day).unwrap(), 13);
    assert_eq!(
        budget::pending_spend(&name, budget::Window::Day, chrono::Local::now()).0,
        0
    );
    assert!(ticket.permit.lock().unwrap().is_none());
    drop(blocker);
    drop(db);
    std::fs::remove_file(file).unwrap();
}

#[test]
fn capacity_covers_all_accepted_requests() {
    let capacity = Arc::new(Semaphore::new(CAPACITY));
    let tickets: Vec<_> = (0..CAPACITY)
        .map(|_| ticket_from(capacity.clone()).unwrap())
        .collect();
    assert_eq!(capacity.available_permits(), 0);
    assert!(ticket_from(capacity.clone()).is_err());
    drop(tickets);
    assert_eq!(capacity.available_permits(), CAPACITY);
}

#[test]
fn exhausted_capacity_refuses_admission_and_recovers_after_release() {
    const CHILD: &str = "JOLU_TEST_SETTLEMENT_CAPACITY";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "gateway::settlement::tests::exhausted_capacity_refuses_admission_and_recovers_after_release"])
            .env(CHILD, "1")
            .output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let tickets: Vec<_> = (0..CAPACITY).map(|_| acquire().unwrap()).collect();
    let refusal = acquire().unwrap_err();
    assert_eq!(refusal.status, 503);
    assert_eq!(refusal.retry_after(), Some(1));
    drop(tickets);
    assert!(acquire().is_ok());
}
