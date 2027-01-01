//! The transfer queue: workers take the queued files one by one, each on an
//! SFTP session of its own over the connection's one SSH login. A queued
//! directory is expanded into its files by the worker that takes it.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use eftipi_remote::{ErrorKind, Server, Session, path};
use serde::{Deserialize, Serialize};

use crate::local;
use crate::session::LogKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Direction {
    Upload,
    Download,
}

/// What to do when the target file exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Exists {
    #[default]
    Ask,
    Overwrite,
    OverwriteIfNewer,
    OverwriteIfDifferentSize,
    OverwriteIfDifferentSizeOrNewer,
    /// Continue a partial file: appends what's missing.
    Resume,
    Rename,
    Skip,
}

impl Exists {
    pub const ALL: [Exists; 8] = [
        Exists::Ask,
        Exists::Overwrite,
        Exists::OverwriteIfNewer,
        Exists::OverwriteIfDifferentSize,
        Exists::OverwriteIfDifferentSizeOrNewer,
        Exists::Resume,
        Exists::Rename,
        Exists::Skip,
    ];

    /// Common size and time rules for copies and same-pane moves.
    pub fn skip_reason(
        self,
        source: (u64, Option<SystemTime>),
        target: (u64, Option<SystemTime>),
    ) -> Option<&'static str> {
        // SFTP modification times have whole-second resolution.
        let seconds = |time: Option<SystemTime>| {
            time.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
        };
        match self {
            Self::OverwriteIfDifferentSize | Self::OverwriteIfDifferentSizeOrNewer
                if source.0 != target.0 =>
            {
                None
            }
            Self::OverwriteIfDifferentSize => Some("the sizes are equal"),
            Self::OverwriteIfNewer | Self::OverwriteIfDifferentSizeOrNewer
                if seconds(source.1) <= seconds(target.1) =>
            {
                Some("the target isn't older")
            }
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Exists::Ask => "Ask",
            Exists::Overwrite => "Overwrite",
            Exists::OverwriteIfNewer => "Overwrite if source newer",
            Exists::OverwriteIfDifferentSize => "Overwrite if different size",
            Exists::OverwriteIfDifferentSizeOrNewer => {
                "Overwrite if different size or source newer"
            }
            Exists::Resume => "Resume",
            Exists::Rename => "Rename",
            Exists::Skip => "Skip",
        }
    }
}

/// Both sides of a file that exists already, for the user to decide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub source_size: u64,
    pub source_modified: Option<SystemTime>,
    pub target_size: u64,
    pub target_modified: Option<SystemTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Queued,
    Active,
    /// Waits for the user: the target exists.
    Asking(Conflict),
    Done,
    Skipped(String),
    Failed(String),
    Cancelled,
}

impl State {
    pub fn finished(&self) -> bool {
        matches!(
            self,
            State::Done | State::Skipped(_) | State::Failed(_) | State::Cancelled
        )
    }
}

#[derive(Debug, Clone)]
pub struct Item {
    pub id: u64,
    /// The first ID allocated for this copy operation, shared by its descendants.
    pub batch: u64,
    pub direction: Direction,
    /// The server the remote path is on, as the connection names it.
    pub server: String,
    pub local: PathBuf,
    pub remote: String,
    pub is_dir: bool,
    /// The size of the source, as far as known.
    pub size: u64,
    pub done: u64,
    pub state: State,
    /// Override for this file or its copy operation.
    pub exists: Option<Exists>,
    pub started: Option<Instant>,
    /// Where the transfer started, for the speed of a resumed one.
    pub resumed_from: u64,
    pub finished_at: Option<Instant>,
    cancel: Arc<AtomicBool>,
}

impl Item {
    /// Bytes per second.
    pub fn speed(&self) -> Option<f64> {
        let started = self.started?;
        let elapsed = self
            .finished_at
            .unwrap_or_else(Instant::now)
            .duration_since(started)
            .as_secs_f64();
        (elapsed > 0.2).then(|| (self.done - self.resumed_from) as f64 / elapsed)
    }
}

#[derive(Default)]
pub struct Queue {
    pub items: Vec<Item>,
    next_id: u64,
    pub policy: Exists,
    /// Directories whose listing changed, for the UI to refresh.
    pub changed_local: Vec<PathBuf>,
    pub changed_remote: Vec<String>,
    /// For the message log.
    pub log: Vec<(LogKind, String)>,
    generation: u64,
}

impl Queue {
    fn item(&mut self, id: u64) -> Option<&mut Item> {
        self.items.iter_mut().find(|i| i.id == id)
    }
}

struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
}

pub struct Transfers {
    shared: Arc<Shared>,
    workers: Vec<JoinHandle<()>>,
}

/// A transfer to add to the queue; what's saved of the queue between runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewItem {
    pub direction: Direction,
    pub local: PathBuf,
    pub remote: String,
    pub is_dir: bool,
    pub size: u64,
}

