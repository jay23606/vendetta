//! In-process channel call server and worker-to-coordinator RPC helpers.

use super::{LOCAL_WRITE, Link};
use crate::park::{self, Park, Pool};
use anyhow::Result;
use serde_json::{Value, json};
use std::{
    io::BufReader,
    os::unix::net::UnixStream,
    sync::{Arc, Mutex},
    time::Duration,
};
use vendetta_protocol::Frame;

/// What answers a channel's requests in-process: a method and its params.
pub type Handler = dyn Fn(&str, Value) -> Result<Value> + Send + Sync;

/// Channels the peer opened that this end answers in-process, as a control
/// socket would: each the far end of what [`super::Accept`] returns. A channel
/// waits for its next request in one poller, holding no thread; a thread of
/// the `read` pool reads it and answers `hello`, and each other request is
/// answered on its own thread of the `calls` pool, so a slow fan-out holds
/// up nothing behind it. Only the calls count to that pool's cap: a full
/// one never stops another channel being read, or its `hello` answered.
pub struct Calls {
    park: Arc<Park<Served>>,
    pool: Arc<Pool>,
}

impl Calls {
    /// Starts the poller, a thread named `name`, whose channels `read`
    /// reads and `calls` answers.
    pub fn start(name: &str, read: Arc<Pool>, calls: Arc<Pool>) -> std::io::Result<Arc<Self>> {
        let park = Park::new(read, NEVER_IDLE)?;
        park.grows(calls.clone());
        let pool = calls;
        {
            let park = park.clone();
            vendetta_instance::Builder::new()
                .name(name.into())
                .spawn(move || park.run())?;
        }
        Ok(Arc::new(Self { park, pool }))
    }

    /// Answers `stream`'s requests with `handle` until it ends.
    pub fn serve(&self, stream: UnixStream, handle: Arc<Handler>) -> Result<()> {
        // Its writer is the link's reader of channels, which never stops
        // reading for long; a frame begun comes whole at once.
        stream.set_write_timeout(Some(LOCAL_WRITE))?;
        stream.set_read_timeout(Some(LOCAL_WRITE))?;
        self.park.add(Served {
            writer: Arc::new(Mutex::new(stream.try_clone()?)),
            reader: BufReader::new(stream),
            handle,
            pool: self.pool.clone(),
        });
        Ok(())
    }

    /// Stops the poller: every channel ends.
    pub fn close(&self) {
        self.park.close();
    }

    /// Channels open now.
    pub fn len(&self) -> usize {
        self.park.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A channel parked between requests never lets go of anything.
const NEVER_IDLE: Duration = Duration::from_secs(365 * 24 * 3600);

/// One channel [`Calls`] serves.
struct Served {
    reader: BufReader<UnixStream>,
    writer: Arc<Mutex<UnixStream>>,
    handle: Arc<Handler>,
    pool: Arc<Pool>,
}

type Job = Box<dyn FnOnce() + Send>;

impl park::Connection for Served {
    fn fd(&self) -> std::os::fd::BorrowedFd<'_> {
        use std::os::fd::AsFd;
        self.reader.get_ref().as_fd()
    }

    /// Reads what it has: `hello` it answers itself, each other request
    /// on a thread of the calls pool, so none waits on another.
    fn serve(&mut self) -> bool {
        loop {
            let frame = match vendetta_protocol::read_frame(&mut self.reader) {
                Ok(Some(frame)) => frame,
                Ok(None) | Err(_) => return false,
            };
            if let Frame::Request { id, method, params } = frame {
                let writer = self.writer.clone();
                let answer = move |result| {
                    let frame = Frame::response(id, result, "The answer is too large");
                    let _ = vendetta_protocol::write_frame(&mut *writer.lock().unwrap(), &frame);
                };
                if method == "hello" {
                    answer(Ok(
                        json!({"protocol": vendetta_protocol::PROTOCOL, "tmux_socket": ""}),
                    ));
                } else {
                    let handle = self.handle.clone();
                    let call: Job = Box::new(move || answer(handle(&method, params)));
                    self.pool.run(call);
                }
            }
            if self.reader.buffer().is_empty() && !park::readable_now(self.fd()) {
                return true;
            }
        }
    }

    fn idle(&mut self) {}

    fn end(self) {
        let _ = self.reader.get_ref().shutdown(std::net::Shutdown::Both);
    }
}

vendetta_instance::instance_local! {
    /// This worker's link to its coordinator, while it is up.
    static LINK: std::sync::Mutex<Option<Arc<Link>>> = Mutex::new(None);
}

/// The coordinator's link while it is up.
pub fn set_link(link: Option<Arc<Link>>) {
    *LINK.lock().unwrap() = link;
}

pub fn link() -> Option<Arc<Link>> {
    LINK.lock().unwrap().clone().filter(|link| !link.closed())
}

/// Whether the coordinator's link is up.
pub fn linked() -> bool {
    link().is_some()
}

/// A store call to the coordinator (`projects_*`), refused
/// `coordinator_unreachable` while its link is down.
pub fn coordinator_call(method: &str, params: Value) -> Result<Value> {
    let link = link().ok_or_else(|| {
        anyhow::anyhow!(
            "{}: the coordinator cannot be reached",
            vendetta_protocol::rpc::coordinator::COORDINATOR_UNREACHABLE
        )
    })?;
    ask(&link, method, params, Duration::from_secs(20))
}

/// Asks the coordinator `method`, while this worker is linked.
pub fn ask_coordinator(method: &str, params: Value, timeout: Duration) -> Result<Value> {
    let link = link().ok_or_else(|| anyhow::anyhow!("The coordinator is not linked"))?;
    ask(&link, method, params, timeout)
}

/// Asks the coordinator, on a channel of this worker's.
pub fn ask(link: &Arc<Link>, method: &str, params: Value, timeout: Duration) -> Result<Value> {
    link.lease()?.call(method, params, timeout)
}

/// A schedule change or claim: the coordinator answers from its own state.
pub const SCHEDULE_TIME: Duration = Duration::from_secs(15);

/// A call on the coordinator's schedules (`schedules_commit`,
/// `schedules_claim`): refused `coordinator_unreachable` while it is down.
pub fn schedules(method: &str, params: Value) -> Result<Value> {
    let link = link().ok_or_else(|| {
        anyhow::anyhow!(
            "{}: the coordinator keeps the schedules, and it cannot be reached",
            vendetta_protocol::rpc::coordinator::COORDINATOR_UNREACHABLE
        )
    })?;
    ask(&link, method, params, SCHEDULE_TIME)
}
