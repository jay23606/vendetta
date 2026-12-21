//! Conversations' titles from OpenCode's own database (`opencode.db`, SQLite in
//! WAL mode), read read-only: its `session` table, `session_v2` since OpenCode 2.

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// The longest a read waits on OpenCode's lock.
const BUSY: Duration = Duration::from_millis(200);

/// What OpenCode 1 calls a conversation until it titles it, before its time.
const UNTITLED: &str = "New session - ";

/// `$XDG_DATA_HOME/opencode/opencode.db`, by default under `~/.local/share`:
/// this process's, as a title query carries no agent's environment. An agent
/// started with `OPENCODE_DB`, or of a release channel that keeps
/// `opencode-CHANNEL.db`, has no title here.
pub(crate) fn database() -> Option<PathBuf> {
    use vendetta_protocol_rt::dirs::var_os;
    let data = var_os("XDG_DATA_HOME")
        .filter(|data| !data.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(var_os("HOME")?).join(".local/share")))?;
    Some(data.join("opencode/opencode.db"))
}

/// The files whose change may change a title: the database and its log.
pub(crate) fn files(database: &Path) -> Vec<PathBuf> {
    vec![
        database.to_owned(),
        database.with_file_name("opencode.db-wal"),
    ]
}

/// The title of conversation `id` in `database`, once it has one.
pub(crate) fn title(database: &Path, id: &str) -> Option<String> {
    let connection = Connection::open_with_flags(
        database,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    connection.busy_timeout(BUSY).ok()?;
    ["session_v2", "session"]
        .into_iter()
        .find_map(|table| {
            // A table this version does not have is no answer.
            connection
                .query_row(
                    &format!("SELECT title FROM {table} WHERE id = ?1"),
                    [id],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()
                .ok()
                .flatten()
        })
        .flatten()
        .filter(|title| !title.starts_with(UNTITLED))
}
