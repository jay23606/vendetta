//! Connections waiting for their next request, parked in one poller, and the
//! pool of threads that answer them: a connection holds a thread only while
//! it is answered, one at a time, in order. The pool grows while every
//! thread is busy, so a long call never holds up another connection. The
//! worker's control socket and the coordinator serve their connections here.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    os::fd::BorrowedFd,
    sync::{Arc, Mutex, OnceLock, Weak},
    thread::{self, JoinHandle, ThreadId},
    time::{Duration, Instant},
};
use vendetta_protocol_rt::poller::{Event, Events, PollMode, Poller};

/// A parked connection's side of the bargain.
pub trait Connection: Send + 'static {
    /// The descriptor that becomes readable with its next request or end.
    fn fd(&self) -> BorrowedFd<'_>;
    /// A second descriptor that wakes it when readable, such as a queue's
    /// wake: watched in the same poller, no poller nested in another.
    fn wake(&self) -> Option<BorrowedFd<'_>> {
        None
    }
    /// Whether [`Self::fd`] is watched for room to write as well, while
    /// what it wrote waits in the socket's buffer.
    fn writing(&self) -> bool {
        false
    }
    /// Answers what it has to read, leaving nothing read but unanswered:
    /// parked again, it wakes only for more. False once it ended.
    fn serve(&mut self) -> bool;
    /// It waited `idle` with no request: it lets go of what it kept.
    fn idle(&mut self);
    /// Whether [`Self::quick`] is asked before a ready connection is handed
    /// to a pool thread.
    const QUICK: bool = false;
    /// On the poller's thread, when its descriptor is ready: does what
    /// takes no time and waits on nothing, such as sending what is queued,
    /// and says whether it is still open; none hands it to a pool thread.
    /// Asked only when [`Self::QUICK`].
    fn quick(&mut self) -> Option<bool> {
        None
    }
    /// When it is served again though nothing came: a connection with work
    /// of its own on a clock (pings, what changed since it last looked).
    fn due(&self) -> Option<Instant> {
        None
    }
    /// It ended, or the server stops: its last word.
    fn end(self);
}

type Job = Box<dyn FnOnce() + Send>;