impl Transfers {
    pub fn new(policy: Exists) -> Self {
        Self {
            shared: Arc::new(Shared {
                queue: Mutex::new(Queue {
                    policy,
                    ..Queue::default()
                }),
                wake: Condvar::new(),
            }),
            workers: Vec::new(),
        }
    }

    pub fn queue(&self) -> MutexGuard<'_, Queue> {
        self.shared.queue.lock().expect("queue mutex")
    }

    /// Starts `count` workers on `connection`.
    pub fn start(&mut self, connection: Arc<dyn Server>, count: usize, ctx: egui::Context) {
        self.stop();
        let generation = self.queue().generation;
        for n in 0..count.max(1) {
            let shared = self.shared.clone();
            let connection = connection.clone();
            let ctx = ctx.clone();
            let handle = thread::Builder::new()
                .name(format!("transfer-{n}"))
                .spawn(move || worker(shared, connection, generation, ctx))
                .expect("spawning a transfer thread");
            self.workers.push(handle);
        }
    }

    /// Ends the workers; what they transfer fails, the rest stays queued.
    pub fn stop(&mut self) {
        {
            let mut queue = self.queue();
            queue.generation += 1;
            for item in &queue.items {
                if item.state == State::Active {
                    item.cancel.store(true, Ordering::SeqCst);
                }
            }
        }
        self.shared.wake.notify_all();
        // Not joined: a worker may be inside a blocking call; it notices
        // the new generation when it returns.
        self.workers.clear();
    }

    pub fn add(&self, server: &str, items: Vec<NewItem>) {
        self.add_with(server, items, None);
    }

    /// Adds transfers that treat an existing target as `exists` says, not
    /// as the policy does. Returns their ids.
    pub fn add_with(&self, server: &str, items: Vec<NewItem>, exists: Option<Exists>) -> Vec<u64> {
        let mut queue = self.queue();
        let mut ids = Vec::new();
        let batch = queue.next_id;
        for new in items {
            let id = queue.next_id;
            queue.next_id += 1;
            queue.items.push(item(id, batch, server, new, exists));
            ids.push(id);
        }
        drop(queue);
        self.shared.wake.notify_all();
        ids
    }

    /// The state of the transfer `id`, if it's still in the queue.
    pub fn state_of(&self, id: u64) -> Option<State> {
        self.queue()
            .items
            .iter()
            .find(|i| i.id == id)
            .map(|i| i.state.clone())
    }

    pub fn cancel(&self, id: u64) {
        let mut queue = self.queue();
        if let Some(item) = queue.item(id) {
            match item.state {
                State::Active => item.cancel.store(true, Ordering::SeqCst),
                State::Queued | State::Asking(_) => item.state = State::Cancelled,
                _ => {}
            }
        }
    }

    pub fn cancel_all(&self) {
        let mut queue = self.queue();
        for item in &mut queue.items {
            match item.state {
                State::Active => item.cancel.store(true, Ordering::SeqCst),
                State::Queued | State::Asking(_) => item.state = State::Cancelled,
                _ => {}
            }
        }
    }

    /// Queues every failed or cancelled transfer again.
    pub fn retry_failed(&self) {
        let ids: Vec<u64> = self
            .queue()
            .items
            .iter()
            .filter(|i| matches!(i.state, State::Failed(_) | State::Cancelled))
            .map(|i| i.id)
            .collect();
        for id in ids {
            self.retry(id);
        }
    }

    /// Move waiting items without merging independent copy operations.
    pub fn move_waiting_to(&self, server: &str, destination: &Transfers) {
        let waiting: Vec<_> = self
            .queue()
            .items
            .extract_if(.., |i| i.state == State::Queued && i.server == server)
            .collect();
        if waiting.is_empty() {
            return;
        }
        // IDs are local to each queue. Preserve both ordering and per-file answers.
        let mut batches = std::collections::HashMap::new();
        let mut queue = destination.queue();
        for mut item in waiting {
            item.id = queue.next_id;
            queue.next_id += 1;
            item.batch = *batches.entry(item.batch).or_insert(item.id);
            queue.items.push(item);
        }
        drop(queue);
        destination.shared.wake.notify_all();
    }

    /// What's still to do, to keep for the next run: with the server.
    pub fn unfinished(&self) -> Vec<(String, NewItem)> {
        self.queue()
            .items
            .iter()
            .filter(|i| matches!(i.state, State::Queued | State::Active | State::Asking(_)))
            .map(|i| {
                (
                    i.server.clone(),
                    NewItem {
                        direction: i.direction,
                        local: i.local.clone(),
                        remote: i.remote.clone(),
                        is_dir: i.is_dir,
                        size: i.size,
                    },
                )
            })
            .collect()
    }

    /// Queues a failed or cancelled transfer again.
    pub fn retry(&self, id: u64) {
        let mut queue = self.queue();
        if let Some(item) = queue.item(id)
            && matches!(item.state, State::Failed(_) | State::Cancelled)
        {
            item.state = State::Queued;
            item.cancel = Arc::new(AtomicBool::new(false));
            item.done = 0;
        }
        drop(queue);
        self.shared.wake.notify_all();
    }

    pub fn remove_finished(&self) {
        self.queue().items.retain(|i| !i.state.finished());
    }

    pub fn remove(&self, id: u64) {
        let mut queue = self.queue();
        if let Some(item) = queue.item(id) {
            item.cancel.store(true, Ordering::SeqCst);
        }
        queue
            .items
            .retain(|i| i.id != id || i.state == State::Active);
    }

    /// Apply the answer to one file or the rest of its copy operation.
    pub fn decide(&self, id: u64, action: Exists, all: bool) {
        let mut queue = self.queue();
        let Some(current) = queue.item(id) else {
            return;
        };
        let batch = current.batch;
        for item in &mut queue.items {
            if item.id != id && !(all && item.batch == batch) {
                continue;
            }
            match item.state {
                State::Asking(_) => {
                    item.exists = Some(action);
                    item.state = State::Queued;
                }
                State::Queued | State::Active if item.exists.is_none() => {
                    item.exists = Some(action);
                }
                _ => {}
            }
        }
        drop(queue);
        self.shared.wake.notify_all();
    }
}

