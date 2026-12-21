//! Pipe polling, copying, flow-control windowing, and socket joining.

use super::{CHUNK, Join, Out, Pipe, Pipes, State, Stream, WINDOW};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    io::{ErrorKind, Read, Write},
    os::unix::net::UnixStream,
    sync::Arc,
    time::{Duration, Instant},
};
use vendetta_protocol_rt::poller::{Event, Events, PollMode};

impl Pipes {
    /// One line from the peer. A peer that sends past its window, or what is
    /// not base64, loses the pipe.
    pub fn receive(&self, pipe: Pipe) {
        let s = match &pipe {
            Pipe::Data { s, .. } | Pipe::Ack { s, .. } | Pipe::Eof { s } | Pipe::Shut { s, .. } => {
                *s
            }
        };
        let Some(stream) = self.streams.lock().unwrap().get(&s).cloned() else {
            // Shut already; its last lines may still come.
            return;
        };
        let mut state = stream.state.lock().unwrap();
        // Whether the pipes' thread has something new to do: one it still
        // has, or its socket's next readiness, wakes it anyway.
        let wake = match pipe {
            Pipe::Data { data, .. } => match STANDARD.decode(data.as_bytes()) {
                Ok(bytes) if !state.got_eof && state.inbound_bytes + bytes.len() <= WINDOW => {
                    state.inbound_bytes += bytes.len();
                    state.inbound.push_back(bytes);
                    state.writable
                }
                _ => {
                    drop(state);
                    self.shut(s, Some("The pipe's peer broke its window".into()), true);
                    return;
                }
            },
            Pipe::Ack { n, .. } => {
                let ack = usize::try_from(n)
                    .unwrap_or(usize::MAX)
                    .min(state.in_flight);
                let full = state.in_flight >= WINDOW;
                state.tx_acked += ack as u64;
                state.unacked.drain(..ack);
                state.in_flight = state.unacked.len();
                full && state.readable && !state.sent_eof
            }
            Pipe::Eof { .. } => {
                state.got_eof = true;
                true
            }
            Pipe::Shut { .. } => {
                drop(state);
                self.shut(s, None, false);
                return;
            }
        };
        if wake && state.driving && !state.marked {
            state.marked = true;
            // Under `state`: a shut, which clears `driving` first, then wakes
            // the thread, finds this entry in `dirty` when the thread ends.
            self.poll.dirty.lock().unwrap().push(stream.clone());
            drop(state);
            self.poll.poller.wake();
        }
    }

    /// Removes a pipe both of whose directions ended.
    pub(super) fn finish(&self, stream: &Stream) {
        let done = {
            let mut state = stream.state.lock().unwrap();
            let done = state.sent_eof && state.wrote_eof && !state.shut && !state.suspended;
            if done {
                state.driving = false;
            }
            done
        };
        if done {
            self.undrive(stream);
            let mut streams = self.streams.lock().unwrap();
            if streams
                .get(&stream.s)
                .is_some_and(|open| std::ptr::eq(open.as_ref(), stream))
            {
                streams.remove(&stream.s);
            }
        }
    }

