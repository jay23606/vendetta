//! Connections waiting for their next request, parked in one poller, and the
//! pool of threads that answer them: a connection holds a thread only while
//! it is answered, one at a time, in order. The pool grows while every
//! thread is busy, so a long call never holds up another connection.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    os::fd::BorrowedFd,
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle, ThreadId},
    time::{Duration, Instant},
};
use vendetta_base::poller::{Event, Events, PollMode, Poller};

/// A parked connection's side of the bargain.
pub(super) trait Connection: Send + 'static {
    /// The descriptor that becomes readable with its next request or end.
    fn fd(&self) -> BorrowedFd<'_>;
    /// Answers what it has to read, leaving nothing read but unanswered:
    /// parked again, it wakes only for more. False once it ended.
    fn serve(&mut self) -> bool;
    /// It waited `idle` with no request: it lets go of what it kept.
    fn idle(&mut self);
    /// It ended, or the server stops: its last word.
    fn end(self);
}

type Job = Box<dyn FnOnce() + Send>;

thread_local! {
    /// This pool thread's job said it is finishing.
    static FINISHING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The pool this thread runs jobs for, for [`lingering`].
    static POOL: std::cell::RefCell<Option<Arc<Pool>>> = const { std::cell::RefCell::new(None) };
}

/// Runs `wait`, a job's wait for more of its own work, as time the pool
/// does not count against its burst: a job queued meanwhile gets a thread
/// at once rather than waiting to grow.
pub(super) fn lingering<T>(wait: impl FnOnce() -> T) -> T {
    let pool = POOL.with_borrow(Clone::clone);
    let Some(pool) = pool else {
        return wait();
    };
    {
        let mut state = pool.state.lock().unwrap();
        state.lingering += 1;
        if state.jobs.len() > state.idle + state.finishing {
            pool.spawn(&mut state);
        }
    }
    let result = wait();
    pool.state.lock().unwrap().lingering -= 1;
    result
}

/// Threads that run jobs, as many as are busy plus a few kept warm.
/// Hand-written: the pool crates are fixed-size, and this one grows when a
/// job waits and shrinks when threads are unneeded.
pub(super) struct Pool {
    name: &'static str,
    state: Mutex<PoolState>,
    work: Condvar,
    /// How long an unneeded thread waits for a job before it ends.
    keep: Duration,
    /// Threads kept however idle.
    warm: usize,
    /// Threads started at once for jobs no idle thread takes; past them, a
    /// job waits [`Self::grow_after`] for one to come free before another
    /// starts ([`Self::grow`]), so a burst of quick jobs starts no crowd.
    quick: usize,
    grow_after: Duration,
}

#[derive(Default)]
struct PoolState {
    /// Each with when it was queued.
    jobs: VecDeque<(Job, Instant)>,
    idle: usize,
    /// Threads whose job is all but done ([`Pool::finishing`]): each takes
    /// the next job queued rather than a new thread.
    finishing: usize,
    threads: Vec<JoinHandle<()>>,
    /// Threads in [`lingering`]: they do not count against `quick`.
    lingering: usize,
    /// A thread could not be started: none is tried again until then.
    no_threads_until: Option<Instant>,
    stop: bool,
}

/// How long the pool waits to start a thread again after one failed.
const SPAWN_RETRY: Duration = Duration::from_secs(1);

impl Pool {
    pub(super) fn new(
        name: &'static str,
        keep: Duration,
        warm: usize,
        quick: usize,
        grow_after: Duration,
    ) -> Arc<Self> {
        Arc::new(Self {
            name,
            state: Mutex::new(PoolState::default()),
            work: Condvar::new(),
            keep,
            warm,
            quick,
            grow_after,
        })
    }