impl Drop for Transfers {
    fn drop(&mut self) {
        self.stop();
    }
}

fn item(id: u64, batch: u64, server: &str, new: NewItem, exists: Option<Exists>) -> Item {
    Item {
        id,
        batch,
        direction: new.direction,
        server: server.to_owned(),
        local: new.local,
        remote: new.remote,
        is_dir: new.is_dir,
        size: new.size,
        done: 0,
        state: State::Queued,
        exists,
        started: None,
        resumed_from: 0,
        finished_at: None,
        cancel: Arc::new(AtomicBool::new(false)),
    }
}

/// How a transfer ended.
enum Outcome {
    Done,
    Skipped(String),
    Ask(Conflict),
    /// A directory, and what it holds.
    Expanded(Vec<NewItem>),
    Failed(String),
    Cancelled,
    /// The connection is gone: the item goes back to the queue.
    Lost(String),
}

fn worker(shared: Arc<Shared>, connection: Arc<dyn Server>, generation: u64, ctx: egui::Context) {
    let server = connection.name().to_owned();
    let log = |kind, text: String| {
        shared
            .queue
            .lock()
            .expect("queue mutex")
            .log
            .push((kind, text));
        ctx.request_repaint();
    };
    let mut sftp: Option<Box<dyn Session>> = None;
    loop {
        let mut job = {
            let mut queue = shared.queue.lock().expect("queue mutex");
            loop {
                if queue.generation != generation {
                    return;
                }
                let next = queue
                    .items
                    .iter_mut()
                    .find(|i| i.state == State::Queued && i.server == server);
                if let Some(item) = next {
                    item.state = State::Active;
                    item.started = Some(Instant::now());
                    item.finished_at = None;
                    item.done = 0;
                    item.resumed_from = 0;
                    break item.clone();
                }
                queue = shared.wake.wait(queue).expect("queue mutex");
            }
        };
        ctx.request_repaint();
        // The session opens with the first transfer.
        let session = match &mut sftp {
            Some(session) => session,
            None => match connection.open() {
                Ok(session) => sftp.insert(session),
                Err(e) => {
                    log(LogKind::Error, e.message.clone());
                    finish(&shared, job.id, Outcome::Lost(e.message));
                    return;
                }
            },
        };
        let policy = shared.queue.lock().expect("queue mutex").policy;
        let outcome = run(session, &shared, &mut job, policy, &ctx);
        let what = match job.direction {
            Direction::Upload => format!("{} -> {}", job.local.display(), job.remote),
            Direction::Download => format!("{} -> {}", job.remote, job.local.display()),
        };
        match &outcome {
            Outcome::Done if !job.is_dir => {
                log(LogKind::Response, format!("Transferred {what}"));
            }
            Outcome::Failed(e) | Outcome::Lost(e) => {
                log(LogKind::Error, format!("Transferring {what}: {e}"));
            }
            _ => {}
        }
        let lost = matches!(outcome, Outcome::Lost(_));
        finish(&shared, job.id, outcome);
        ctx.request_repaint();
        if lost {
            return;
        }
    }
}

