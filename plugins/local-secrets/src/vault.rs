//! The vault files: one per vault, 0600 in a 0700 folder, each the whole
//! vault's JSON sealed with ChaCha20-Poly1305 under the key. A file is
//! `VLS1`, a 12-byte nonce, then the ciphertext and its tag; the vault's name
//! is authenticated, so a file renamed to another vault does not open.

use crate::{
    fault::{self, Fault},
    key::Key,
};
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

const MAGIC: &[u8; 4] = b"VLS1";
const NONCE: usize = 12;
const EXTENSION: &str = "vault";
/// A vault's plaintext at most: far above any token set.
const MAX_VAULT: u64 = 8 * 1024 * 1024;

/// One item. Fields hold the values; `owner` is the plugin that saved it
/// (`plugin:NAME`), absent for what the owner or an agent saved.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    pub fields: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub urls: Vec<String>,
    pub created_ms: u64,
    pub updated_ms: u64,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Vault {
    pub items: Vec<Item>,
}

/// An item shown with its fields' names alone, never their values.
impl std::fmt::Debug for Item {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Item")
            .field("id", &self.id)
            .field("title", &self.title)
            .field("owner", &self.owner)
            .field("fields", &self.fields.keys().collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Vault {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Vault")
            .field("items", &self.items)
            .finish()
    }
}

/// A vault name that is one file name and nothing else.
pub fn valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '_' | '-'))
}

pub struct Store {
    dir: PathBuf,
    key: Key,
}

impl Store {
    /// `dir` and `key`; the folder is made private if it is new.
    pub fn new(dir: PathBuf, key: Key) -> Result<Self, Fault> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .map_err(|_| fault::STORE)?;
        Ok(Self { dir, key })
    }

    fn path(&self, name: &str) -> Result<PathBuf, Fault> {
        if !valid_name(name) {
            return Err(fault::BAD_NAME);
        }
        Ok(self.dir.join(format!("{name}.{EXTENSION}")))
    }

    fn sealing(&self) -> Result<LessSafeKey, Fault> {
        UnboundKey::new(&CHACHA20_POLY1305, &*self.key)
            .map(LessSafeKey::new)
            .map_err(|_| fault::CORRUPT)
    }

    /// The vault names, sorted.
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                (path.extension()? == EXTENSION)
                    .then(|| path.file_stem()?.to_str().map(str::to_owned))?
            })
            .filter(|name| valid_name(name))
            .collect();
        names.sort();
        names
    }

    /// The vault, or `None` when there is none by that name.
    pub fn read(&self, name: &str) -> Result<Option<Vault>, Fault> {
        let path = self.path(name)?;
        let meta = match fs::metadata(&path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(fault::STORE),
        };
        if meta.len() > MAX_VAULT {
            return Err(fault::CORRUPT);
        }
        let bytes = fs::read(&path).map_err(|_| fault::STORE)?;
        if bytes.len() < MAGIC.len() + NONCE || &bytes[..MAGIC.len()] != MAGIC {
            return Err(fault::CORRUPT);
        }
        let (nonce, sealed) = bytes[MAGIC.len()..].split_at(NONCE);
        let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| fault::CORRUPT)?;
        let mut buffer = Zeroizing::new(sealed.to_vec());
        let opened = self
            .sealing()?
            .open_in_place(nonce, Aad::from(aad(name)), &mut buffer)
            .map_err(|_| fault::CORRUPT)?;
        serde_json::from_slice(opened)
            .map(Some)
            .map_err(|_| fault::CORRUPT)
    }

    /// Replaces the vault's file, all or nothing.
    pub fn write(&self, name: &str, vault: &Vault) -> Result<(), Fault> {
        let path = self.path(name)?;
        let mut buffer = Zeroizing::new(serde_json::to_vec(vault).map_err(|_| fault::STORE)?);
        let mut nonce = [0u8; NONCE];
        ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut nonce)
            .map_err(|_| fault::STORE)?;
        self.sealing()?
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(aad(name)),
                &mut *buffer,
            )
            .map_err(|_| fault::STORE)?;
        let mut file_bytes = Vec::with_capacity(MAGIC.len() + NONCE + buffer.len());
        file_bytes.extend_from_slice(MAGIC);
        file_bytes.extend_from_slice(&nonce);
        file_bytes.extend_from_slice(&buffer);
        // A vault `read` would refuse is never written.
        if file_bytes.len() as u64 > MAX_VAULT {
            return Err(fault::TOO_LARGE);
        }
        // A name no one can guess, made new, never through a link.
        let mut unique = [0u8; 8];
        ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut unique)
            .map_err(|_| fault::STORE)?;
        let unique: String = unique.iter().map(|byte| format!("{byte:02x}")).collect();
        let temporary = self.dir.join(format!(".{name}.{unique}.tmp"));
        let written = (|| -> std::io::Result<()> {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .custom_flags(libc::O_NOFOLLOW)
                .mode(0o600)
                .open(&temporary)?;
            file.write_all(&file_bytes)?;
            file.sync_all()?;
            fs::rename(&temporary, &path)
        })();
        if written.is_err() {
            let _ = fs::remove_file(&temporary);
            return Err(fault::STORE);
        }
        if let Some(parent) = Path::new(&path).parent()
            && let Ok(dir) = fs::File::open(parent)
        {
            let _ = dir.sync_all();
        }
        Ok(())
    }
}

fn aad(name: &str) -> Vec<u8> {
    let mut aad = b"vendetta-local-secrets/1\0".to_vec();
    aad.extend_from_slice(name.as_bytes());
    aad
}