thread_local! {
    /// This pool thread's job said it is finishing.
    static FINISHING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Threads that run jobs, as many as are busy plus a few kept warm, and at
/// most `most`.
/// Hand-written for what the pool crates lack: a job can go back to the
/// thread that ran its connection last (`run_on`), keeping the connection's
/// memory in one malloc arena; growth is held back, 8 threads at once and
/// then one each 2 ms while a job waits (a burst otherwise started 77); and a
/// thread finishing a job counts as free (`finishing`).
pub struct Pool {
    name: &'static str,
    state: Mutex<PoolState>,
    /// How long an unneeded thread waits for a job before it ends.
    keep: Duration,
    /// Threads kept however idle.
    warm: usize,
    /// Threads started at once for jobs no idle thread takes; past them, a
    /// job waits [`Self::grow_after`] for one to come free before another
    /// starts ([`Self::grow`]), so a burst of quick jobs starts no crowd.
    quick: usize,
    grow_after: Duration,
    /// Threads at most: past them a job waits for one to come free.
    most: usize,
    /// A connection goes back to the thread that ran it last
    /// ([`Self::run_on`]), and a job wakes the longest idle thread. Else a
    /// job wakes the thread idle the shortest, so the threads a burst
    /// started end while a few connections keep one or two busy.
    pinned: bool,
    /// Wakes the poller that grows the pool ([`Park::run`]), for a job
    /// queued from outside it ([`Self::run`]).
    waker: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

#[derive(Default)]
struct PoolState {
    /// Each with when it was queued.
    jobs: VecDeque<(Job, Instant)>,
    /// Idle threads, the longest idle first.
    sleepers: VecDeque<thread::Thread>,
    /// Jobs given to one idle thread ([`Pool::run_on`]).
    pinned: HashMap<ThreadId, Job>,
    /// Threads whose job is all but done ([`Pool::finishing`]): each takes
    /// the next job queued rather than a new thread.
    finishing: usize,
    /// Sleepers woken for a queued job that have not yet taken it: free,
    /// as [`Pool::grow`] counts, so a job they take starts no thread nor
    /// wakes the poller for one.
    woken: usize,
    threads: Vec<JoinHandle<()>>,
    /// When [`Pool::grow`] last started a thread.
    grown: Option<Instant>,
    /// A thread could not be started: none is tried again until then.
    no_threads_until: Option<Instant>,
    stop: bool,
}

/// How long the pool waits to start a thread again after one failed.
const SPAWN_RETRY: Duration = Duration::from_secs(1);

impl Pool {
    pub fn new(
        name: &'static str,
        keep: Duration,
        warm: usize,
        quick: usize,
        grow_after: Duration,
        most: usize,
        pinned: bool,
    ) -> Arc<Self> {
        Arc::new(Self {
            name,
            state: Mutex::new(PoolState::default()),
            keep,
            warm,
            quick,
            grow_after,
            most,
            pinned,
            waker: OnceLock::new(),
        })
    }

    /// Runs `job` on `on` when that thread is idle, else as [`Self::run`].
    pub fn run_on(self: &Arc<Self>, job: Job, on: Option<ThreadId>) {
        let mut state = self.state.lock().unwrap();
        if let Some(id) = on.filter(|_| self.pinned)
            && let Some(at) = state.sleepers.iter().position(|t| t.id() == id)
            && let Some(sleeper) = state.sleepers.remove(at)
        {
            state.pinned.insert(id, job);
            sleeper.unpark();
            return;
        }
        self.queue(&mut state, job);
    }

    /// Runs `job` on an idle thread, or a new one while fewer than `quick`
    /// run; else it waits for [`Self::grow`], whose poller it wakes.
    pub fn run(self: &Arc<Self>, job: Job) {
        let mut state = self.state.lock().unwrap();
        self.queue(&mut state, job);
        let waits = state.jobs.len() > state.sleepers.len() + state.finishing + state.woken;
        drop(state);
        if waits && let Some(wake) = self.waker.get() {
            wake();
        }
    }

    fn queue(self: &Arc<Self>, state: &mut PoolState, job: Job) {
        state.jobs.push_back((job, Instant::now()));
        if state.jobs.len() <= state.sleepers.len() + state.finishing {
            let sleeper = if self.pinned {
                state.sleepers.pop_front()
            } else {
                state.sleepers.pop_back()
            };
            if let Some(sleeper) = sleeper {
                state.woken += 1;
                sleeper.unpark();
            }
            return;
        }
        state.threads.retain(|thread| !thread.is_finished());
        if state.threads.len() < self.quick.min(self.most) {
            self.spawn(state);
        }
    }

    /// False when no thread could be started, now or lately.
    fn spawn(self: &Arc<Self>, state: &mut PoolState) -> bool {
        let now = Instant::now();
        if state.no_threads_until.is_some_and(|until| now < until) {
            return false;
        }
        state.no_threads_until = None;
        let pool = self.clone();
        match vendetta_instance::Builder::new()
            .name(self.name.into())
            .spawn(move || pool.work())
        {
            Ok(thread) => {
                state.threads.push(thread);
                true
            }
            // No thread to be had: an idle one takes it once free, and
            // none is tried for a while.
            Err(error) => {
                eprintln!("{}: no thread for a job: {error}", self.name);
                state.no_threads_until = Some(now + SPAWN_RETRY);
                false
            }
        }
    }

    /// Starts a thread while a job has waited `grow_after` with every
    /// thread busy, one each `grow_after`: a long call never holds up the
    /// jobs behind it for long, and a burst of quick ones starts few. When
    /// to look again, while any job waits.
    pub fn grow(self: &Arc<Self>) -> Option<Instant> {
        let mut state = self.state.lock().unwrap();
        let now = Instant::now();
        let free = state.sleepers.len() + state.finishing + state.woken;
        let waiting = state.jobs.get(free).map(|(_, queued)| *queued)?;
        if self.most != usize::MAX {
            state.threads.retain(|thread| !thread.is_finished());
            // At the most: a thread that comes free takes the job.
            if state.threads.len() >= self.most {
                return None;
            }
        }
        let due = (waiting + self.grow_after)
            .max(state.grown.map_or(now, |at| at + self.grow_after))
            .max(state.no_threads_until.unwrap_or(now));
        if now < due {
            return Some(due);
        }
        if self.spawn(&mut state) {
            state.grown = Some(now);
        }
        // Looked at again once the new thread could have taken a job.
        let next = now + self.grow_after;
        Some(state.no_threads_until.map_or(next, |until| next.max(until)))
    }

    fn work(&self) {
        let me = thread::current();
        let mut state = self.state.lock().unwrap();
        loop {
            let job = state
                .pinned
                .remove(&me.id())
                .or_else(|| state.jobs.pop_front().map(|(job, _)| job));
            if let Some(job) = job {
                drop(state);
                job();
                state = self.state.lock().unwrap();
                if FINISHING.replace(false) {
                    state.finishing -= 1;
                }
                continue;
            }
            if state.stop {
                return;
            }
            state.sleepers.push_back(me.clone());
            let until = Instant::now() + self.keep;
            let timed_out = loop {
                drop(state);
                thread::park_timeout(until.saturating_duration_since(Instant::now()));
                state = self.state.lock().unwrap();
                // Still listed: not woken (a timeout, or a spurious wake).
                let Some(at) = state.sleepers.iter().position(|t| t.id() == me.id()) else {
                    if !state.pinned.contains_key(&me.id()) {
                        state.woken = state.woken.saturating_sub(1);
                    }
                    break false;
                };
                if state.stop || Instant::now() >= until {
                    state.sleepers.remove(at);
                    break true;
                }
            };
            let alive = state.threads.iter().filter(|t| !t.is_finished()).count();
            if timed_out
                && state.jobs.is_empty()
                && !state.pinned.contains_key(&me.id())
                && alive > self.warm
            {
                return;
            }
        }
    }

    /// Says, from a job, that it is all but done: what it does still takes
    /// no time worth another thread.
    pub fn finishing(&self) {
        if !FINISHING.replace(true) {
            self.state.lock().unwrap().finishing += 1;
        }
    }

    /// Threads alive now.
    pub fn threads(&self) -> usize {
        let state = self.state.lock().unwrap();
        state.threads.iter().filter(|t| !t.is_finished()).count()
    }

    /// Ends idle threads, and waits for busy ones but those `left(thread)`
    /// names, which end on their own.
    pub fn end(&self, left: impl Fn(ThreadId) -> bool) {
        let threads = {
            let mut state = self.state.lock().unwrap();
            state.stop = true;
            for sleeper in state.sleepers.drain(..) {
                sleeper.unpark();
            }
            std::mem::take(&mut state.threads)
        };
        for thread in threads {
            while !thread.is_finished() && !left(thread.thread().id()) {
                thread::sleep(Duration::from_millis(20));
            }
            if thread.is_finished() {
                let _ = thread.join();
            }
        }
    }
}

/// Where connections wait for their next request.
pub struct Park<C: Connection> {
    poller: Poller,
    parked: Mutex<Parked<C>>,
    pool: Arc<Pool>,
    /// A pool its connections queue jobs on, grown by its poller too
    /// ([`Self::grows`]).
    also: OnceLock<Arc<Pool>>,
    /// A connection idle this long lets go of what it kept ([`Connection::idle`]).
    idle_after: Duration,
}

struct Parked<C> {
    closed: bool,
    next: u64,
    waiting: HashMap<u64, Slot<C>>,
    /// Connections being answered, by key.
    out: HashSet<u64>,
    /// When the poller wakes next to let idle connections go: none while
    /// it waits for requests alone.
    deadline: Option<Instant>,
    /// Due connections being served together ([`Round`]).
    rounds: Vec<Arc<Round<C>>>,
    /// Waits the poller has set out on, each until a fixed time or event.
    #[cfg(test)]
    waits: u64,
}

/// Connections due together, served one after another, so a round of
/// clock turns wakes one thread, not one each. A turn that runs past
/// [`ROUND_TURN`] (a write that waits) brings another thread for the rest,
/// so it holds up none of them for long.
struct Round<C> {
    left: Mutex<VecDeque<(u64, Slot<C>)>>,
    /// When its last turn began.
    turned: Mutex<Instant>,
}

/// How long a round's turn may take before another thread serves the rest.
const ROUND_TURN: Duration = Duration::from_millis(20);

struct Slot<C> {
    connection: C,
    since: Instant,
    released: bool,
    /// The thread that answered it last: it answers it again when idle, so
    /// what the connection keeps stays in that thread's malloc arena rather
    /// than each call freeing into another thread's, under its lock.
    thread: Option<ThreadId>,
}

impl<C: Connection> Park<C> {
    pub fn new(pool: Arc<Pool>, idle_after: Duration) -> std::io::Result<Arc<Self>> {
        let poller = Poller::new()?;
        Ok(Arc::new_cyclic(|park: &Weak<Self>| {
            let park = park.clone();
            // The first park of a pool grows it for jobs run from outside.
            let _ = pool.waker.set(Box::new(move || {
                if let Some(park) = park.upgrade() {
                    park.poke();
                }
            }));
            Self {
                poller,
                parked: Mutex::new(Parked {
                    closed: false,
                    next: 0,
                    waiting: HashMap::new(),
                    out: HashSet::new(),
                    deadline: None,
                    rounds: Vec::new(),
                    #[cfg(test)]
                    waits: 0,
                }),
                pool,
                also: OnceLock::new(),
                idle_after,
            }
        }))
    }

    /// Grows `pool` too, as its own: its connections queue jobs there.
    pub fn grows(self: &Arc<Self>, pool: Arc<Pool>) {
        if Arc::ptr_eq(&pool, &self.pool) {
            return;
        }
        let park = Arc::downgrade(self);
        let _ = pool.waker.set(Box::new(move || {
            if let Some(park) = park.upgrade() {
                park.poke();
            }
        }));
        let _ = self.also.set(pool);
    }

    /// Watches `connection`'s descriptors for its next request, first
    /// `added`, else again.
    fn watch(&self, key: u64, connection: &C, added: bool) -> std::io::Result<()> {
        let arm = |fd: BorrowedFd<'_>, interest| {
            if added {
                self.poller.add(&fd, interest, PollMode::Oneshot)
            } else {
                self.poller.modify(&fd, interest, PollMode::Oneshot)
            }
        };
        let key = (key as usize) << 1;
        arm(
            connection.fd(),
            if connection.writing() {
                Event::all(key)
            } else {
                Event::readable(key)
            },
        )?;
        if let Some(wake) = connection.wake() {
            arm(wake, Event::readable(key | 1))?;
        }
        Ok(())
    }

    fn unwatch(&self, connection: &C) {
        self.poller.delete(&connection.fd());
        if let Some(wake) = connection.wake() {
            self.poller.delete(&wake);
        }
    }

    /// Parks a new connection until its first request.
    pub fn add(self: &Arc<Self>, connection: C) {
        let mut parked = self.parked.lock().unwrap();
        if parked.closed {
            drop(parked);
            connection.end();
            return;
        }
        let key = parked.next;
        parked.next += 1;
        if self.watch(key, &connection, true).is_err() {
            drop(parked);
            self.unwatch(&connection);
            connection.end();
            return;
        }
        parked.waiting.insert(
            key,
            Slot {
                connection,
                since: Instant::now(),
                released: false,
                thread: None,
            },
        );
        self.wait_for(parked, key);
    }

    /// Answers connections as their requests come, until [`Self::close`].
    pub fn run(self: &Arc<Self>) {
        let mut events = Events::new();
        loop {
            let wait = {
                let mut parked = self.parked.lock().unwrap();
                if parked.closed {
                    break;
                }
                parked.deadline = parked
                    .waiting
                    .values()
                    .filter_map(|slot| slot.wake(self.idle_after))
                    .min();
                parked
                    .rounds
                    .retain(|round| !round.left.lock().unwrap().is_empty());
                let stuck = parked
                    .rounds
                    .iter()
                    .map(|round| *round.turned.lock().unwrap() + ROUND_TURN)
                    .min();
                let grow = self.pool.grow();
                let also = self.also.get().and_then(|pool| pool.grow());
                #[cfg(test)]
                {
                    parked.waits += 1;
                }
                parked
                    .deadline
                    .into_iter()
                    .chain(stuck)
                    .chain(grow)
                    .chain(also)
                    .min()
                    .map(|deadline| deadline.saturating_duration_since(Instant::now()))
            };
            self.poller.wait(&mut events, wait);
            let mut parked = self.parked.lock().unwrap();
            if parked.closed {
                break;
            }
            let mut ready = Vec::new();
            for event in events.iter() {
                let key = (event.key >> 1) as u64;
                // Gone: out being let go of; it is armed again once back.
                if let Some(slot) = parked.waiting.remove(&key) {
                    parked.out.insert(key);
                    if C::QUICK {
                        ready.push((key, slot));
                    } else {
                        self.dispatch(key, slot, true);
                    }
                }
            }
            let now = Instant::now();
            let due: Vec<u64> = parked
                .waiting
                .iter()
                .filter(|(_, slot)| slot.connection.due().is_some_and(|due| now >= due))
                .map(|(key, _)| *key)
                .collect();
            let due: VecDeque<(u64, Slot<C>)> = due
                .into_iter()
                .filter_map(|key| {
                    let slot = parked.waiting.remove(&key)?;
                    parked.out.insert(key);
                    Some((key, slot))
                })
                .collect();
            // A round whose turn runs long: another thread serves the rest.
            for round in &parked.rounds {
                // One lock at a time: its server takes `left`, then `turned`.
                let stuck = now >= *round.turned.lock().unwrap() + ROUND_TURN;
                if stuck && !round.left.lock().unwrap().is_empty() {
                    *round.turned.lock().unwrap() = now;
                    let (park, round) = (self.clone(), round.clone());
                    self.pool.run(Box::new(move || park.serve_round(&round)));
                }
            }
            if !due.is_empty() {
                let on = due[0].1.thread;
                let round = Arc::new(Round {
                    left: Mutex::new(due),
                    turned: Mutex::new(now),
                });
                parked.rounds.push(round.clone());
                let park = self.clone();
                self.pool
                    .run_on(Box::new(move || park.serve_round(&round)), on);
            }
            let idle: Vec<u64> = parked
                .waiting
                .iter()
                .filter(|(_, slot)| !slot.released && now >= slot.since + self.idle_after)
                .map(|(key, _)| *key)
                .collect();
            for key in idle {
                if let Some(slot) = parked.waiting.remove(&key) {
                    parked.out.insert(key);
                    self.dispatch(key, slot, false);
                }
            }
            drop(parked);
            // What takes no time is done here, saving a hand-off.
            for (key, mut slot) in ready {
                match slot.connection.quick() {
                    Some(open) => self.back(key, slot, open),
                    None => self.dispatch(key, slot, true),
                }
            }
        }
        // Stopping: every waiting connection ends here; those being
        // answered end on their threads.
        let waiting: Vec<_> = {
            let mut parked = self.parked.lock().unwrap();
            parked.waiting.drain().collect()
        };
        for (_, slot) in waiting {
            self.unwatch(&slot.connection);
            slot.connection.end();
        }
    }

    /// Serves what is left of `round`, one after another.
    fn serve_round(&self, round: &Round<C>) {
        loop {
            let (key, slot, last) = {
                let mut left = round.left.lock().unwrap();
                let Some((key, slot)) = left.pop_front() else {
                    return;
                };
                *round.turned.lock().unwrap() = Instant::now();
                (key, slot, left.is_empty())
            };
            self.turn(key, slot, true, last);
        }
    }

    /// Hands `slot` to a thread: to answer it when `readable`, else to let
    /// go of what it kept while idle.
    fn dispatch(self: &Arc<Self>, key: u64, slot: Slot<C>, readable: bool) {
        let park = self.clone();
        let on = slot.thread;
        self.pool
            .run_on(Box::new(move || park.turn(key, slot, readable, true)), on);
    }

    /// On a pool thread: answers `slot` when `readable`, else lets go of
    /// what it kept while idle; `last` of its job's.
    fn turn(&self, key: u64, mut slot: Slot<C>, readable: bool, last: bool) {
        slot.thread = Some(thread::current().id());
        let open = if readable {
            slot.released = false;
            slot.connection.serve()
        } else {
            slot.connection.idle();
            slot.released = true;
            true
        };
        if readable {
            slot.since = Instant::now();
        }
        // Parked again, what is left takes no time; an end (the
        // session's cleanup) may, so it counts as busy.
        if open && last {
            self.pool.finishing();
        }
        self.back(key, slot, open);
    }

    /// A connection answered: parked again, or ended.
    fn back(&self, key: u64, slot: Slot<C>, open: bool) {
        let mut parked = self.parked.lock().unwrap();
        parked.out.remove(&key);
        if !open || parked.closed {
            drop(parked);
            self.unwatch(&slot.connection);
            slot.connection.end();
            return;
        }
        // Armed again, it reports a request already waiting.
        if self.watch(key, &slot.connection, false).is_err() {
            drop(parked);
            self.unwatch(&slot.connection);
            slot.connection.end();
            return;
        }
        parked.waiting.insert(key, slot);
        self.wait_for(parked, key);
    }

    /// The waiting connection `key`'s idle or due time comes before the
    /// poller's next wake, if any: the poller wakes to wait for it too.
    fn wait_for(&self, mut parked: std::sync::MutexGuard<'_, Parked<C>>, key: u64) {
        let deadline = slot_deadline(&parked, key, self.idle_after);
        let sooner = deadline.is_some_and(|at| parked.deadline.is_none_or(|next| at < next));
        if sooner {
            parked.deadline = deadline;
        }
        drop(parked);
        if sooner {
            self.poke();
        }
    }

    fn poke(&self) {
        self.poller.wake();
    }

    /// Stops [`Self::run`]: waiting connections end, and those being
    /// answered end once answered.
    pub fn close(&self) {
        self.parked.lock().unwrap().closed = true;
        self.poke();
    }

    /// Connections open now, waiting or being answered.
    pub fn len(&self) -> usize {
        let parked = self.parked.lock().unwrap();
        parked.waiting.len() + parked.out.len()
    }

    /// No connection open now.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl<C: Connection> Slot<C> {
    /// When it is next taken though nothing came: it lets go of what it
    /// kept, unless it did, or it is due.
    fn wake(&self, idle_after: Duration) -> Option<Instant> {
        let idle = (!self.released).then(|| self.since + idle_after);
        match (idle, self.connection.due()) {
            (Some(idle), Some(due)) => Some(idle.min(due)),
            (idle, due) => idle.or(due),
        }
    }
}

/// When the waiting connection `key` is next taken though nothing came.
fn slot_deadline<C: Connection>(
    parked: &Parked<C>,
    key: u64,
    idle_after: Duration,
) -> Option<Instant> {
    parked
        .waiting
        .get(&key)
        .and_then(|slot| slot.wake(idle_after))
}

/// A parked connection's stream, read by one deadline per frame, which
/// its reader sets before each: a client that trickles a frame, or stops
/// inside it, holds its thread no longer.
pub struct Frames {
    pub stream: std::os::unix::net::UnixStream,
    /// How long a frame may take.
    pub stalled: Duration,
    pub deadline: Instant,
}

impl std::io::Read for Frames {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        std::io::Read::read(
            &mut vendetta_protocol_rt::bounded::Within::new(&self.stream, self.deadline),
            buf,
        )
    }
}

