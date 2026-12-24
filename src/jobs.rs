//! Job registry: long-running operations run as tokio tasks and report into a replayable
//! event log that browsers follow over SSE.
//!
//! Jobs lock *resources* (a console, a USB device, a library path), not one global lock: two
//! jobs conflict only when they name the same resource.

use std::{
    collections::VecDeque,
    future::Future,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::{
    db::Db,
    error::{BoxError, Error},
};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Waiting for another job to finish with a resource this one needs.
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
}

impl Status {
    pub fn is_terminal(self) -> bool {
        !matches!(self, Status::Running | Status::Queued)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Progress {
        pct: f32,
    },
    Step {
        msg: String,
    },
    Activity {
        msg: String,
    },
    Upload {
        msg: String,
        item: String,
        file: String,
        file_done: u64,
        file_bytes: u64,
        item_done: u64,
        item_bytes: u64,
        rate: f64,
        attempt: u32,
        file_seconds: Option<u64>,
        item_seconds: Option<u64>,
        batch_seconds: Option<u64>,
        #[serde(default)]
        single_item: bool,
    },
    Log {
        msg: String,
    },
    Status {
        status: Status,
    },
    /// Structured output for the browser, e.g. a transfer summary.
    Result {
        name: String,
        data: serde_json::Value,
    },
    Error {
        error: String,
        message: String,
        recoverable: bool,
    },
}

/// Indices are absolute SSE cursors. Retain only messages that would be shown in the log.
#[derive(Default, Serialize, Deserialize)]
struct EarlierLog {
    lines: VecDeque<(usize, Event)>,
    expired_before: usize,
}

struct Inner {
    earlier: EarlierLog,
    events: VecDeque<Event>,
    event_base: usize,
    status: Status,
    pct: f32,
    step: String,
    error: Option<BoxError>,
    finished: Option<u64>,
}

pub struct Job {
    pub id: u64,
    pub kind: String,
    pub title: String,
    /// What this job holds while it runs, e.g. `console:living-room`, `usb:/dev/sdb`, `path:/data/iso`.
    pub resources: Vec<String>,
    pub started: u64,
    inner: Mutex<Inner>,
    tx: watch::Sender<usize>,
    cancel: CancellationToken,
    order: AtomicU64,
    // 0 unavailable, 1 transferring, 2 pause requested, 3 paused
    transfer: AtomicU64,
}

impl std::fmt::Debug for Job {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Job #{} ({})", self.id, self.title)
    }
}

#[derive(Serialize)]
pub struct JobSummary {
    pub id: u64,
    pub kind: String,
    pub title: String,
    pub resources: Vec<String>,
    pub status: Status,
    pub pct: f32,
    pub step: String,
    pub error: Option<BoxError>,
    pub started: u64,
    pub finished: Option<u64>,
    pub events: usize,
    pub queue_order: u64,
    pub transfer: Option<&'static str>,
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl Job {
    pub fn push(&self, ev: Event) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        // The same percentage again adds nothing: don't grow the log (and every browser's replay).
        if let Event::Progress { pct } = &ev
            && (*pct == g.pct || (*pct < 100.0 && (*pct - g.pct).abs() < 0.05))
        {
            return;
        }
        // Transfer callbacks report the current step alongside every byte update.
        // Keep progress events, but only record a step when the description changes.
        if let Event::Step { msg } | Event::Activity { msg } = &ev
            && *msg == g.step
        {
            return;
        }
        match &ev {
            Event::Progress { pct } => g.pct = *pct,
            Event::Step { msg } | Event::Activity { msg } | Event::Upload { msg, .. } => {
                g.step = msg.clone()
            }
            Event::Status { status } => {
                g.status = *status;
                if status.is_terminal() {
                    g.finished = Some(now());
                }
            }
            Event::Error {
                error,
                message,
                recoverable,
            } => {
                g.error = Some(BoxError {
                    error: error.clone(),
                    message: message.clone(),
                    recoverable: *recoverable,
                });
            }
            _ => {}
        }
        if g.events.len() == KEPT_EVENTS {
            if let Some(
                old @ (Event::Step { .. }
                | Event::Log { .. }
                | Event::Error { .. }
                | Event::Result { .. }),
            ) = g.events.pop_front()
            {
                if g.earlier.lines.len() >= KEPT_EVENTS {
                    if let Some((id, _)) = g.earlier.lines.pop_front() {
                        g.earlier.expired_before = id + 1;
                    }
                }
                let id = g.event_base;
                g.earlier.lines.push_back((id, old));
            }
            g.event_base += 1;
        }
        let status = if let Event::Status { status } = &ev {
            Some((*status, g.pct, g.error.as_ref().map(|e| e.error.clone())))
        } else {
            None
        };
        g.events.push_back(ev);
        let len = g.event_base + g.events.len();
        drop(g);
        self.tx.send_replace(len);
        if let Some((status, pct, code)) = status {
            eprintln!(
                "{}",
                serde_json::json!({"event":"job_status","job":self.id,"kind":self.kind,"status":status,
                "pct":pct.round(),"elapsed_seconds":now().saturating_sub(self.started),"error_code":code})
            );
        }
    }

