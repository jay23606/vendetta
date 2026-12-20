//! How a skill's files cross a socket: one JSON line, whose `files` list
//! `{path, mode, size}`, then the files' bytes back to back in that order.
//! Sizes are checked against the limits before anything is read.
use crate::files::{File, MAX_BYTES, MAX_FILES};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{BufRead, Read, Write};

/// The longest header line taken.
const MAX_LINE: u64 = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meta {
    pub path: String,
    pub mode: u32,
    pub size: u64,
}

/// Writes `header` (an object), with `files` listed in it, then the bytes.
pub fn write_frame(out: &mut impl Write, header: &Value, files: &[File]) -> Result<()> {
    let mut header = header.clone();
    let object = header
        .as_object_mut()
        .context("A frame's header is an object")?;
    if !files.is_empty() {
        let metas: Vec<Meta> = files
            .iter()
            .map(|file| Meta {
                path: file.path.clone(),
                mode: file.mode,
                size: file.bytes.len() as u64,
            })
            .collect();
        object.insert("files".into(), json!(metas));
    }
    out.write_all(header.to_string().as_bytes())?;
    out.write_all(b"\n")?;
    for file in files {
        out.write_all(&file.bytes)?;
    }
    out.flush()?;
    Ok(())
}

/// One header line, then the files it lists. The header keeps its `files`.
pub fn read_frame(input: &mut impl BufRead) -> Result<(Value, Vec<File>)> {
    let mut line = Vec::new();
    let read = input.take(MAX_LINE).read_until(b'\n', &mut line)?;
    ensure!(read > 0, "The connection ended early");
    ensure!(line.last() == Some(&b'\n'), "The first line is too long");
    let header: Value = serde_json::from_slice(&line).context("A frame's header")?;
    let metas: Vec<Meta> = match header.get("files") {
        None | Some(Value::Null) => Vec::new(),
        Some(files) => serde_json::from_value(files.clone()).context("A frame's files")?,
    };
    ensure!(metas.len() <= MAX_FILES, "Too many files");
    let mut total = 0u64;
    for meta in &metas {
        total = total.saturating_add(meta.size);
        ensure!(total <= MAX_BYTES, "The files are too large");
    }
    let mut files = Vec::with_capacity(metas.len());
    for meta in metas {
        let mut bytes = vec![0; usize::try_from(meta.size)?];
        input
            .read_exact(&mut bytes)
            .with_context(|| format!("Reading {}", meta.path))?;
        files.push(File {
            path: meta.path,
            mode: meta.mode,
            bytes,
        });
    }
    Ok((header, files))
}

/// A reply's error, when it is one.
pub fn failed(header: &Value) -> Result<()> {
    match header.get("error").and_then(Value::as_str) {
        Some(error) => bail!("{error}"),
        None => Ok(()),
    }
}

/// One request and its reply on a connected stream.
pub fn call<S: Read + Write>(
    stream: S,
    request: &Value,
    files: &[File],
) -> Result<(Value, Vec<File>)> {
    let mut reader = std::io::BufReader::new(stream);
    write_frame(reader.get_mut(), request, files)?;
    let (reply, files) = read_frame(&mut reader)?;
    failed(&reply)?;
    Ok((reply, files))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_cross_whole_and_a_lying_size_is_refused() {
        let files = vec![
            File {
                path: "SKILL.md".into(),
                mode: 0o644,
                bytes: b"hello\nworld".to_vec(),
            },
            File {
                path: "bin/run".into(),
                mode: 0o755,
                bytes: vec![0, 1, 2, b'\n'],
            },
        ];
        let mut wire = Vec::new();
        write_frame(&mut wire, &json!({"op": "put"}), &files).unwrap();
        let (header, read) = read_frame(&mut wire.as_slice()).unwrap();
        assert_eq!(header["op"], "put");
        assert_eq!(read, files);
        let huge = format!(
            "{{\"files\":[{{\"path\":\"a\",\"mode\":420,\"size\":{}}}]}}\n",
            MAX_BYTES + 1
        );
        assert!(read_frame(&mut huge.as_bytes()).is_err());
        let short = b"{\"files\":[{\"path\":\"a\",\"mode\":420,\"size\":9}]}\nabc";
        assert!(read_frame(&mut short.as_slice()).is_err());
        assert!(failed(&json!({"error": "unknown"})).is_err());
    }
}
