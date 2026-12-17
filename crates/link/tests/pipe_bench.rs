//! Pipe throughput, latency, threads and CPU across two in-process ends whose
//! lines pass through their JSON wire form, as on a link. Ignored by default:
//! `cargo test --release -p vendetta-link --test pipe_bench -- --ignored --nocapture --test-threads 1`.

use serde_json::{from_slice, to_vec};
use std::{
    io::{Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};
use vendetta_link::{Pipe, Pipes, Side, pipes::Sender};

/// The sending thread serializes each line, as a link's sender does; the
/// receiving end's one thread parses it, as a link's reader does.
fn wire() -> (Sender, mpsc::Receiver<Vec<u8>>) {
    let (sender, lines) = mpsc::channel();
    let sender = Mutex::new(sender);
    (
        Box::new(move |pipe| {
            let line = to_vec(&pipe).unwrap();
            sender.lock().unwrap().send(line).is_ok()
        }),
        lines,
    )
}

fn deliver(lines: mpsc::Receiver<Vec<u8>>, to: Arc<Pipes>) {
    std::thread::spawn(move || {
        for line in lines {
            to.receive(from_slice::<Pipe>(&line).unwrap());
        }
    });
}

fn pair() -> (Arc<Pipes>, Arc<Pipes>) {
    let (to_far, far_lines) = wire();
    let (to_near, near_lines) = wire();
    let near = Pipes::with_most(Side::Dialer, to_far, 256);
    let far = Pipes::with_most(Side::Listener, to_near, 256);
    deliver(far_lines, far.clone());
    deliver(near_lines, near.clone());
    (near, far)
}

/// A client's end of one pipe whose far end is `server`'s next connection.
fn connect(near: &Arc<Pipes>, far: &Arc<Pipes>, server: &std::path::Path) -> UnixStream {
    let (client, near_end) = UnixStream::pair().unwrap();
    let s = near.open().unwrap();
    far.accept(s).unwrap();
    near.start(s, near_end);
    far.start(s, UnixStream::connect(server).unwrap());
    client
}

fn echo(dir: &std::path::Path) -> std::path::PathBuf {
    let path = dir.join("echo.sock");
    let listener = UnixListener::bind(&path).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            std::thread::spawn(move || {
                let mut writer = stream.try_clone().unwrap();
                let _ = std::io::copy(&mut stream, &mut writer);
                let _ = writer.shutdown(std::net::Shutdown::Write);
            });
        }
    });
    path
}

fn sink(dir: &std::path::Path) -> std::path::PathBuf {
    let path = dir.join("sink.sock");
    let listener = UnixListener::bind(&path).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut stream, &mut std::io::sink());
                let _ = stream.shutdown(std::net::Shutdown::Write);
            });
        }
    });
    path
}

fn threads() -> usize {
    std::fs::read_dir("/proc/self/task").unwrap().count()
}

fn cpu() -> f64 {
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: getrusage writes one rusage.
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) };
    let secs = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
    secs(usage.ru_utime) + secs(usage.ru_stime)
}

fn status(field: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find(|line| line.starts_with(field))
        .and_then(|line| line.split_whitespace().nth(1)?.parse().ok())
        .unwrap_or(0)
}

/// A server that reads each connection's request to its half-close, then
/// answers 64 bytes: one request a pipe, as a proxied call.
fn answering(dir: &std::path::Path) -> std::path::PathBuf {
    let path = dir.join("answer.sock");
    let listener = UnixListener::bind(&path).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut &stream, &mut std::io::sink());
                let _ = (&stream).write_all(&[2u8; 64]);
            });
        }
    });
    path
}

/// Requests of `size` bytes, each on a pipe of its own, one at a time:
/// p50 and p99 from opening the pipe to the whole answer.
fn requests(
    near: &Arc<Pipes>,
    far: &Arc<Pipes>,
    server: &std::path::Path,
    size: usize,
    count: usize,
) {
    let body = vec![1u8; size];
    let mut times = Vec::new();
    for _ in 0..count {
        let at = Instant::now();
        let client = connect(near, far, server);
        (&client).write_all(&body).unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        let mut answer = Vec::new();
        (&client).read_to_end(&mut answer).unwrap();
        assert_eq!(answer.len(), 64);
        times.push(at.elapsed());
    }
    times.sort();
    println!(
        "BENCH request {} KiB: p50 {} us, p99 {} us",
        size >> 10,
        times[times.len() / 2].as_micros(),
        times[times.len() * 99 / 100].as_micros()
    );
}