    pub fn progress(&self, pct: f32) {
        self.push(Event::Progress {
            pct: pct.clamp(0.0, 100.0),
        });
    }

    pub fn step(&self, msg: impl Into<String>) {
        self.push(Event::Step { msg: msg.into() });
    }

    pub fn activity(&self, msg: impl Into<String>) {
        self.push(Event::Activity { msg: msg.into() });
    }

    pub fn log(&self, msg: impl Into<String>) {
        self.push(Event::Log { msg: msg.into() });
    }

    pub fn result(&self, name: &str, data: serde_json::Value) {
        self.push(Event::Result {
            name: name.into(),
            data,
        });
    }

    pub fn status(&self) -> Status {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).status
    }

    pub fn summary(&self) -> JobSummary {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        JobSummary {
            id: self.id,
            kind: self.kind.clone(),
            title: self.title.clone(),
            resources: self.resources.clone(),
            status: g.status,
            pct: g.pct,
            step: g.step.clone(),
            error: g.error.clone(),
            started: self.started,
            finished: g.finished,
            events: g.event_base + g.events.len(),
            queue_order: self.order.load(Ordering::SeqCst),
            transfer: match self.transfer.load(Ordering::SeqCst) {
                1 => Some("active"),
                2 => Some("pausing"),
                3 => Some("paused"),
                _ => None,
            },
        }
    }

    /// Events from `from` onward, plus whether the job has reached a terminal state.
    pub fn events_since(&self, from: usize) -> (Vec<Event>, bool) {
        let (_, events, terminal) = self.event_window(from);
        (events, terminal)
    }

    /// Absolute cursor of the first returned event. Slow readers can skip
    /// evicted events without replaying the retained tail on every update.
    pub fn event_window(&self, from: usize) -> (usize, Vec<Event>, bool) {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let offset = from.saturating_sub(g.event_base).min(g.events.len());
        (
            g.event_base + offset,
            g.events.range(offset..).cloned().collect(),
            g.status.is_terminal(),
        )
    }

    /// Recover log messages that have rolled out of the SSE window, excluding
    /// everything already delivered or included in the accompanying live tail.
    pub fn earlier_log(&self, from: usize, until: usize) -> (Vec<Event>, bool) {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        (
            g.earlier
                .lines
                .iter()
                .filter(|(i, _)| *i >= from && *i < until)
                .map(|(_, ev)| ev.clone())
                .collect(),
            from < g.earlier.expired_before,
        )
    }

    pub fn subscribe(&self) -> watch::Receiver<usize> {
        self.tx.subscribe()
    }

    pub fn request_cancel(&self) {
        eprintln!(
            "{}",
            serde_json::json!({"event":"job_cancel_requested","job":self.id,"kind":self.kind})
        );
        self.cancel.cancel();
    }

    /// Long-running work should poll this (or `.cancelled().await`) and stop promptly.
    pub fn cancel_token(&self) -> CancellationToken {
        self.cancel.clone()
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// Wait until every earlier job holding one of this job's resources has finished.
    pub(crate) fn enable_transfer(&self, enabled: bool) {
        self.transfer.store(u64::from(enabled), Ordering::SeqCst);
    }
    // Called by the blocking uploader only, with no open data transfer.
    pub(crate) fn file_boundary(&self) -> bool {
        if self
            .transfer
            .compare_exchange(2, 3, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return false;
        }
        self.step("Paused at a file boundary");
        while self.transfer.load(Ordering::SeqCst) == 3 && !self.is_cancelled() {
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
        true
    }

    async fn wait_for_turn(&self, list: &Mutex<Vec<Arc<Job>>>) {
        let mut told = 0;
        while !self.is_cancelled() && self.status() == Status::Queued {
            // Claim under the same lock as register and reorder. A total
            // ordering across all resources prevents dependency cycles.
            {
                let jobs = list.lock().unwrap_or_else(|e| e.into_inner());
                let order = self.order.load(Ordering::SeqCst);
                let blocker = jobs
                    .iter()
                    .filter(|j| {
                        let state = j.status();
                        !state.is_terminal()
                            && j.id != self.id
                            && (state != Status::Queued || j.order.load(Ordering::SeqCst) < order)
                            && j.resources.iter().any(|r| self.resources.contains(r))
                    })
                    .min_by_key(|j| j.order.load(Ordering::SeqCst));
                if let Some(b) = blocker {
                    if told != b.id {
                        told = b.id;
                        self.step(format!("Waiting for job #{} ({})", b.id, b.title));
                    }
                } else {
                    self.push(Event::Status {
                        status: Status::Running,
                    });
                    return;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        }
    }

    fn fail(&self, e: &Error) {
        let e = e.to_box_error();
        self.push(Event::Error {
            error: e.error,
            message: e.message,
            recoverable: e.recoverable,
        });
        self.push(Event::Status {
            status: Status::Failed,
        });
    }
}

#[derive(Default)]
pub struct Jobs {
    list: Arc<Mutex<Vec<Arc<Job>>>>,
    next: AtomicU64,
    /// Where the record of jobs is kept, once there is a database.
    store: Arc<OnceLock<Db>>,
}

/// How many events of a job are kept in the record (the newest ones).
pub(crate) const KEPT_EVENTS: usize = 800;
pub(crate) const KEPT_JOBS: usize = 200;

/// Write a job's current state to the record. Failing to is never a reason to stop a job.
fn save(store: &OnceLock<Db>, job: &Job) {
    let Some(db) = store.get() else { return };
    let s = job.summary();
    let (base, events, _) = job.event_window(0);
    let earlier = {
        let g = job.inner.lock().unwrap_or_else(|e| e.into_inner());
        serde_json::to_string(&g.earlier).ok()
    };
    let result = db.with(|c| {
        c.execute(
            "INSERT INTO job_history(id, kind, title, resources, status, pct, step, error, started, finished, events, event_base, earlier_log)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT(id) DO UPDATE SET status = excluded.status, pct = excluded.pct, step = excluded.step,
                 error = excluded.error, finished = excluded.finished, events = excluded.events, event_base = excluded.event_base, earlier_log = excluded.earlier_log",
            rusqlite::params![
                s.id as i64,
                s.kind,
                s.title,
                serde_json::to_string(&s.resources).unwrap_or_default(),
                serde_json::to_string(&s.status).unwrap_or_default().trim_matches('"'),
                s.pct as f64,
                s.step,
                s.error.as_ref().and_then(|e| serde_json::to_string(e).ok()),
                s.started as i64,
                s.finished.map(|f| f as i64),
                serde_json::to_string(&events).unwrap_or_else(|_| "[]".into()),
                base as i64,
                earlier,
            ],
        )?;
        c.execute(
            "DELETE FROM job_history WHERE status IN ('done','failed','cancelled') AND id IN
                (SELECT id FROM job_history ORDER BY id DESC LIMIT -1 OFFSET ?1)",
            [KEPT_JOBS as i64],
        )?;
        Ok(())
    });
    if result.is_err() {
        eprintln!(
            "{}",
            serde_json::json!({"event":"job_history_save_failed","job":job.id})
        );
    }
}

impl Jobs {
    /// Keep a record of jobs in `db`, and bring back the ones from before a restart: finished
    /// ones as they were, ones that were still running as failed (they were cut off). Job
    /// numbers carry on from the last one, so a number saved elsewhere never means another job.
    pub fn attach(&self, db: Db) -> Result<(), Error> {
        type Row = (
            i64,
            String,
            String,
            String,
            String,
            f64,
            String,
            Option<String>,
            i64,
            Option<i64>,
            String,
            usize,
            Option<String>,
        );
        let rows: Vec<Row> = db.with(|c| {
            let mut s = c.prepare(
                "SELECT id, kind, title, resources, status, pct, step, error, started, finished, events, event_base, earlier_log FROM job_history ORDER BY id",
            )?;
            Ok(s.query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?, r.get(10)?, r.get::<_,i64>(11)?.max(0) as usize,r.get(12)?))
            })?
            .collect::<Result<_, _>>()?)
        })?;
        let mut list = self.list.lock().unwrap_or_else(|e| e.into_inner());
        let mut max: u64 = db.with(|c| {
            Ok(c.query_row("SELECT last_id FROM job_sequence", [], |r| {
                r.get::<_, i64>(0)
            })?
            .max(0) as u64)
        })?;
        let _ = self.store.set(db);
        for (
            id,
            kind,
            title,
            resources,
            status,
            pct,
            step,
            error,
            started,
            finished,
            events,
            mut event_base,
            earlier,
        ) in rows
        {
            let id = id as u64;
            max = max.max(id);
            let mut status: Status =
                serde_json::from_str(&format!("\"{status}\"")).unwrap_or(Status::Failed);
            let mut events: Vec<Event> = serde_json::from_str(&events).unwrap_or_default();
            let mut error: Option<BoxError> = error.and_then(|e| serde_json::from_str(&e).ok());
            let mut finished = finished.map(|f| f as u64);
            let interrupted = !status.is_terminal();
            if interrupted {
                let e = BoxError {
                    error: "INTERRUPTED".into(),
                    message: "RustyBox was restarted while this was running, so it was cut off."
                        .into(),
                    recoverable: true,
                };
                events.push(Event::Error {
                    error: e.error.clone(),
                    message: e.message.clone(),
                    recoverable: true,
                });
                events.push(Event::Status {
                    status: Status::Failed,
                });
                error = Some(e);
                status = Status::Failed;
                finished = Some(now());
            }
            let extra = events.len().saturating_sub(KEPT_EVENTS);
            events.drain(..extra);
            event_base += extra;
            let (tx, _rx) = watch::channel(event_base + events.len());
            let job = Arc::new(Job {
                id,
                kind,
                title,
                resources: serde_json::from_str(&resources).unwrap_or_default(),
                started: started as u64,
                inner: Mutex::new(Inner {
                    events: events.into(),
                    earlier: earlier
                        .and_then(|v| serde_json::from_str(&v).ok())
                        .unwrap_or(EarlierLog {
                            lines: VecDeque::new(),
                            expired_before: event_base,
                        }),
                    event_base,
                    status,
                    pct: pct as f32,
                    step,
                    error,
                    finished,
                }),
                tx,
                cancel: CancellationToken::new(),
                order: AtomicU64::new(id),
                transfer: AtomicU64::new(0),
            });
            if interrupted {
                save(&self.store, &job);
            }
            list.push(job);
        }
        self.next.fetch_max(max, Ordering::SeqCst);
        drop(list);
        Ok(())
    }

    /// Register a job. Fails with the job already holding one of the requested resources.
    pub fn create(
        &self,
        kind: &str,
        title: &str,
        resources: Vec<String>,
    ) -> Result<Arc<Job>, Arc<Job>> {
        self.register(kind, title, resources, false)
    }

    /// Register a job that waits its turn when a resource it needs is busy, instead of failing.
    pub fn create_queued(&self, kind: &str, title: &str, resources: Vec<String>) -> Arc<Job> {
        self.register(kind, title, resources, true)
            .unwrap_or_else(|j| j)
    }

    fn register(
        &self,
        kind: &str,
        title: &str,
        resources: Vec<String>,
        queue: bool,
    ) -> Result<Arc<Job>, Arc<Job>> {
        let mut list = self.list.lock().unwrap_or_else(|e| e.into_inner());
        let blockers: Vec<Arc<Job>> = list
            .iter()
            .filter(|j| {
                !j.status().is_terminal() && j.resources.iter().any(|r| resources.contains(r))
            })
            .cloned()
            .collect();
        if !queue && let Some(busy) = blockers.first() {
            return Err(busy.clone());
        }
        let queued = !blockers.is_empty();
        let first = if queued {
            Status::Queued
        } else {
            Status::Running
        };
        let (tx, _rx) = watch::channel(0usize);
        let id = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        let mut events = vec![Event::Status { status: first }];
        let mut step = String::new();
        if let Some(b) = blockers.first() {
            step = format!("Waiting for job #{} ({})", b.id, b.title);
            events.push(Event::Step { msg: step.clone() });
        }
        let job = Arc::new(Job {
            id,
            kind: kind.into(),
            title: title.into(),
            resources,
            started: now(),
            inner: Mutex::new(Inner {
                events: events.into(),
                earlier: EarlierLog::default(),
                event_base: 0,
                status: first,
                pct: 0.0,
                step,
                error: None,
                finished: None,
            }),
            tx,
            cancel: CancellationToken::new(),
            order: AtomicU64::new(id),
            transfer: AtomicU64::new(0),
        });
        eprintln!(
            "{}",
            serde_json::json!({"event":"job_created","job":id,"kind":kind,"status":first})
        );
        list.push(job.clone());
        save(&self.store, &job);
        // Keep the history bounded: drop the oldest finished jobs beyond 200.
        if list.len() > 200
            && let Some(pos) = list.iter().position(|j| j.status().is_terminal())
        {
            list.remove(pos);
        }
        Ok(job)
    }

    /// Run `work` for `job` as a task. Returning `Ok` finishes the job as done, `Err` as failed,
    /// and a cancel request stops the task and finishes it as cancelled.
    pub fn spawn<F, Fut>(&self, job: Arc<Job>, work: F)
    where
        F: FnOnce(Arc<Job>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<(), Error>> + Send + 'static,
    {
        let store = self.store.clone();
        let list = self.list.clone();
        tokio::spawn(async move {
            let token = job.cancel_token();
            let j2 = job.clone();
            let queue = list.clone();
            let fut = async move {
                j2.wait_for_turn(&queue).await;
                if j2.is_cancelled() {
                    return Ok(());
                }
                work(j2).await
            };
            // A panic in the work must end the job (and free its resources), not leave it
            // "running" for ever.
            let fut = futures_util::FutureExt::catch_unwind(std::panic::AssertUnwindSafe(fut));
            tokio::pin!(fut);
            tokio::select! {
                r = &mut fut => match r {
                    _ if token.is_cancelled() => {
                        job.push(Event::Status { status: Status::Cancelled });
                    }
                    Ok(Ok(())) => {
                        job.progress(100.0);
                        job.push(Event::Status { status: Status::Done });
                    }
                    Ok(Err(e)) => job.fail(&e),
                    Err(_) => job.fail(&Error::backend("The job stopped unexpectedly (an internal error); see the server log")),
                },
                _ = token.cancelled() => {
                    // A blocking worker can still be using FTP or deleting a file.
                    // Retain its resource lock until that operation has returned.
                    if matches!(job.kind.as_str(), "console" | "remove" | "audit") {
                        job.step("Cancelling: waiting for the current operation to stop");
                        let _ = fut.await;
                    }
                    job.step("Cancelled");
                    job.push(Event::Status { status: Status::Cancelled });
                }
            }
            // A client may remove a completed job as soon as its final SSE event arrives.
            // Serialize the last save with removal so it cannot recreate a deleted record.
            let list = list.lock().unwrap_or_else(|e| e.into_inner());
            if list.iter().any(|j| j.id == job.id) {
                save(&store, &job);
            }
        });
    }

    pub(crate) fn control(&self, id: u64, action: &str) -> Result<(), Error> {
        let list = self.list.lock().unwrap_or_else(|e| e.into_inner());
        let j = list
            .iter()
            .find(|j| j.id == id && j.transfer.load(Ordering::SeqCst) > 0 && !j.is_cancelled())
            .ok_or_else(|| Error::validation("Transfer unavailable"))?;
        match (j.status(), action) {
            (Status::Running, "pause" | "resume") => {
                j.transfer
                    .try_update(Ordering::SeqCst, Ordering::SeqCst, |v| match (v, action) {
                        (1, "pause") => Some(2),
                        (2 | 3, "resume") => Some(1),
                        _ => None,
                    })
                    .map_err(|_| Error::validation("Transfer state changed"))?;
                j.log(if action == "pause" {
                    "Pause requested at the next file boundary"
                } else {
                    "Resume requested"
                });
            }
            (Status::Queued, "earlier" | "later") => {
                let order = j.order.load(Ordering::SeqCst);
                let other = list
                    .iter()
                    .filter(|k| {
                        k.status() == Status::Queued
                            && k.transfer.load(Ordering::SeqCst) > 0
                            && !k.is_cancelled()
                            && k.resources
                                .iter()
                                .any(|r| r.starts_with("console:") && j.resources.contains(r))
                            && if action == "earlier" {
                                k.order.load(Ordering::SeqCst) < order
                            } else {
                                k.order.load(Ordering::SeqCst) > order
                            }
                    })
                    .min_by_key(|k| k.order.load(Ordering::SeqCst).abs_diff(order))
                    .ok_or_else(|| Error::validation("No transfer in that direction"))?;
                j.order
                    .store(other.order.swap(order, Ordering::SeqCst), Ordering::SeqCst);
            }
            _ => return Err(Error::validation("Invalid action for this transfer")),
        }
        Ok(())
    }
    /// Forget only the selected job records. Keep files and deployment evidence intact.
    pub fn forget(&self, ids: &[u64]) -> Result<usize, Error> {
        let ids: std::collections::HashSet<_> = ids.iter().copied().collect();
        if ids.is_empty() {
            return Err(Error::validation("Select finished jobs to remove"));
        }
        let mut list = self.list.lock().unwrap_or_else(|e| e.into_inner());
        for id in &ids {
            let job = list
                .iter()
                .find(|j| j.id == *id)
                .ok_or_else(|| Error::not_found(format!("No job #{id}")))?;
            if !job.status().is_terminal() {
                return Err(Error::conflict(format!("Job #{id} is still active")));
            }
        }
        if let Some(db) = self.store.get() {
            db.with(|c| {
                let tx = c.transaction()?;
                tx.execute(
                    "UPDATE job_sequence SET last_id = max(last_id, ?1)",
                    [self.next.load(Ordering::SeqCst) as i64],
                )?;
                for id in &ids {
                    tx.execute("DELETE FROM job_history WHERE id = ?1", [*id as i64])?;
                }
                tx.commit()?;
                Ok(())
            })?;
        }
        list.retain(|j| !ids.contains(&j.id));
        Ok(ids.len())
    }

    pub fn get(&self, id: u64) -> Option<Arc<Job>> {
        self.list
            .lock()
            .unwrap()
            .iter()
            .find(|j| j.id == id)
            .cloned()
    }

    /// Newest first.
    pub fn all(&self) -> Vec<Arc<Job>> {
        self.list
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .rev()
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forgetting_is_atomic_and_does_not_reuse_job_numbers() {
        let db = Db::open_memory().unwrap();
        let jobs = Jobs::default();
        jobs.attach(db.clone()).unwrap();
        let first = jobs.create("test", "failed", vec![]).unwrap();
        let last = jobs.create("test", "running", vec![]).unwrap();
        first.fail(&Error::backend("failed"));
        save(&jobs.store, &first);
        assert!(jobs.forget(&[first.id, last.id]).is_err());
        assert!(jobs.get(first.id).is_some());
        last.push(Event::Status {
            status: Status::Done,
        });
        save(&jobs.store, &last);
        assert_eq!(jobs.forget(&[last.id, first.id]).unwrap(), 2);
        let restored = Jobs::default();
        restored.attach(db).unwrap();
        assert!(restored.all().is_empty());
        assert!(restored.create("test", "new", vec![]).unwrap().id > last.id);
    }

    #[test]
    fn conflicts_only_on_shared_resources() {
        let jobs = Jobs::default();
        let a = jobs.create("t", "a", vec!["usb:/dev/sdb".into()]).unwrap();
        assert!(jobs.create("t", "b", vec!["console:x".into()]).is_ok());
        let busy = jobs
            .create("t", "c", vec!["usb:/dev/sdb".into(), "console:y".into()])
            .unwrap_err();
        assert_eq!(busy.id, a.id);
        a.push(Event::Status {
            status: Status::Done,
        });
        assert!(jobs.create("t", "d", vec!["usb:/dev/sdb".into()]).is_ok());
    }

    #[tokio::test]
    async fn transfer_order_and_pause() {
        let jobs = Jobs::default();
        let make = |name| {
            let j = jobs.create_queued("console", name, vec!["console:1".into()]);
            j.enable_transfer(true);
            j
        };
        let a = make("a");
        let b = make("b");
        let c = make("c");
        jobs.control(c.id, "earlier").unwrap();
        assert!(c.summary().queue_order < b.summary().queue_order);
        jobs.control(a.id, "pause").unwrap();
        let paused = a.clone();
        let h = std::thread::spawn(move || paused.file_boundary());
        for _ in 0..100 {
            if a.summary().transfer == Some("paused") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(a.summary().transfer, Some("paused"));
        jobs.control(a.id, "resume").unwrap();
        assert!(h.join().unwrap());
        a.push(Event::Status {
            status: Status::Done,
        });
        c.wait_for_turn(&jobs.list).await;
        assert_eq!(c.status(), Status::Running);
        assert_eq!(b.status(), Status::Queued);
    }

    #[tokio::test]
    async fn queued_jobs_wait_their_turn_in_order() {
        let jobs = Jobs::default();
        let first = jobs.create("t", "first", vec!["r".into()]).unwrap();
        let second = jobs.create_queued("t", "second", vec!["r".into()]);
        let third = jobs.create_queued("t", "third", vec!["r".into()]);
        assert_eq!(second.status(), Status::Queued);
        let order = Arc::new(Mutex::new(Vec::new()));
        for (j, n) in [(&second, 2), (&third, 3)] {
            let o = order.clone();
            jobs.spawn(j.clone(), move |_| async move {
                o.lock().unwrap_or_else(|e| e.into_inner()).push(n);
                Ok(())
            });
        }
        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        assert!(
            order.lock().unwrap_or_else(|e| e.into_inner()).is_empty(),
            "must not start while the first runs"
        );
        first.push(Event::Status {
            status: Status::Done,
        });
        for _ in 0..100 {
            if third.status().is_terminal() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(*order.lock().unwrap_or_else(|e| e.into_inner()), vec![2, 3]);
        assert_eq!(second.status(), Status::Done);
    }

    #[tokio::test]
    async fn job_history_survives_a_restart_and_numbers_are_not_reused() {
        let db = Db::open_memory().unwrap();
        let first = Jobs::default();
        first.attach(db.clone()).unwrap();
        let done = first.create("t", "finished", vec!["r".into()]).unwrap();
        first.spawn(done.clone(), |j| async move {
            j.log("did it");
            Ok(())
        });
        let cut_off = first.create("t", "running", vec!["x".into()]).unwrap();
        for _ in 0..50 {
            if done.status().is_terminal() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        // "Restart": a new registry over the same database.
        let second = Jobs::default();
        second.attach(db).unwrap();
        let old = second.get(done.id).expect("the finished job is remembered");
        assert_eq!(old.status(), Status::Done);
        assert!(
            old.events_since(0)
                .0
                .iter()
                .any(|e| matches!(e, Event::Log { msg } if msg == "did it"))
        );
        let interrupted = second.get(cut_off.id).unwrap();
        assert_eq!(interrupted.status(), Status::Failed);
        assert_eq!(interrupted.summary().error.unwrap().error, "INTERRUPTED");
        // The next job gets a number nobody has used, and resources of the dead job are free.
        let fresh = second.create("t", "new", vec!["x".into()]).unwrap();
        assert!(fresh.id > cut_off.id);
    }

    #[tokio::test]
    async fn a_panicking_job_fails_and_frees_its_resources() {
        let jobs = Jobs::default();
        let j = jobs.create("t", "boom", vec!["r".into()]).unwrap();
        jobs.spawn(j.clone(), |_| async {
            if true {
                panic!("boom");
            }
            Ok(())
        });
        for _ in 0..50 {
            if j.status().is_terminal() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert_eq!(j.status(), Status::Failed);
        assert!(jobs.create("t", "next", vec!["r".into()]).is_ok());
    }

    #[tokio::test]
    async fn cancelling_console_work_keeps_the_resource_until_the_worker_stops() {
        let jobs = Jobs::default();
        let job = jobs
            .create("console", "transfer", vec!["console:1".into()])
            .unwrap();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
        jobs.spawn(job.clone(), move |_| async move {
            let _ = started_tx.send(());
            let _ = stop_rx.await;
            Ok(())
        });
        started_rx.await.unwrap();
        job.request_cancel();
        tokio::task::yield_now().await;
        assert!(
            jobs.create("console", "next", vec!["console:1".into()])
                .is_err()
        );
        stop_tx.send(()).unwrap();
        for _ in 0..50 {
            if job.status().is_terminal() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(job.status(), Status::Cancelled);
        assert!(
            jobs.create("console", "next", vec!["console:1".into()])
                .is_ok()
        );
    }

    #[test]
    fn bounded_history_has_absolute_cursors_across_restart() {
        let db = Db::open_memory().unwrap();
        let jobs = Jobs::default();
        jobs.attach(db.clone()).unwrap();
        let j = jobs.create("test", "many events", vec![]).unwrap();
        for n in 0..5000 {
            j.log(format!("line {n}"));
        }
        let (base, events, _) = j.event_window(1);
        assert_eq!(events.len(), KEPT_EVENTS);
        assert_eq!(base, 5001 - KEPT_EVENTS);
        let cursor = j.summary().events;
        j.log("tail");
        assert_eq!(j.event_window(cursor).1.len(), 1);
        j.push(Event::Status {
            status: Status::Done,
        });
        save(&jobs.store, &j);
        let restored = Jobs::default();
        restored.attach(db).unwrap();
        let (start, delta, terminal) = restored.get(j.id).unwrap().event_window(cursor);
        assert_eq!(start, cursor);
        assert_eq!(delta.len(), 2);
        assert!(terminal);
    }

    #[test]
    fn transfer_steps_survive_progress_churn_and_restart() {
        let db = Db::open_memory().unwrap();
        let jobs = Jobs::default();
        jobs.attach(db.clone()).unwrap();
        let job = jobs.create("console", "test", vec![]).unwrap();
        job.step("Checking space");
        let cursor = job.summary().events;
        job.log("First file verified");
        for n in 1..1300 {
            job.progress(n as f32 / 14.0);
        }
        job.push(Event::Status {
            status: Status::Done,
        });
        save(&jobs.store, &job);
        let restored = Jobs::default();
        restored.attach(db).unwrap();
        let j = restored.get(job.id).unwrap();
        let (base, _, _) = j.event_window(0);
        let (earlier, dropped) = j.earlier_log(0, base);
        assert!(!dropped);
        assert_eq!(earlier.len(), 2);
        assert!(
            matches!(j.earlier_log(cursor,base).0.as_slice(),[Event::Log{msg}] if msg=="First file verified")
        );
        assert!(j.earlier_log(base, base).0.is_empty());
    }

    #[test]
    fn repeated_progress_is_not_logged_twice() {
        let jobs = Jobs::default();
        let j = jobs.create("t", "p", vec![]).unwrap();
        let before = j.summary().events;
        j.progress(10.0);
        j.progress(10.0);
        j.progress(10.0);
        assert_eq!(j.summary().events, before + 1);
    }

    #[test]
    fn unchanged_steps_are_not_repeated_between_progress_updates() {
        let jobs = Jobs::default();
        let j = jobs.create("t", "transfer", vec![]).unwrap();
        j.step("Uploading Data0000");
        for pct in [1.0, 2.0, 3.0] {
            j.progress(pct);
            j.step("Uploading Data0000");
        }
        j.step("Verifying Data0000");
        j.step("Uploading Data0000");
        let steps: Vec<_> = j
            .events_since(0)
            .0
            .into_iter()
            .filter_map(|ev| {
                if let Event::Step { msg } = ev {
                    Some(msg)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(
            steps,
            vec![
                "Uploading Data0000",
                "Verifying Data0000",
                "Uploading Data0000"
            ]
        );
        assert_eq!(j.summary().pct, 3.0);
    }

    #[tokio::test]
    async fn spawn_reports_done_failed_and_cancelled() {
        let jobs = Jobs::default();
        let ok = jobs.create("t", "ok", vec![]).unwrap();
        jobs.spawn(ok.clone(), |_| async { Ok(()) });
        let bad = jobs.create("t", "bad", vec![]).unwrap();
        jobs.spawn(bad.clone(), |_| async { Err(Error::validation("nope")) });
        let slow = jobs.create("t", "slow", vec![]).unwrap();
        jobs.spawn(slow.clone(), |_| async {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            Ok(())
        });
        slow.request_cancel();
        for _ in 0..50 {
            if [&ok, &bad, &slow].iter().all(|j| j.status().is_terminal()) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert_eq!(ok.status(), Status::Done);
        assert_eq!(bad.status(), Status::Failed);
        assert_eq!(bad.summary().error.unwrap().message, "nope");
        assert_eq!(slow.status(), Status::Cancelled);
    }
}