fn finish(shared: &Shared, id: u64, outcome: Outcome) {
    let mut queue = shared.queue.lock().expect("queue mutex");
    let Some(index) = queue.items.iter().position(|i| i.id == id) else {
        return;
    };
    let item = &mut queue.items[index];
    item.finished_at = Some(Instant::now());
    let (direction, local, remote) = (item.direction, item.local.clone(), item.remote.clone());
    let server = item.server.clone();
    match outcome {
        Outcome::Done => item.state = State::Done,
        Outcome::Skipped(why) => item.state = State::Skipped(why),
        // A parallel worker may have started before the batch decision.
        Outcome::Ask(_) if item.exists.is_some_and(|action| action != Exists::Ask) => {
            item.state = State::Queued;
        }
        Outcome::Ask(conflict) => item.state = State::Asking(conflict),
        Outcome::Failed(e) => item.state = State::Failed(e),
        Outcome::Cancelled => item.state = State::Cancelled,
        // Back to the queue, for when the connection is back.
        Outcome::Lost(_) => {
            item.state = State::Queued;
            item.started = None;
        }
        Outcome::Expanded(children) => {
            let (batch, exists) = (item.batch, item.exists);
            item.state = State::Done;
            for (position, new) in (index + 1..).zip(children) {
                let id = queue.next_id;
                queue.next_id += 1;
                queue
                    .items
                    .insert(position, self::item(id, batch, &server, new, exists));
            }
        }
    }
    let finished = queue.items[index].state == State::Done;
    if finished {
        match direction {
            Direction::Download => {
                if let Some(parent) = local.parent() {
                    queue.changed_local.push(parent.to_owned());
                }
            }
            Direction::Upload => queue.changed_remote.push(path::parent(&remote)),
        }
    }
    drop(queue);
    shared.wake.notify_all();
}

/// Insert a number before the last extension, including for names like .env.
pub(crate) fn numbered_path(path: &Path, number: u64) -> PathBuf {
    let mut name = path.file_stem().unwrap_or_default().to_os_string();
    name.push(format!(" {number}"));
    if let Some(extension) = path.extension() {
        name.push(".");
        name.push(extension);
    }
    path.with_file_name(name)
}

fn rename_target(
    session: &mut dyn Session,
    shared: &Shared,
    job: &mut Item,
) -> Result<(), eftipi_remote::Error> {
    for number in 1.. {
        if job.cancel.load(Ordering::SeqCst) {
            return Err(eftipi_remote::Error::cancelled());
        }
        match job.direction {
            Direction::Download => {
                let candidate = numbered_path(&job.local, number);
                match fs::File::create_new(&candidate) {
                    Ok(_) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => {
                        return Err(eftipi_remote::Error::new(format!(
                            "creating {}: {e}",
                            candidate.display()
                        )));
                    }
                }
                job.local = candidate;
                if let Some(item) = shared.queue.lock().expect("queue mutex").item(job.id) {
                    item.local.clone_from(&job.local);
                }
            }
            Direction::Upload => {
                let candidate = numbered_path(Path::new(&job.remote), number)
                    .to_string_lossy()
                    .into_owned();
                let checked_at = Instant::now();
                if session.stat(&candidate)?.is_some() {
                    continue;
                }
                // Claim the name under the queue lock, accounting for uploads that
                // finished while the server was answering the stat request.
                let mut queue = shared.queue.lock().expect("queue mutex");
                if queue.items.iter().any(|other| {
                    other.direction == Direction::Upload
                        && other.server == job.server
                        && other.remote == candidate
                        && (!other.state.finished()
                            || other.finished_at.is_some_and(|at| at >= checked_at))
                }) {
                    continue;
                }
                job.remote = candidate;
                if let Some(item) = queue.item(job.id) {
                    item.remote.clone_from(&job.remote);
                }
            }
        }
        return Ok(());
    }
    unreachable!()
}

