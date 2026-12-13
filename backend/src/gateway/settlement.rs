//! 有界结算执行器。接纳时占容量，只有成功提交后才归还容量。
use super::budget::{self, Db, Reservation, UsageMeter};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    mpsc, Arc, LazyLock, Mutex,
};
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const CAPACITY: usize = 4096;
static CAPACITY_PERMITS: LazyLock<Arc<Semaphore>> =
    LazyLock::new(|| Arc::new(Semaphore::new(CAPACITY)));
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
enum Work {
    Task(Task),
    #[cfg(test)]
    Flush(mpsc::Sender<()>),
}

static EXECUTOR: LazyLock<Result<mpsc::SyncSender<Work>, String>> = LazyLock::new(|| {
    let (sender, receiver) = mpsc::sync_channel::<Work>(CAPACITY);
    std::thread::Builder::new()
        .name("jolu-settlement".into())
        .spawn(move || {
            for work in receiver {
                let mut task = match work {
                    Work::Task(task) => task,
                    #[cfg(test)]
                    Work::Flush(ack) => {
                        let _ = ack.send(());
                        continue;
                    }
                };
                let mut delay = Duration::from_millis(50);
                loop {
                    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| task.commit())) {
                        Ok(Ok(())) => break,
                        result => {
                            let error = match result {
                                Ok(Err(error)) => error.to_string(),
                                _ => "结算执行异常".into(),
                            };
                            eprintln!(
                                "[额度结算] 任务 {} 提交失败，保留待结算金额并重试：{error}",
                                task.id
                            );
                            std::thread::sleep(delay);
                            delay = (delay * 2).min(Duration::from_secs(5));
                        }
                    }
                }
            }
        })
        .map_err(|error| error.to_string())?;
    Ok(sender)
});

#[derive(Debug)]
pub(crate) struct Ticket {
    pub(crate) submitted: AtomicBool,
    pub(crate) reservations: AtomicUsize,
    permit: Mutex<Option<OwnedSemaphorePermit>>,
}

pub(crate) fn acquire() -> Result<Arc<Ticket>, super::access::RequestLimitRefusal> {
    let refusal = || super::access::RequestLimitRefusal {
        message: "额度结算繁忙，请稍后重试".into(),
        status: 503,
        retry_after_seconds: 1,
    };
    EXECUTOR.as_ref().map_err(|_| refusal())?;
    ticket_from(CAPACITY_PERMITS.clone()).map_err(|_| refusal())
}

fn ticket_from(capacity: Arc<Semaphore>) -> Result<Arc<Ticket>, tokio::sync::TryAcquireError> {
    let permit = capacity.try_acquire_owned()?;
    Ok(Arc::new(Ticket {
        submitted: AtomicBool::new(false),
        reservations: AtomicUsize::new(1),
        permit: Mutex::new(Some(permit)),
    }))
}

struct Task {
    id: u64,
    reservation: Reservation,
    db: Db,
    tokens: i64,
    cost_micros: Option<i64>,
    input: Option<i64>,
    output: Option<i64>,
    semantics: &'static str,
    cache_read: Option<i64>,
    cache_write: Option<i64>,
    cache_write_1h: i64,
    tool: i64,
    has_usage: bool,
    at: chrono::DateTime<chrono::Utc>,
    committed: bool,
}

impl Task {
    fn price(&self, conn: &rusqlite::Connection) -> i64 {
        let routed = self
            .reservation
            .routed
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let Some(target) = routed.as_ref().filter(|_| self.has_usage) else {
            return 0;
        };
        crate::pricing::PriceResolver::load(conn)
            .price_request(&crate::pricing::PriceRequest {
                platform: &target.platform,
                model: Some(&target.model),
                upstream_model: None,
                served_model: None,
                connection_id: Some(&target.connection_id),
                input_semantics: self.semantics,
                input: Some(self.input.unwrap_or(0)),
                output: Some(self.output.unwrap_or(0)),
                cache_read: self.cache_read,
                cache_write: self.cache_write,
                cache_write_1h: self.cache_write_1h,
                reasoning: 0,
                tool: self.tool,
                at: self.at,
            })
            .cost
            .map(|cost| (cost.max(0.0) * 1_000_000.0).round() as i64)
            .unwrap_or(0)
    }

    fn commit(&mut self) -> rusqlite::Result<()> {
        if self.committed {
            return Ok(());
        }
        let conn = self.db.lock().unwrap_or_else(|e| e.into_inner());
        if self.cost_micros.is_none() {
            let micros = self.price(&conn);
            self.cost_micros = Some(micros);
            budget::adjust_pending_cost(&self.reservation, micros);
        }
        let tx = conn.unchecked_transaction()?;
        budget::init(&tx)?;
        tx.execute(
            "INSERT INTO gateway_key_tokens(name, day, spent, cost_micros) VALUES(?1, ?2, ?3, ?4)
             ON CONFLICT(name, day) DO UPDATE SET spent = spent + excluded.spent, cost_micros = cost_micros + excluded.cost_micros",
            rusqlite::params![self.reservation.name, self.reservation.day, self.tokens, self.cost_micros],
        )?;
        tx.commit()?;
        self.committed = true;
        budget::finish_pending_spend(
            &self.reservation.name,
            &self.reservation.day,
            self.tokens,
            self.cost_micros.unwrap_or(0),
        );
        self.reservation
            .ticket
            .permit
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        Ok(())
    }
}

pub(crate) fn submit(reservation: Reservation, db: Db, meter: &mut UsageMeter, success: bool) {
    if reservation.ticket.submitted.swap(true, Ordering::AcqRel) {
        return;
    }
    let tokens = meter
        .finish()
        .or(if success { None } else { Some(0) })
        .unwrap_or(reservation.estimate)
        .max(0);
    budget::transfer_to_pending(&reservation, tokens);
    let (input, output) = meter.parts();
    let task = Task {
        id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        reservation,
        db,
        tokens,
        cost_micros: None,
        input,
        output,
        semantics: meter.input_semantics_str(),
        cache_read: meter.cache_read(),
        cache_write: meter.cache_write(),
        cache_write_1h: meter.cache_write_1h().unwrap_or(0),
        tool: meter.tool().unwrap_or(0),
        has_usage: meter.has_usage(),
        at: chrono::Utc::now(),
        committed: false,
    };
    // 每个任务持有接纳凭证，队列容量覆盖所有凭证，发送无需等待空位。
    if let Ok(sender) = EXECUTOR.as_ref() {
        if let Err(error) = sender.send(Work::Task(task)) {
            let mut task = match error.0 {
                Work::Task(task) => task,
                #[cfg(test)]
                Work::Flush(_) => return,
            };
            while task.commit().is_err() {
                std::thread::sleep(Duration::from_secs(5));
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn flush() {
    let (send, receive) = mpsc::channel();
    EXECUTOR
        .as_ref()
        .expect("结算执行器")
        .send(Work::Flush(send))
        .ok()
        .expect("结算队列");
    receive
        .recv_timeout(Duration::from_secs(15))
        .expect("结算队列未完成");
}

#[cfg(test)]
#[path = "settlement_tests.rs"]
mod tests;