    /// The pipes' thread: copies every driven pipe's socket as it is ready
    /// and the peer has room, and joins pipes to their sockets. It runs
    /// while any pipe is driven or joining.
    pub(super) fn copy(self: Arc<Self>) {
        let mut events = Events::new();
        let mut buffer = vec![0u8; CHUNK];
        let mut out = Vec::new();
        // Since when no pipe is driven or joining.
        let mut idle: Option<Instant> = None;
        loop {
            let left = idle.map(|since| self.linger.saturating_sub(since.elapsed()));
            let wait = match (self.next_join(), left) {
                (Some(join), Some(left)) => Some(join.min(left)),
                (join, left) => join.or(left),
            };
            self.poll.poller.wait(&mut events, wait);
            for event in events.iter() {
                let (stream, joining) = {
                    let polled = self.poll.state.lock().unwrap();
                    (
                        polled.driven.get(&event.key).cloned(),
                        polled.joining.contains_key(&event.key),
                    )
                };
                if joining {
                    self.join_step(event.key);
                } else if let Some(stream) = stream {
                    {
                        let mut state = stream.state.lock().unwrap();
                        state.readable |= event.readable;
                        state.writable |= event.writable;
                    }
                    self.turn(&stream, &mut buffer, &mut out);
                }
            }
            let dirty = std::mem::take(&mut *self.poll.dirty.lock().unwrap());
            for stream in dirty {
                self.turn(&stream, &mut buffer, &mut out);
            }
            let now = Instant::now();
            let due: Vec<usize> = (self.poll.state.lock().unwrap().joining.iter())
                .filter(|(_, join)| join.again.min(join.deadline) <= now)
                .map(|(key, _)| *key)
                .collect();
            for key in due {
                self.join_step(key);
            }
            let mut polled = self.poll.state.lock().unwrap();
            if !polled.driven.is_empty() || !polled.joining.is_empty() {
                idle = None;
                continue;
            }
            // Nothing driven: what is left in `dirty` was shut since, and no
            // pipe is pushed again until one is driven.
            self.poll.dirty.lock().unwrap().clear();
            let since = *idle.get_or_insert_with(Instant::now);
            if polled.ended || since.elapsed() >= self.linger {
                polled.running = false;
                return;
            }
        }
    }

    /// How long the thread may wait before a join must try again or ends.
    fn next_join(&self) -> Option<Duration> {
        let polled = self.poll.state.lock().unwrap();
        let next = polled
            .joining
            .values()
            .map(|join| join.again.min(join.deadline))
            .min()?;
        Some(next.saturating_duration_since(Instant::now()))
    }

    /// Copies what `stream`'s socket and the peer allow now, telling the peer
    /// of each chunk as it is read, as a pipe's own thread would.
    fn turn(&self, stream: &Arc<Stream>, buffer: &mut [u8], out: &mut Vec<Out>) {
        let s = stream.s;
        let mut first = true;
        // Bytes moved this turn, both ways together: past two windows, the
        // pipe waits its turn again, so one busy pipe holds up no other.
        let mut moved = 0;
        loop {
            out.clear();
            let (copied, more, done) = {
                let mut state = stream.state.lock().unwrap();
                if first {
                    state.marked = false;
                    first = false;
                }
                let Some(socket) = stream.socket.get().filter(|_| state.driving) else {
                    return;
                };
                let copied = Self::copy_ready(&mut state, socket, buffer, out);
                let more = matches!(copied, Ok(true))
                    && state.readable
                    && !state.sent_eof
                    && state.in_flight < WINDOW;
                (copied, more, state.sent_eof && state.wrote_eof)
            };
            if let Err(error) = copied {
                self.shut_stream(stream, Some(error.to_string()), true);
                return;
            }
            for line in out.drain(..) {
                let line = match line {
                    Out::Data(data) => {
                        // Base64: four bytes for every three read.
                        moved += data.len() / 4 * 3;
                        Pipe::Data { s, data }
                    }
                    Out::Ack(n) => {
                        moved += n as usize;
                        Pipe::Ack { s, n }
                    }
                    Out::Eof => Pipe::Eof { s },
                };
                if !(self.send)(line) {
                    if stream.resume.is_some() {
                        // The link is going: its suspension takes the pipe as it is.
                        stream.state.lock().unwrap().driving = false;
                        self.undrive(stream);
                    } else {
                        self.shut_stream(stream, None, false);
                    }
                    return;
                }
            }
            if done {
                self.finish(stream);
                return;
            }
            if !more {
                return;
            }
            if moved >= 2 * WINDOW {
                let mut state = stream.state.lock().unwrap();
                if state.driving && !state.marked {
                    state.marked = true;
                    self.poll.dirty.lock().unwrap().push(stream.clone());
                    drop(state);
                    self.poll.poller.wake();
                }
                return;
            }
        }
    }

