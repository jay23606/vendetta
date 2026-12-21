//! A worker's calls to the coordinator it joined (docs/coordinator.md): its
//! URL and this worker's enrollment, one WebSocket exchange, and the
//! releases `vendetta update` uploads, fetches, and reports on.

use crate::coordinator::{Line, Own, endpoint, serve};
use anyhow::{Context, Result, bail, ensure};
use std::{
    net::{SocketAddr, TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};
use tungstenite::{WebSocket, stream::MaybeTlsStream};
use vendetta_base::enrollment::{Enrollment, enrollment};
use vendetta_base::settings::coordinator::Settings;

/// The `[coordinator]` table of the config at `path`, read alone and often:
/// the link follows a `join` or `leave` without a restart.
pub fn settings(path: &Path) -> Option<Settings> {
    let raw = std::fs::read_to_string(path).ok()?;
    let mut table: toml::Table = toml::from_str(&raw).ok()?;
    table.remove("coordinator")?.try_into().ok()
}

pub fn config_file(config: Option<PathBuf>) -> Result<PathBuf> {
    Ok(std::path::absolute(
        config.unwrap_or_else(vendetta_base::config::default_path),
    )?)
}

/// What the link needs to dial: the coordinator's URL and this worker's enrollment.
pub fn target(path: &Path) -> Option<(String, Enrollment)> {
    Some((settings(path)?.url, enrollment()?))
}

pub type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

/// Opens `url`'s worker endpoint: resolving, connecting, and the TLS and
/// WebSocket handshakes each end within `timeout`.
pub fn dial(url: &str, timeout: Duration) -> Result<Socket> {
    let endpoint = endpoint(url)?;
    let uri: tungstenite::http::Uri = endpoint.parse()?;
    let host = uri.host().context("No host")?;
    let port = uri
        .port_u16()
        .unwrap_or(if uri.scheme_str() == Some("wss") {
            443
        } else {
            80
        });
    let address = resolve(host, port, timeout)?;
    let stream = TcpStream::connect_timeout(&address, timeout)
        .with_context(|| {
            format!("No coordinator answers at {host}:{port}: check the URL, and that `vendetta coordinator run` runs there")
        })?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    stream.set_nodelay(true)?;
    // A socket timeout restarts on every byte: a peer trickling its
    // handshake is cut off once the whole of it has taken `timeout`.
    let shut = stream.try_clone()?;
    let cut = vendetta_protocol_rt::bounded::CutOff::after(timeout, move || {
        let _ = shut.shutdown(std::net::Shutdown::Both);
    })?;
    let shaken = tungstenite::client_tls_with_config(
        endpoint,
        stream,
        Some(serve::websocket_config()),
        None,
    );
    // Cut off, the socket is shut even if the handshake came back whole.
    ensure!(
        !cut.done(),
        "The coordinator's WebSocket did not open within {timeout:?}"
    );
    let (socket, _) =
        shaken.map_err(|error| anyhow::anyhow!("The coordinator's WebSocket: {error}"))?;
    Ok(socket)
}

/// `host:port`'s first address within `wait`: the system resolver may wait
/// on unreachable name servers far longer. A lookup past it is left to end
/// on its own thread.
fn resolve(host: &str, port: u16, wait: Duration) -> Result<SocketAddr> {
    let (sender, answer) = mpsc::sync_channel(1);
    let name = (host.to_owned(), port);
    vendetta_instance::Builder::new()
        .name("coordinator resolve".into())
        .spawn(move || {
            let _ = sender.send(name.to_socket_addrs().map(|mut found| found.next()));
        })?;
    match answer.recv_timeout(wait) {
        Ok(found) => found?.with_context(|| format!("{host} has no address")),
        Err(_) => bail!("{host} did not resolve within {wait:?}"),
    }
}

pub fn tcp(socket: &Socket) -> Result<&TcpStream> {
    Ok(match socket.get_ref() {
        MaybeTlsStream::Plain(stream) => stream,
        MaybeTlsStream::Rustls(stream) => stream.get_ref(),
        _ => bail!("Unexpected stream"),
    })
}

pub fn tick(socket: &Socket, every: Duration) -> Result<()> {
    tcp(socket)?.set_read_timeout(Some(every))?;
    Ok(())
}

/// The first line a coordinator answers, within `timeout`. A read restarts
/// its socket timeout on every byte and reads on while a frame is partial, so
/// past `timeout` the socket is shut: a trickled answer ends too.
pub fn answer(socket: &mut Socket, timeout: Duration) -> Result<Own> {
    let shut = tcp(socket)?.try_clone()?;
    let cut = vendetta_protocol_rt::bounded::CutOff::after(timeout, move || {
        let _ = shut.shutdown(std::net::Shutdown::Both);
    })?;
    let answered = first_answer(socket, Instant::now() + timeout);
    ensure!(
        !cut.done(),
        "The coordinator did not answer within {timeout:?}"
    );
    answered
}

fn first_answer(socket: &mut Socket, deadline: Instant) -> Result<Own> {
    loop {
        if let Some(line) = receive(socket)? {
            return match line {
                Line::Other(own) => Ok(own),
                _ => bail!("The coordinator answered with no reply"),
            };
        }
        ensure!(Instant::now() < deadline, "The coordinator did not answer");
    }
}

pub fn receive(socket: &mut Socket) -> Result<Option<Line>> {
    Ok(serve::receive(socket)?)
}

pub fn one_exchange(url: &str, own: Own) -> Result<Own> {
    exchange_within(url, own, Duration::from_secs(15))
}

/// One line to the coordinator and its answer, each step within `wait`.
pub fn exchange_within(url: &str, own: Own, wait: Duration) -> Result<Own> {
    let mut socket = dial(url, wait)?;
    serve::send(&mut socket, &Line::Other(own))?;
    tick(&socket, Duration::from_millis(500))?;
    let answer = answer(&mut socket, wait);
    let _ = socket.close(None);
    let _ = socket.flush();
    answer
}

/// The coordinator this worker joined: its URL and this worker's enrollment.
pub fn joined(config: Option<PathBuf>) -> Result<(String, Enrollment)> {
    target(&config_file(config)?)
        .context("This worker has joined no coordinator: `vendetta coordinator join` first")
}

/// The archive's pieces on the wire.
const PIECE: usize = 1 << 20;

/// Uploads the release in `folder`, this worker's own: its name there.
pub fn upload(config: Option<PathBuf>, folder: &Path) -> Result<String> {
    let (url, enrolled) = joined(config)?;
    let release: vendetta_protocol::rpc::coordinator::Release =
        serde_json::from_slice(&std::fs::read(folder.join("release.json"))?)?;
    let mut socket = dial(&url, Duration::from_secs(30))?;
    serve::send(
        &mut socket,
        &Line::Other(Own::Upload {
            worker_id: enrolled.worker_id,
            token: enrolled.token,
            release,
        }),
    )?;
    use std::io::Read;
    let mut archive = std::fs::File::open(folder.join("files.tar.gz"))?;
    let mut piece = vec![0; PIECE];
    loop {
        let read = archive.read(&mut piece)?;
        if read == 0 {
            break;
        }
        socket.send(tungstenite::Message::binary(piece[..read].to_vec()))?;
    }
    serve::send(&mut socket, &Line::Other(Own::UploadEnd))?;
    tick(&socket, Duration::from_millis(500))?;
    let answered = answer(&mut socket, Duration::from_secs(120));
    let _ = socket.close(None);
    let _ = socket.flush();
    match answered? {
        Own::Uploaded { name } => Ok(name),
        Own::Refused { error } => bail!("The coordinator refused the release: {error}"),
        other => bail!("Unexpected answer: {other:?}"),
    }
}

/// Fetches `revision` for this platform into `into`, as `release publish` writes one.
pub fn fetch(config: Option<PathBuf>, revision: &str, into: &Path) -> Result<()> {
    let (url, enrolled) = joined(config)?;
    let mut socket = dial(&url, Duration::from_secs(30))?;
    serve::send(
        &mut socket,
        &Line::Other(Own::Fetch {
            worker_id: enrolled.worker_id,
            token: enrolled.token,
            revision: revision.to_owned(),
        }),
    )?;
    let release = match answer(&mut socket, Duration::from_secs(60))? {
        Own::Release(release) => release,
        Own::Refused { error } => bail!("The coordinator has no such release: {error}"),
        other => bail!("Unexpected answer: {other:?}"),
    };
    std::fs::create_dir_all(into)?;
    std::fs::write(into.join("release.json"), serde_json::to_vec(&release)?)?;
    use std::io::Write;
    let mut archive = std::fs::File::create(into.join("files.tar.gz"))?;
    let deadline = Instant::now() + Duration::from_secs(600);
    loop {
        ensure!(
            Instant::now() < deadline,
            "The release took too long to arrive"
        );
        match socket.read() {
            Ok(tungstenite::Message::Binary(piece)) => archive.write_all(&piece)?,
            Ok(tungstenite::Message::Text(text)) => match Line::parse(text.as_bytes())? {
                Line::Other(Own::FetchEnd) => break,
                Line::Other(Own::Refused { error }) => bail!("The coordinator: {error}"),
                _ => bail!("Unexpected line while fetching"),
            },
            Ok(tungstenite::Message::Close(_)) => bail!("The coordinator closed mid-release"),
            Ok(_) => {}
            Err(tungstenite::Error::Io(error))
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(error) => return Err(error.into()),
        }
    }
    archive.sync_all()?;
    let _ = socket.close(None);
    let _ = socket.flush();
    Ok(())
}

/// Tells the coordinator what this worker's apply or rollback of `revision` did.
pub fn report(
    config: Option<PathBuf>,
    revision: &str,
    state: &str,
    error: Option<String>,
) -> Result<()> {
    let (url, enrolled) = joined(config)?;
    match one_exchange(
        &url,
        Own::UpdateReport {
            worker_id: enrolled.worker_id,
            token: enrolled.token,
            revision: revision.to_owned(),
            state: state.to_owned(),
            error,
        },
    )? {
        Own::Noted => Ok(()),
        Own::Refused { error } => bail!("The coordinator refused the report: {error}"),
        other => bail!("Unexpected answer: {other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};

    #[test]
    fn a_coordinator_that_trickles_its_handshake_is_cut_off_by_the_deadline() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut request = String::new();
            let mut reader = BufReader::new(&stream);
            while reader.read_line(&mut request).is_ok_and(|read| read > 2) {}
            // A byte each 50 ms keeps a per-read timeout from firing; the
            // answer's head never ends.
            // sleep-ok: the stand-in's pace is what is under test.
            let _ = (&stream).write_all(b"HTTP/1.1 101 Switching Protocols\r\n");
            while (&stream).write_all(b"X").is_ok() {
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let wait = Duration::from_millis(300);
        let started = Instant::now();
        let error = dial(&format!("ws://127.0.0.1:{port}"), wait).err().unwrap();
        assert!(
            format!("{error:#}").contains("did not open within"),
            "{error:#}"
        );
        assert!(started.elapsed() < wait + Duration::from_secs(3));
        server.join().unwrap();
    }

    #[test]
    fn a_coordinator_that_trickles_its_answer_is_cut_off_by_the_deadline() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            let _ = socket.read();
            // A text frame's header promising 100 bytes, then a byte each
            // 50 ms: the frame never completes.
            let stream = socket.get_mut();
            let _ = stream.write_all(&[0x81, 100]);
            // sleep-ok: the stand-in's pace is what is under test.
            while stream.write_all(b"x").is_ok() {
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let wait = Duration::from_millis(500);
        let mut socket = dial(&format!("ws://127.0.0.1:{port}"), wait).unwrap();
        serve::send(&mut socket, &Line::Other(Own::Left)).unwrap();
        tick(&socket, Duration::from_millis(200)).unwrap();
        let started = Instant::now();
        let error = answer(&mut socket, wait).err().unwrap();
        assert!(
            format!("{error:#}").contains("did not answer within"),
            "{error:#}"
        );
        assert!(started.elapsed() < wait + Duration::from_secs(3));
        drop(socket);
        server.join().unwrap();
    }
}