fn run(
    sftp: &mut Box<dyn Session>,
    shared: &Shared,
    job: &mut Item,
    policy: Exists,
    ctx: &egui::Context,
) -> Outcome {
    let lost_or_failed = |e: eftipi_remote::Error| match e.kind {
        ErrorKind::Cancelled => Outcome::Cancelled,
        ErrorKind::Disconnected => Outcome::Lost(e.message),
        _ => Outcome::Failed(e.message),
    };
    let cancel = job.cancel.clone();
    let cancelled = || cancel.load(Ordering::SeqCst);
    let action = job.exists.unwrap_or(policy);
    match (job.direction, job.is_dir) {
        (Direction::Download, true) => {
            if let Err(e) = fs::create_dir_all(&job.local) {
                return Outcome::Failed(format!("creating {}: {e}", job.local.display()));
            }
            let entries = match sftp.walk(&job.remote, &cancelled) {
                Ok(entries) => entries,
                Err(e) => return lost_or_failed(e),
            };
            let mut children = Vec::new();
            for (relative, entry) in entries {
                let local = relative
                    .split('/')
                    .fold(job.local.clone(), |p, part| p.join(part));
                if entry.is_dir() && !entry.symlink {
                    if let Err(e) = fs::create_dir_all(&local) {
                        return Outcome::Failed(format!("creating {}: {e}", local.display()));
                    }
                } else if entry.kind == eftipi_remote::EntryKind::File {
                    children.push(NewItem {
                        direction: Direction::Download,
                        local,
                        remote: path::join(&job.remote, &relative),
                        is_dir: false,
                        size: entry.size,
                    });
                }
            }
            Outcome::Expanded(children)
        }
        (Direction::Upload, true) => {
            if let Err(e) = sftp.mkdir_all(&job.remote) {
                return lost_or_failed(e);
            }
            let entries = match local::walk(&job.local) {
                Ok(entries) => entries,
                Err(e) => return Outcome::Failed(format!("reading {}: {e}", job.local.display())),
            };
            let mut children = Vec::new();
            for (relative, is_dir) in entries {
                if cancelled() {
                    return Outcome::Cancelled;
                }
                let remote = relative.components().fold(job.remote.clone(), |p, c| {
                    path::join(&p, &c.as_os_str().to_string_lossy())
                });
                let local = job.local.join(&relative);
                if is_dir {
                    if let Err(e) = sftp.mkdir_all(&remote) {
                        return lost_or_failed(e);
                    }
                } else {
                    let size = fs::metadata(&local).map_or(0, |m| m.len());
                    children.push(NewItem {
                        direction: Direction::Upload,
                        local,
                        remote,
                        is_dir: false,
                        size,
                    });
                }
            }
            Outcome::Expanded(children)
        }
        (direction, false) => {
            // The source, and the target if it exists.
            let remote = match sftp.stat(&job.remote) {
                Ok(remote) => remote,
                Err(e) => return lost_or_failed(e),
            };
            let local = if direction == Direction::Download && action == Exists::Rename {
                // A dangling link also occupies the target name.
                match fs::symlink_metadata(&job.local) {
                    Ok(metadata) => Some(metadata),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                    Err(e) => {
                        return Outcome::Failed(format!("checking {}: {e}", job.local.display()));
                    }
                }
            } else {
                fs::metadata(&job.local).ok()
            };
            let (source, target) = match direction {
                Direction::Download => {
                    let Some(remote) = remote else {
                        return Outcome::Failed("the file is gone".into());
                    };
                    let source = (remote.size, remote.modified);
                    let target = local.map(|m| (m.len(), m.modified().ok()));
                    (source, target)
                }
                Direction::Upload => {
                    let Some(local) = local else {
                        return Outcome::Failed("the file is gone".into());
                    };
                    let source = (local.len(), local.modified().ok());
                    let target = remote.map(|r| (r.size, r.modified));
                    (source, target)
                }
            };
            set_size(shared, job.id, source.0);
            let offset = match target {
                None => 0,
                Some((target_size, target_modified)) => match action {
                    Exists::Ask => {
                        return Outcome::Ask(Conflict {
                            source_size: source.0,
                            source_modified: source.1,
                            target_size,
                            target_modified,
                        });
                    }
                    Exists::Overwrite => 0,
                    Exists::Skip => return Outcome::Skipped("the file exists".into()),
                    Exists::Rename => {
                        if let Err(e) = rename_target(sftp.as_mut(), shared, job) {
                            return lost_or_failed(e);
                        }
                        0
                    }
                    Exists::OverwriteIfNewer
                    | Exists::OverwriteIfDifferentSize
                    | Exists::OverwriteIfDifferentSizeOrNewer => {
                        if let Some(reason) =
                            action.skip_reason(source, (target_size, target_modified))
                        {
                            return Outcome::Skipped(reason.into());
                        }
                        0
                    }
                    Exists::Resume if target_size < source.0 => target_size,
                    Exists::Resume if target_size == source.0 => {
                        return Outcome::Skipped("the file is complete".into());
                    }
                    // Bigger than the source: no part of it.
                    Exists::Resume => 0,
                },
            };
            let mut last = Instant::now();
            let mut counted = offset;
            let mut progress = |done: u64| {
                throttle(direction, done.saturating_sub(counted));
                counted = done;
                if last.elapsed().as_millis() >= 100 {
                    last = Instant::now();
                    if let Some(item) = shared.queue.lock().expect("queue mutex").item(job.id) {
                        item.done = done;
                    }
                    ctx.request_repaint();
                }
                !cancelled()
            };
            {
                let mut queue = shared.queue.lock().expect("queue mutex");
                if let Some(item) = queue.item(job.id) {
                    item.done = offset;
                    item.resumed_from = offset;
                }
            }
            let result = match direction {
                Direction::Download => {
                    if let Some(parent) = job.local.parent()
                        && let Err(e) = fs::create_dir_all(parent)
                    {
                        return Outcome::Failed(format!("creating {}: {e}", parent.display()));
                    }
                    sftp.download(&job.remote, &job.local, offset, &mut progress)
                }
                Direction::Upload => sftp.upload(&job.local, &job.remote, offset, &mut progress),
            };
            match result {
                Ok(done) => {
                    if let Some(item) = shared.queue.lock().expect("queue mutex").item(job.id) {
                        item.done = done;
                    }
                    Outcome::Done
                }
                Err(e) => lost_or_failed(e),
            }
        }
    }
}