    /// Writes the peer's bytes as far as the socket takes them without
    /// blocking, then reads one chunk as the window lets: whether it read one.
    fn copy_ready(
        state: &mut State,
        mut socket: &UnixStream,
        buffer: &mut [u8],
        out: &mut Vec<Out>,
    ) -> std::io::Result<bool> {
        let mut written = 0;
        while state.writable && !state.inbound.is_empty() {
            let at = state.written;
            match socket.write(&state.inbound[0][at..]) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(wrote) => {
                    written += wrote;
                    state.written += wrote;
                    state.inbound_bytes -= wrote;
                    if state.written == state.inbound[0].len() {
                        state.inbound.pop_front();
                        state.written = 0;
                    }
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => state.writable = false,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        if written > 0 {
            state.rx_written += written as u64;
            out.push(Out::Ack(written as u64));
        }
        if state.inbound.is_empty() && state.got_eof && !state.wrote_eof {
            let _ = socket.shutdown(std::net::Shutdown::Write);
            state.wrote_eof = true;
        }
        while state.readable && !state.sent_eof && state.in_flight < WINDOW {
            let room = (WINDOW - state.in_flight).min(CHUNK);
            match socket.read(&mut buffer[..room]) {
                Ok(0) => {
                    state.sent_eof = true;
                    out.push(Out::Eof);
                }
                Ok(read) => {
                    state.tx_offset += read as u64;
                    state.unacked.extend(&buffer[..read]);
                    state.in_flight = state.unacked.len();
                    out.push(Out::Data(STANDARD.encode(&buffer[..read])));
                    return Ok(true);
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => state.readable = false,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(false)
    }

    /// Takes join `key` a step: connects, writes its header, starts the pipe
    /// once both are done, or shuts it past its deadline.
    fn join_step(self: &Arc<Self>, key: usize) {
        let Some(mut join) = self.poll.state.lock().unwrap().joining.remove(&key) else {
            return;
        };
        let stepped = self.join_ready(key, &mut join);
        let unregister = |join: &Join| {
            if let (true, Some(socket)) = (join.registered, &join.socket) {
                self.poll.poller.delete(socket);
            }
        };
        match stepped {
            Ok(true) => {
                unregister(&join);
                let socket = join.socket.take().expect("a joined socket");
                match self.joined(join.s, key) {
                    Some(stream) => self.attach(&stream, socket),
                    None => {
                        let _ = socket.shutdown(std::net::Shutdown::Both);
                    }
                }
            }
            Ok(false) => {
                let mut polled = self.poll.state.lock().unwrap();
                // Shut meanwhile: the shut found no join to drop.
                if self.joined(join.s, key).is_some() {
                    polled.joining.insert(key, join);
                } else {
                    drop(polled);
                    unregister(&join);
                }
            }
            Err(error) => {
                unregister(&join);
                self.shut(join.s, Some(error.to_string()), true);
            }
        }
    }

    /// Pipe `s`, still the one join `key` joins: its number may be another's since.
    fn joined(&self, s: u32, key: usize) -> Option<Arc<Stream>> {
        let streams = self.streams.lock().unwrap();
        streams.get(&s).filter(|stream| stream.key == key).cloned()
    }

    /// Whether `join` connected and wrote its header; an error once it
    /// cannot, or its deadline passed.
    fn join_ready(&self, key: usize, join: &mut Join) -> std::io::Result<bool> {
        vendetta_protocol_rt::bounded::remaining(join.deadline)?;
        if join.socket.is_none() {
            match vendetta_protocol_rt::bounded::try_connect(&join.path)? {
                Some(socket) => join.socket = Some(socket),
                None => {
                    join.again = Instant::now() + vendetta_protocol_rt::bounded::CONNECT_AGAIN;
                    return Ok(false);
                }
            }
        }
        let mut socket = join.socket.as_ref().expect("a connected socket");
        while join.written < join.header.len() {
            match socket.write(&join.header[join.written..]) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(wrote) => join.written += wrote,
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    if !join.registered {
                        self.poll
                            .poller
                            .add(socket, Event::writable(key), PollMode::Edge)?;
                        join.registered = true;
                    }
                    join.again = join.deadline;
                    return Ok(false);
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(true)
    }
}