/// Whether `fd` has something to read, or has closed, now.
pub fn readable_now(fd: BorrowedFd<'_>) -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let now = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    poll(&mut [PollFd::new(&fd, PollFlags::IN)], Some(&now)).is_ok_and(|ready| ready > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsFd;
    use std::sync::atomic::Ordering;
    use std::{
        io::{BufRead, BufReader, Write},
        os::unix::net::UnixStream,
        sync::atomic::AtomicUsize,
    };

    /// Echoes each line; counts its ends and idles.
    struct Echo {
        reader: BufReader<UnixStream>,
        ended: Arc<AtomicUsize>,
        idled: Arc<AtomicUsize>,
    }

    impl Connection for Echo {
        fn fd(&self) -> BorrowedFd<'_> {
            self.reader.get_ref().as_fd()
        }
        fn serve(&mut self) -> bool {
            loop {
                let mut line = String::new();
                if self.reader.read_line(&mut line).unwrap_or(0) == 0 {
                    return false;
                }
                if line.trim() == "slow" {
                    thread::sleep(Duration::from_millis(500));
                }
                if self.reader.get_mut().write_all(line.as_bytes()).is_err() {
                    return false;
                }
                if self.reader.buffer().is_empty() {
                    return true;
                }
            }
        }
        fn idle(&mut self) {
            self.idled.fetch_add(1, Ordering::AcqRel);
        }
        fn end(self) {
            self.ended.fetch_add(1, Ordering::AcqRel);
        }
    }

    fn park(idle: Duration) -> (Arc<Park<Echo>>, Arc<Pool>, JoinHandle<()>) {
        park_of(idle)
    }

    fn park_of<C: Connection>(idle: Duration) -> (Arc<Park<C>>, Arc<Pool>, JoinHandle<()>) {
        let pool = Pool::new(
            "test-connection",
            Duration::from_millis(200),
            1,
            2,
            Duration::from_millis(20),
            usize::MAX,
            true,
        );
        let park = Park::new(pool.clone(), idle).unwrap();
        let poller = {
            let park = park.clone();
            thread::spawn(move || park.run())
        };
        (park, pool, poller)
    }

    fn client(
        park: &Arc<Park<Echo>>,
        ended: &Arc<AtomicUsize>,
        idled: &Arc<AtomicUsize>,
    ) -> BufReader<UnixStream> {
        let (near, far) = UnixStream::pair().unwrap();
        park.add(Echo {
            reader: BufReader::new(far),
            ended: ended.clone(),
            idled: idled.clone(),
        });
        BufReader::new(near)
    }

    fn call(client: &mut BufReader<UnixStream>, line: &str) -> String {
        client
            .get_mut()
            .write_all(format!("{line}\n").as_bytes())
            .unwrap();
        let mut answer = String::new();
        client.read_line(&mut answer).unwrap();
        answer.trim().to_owned()
    }

    #[test]
    fn many_idle_connections_hold_no_threads_and_answer_in_order() {
        let (park, pool, poller) = park(Duration::from_secs(60));
        let (ended, idled) = Default::default();
        let mut clients: Vec<_> = (0..200).map(|_| client(&park, &ended, &idled)).collect();
        for (index, client) in clients.iter_mut().enumerate() {
            assert_eq!(call(client, &format!("hi {index}")), format!("hi {index}"));
        }
        // Requests written back to back come back in order.
        let first = &mut clients[0];
        first.get_mut().write_all(b"a\nb\nc\n").unwrap();
        for expected in ["a", "b", "c"] {
            let mut answer = String::new();
            first.read_line(&mut answer).unwrap();
            assert_eq!(answer.trim(), expected);
        }
        assert!(
            pool.threads() <= 8,
            "{} threads for 200 idle connections",
            pool.threads()
        );
        assert_eq!(park.len(), 200);
        drop(clients);
        let deadline = Instant::now() + Duration::from_secs(10);
        while ended.load(Ordering::Acquire) < 200 {
            assert!(Instant::now() < deadline, "connections never ended");
            thread::sleep(Duration::from_millis(10));
        }
        // 200 ends at once, each quick, start no crowd of threads.
        assert!(
            pool.threads() <= 10,
            "{} threads for 200 ends",
            pool.threads()
        );
        park.close();
        poller.join().unwrap();
        pool.end(|_| false);
    }

    #[test]
    fn a_long_call_holds_up_no_other_connection() {
        let (park, pool, poller) = park(Duration::from_secs(60));
        let (ended, idled) = Default::default();
        let mut slow: Vec<_> = (0..4).map(|_| client(&park, &ended, &idled)).collect();
        for client in &mut slow {
            client.get_mut().write_all(b"slow\n").unwrap();
        }
        let mut quick = client(&park, &ended, &idled);
        let started = Instant::now();
        assert_eq!(call(&mut quick, "quick"), "quick");
        assert!(
            started.elapsed() < Duration::from_millis(300),
            "{:?}",
            started.elapsed()
        );
        for client in &mut slow {
            let mut answer = String::new();
            client.read_line(&mut answer).unwrap();
            assert_eq!(answer.trim(), "slow");
        }
        park.close();
        poller.join().unwrap();
        pool.end(|_| false);
        drop((slow, quick));
    }

    #[test]
    fn an_idle_connection_lets_go_once_then_still_answers() {
        let (park, pool, poller) = park(Duration::from_millis(100));
        let (ended, idled) = Default::default();
        let mut client = client(&park, &ended, &idled);
        assert_eq!(call(&mut client, "one"), "one");
        let deadline = Instant::now() + Duration::from_secs(10);
        while idled.load(Ordering::Acquire) == 0 {
            assert!(Instant::now() < deadline, "never idled");
            thread::sleep(Duration::from_millis(10));
        }
        // sleep-ok: a window in which an idle connection must not let go again.
        thread::sleep(Duration::from_millis(300));
        assert_eq!(idled.load(Ordering::Acquire), 1);
        assert_eq!(call(&mut client, "two"), "two");
        park.close();
        poller.join().unwrap();
        // Answered, it may still be on its thread: it ends there.
        pool.end(|_| false);
        assert_eq!(ended.load(Ordering::Acquire), 1);
    }

    #[test]
    fn a_capped_pool_runs_jobs_from_outside_on_its_most_threads() {
        let pool = Pool::new(
            "test-capped",
            Duration::from_millis(200),
            0,
            1,
            Duration::from_millis(2),
            3,
            false,
        );
        // Its park grows it for jobs run from outside, as a link's calls are.
        let (park, poller) = {
            let park: Arc<Park<Echo>> = Park::new(pool.clone(), Duration::from_secs(60)).unwrap();
            let poller = {
                let park = park.clone();
                thread::spawn(move || park.run())
            };
            (park, poller)
        };
        // Each job holds its thread until released, once three run at once.
        let (started, running) = std::sync::mpsc::channel();
        let (release, gate) = std::sync::mpsc::channel::<()>();
        let gate = Arc::new(Mutex::new(gate));
        let (done, finished) = std::sync::mpsc::channel();
        let busy = Arc::new(AtomicUsize::new(0));
        let most = Arc::new(AtomicUsize::new(0));
        for _ in 0..12 {
            let (started, gate, done) = (started.clone(), gate.clone(), done.clone());
            let (busy, most) = (busy.clone(), most.clone());
            pool.run(Box::new(move || {
                let now = busy.fetch_add(1, Ordering::AcqRel) + 1;
                most.fetch_max(now, Ordering::AcqRel);
                started.send(()).unwrap();
                let released = gate.lock().unwrap().recv_timeout(Duration::from_secs(10));
                busy.fetch_sub(1, Ordering::AcqRel);
                done.send(released.is_ok()).unwrap();
            }));
        }
        for _ in 0..3 {
            running.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        for _ in 0..12 {
            release.send(()).unwrap();
        }
        for _ in 0..12 {
            assert!(finished.recv_timeout(Duration::from_secs(10)).unwrap());
        }
        assert_eq!(most.load(Ordering::Acquire), 3);
        assert!(pool.threads() <= 3, "{} threads", pool.threads());
        park.close();
        poller.join().unwrap();
        pool.end(|_| false);
    }

    /// Counts its turns: due each 50 ms though nothing comes.
    struct Ticking {
        stream: UnixStream,
        turns: Arc<AtomicUsize>,
        next: Instant,
    }

    impl Connection for Ticking {
        fn fd(&self) -> BorrowedFd<'_> {
            self.stream.as_fd()
        }
        fn serve(&mut self) -> bool {
            self.turns.fetch_add(1, Ordering::AcqRel);
            self.next = Instant::now() + Duration::from_millis(50);
            true
        }
        fn idle(&mut self) {}
        fn due(&self) -> Option<Instant> {
            Some(self.next)
        }
        fn end(self) {}
    }

    #[test]
    fn a_due_connection_is_served_on_its_clock() {
        let pool = Pool::new(
            "test-due",
            Duration::from_millis(200),
            1,
            2,
            Duration::from_millis(20),
            usize::MAX,
            false,
        );
        let park = Park::new(pool.clone(), Duration::from_secs(60)).unwrap();
        let poller = {
            let park = park.clone();
            thread::spawn(move || park.run())
        };
        let (_near, far) = UnixStream::pair().unwrap();
        let turns = Arc::new(AtomicUsize::new(0));
        park.add(Ticking {
            stream: far,
            turns: turns.clone(),
            next: Instant::now() + Duration::from_millis(50),
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        while turns.load(Ordering::Acquire) < 4 {
            assert!(Instant::now() < deadline, "never due");
            thread::sleep(Duration::from_millis(10));
        }
        park.close();
        poller.join().unwrap();
        pool.end(|_| false);
    }

    /// A link's shape: a socket and a wake, each drained by its turn,
    /// which says what it drained.
    struct Woken {
        socket: UnixStream,
        wake: UnixStream,
        drained: std::sync::mpsc::Sender<(usize, usize)>,
    }

    /// Bytes `stream` has now, read.
    fn drain(mut stream: &UnixStream) -> usize {
        let (mut total, mut buffer) = (0, [0u8; 64]);
        while let Ok(read @ 1..) = std::io::Read::read(&mut stream, &mut buffer) {
            total += read;
        }
        total
    }

    impl Connection for Woken {
        fn fd(&self) -> BorrowedFd<'_> {
            self.socket.as_fd()
        }
        fn wake(&self) -> Option<BorrowedFd<'_>> {
            Some(self.wake.as_fd())
        }
        fn serve(&mut self) -> bool {
            let drained = (drain(&self.socket), drain(&self.wake));
            self.drained.send(drained).is_ok()
        }
        fn idle(&mut self) {}
        fn end(self) {}
    }

    #[test]
    fn a_drained_connection_takes_no_turn_until_its_socket_or_wake_has_more() {
        let (park, pool, poller) = park_of::<Woken>(Duration::from_secs(60));
        let (mut socket, far_socket) = UnixStream::pair().unwrap();
        let (mut wake, far_wake) = UnixStream::pair().unwrap();
        for far in [&far_socket, &far_wake] {
            far.set_nonblocking(true).unwrap();
        }
        let (drained, turns) = std::sync::mpsc::channel();
        park.add(Woken {
            socket: far_socket,
            wake: far_wake,
            drained,
        });
        // Each turn finds what woke it: one that found nothing would be a
        // poller still ready for what was read (a nested kqueue's spin).
        let turn = || turns.recv_timeout(Duration::from_secs(10)).unwrap();
        for _ in 0..3 {
            socket.write_all(b"line").unwrap();
            assert_eq!(turn(), (4, 0));
            wake.write_all(b"w").unwrap();
            assert_eq!(turn(), (0, 1));
        }
        socket.write_all(b"last").unwrap();
        assert_eq!(turn(), (4, 0));
        park.close();
        poller.join().unwrap();
        pool.end(|_| false);
    }

    /// Due at `at`; the first of them served waits on `gate`.
    struct Gated {
        stream: UnixStream,
        id: usize,
        at: Option<Instant>,
        first: Arc<std::sync::atomic::AtomicBool>,
        gate: Arc<Mutex<std::sync::mpsc::Receiver<()>>>,
        served: std::sync::mpsc::Sender<usize>,
    }

    impl Connection for Gated {
        fn fd(&self) -> BorrowedFd<'_> {
            self.stream.as_fd()
        }
        fn serve(&mut self) -> bool {
            if !self.first.swap(true, Ordering::AcqRel) {
                let _ = self
                    .gate
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(10));
            }
            self.at = None;
            self.served.send(self.id).is_ok()
        }
        fn idle(&mut self) {}
        fn due(&self) -> Option<Instant> {
            self.at
        }
        fn end(self) {}
    }

    #[test]
    fn a_turn_that_waits_holds_up_none_due_with_it() {
        let (park, pool, poller) = park_of::<Gated>(Duration::from_secs(60));
        let (release, gate) = std::sync::mpsc::channel();
        let (gate, first) = (Arc::new(Mutex::new(gate)), Arc::default());
        let (served, turns) = std::sync::mpsc::channel();
        let at = Instant::now() + Duration::from_millis(50);
        let mut ends = Vec::new();
        for id in 0..6 {
            let (near, far) = UnixStream::pair().unwrap();
            ends.push(near);
            park.add(Gated {
                stream: far,
                id,
                at: Some(at),
                first: Arc::clone(&first),
                gate: gate.clone(),
                served: served.clone(),
            });
        }
        // Due together, one waits: the other five are served meanwhile.
        let mut seen: Vec<usize> = (0..5)
            .map(|_| turns.recv_timeout(Duration::from_secs(5)).unwrap())
            .collect();
        release.send(()).unwrap();
        seen.push(turns.recv_timeout(Duration::from_secs(10)).unwrap());
        seen.sort();
        assert_eq!(seen, (0..6).collect::<Vec<_>>());
        park.close();
        poller.join().unwrap();
        pool.end(|_| false);
    }

    #[test]
    fn a_connection_added_while_the_poller_waits_is_served_on_its_clock() {
        let (park, pool, poller) = park_of::<Gated>(Duration::from_secs(60));
        // The poller waits with nothing to wake it but a request.
        let deadline = Instant::now() + Duration::from_secs(5);
        while park.parked.lock().unwrap().waits == 0 {
            assert!(Instant::now() < deadline, "the poller never waits");
            thread::yield_now();
        }
        let (_release, gate) = std::sync::mpsc::channel();
        let (served, turns) = std::sync::mpsc::channel();
        let (_near, far) = UnixStream::pair().unwrap();
        park.add(Gated {
            stream: far,
            id: 0,
            at: Some(Instant::now() + Duration::from_millis(20)),
            first: Arc::new(true.into()),
            gate: Arc::new(Mutex::new(gate)),
            served,
        });
        assert_eq!(turns.recv_timeout(Duration::from_secs(5)).unwrap(), 0);
        park.close();
        poller.join().unwrap();
        pool.end(|_| false);
    }

    #[test]
    fn unneeded_threads_end() {
        let (park, pool, poller) = park(Duration::from_secs(60));
        let (ended, idled) = Default::default();
        let mut slow: Vec<_> = (0..6).map(|_| client(&park, &ended, &idled)).collect();
        for client in &mut slow {
            client.get_mut().write_all(b"slow\n").unwrap();
        }
        // Six calls running together, each on its own thread; once
        // answered, the first done may already have ended.
        let deadline = Instant::now() + Duration::from_secs(10);
        while pool.threads() < 6 {
            assert!(Instant::now() < deadline, "{} threads", pool.threads());
            thread::sleep(Duration::from_millis(5));
        }
        for client in &mut slow {
            let mut answer = String::new();
            client.read_line(&mut answer).unwrap();
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while pool.threads() > 1 {
            assert!(Instant::now() < deadline, "{} threads stay", pool.threads());
            thread::sleep(Duration::from_millis(20));
        }
        park.close();
        poller.join().unwrap();
        pool.end(|_| false);
    }
}