/// The speed limits, in bytes per second (0: none), downloads and uploads,
/// for all transfers together.
static LIMITS: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

/// When the bytes counted so far may have gone, by the limit: a transfer
/// that's ahead of it waits.
static PACE: Mutex<[Option<Instant>; 2]> = Mutex::new([None, None]);

fn slot(direction: Direction) -> usize {
    match direction {
        Direction::Download => 0,
        Direction::Upload => 1,
    }
}

/// Sets the speed limit of `direction` in bytes per second; 0 for none.
pub fn set_limit(direction: Direction, bytes_per_second: u64) {
    LIMITS[slot(direction)].store(bytes_per_second, Ordering::Relaxed);
}

/// Waits as long as `bytes` more take at the speed limit, less what's left
/// of the time before: transfers share the limit.
fn throttle(direction: Direction, bytes: u64) {
    let limit = LIMITS[slot(direction)].load(Ordering::Relaxed);
    if limit == 0 || bytes == 0 {
        return;
    }
    let wait = {
        let mut pace = PACE.lock().expect("pace mutex");
        pace_for(&mut pace[slot(direction)], Instant::now(), bytes, limit)
    };
    if !wait.is_zero() {
        thread::sleep(wait);
    }
}

/// How long to wait after `bytes` at `limit` bytes per second, `at` being
/// when what went before may have gone. A pause doesn't save up: at most a
/// quarter second of credit.
fn pace_for(at: &mut Option<Instant>, now: Instant, bytes: u64, limit: u64) -> Duration {
    let credit = now.checked_sub(Duration::from_millis(250)).unwrap_or(now);
    let from = at.unwrap_or(now).max(credit);
    let next = from + Duration::from_secs_f64(bytes as f64 / limit as f64);
    *at = Some(next);
    next.saturating_duration_since(now)
}

fn set_size(shared: &Shared, id: u64, size: u64) {
    if let Some(item) = shared.queue.lock().expect("queue mutex").item(id) {
        item.size = size;
    }
}

#[cfg(test)]
mod tests {
    use eftipi_remote::testserver::TestServer;

    use super::*;

    /// Waits until no transfer is queued or active.
    fn settle(transfers: &Transfers) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let busy = transfers
                .queue()
                .items
                .iter()
                .any(|i| matches!(i.state, State::Queued | State::Active));
            if !busy {
                return;
            }
            assert!(Instant::now() < deadline, "transfers didn't finish");
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn states(transfers: &Transfers) -> Vec<(String, State)> {
        transfers
            .queue()
            .items
            .iter()
            .filter(|i| !i.is_dir)
            .map(|i| (i.remote.clone(), i.state.clone()))
            .collect()
    }

    #[test]
    fn numbered_names_preserve_extensions() {
        for (input, expected) in [
            ("report.txt", "report 1.txt"),
            ("dir/file", "dir/file 1"),
            (".env", ".env 1"),
            ("archive.tar.gz", "archive.tar 1.gz"),
        ] {
            assert_eq!(numbered_path(Path::new(input), 1), Path::new(expected));
        }
    }

    #[test]
    fn numbered_copies_and_conditional_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let served = dir.path().join("served");
        let server = TestServer::start(&served, &dir.path().join("known_hosts"));
        let connection =
            eftipi_remote::connect(&eftipi_remote::Params::Sftp(server.params())).unwrap();
        let name = connection.name().to_owned();
        let mut transfers = Transfers::new(Exists::Rename);
        transfers.start(connection, 2, egui::Context::default());
        let local = dir.path().join("report.txt");
        let remote = served.join("report.txt");
        fs::write(&local, "local").unwrap();
        fs::write(&remote, "other").unwrap();
        let item = |direction| NewItem {
            direction,
            local: local.clone(),
            remote: "/report.txt".into(),
            is_dir: false,
            size: 5,
        };
        for (direction, folder, content) in [
            (Direction::Upload, served.as_path(), "local"),
            (Direction::Download, dir.path(), "other"),
        ] {
            fs::write(folder.join("report 1.txt"), "existing").unwrap();
            transfers.add(&name, vec![item(direction), item(direction)]);
            settle(&transfers);
            assert!(states(&transfers).iter().all(|(_, s)| *s == State::Done));
            assert_eq!(
                fs::read_to_string(folder.join("report 1.txt")).unwrap(),
                "existing"
            );
            for i in [2, 3] {
                let path = format!("report {i}.txt");
                assert_eq!(fs::read_to_string(folder.join(&path)).unwrap(), content);
                assert!(transfers.queue().items.iter().any(|t| match direction {
                    Direction::Upload => t.remote == format!("/{path}"),
                    Direction::Download => t.local == folder.join(&path),
                }));
            }
            transfers.remove_finished();
        }
        assert_eq!(fs::read_to_string(&local).unwrap(), "local");
        assert_eq!(fs::read_to_string(&remote).unwrap(), "other");