#[test]
#[ignore]
fn requests_one_at_a_time() {
    let dir = tempfile::tempdir().unwrap();
    let server = answering(dir.path());
    let (near, far) = pair();
    for (size, count) in [(1 << 10, 1000), (64 << 10, 1000), (4 << 20, 200)] {
        requests(&near, &far, &server, size, count);
    }
}

#[test]
#[ignore]
fn requests_beside_an_idle_pipe() {
    let dir = tempfile::tempdir().unwrap();
    let (server, echo) = (answering(dir.path()), echo(dir.path()));
    let (near, far) = pair();
    let _idle = connect(&near, &far, &echo);
    for (size, count) in [(1 << 10, 1000), (64 << 10, 1000), (4 << 20, 200)] {
        requests(&near, &far, &server, size, count);
    }
}

#[test]
#[ignore]
fn bench() {
    let dir = tempfile::tempdir().unwrap();
    let (echo, sink) = (echo(dir.path()), sink(dir.path()));
    let (near, far) = pair();
    let idle = threads();

    // One large upload.
    let total = 512 << 20;
    let client = connect(&near, &far, &sink);
    let (started, spent) = (Instant::now(), cpu());
    let chunk = vec![7u8; 1 << 20];
    for _ in 0..total >> 20 {
        (&client).write_all(&chunk).unwrap();
    }
    client.shutdown(std::net::Shutdown::Write).unwrap();
    (&client).read_to_end(&mut Vec::new()).unwrap();
    let elapsed = started.elapsed().as_secs_f64();
    println!(
        "BENCH bulk {:.0} MiB/s, cpu {:.2} s/GiB",
        (total >> 20) as f64 / elapsed,
        (cpu() - spent) / (total as f64 / (1u64 << 30) as f64)
    );

    // Small round trips.
    let client = connect(&near, &far, &echo);
    let mut times = Vec::new();
    let mut answer = [0u8; 64];
    for _ in 0..3000 {
        let at = Instant::now();
        (&client).write_all(&[1u8; 64]).unwrap();
        (&client).read_exact(&mut answer).unwrap();
        times.push(at.elapsed());
    }
    drop(client);
    times.sort();
    println!(
        "BENCH rtt p50 {} us, p99 {} us",
        times[times.len() / 2].as_micros(),
        times[times.len() * 99 / 100].as_micros()
    );

    // Many at once, both ways.
    let open = 128;
    let each = 4 << 20;
    let clients: Vec<_> = (0..open).map(|_| connect(&near, &far, &echo)).collect();
    // The echo server's threads, one per connection, start as it accepts.
    // sleep-ok: a bench, not a check: the echo threads settle before they are counted.
    std::thread::sleep(Duration::from_millis(300));
    let open_threads = threads();
    let (started, spent) = (Instant::now(), cpu());
    let workers: Vec<_> = clients
        .into_iter()
        .map(|client| {
            std::thread::spawn(move || {
                let mut writer = client.try_clone().unwrap();
                let writing = std::thread::spawn(move || {
                    let chunk = vec![3u8; 64 << 10];
                    for _ in 0..each / chunk.len() {
                        writer.write_all(&chunk).unwrap();
                    }
                    writer.shutdown(std::net::Shutdown::Write).unwrap();
                });
                let mut got = 0;
                let mut buffer = vec![0u8; 64 << 10];
                loop {
                    let read = (&client).read(&mut buffer).unwrap();
                    if read == 0 {
                        break;
                    }
                    got += read;
                }
                writing.join().unwrap();
                assert_eq!(got, each);
            })
        })
        .collect();
    let rss_during = {
        // sleep-ok: a bench, not a check: memory sampled once the load is under way.
        std::thread::sleep(Duration::from_millis(200));
        status("RssAnon:")
    };
    for worker in workers {
        worker.join().unwrap();
    }
    let elapsed = started.elapsed().as_secs_f64();
    println!(
        "BENCH many {open} pipes: {:.0} MiB/s echoed, cpu {:.2} s/GiB, pipe threads {} for {open} open, RssAnon under load {} KiB",
        ((open * each) >> 20) as f64 / elapsed,
        (cpu() - spent) / ((open * each * 2) as f64 / (1u64 << 30) as f64),
        open_threads.saturating_sub(idle + open),
        rss_during,
    );
}