    /// Runs `job` on an idle thread, or a new one while fewer than `quick`
    /// run; else it waits for [`Self::grow`].
    pub(super) fn run(self: &Arc<Self>, job: Job) {
        let mut state = self.state.lock().unwrap();
        state.jobs.push_back((job, Instant::now()));
        if state.jobs.len() <= state.idle + state.finishing {
            self.work.notify_one();
            return;
        }
        state.threads.retain(|thread| !thread.is_finished());
        if state.threads.len() < self.quick + state.lingering {
            self.spawn(&mut state);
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
            .spawn(move || {
                POOL.set(Some(pool.clone()));
                pool.work();
            }) {
            Ok(thread) => {
                state.threads.push(thread);
                true
            }
            // No thread to be had: an idle one takes it once free, and
            // none is tried for a while.
            Err(error) => {
                eprintln!("Control: no thread for a connection: {error}");
                state.no_threads_until = Some(now + SPAWN_RETRY);
                false
            }
        }
    }

    /// Starts a thread for each job that waited `grow_after` with every
    /// thread busy: a long call never holds up the jobs behind it. When to
    /// look again, while any job waits.
    pub(super) fn grow(self: &Arc<Self>) -> Option<Instant> {
        let mut state = self.state.lock().unwrap();
        let now = Instant::now();
        let free = state.idle + state.finishing;
        // Lingering threads hold a job up no longer than it takes to start one.
        let stuck = state
            .jobs
            .iter()
            .skip(free)
            .filter(|(_, queued)| state.lingering > 0 || now >= *queued + self.grow_after)
            .count();
        let mut started = 0;
        while started < stuck && self.spawn(&mut state) {
            started += 1;
        }
        state
            .jobs
            .iter()
            .skip(free + started)
            .map(|(_, queued)| (*queued + self.grow_after).max(now))
            .map(|at| state.no_threads_until.map_or(at, |until| at.max(until)))
            .min()
    }

    fn work(&self) {
        let mut state = self.state.lock().unwrap();
        loop {
            if let Some((job, _)) = state.jobs.pop_front() {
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
            state.idle += 1;
            let (next, waited) = self.work.wait_timeout(state, self.keep).unwrap();
            state = next;
            state.idle -= 1;
            let alive = state.threads.iter().filter(|t| !t.is_finished()).count();
            if waited.timed_out() && state.jobs.is_empty() && alive > self.warm {
                return;
            }
        }
    }

    /// Says, from a job, that it is all but done: what it does still takes
    /// no time worth another thread.
    pub(super) fn finishing(&self) {
        if !FINISHING.replace(true) {
            self.state.lock().unwrap().finishing += 1;
        }
    }

    /// Threads alive now.
    #[cfg(test)]
    pub(super) fn threads(&self) -> usize {
        let state = self.state.lock().unwrap();
        state.threads.iter().filter(|t| !t.is_finished()).count()
    }

    /// Ends idle threads, and waits for busy ones but those `left(thread)`
    /// names, which end on their own.
    pub(super) fn end(&self, left: impl Fn(ThreadId) -> bool) {
        let threads = {
            let mut state = self.state.lock().unwrap();
            state.stop = true;
            self.work.notify_all();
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
pub(super) struct Park<C: Connection> {
    poller: Poller,
    parked: Mutex<Parked<C>>,
    pool: Arc<Pool>,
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
}

struct Slot<C> {
    connection: C,
    since: Instant,
    released: bool,
}

impl<C: Connection> Park<C> {
    pub(super) fn new(pool: Arc<Pool>, idle_after: Duration) -> std::io::Result<Arc<Self>> {
        let poller = Poller::new()?;
        Ok(Arc::new(Self {
            poller,
            parked: Mutex::new(Parked {
                closed: false,
                next: 0,
                waiting: HashMap::new(),
                out: HashSet::new(),
                deadline: None,
            }),
            pool,
            idle_after,
        }))
    }

    /// Parks a new connection until its first request.
    pub(super) fn add(self: &Arc<Self>, connection: C) {
        let mut parked = self.parked.lock().unwrap();
        if parked.closed {
            drop(parked);
            connection.end();
            return;
        }
        let key = parked.next;
        parked.next += 1;
        if self
            .poller
            .add(&connection.fd(), watched(key), PollMode::Oneshot)
            .is_err()
        {
            drop(parked);
            connection.end();
            return;
        }
        parked.waiting.insert(
            key,
            Slot {
                connection,
                since: Instant::now(),
                released: false,
            },
        );
    }

    /// Answers connections as their requests come, until [`Self::close`].
    pub(super) fn run(self: &Arc<Self>) {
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
                    .filter(|slot| !slot.released)
                    .map(|slot| slot.since + self.idle_after)
                    .min();
                let grow = self.pool.grow();
                parked
                    .deadline
                    .into_iter()
                    .chain(grow)
                    .min()
                    .map(|deadline| deadline.saturating_duration_since(Instant::now()))
            };
            self.poller.wait(&mut events, wait);
            let mut parked = self.parked.lock().unwrap();
            if parked.closed {
                break;
            }
            for event in events.iter() {
                let key = event.key as u64;
                // Gone: out being let go of; it is armed again once back.
                if let Some(slot) = parked.waiting.remove(&key) {
                    parked.out.insert(key);
                    self.dispatch(key, slot, true);
                }
            }
            let now = Instant::now();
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
        }
        // Stopping: every waiting connection ends here; those being
        // answered end on their threads.
        let waiting: Vec<_> = {
            let mut parked = self.parked.lock().unwrap();
            parked.waiting.drain().collect()
        };
        for (_, slot) in waiting {
            self.poller.delete(&slot.connection.fd());
            slot.connection.end();
        }
    }

    /// Hands `slot` to a thread: to answer it when `readable`, else to let
    /// go of what it kept while idle.
    fn dispatch(self: &Arc<Self>, key: u64, mut slot: Slot<C>, readable: bool) {
        let park = self.clone();
        self.pool.run(Box::new(move || {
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
            if open {
                park.pool.finishing();
            }
            park.back(key, slot, open);
        }));
    }

    /// A connection answered: parked again, or ended.
    fn back(&self, key: u64, slot: Slot<C>, open: bool) {
        let mut parked = self.parked.lock().unwrap();
        parked.out.remove(&key);
        if !open || parked.closed {
            drop(parked);
            self.poller.delete(&slot.connection.fd());
            slot.connection.end();
            return;
        }
        // Armed again, it reports a request already waiting.
        if self
            .poller
            .modify(&slot.connection.fd(), watched(key), PollMode::Oneshot)
            .is_err()
        {
            drop(parked);
            slot.connection.end();
            return;
        }
        parked.waiting.insert(key, slot);
        // Its idle deadline comes before the poller's next wake, if any.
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
    pub(super) fn close(&self) {
        self.parked.lock().unwrap().closed = true;
        self.poke();
    }

    /// Connections open now, waiting or being answered.
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        let parked = self.parked.lock().unwrap();
        parked.waiting.len() + parked.out.len()
    }
}

/// When the waiting connection `key` lets go of what it kept, unless it did.
fn slot_deadline<C>(parked: &Parked<C>, key: u64, idle_after: Duration) -> Option<Instant> {
    parked
        .waiting
        .get(&key)
        .filter(|slot| !slot.released)
        .map(|slot| slot.since + idle_after)
}

/// Its next request, or its end, which reads as readable too.
fn watched(key: u64) -> Event {
    Event::readable(key as usize)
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
        let pool = Pool::new(
            "test-connection",
            Duration::from_millis(200),
            1,
            2,
            Duration::from_millis(20),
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
        assert_eq!(ended.load(Ordering::Acquire), 1);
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
        for client in &mut slow {
            let mut answer = String::new();
            client.read_line(&mut answer).unwrap();
        }
        assert!(pool.threads() >= 6);
        let deadline = Instant::now() + Duration::from_secs(10);
        while pool.threads() > 1 {
            assert!(Instant::now() < deadline, "{} threads stay", pool.threads());
            thread::sleep(Duration::from_millis(20));
        }
        park.close();
        poller.join().unwrap();
        pool.end(|_| false);
    }

    #[test]
    fn a_job_queued_behind_a_lingering_thread_starts_at_once() {
        // One thread at once, and growth that never comes: only lingering frees one.
        let pool = Pool::new(
            "linger test",
            Duration::from_secs(10),
            0,
            1,
            Duration::from_secs(60),
        );
        let (lingered, started) = (
            Arc::new(std::sync::Barrier::new(2)),
            Arc::new(AtomicUsize::new(0)),
        );
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        {
            let (lingered, release) = (lingered.clone(), release.clone());
            pool.run(Box::new(move || {
                lingering(|| {
                    lingered.wait();
                    let (lock, cv) = &*release;
                    let _unused = cv.wait_while(lock.lock().unwrap(), |go| !*go).unwrap();
                });
            }));
        }
        lingered.wait();
        let queued = Instant::now();
        let done = Arc::new((Mutex::new(false), Condvar::new()));
        {
            let (started, done) = (started.clone(), done.clone());
            pool.run(Box::new(move || {
                started.fetch_add(1, Ordering::SeqCst);
                *done.0.lock().unwrap() = true;
                done.1.notify_all();
            }));
        }
        let (lock, cv) = &*done;
        let (_ran, waited) = cv
            .wait_timeout_while(lock.lock().unwrap(), Duration::from_secs(5), |ran| !*ran)
            .unwrap();
        assert!(
            !waited.timed_out(),
            "the second job waited for the lingering one"
        );
        assert!(
            queued.elapsed() < Duration::from_secs(1),
            "{:?}",
            queued.elapsed()
        );
        *release.0.lock().unwrap() = true;
        release.1.notify_all();
        pool.end(|_| false);
    }
}