        let copy = |action| {
            let id = transfers.add_with(&name, vec![item(Direction::Upload)], Some(action))[0];
            settle(&transfers);
            transfers.state_of(id).unwrap()
        };
        let modified = |file: &Path, secs| {
            fs::File::open(file)
                .unwrap()
                .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
                .unwrap();
        };
        modified(&local, 2000);
        modified(&remote, 1000);
        assert!(matches!(
            copy(Exists::OverwriteIfDifferentSize),
            State::Skipped(_)
        ));
        assert_eq!(copy(Exists::OverwriteIfDifferentSizeOrNewer), State::Done);
        assert_eq!(fs::read_to_string(&remote).unwrap(), "local");
        modified(&local, 1000);
        modified(&remote, 2000);
        assert!(matches!(
            copy(Exists::OverwriteIfDifferentSizeOrNewer),
            State::Skipped(_)
        ));
        fs::write(&local, "different").unwrap();
        modified(&local, 1000);
        assert_eq!(copy(Exists::OverwriteIfDifferentSizeOrNewer), State::Done);
        fs::write(&local, "abc").unwrap();
        assert_eq!(copy(Exists::OverwriteIfDifferentSize), State::Done);
        assert_eq!(fs::read_to_string(&remote).unwrap(), "abc");
    }

    #[test]
    fn speed_limit_paces() {
        let start = Instant::now() + Duration::from_secs(1);
        let mut at = None;
        // 1000 bytes/s: 500 bytes are half a second ahead.
        assert_eq!(
            pace_for(&mut at, start, 500, 1000),
            Duration::from_millis(500)
        );
        // Another 500 at once: a second ahead.
        assert_eq!(pace_for(&mut at, start, 500, 1000), Duration::from_secs(1));
        // After a long pause only a quarter second counts as credit.
        let later = start + Duration::from_secs(10);
        assert_eq!(
            pace_for(&mut at, later, 500, 1000),
            Duration::from_millis(250)
        );
    }

    #[test]
    fn apply_to_all_stays_in_the_current_batch() {
        let transfers = Transfers::new(Exists::Ask);
        let file = |name: &str| NewItem {
            direction: Direction::Download,
            local: PathBuf::from(name),
            remote: format!("/{name}"),
            is_dir: false,
            size: 1,
        };
        let conflict = || {
            Outcome::Ask(Conflict {
                source_size: 1,
                source_modified: None,
                target_size: 1,
                target_modified: None,
            })
        };
        let ids = transfers.add_with(
            "server",
            vec![
                file("a"),
                file("b"),
                file("c"),
                file("d"),
                NewItem {
                    is_dir: true,
                    ..file("dir")
                },
            ],
            None,
        );
        let other = transfers.add_with("server", vec![file("other")], None)[0];
        for id in [ids[0], ids[1], other] {
            finish(&transfers.shared, id, conflict());
        }
        transfers.queue().item(ids[2]).unwrap().state = State::Active;
        transfers.decide(ids[0], Exists::Skip, true);
        finish(&transfers.shared, ids[2], conflict());
        finish(
            &transfers.shared,
            ids[4],
            Outcome::Expanded(vec![file("dir/child")]),
        );
        transfers.add("server", vec![file("next")]);
        let queue = transfers.queue();
        assert_eq!(queue.policy, Exists::Ask);
        for item in &queue.items {
            if item.id == other {
                assert!(matches!(item.state, State::Asking(_)));
                assert_eq!(item.exists, None);
            } else if item.remote == "/next" {
                assert_eq!(item.exists, None);
            } else if !item.is_dir {
                assert_eq!(item.exists, Some(Exists::Skip));
                assert_eq!(item.state, State::Queued);
            }
        }
    }

    #[test]
    fn waiting_transfers_move_and_are_kept() {
        let transfers = Transfers::new(Exists::Ask);
        let item = |name: &str| NewItem {
            direction: Direction::Upload,
            local: PathBuf::from(name),
            remote: format!("/{name}"),
            is_dir: false,
            size: 1,
        };
        transfers.add("a", vec![item("1"), item("2")]);
        transfers.add("b", vec![item("3")]);
        assert_eq!(transfers.unfinished().len(), 3);
        transfers.add_with("a", vec![item("4")], Some(Exists::Skip));
        let destination = Transfers::new(Exists::Ask);
        destination.add("a", vec![item("0")]);
        transfers.move_waiting_to("a", &destination);
        let queue = destination.queue();
        assert_eq!(queue.items.len(), 4);
        assert_ne!(queue.items[0].batch, queue.items[1].batch);
        assert_eq!(queue.items[1].batch, queue.items[2].batch);
        assert_ne!(queue.items[2].batch, queue.items[3].batch);
        assert_eq!(queue.items[3].exists, Some(Exists::Skip));
        assert_eq!(transfers.unfinished(), vec![("b".to_owned(), item("3"))]);
    }

    #[test]
    fn directories_up_and_down_with_conflicts() {
        let dir = std::env::temp_dir().join(format!("eftipi-tq-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let server = TestServer::start(&dir.join("served"), &dir.join("known_hosts"));
        let connection =
            eftipi_remote::connect(&eftipi_remote::Params::Sftp(server.params())).unwrap();
        let name = connection.name().to_owned();

        // A tree to upload.
        let source = dir.join("source");
        fs::create_dir_all(source.join("sub/deeper")).unwrap();
        fs::write(source.join("a.txt"), "alpha").unwrap();
        fs::write(source.join("sub/b.txt"), vec![7u8; 300_000]).unwrap();
        fs::write(source.join("sub/deeper/c.txt"), "gamma").unwrap();

        let mut transfers = Transfers::new(Exists::Ask);
        transfers.start(connection.clone(), 2, egui::Context::default());
        transfers.add(
            &name,
            vec![NewItem {
                direction: Direction::Upload,
                local: source.clone(),
                remote: "/tree".into(),
                is_dir: true,
                size: 0,
            }],
        );
        settle(&transfers);
        assert!(
            states(&transfers).iter().all(|(_, s)| *s == State::Done),
            "{:?}",
            states(&transfers)
        );
        let served = dir.join("served/tree");
        assert_eq!(
            fs::read(served.join("sub/b.txt")).unwrap(),
            vec![7u8; 300_000]
        );
        assert_eq!(
            fs::read_to_string(served.join("sub/deeper/c.txt")).unwrap(),
            "gamma"
        );
        assert!(
            transfers
                .queue()
                .changed_remote
                .contains(&"/tree/sub".to_owned())
        );

        // Down again into a fresh directory, where one file is half there.
        let target = dir.join("target");
        fs::create_dir_all(target.join("sub")).unwrap();
        fs::write(target.join("sub/b.txt"), vec![7u8; 1000]).unwrap();
        transfers.remove_finished();
        transfers.add(
            &name,
            vec![NewItem {
                direction: Direction::Download,
                local: target.clone(),
                remote: "/tree".into(),
                is_dir: true,
                size: 0,
            }],
        );
        settle(&transfers);
        // The half file waits for the user; the others are done.
        let asking: Vec<_> = transfers
            .queue()
            .items
            .iter()
            .filter(|i| matches!(i.state, State::Asking(_)))
            .map(|i| (i.id, i.remote.clone()))
            .collect();
        assert_eq!(asking.len(), 1, "{:?}", states(&transfers));
        assert_eq!(asking[0].1, "/tree/sub/b.txt");
        assert_eq!(
            fs::read_to_string(target.join("sub/deeper/c.txt")).unwrap(),
            "gamma"
        );
        transfers.decide(asking[0].0, Exists::Resume, false);
        settle(&transfers);
        assert_eq!(
            fs::read(target.join("sub/b.txt")).unwrap(),
            vec![7u8; 300_000]
        );
        let resumed = transfers
            .queue()
            .items
            .iter()
            .find(|i| i.id == asking[0].0)
            .map(|i| (i.resumed_from, i.done, i.state.clone()))
            .unwrap();
        assert_eq!(resumed, (1000, 300_000, State::Done));

        // Skip and overwrite-if-newer as the policy.
        transfers.remove_finished();
        transfers.queue().policy = Exists::Skip;
        let item = || NewItem {
            direction: Direction::Download,
            local: target.join("a.txt"),
            remote: "/tree/a.txt".into(),
            is_dir: false,
            size: 5,
        };
        transfers.add(&name, vec![item()]);
        settle(&transfers);
        assert!(matches!(states(&transfers)[0].1, State::Skipped(_)));
        transfers.remove_finished();
        transfers.queue().policy = Exists::OverwriteIfNewer;
        transfers.add(&name, vec![item()]);
        settle(&transfers);
        // Same time (the download kept the server's): not newer.
        assert!(
            matches!(states(&transfers)[0].1, State::Skipped(_)),
            "{:?}",
            states(&transfers)
        );

        // A missing source fails; retry is possible.
        transfers.remove_finished();
        transfers.add(
            &name,
            vec![NewItem {
                direction: Direction::Download,
                local: target.join("nope"),
                remote: "/tree/nope".into(),
                is_dir: false,
                size: 0,
            }],
        );
        settle(&transfers);
        assert!(matches!(states(&transfers)[0].1, State::Failed(_)));

        // Items of another server wait for it.
        transfers.remove_finished();
        transfers.add("elsewhere", vec![item()]);
        thread::sleep(Duration::from_millis(200));
        assert_eq!(states(&transfers)[0].1, State::Queued);

        transfers.stop();
        connection.disconnect();
        let _ = fs::remove_dir_all(&dir);
    }
}
