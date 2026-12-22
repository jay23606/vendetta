//! A repository's identity (docs/dev/projects.md): the checkout a folder is in,
//! and the id of the project it belongs to, read from the repository's own
//! files, never by running git. The id is `git:` and the origin's normalized
//! URL, else the default branch's upstream remote's; a repository with no
//! remote is `local:PLACE:DIGEST`, of its common directory.

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// The most a repository's `config`, `HEAD`, or `.git` file read here may hold.
const MAX_FILE: u64 = 256 * 1024;
/// A remote that is another repository on this host is followed this far.
const MAX_HOPS: usize = 4;

/// The checkout a folder is in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Root {
    /// Its working tree's top: the checkout, or the worktree.
    pub top: PathBuf,
    /// The repository's common directory, shared by all its worktrees.
    pub common: PathBuf,
    /// Its own git directory, holding its `HEAD`: a worktree's is apart.
    pub git: PathBuf,
}

impl Root {
    /// The folder of the repository's main checkout: what it is named after.
    pub fn main_top(&self) -> PathBuf {
        if self.common.file_name().is_some_and(|name| name == ".git") {
            self.common
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default()
        } else {
            // A bare repository: named after itself.
            self.common.clone()
        }
    }
}

fn read(path: &Path) -> Option<String> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut text = String::new();
    file.take(MAX_FILE).read_to_string(&mut text).ok()?;
    Some(text)
}

/// The checkout `cwd` is in: the nearest folder holding `.git`, a folder or a
/// worktree's file naming its git directory.
pub fn root(cwd: &Path) -> Option<Root> {
    if !cwd.is_absolute() {
        return None;
    }
    let top = cwd.ancestors().find(|dir| dir.join(".git").exists())?;
    let dot_git = top.join(".git");
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else {
        let text = read(&dot_git)?;
        let named = PathBuf::from(text.trim().strip_prefix("gitdir:")?.trim());
        if named.is_absolute() {
            named
        } else {
            top.join(named)
        }
    };
    let git = git_dir.clone();
    let common = match read(&git_dir.join("commondir")) {
        Some(text) => {
            let named = PathBuf::from(text.trim());
            if named.is_absolute() {
                named
            } else {
                git_dir.join(named)
            }
        }
        None => git_dir,
    };
    let common = common.canonicalize().unwrap_or(common);
    Some(Root {
        top: top.to_path_buf(),
        common,
        git,
    })
}

/// The branch the checkout has out, from its `HEAD`; a detached one's
/// commit, shortened. None when `HEAD` is unreadable.
pub fn branch(root: &Root) -> Option<String> {
    let head = read(&root.git.join("HEAD"))?;
    let head = head.trim();
    if let Some(name) = head.strip_prefix("ref:") {
        let name = name.trim();
        let name = name.strip_prefix("refs/heads/").unwrap_or(name);
        return (!name.is_empty() && name.len() <= 255 && !name.chars().any(char::is_control))
            .then(|| name.to_owned());
    }
    (head.len() >= 7 && head.chars().all(|c| c.is_ascii_hexdigit())).then(|| head[..7].to_owned())
}

/// One `[section "sub"]` of a git config, as `(section, subsection, key, value)`
/// lines; enough of git's format for remotes and branches.
fn entries(text: &str) -> Vec<(String, String, String, String)> {
    let mut found = Vec::new();
    let (mut section, mut sub) = (String::new(), String::new());
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if let Some(header) = line.strip_prefix('[').and_then(|l| l.split(']').next()) {
            match header.split_once(char::is_whitespace) {
                Some((name, rest)) => {
                    section = name.to_ascii_lowercase();
                    sub = rest.trim().trim_matches('"').to_owned();
                }
                None => match header.split_once('.') {
                    Some((name, rest)) => {
                        section = name.to_ascii_lowercase();
                        sub = rest.to_owned();
                    }
                    None => {
                        section = header.to_ascii_lowercase();
                        sub.clear();
                    }
                },
            }
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let value = value.trim().trim_matches('"').to_owned();
            found.push((
                section.clone(),
                sub.clone(),
                key.trim().to_ascii_lowercase(),
                value,
            ));
        }
    }
    found
}

fn get<'a>(
    config: &'a [(String, String, String, String)],
    section: &str,
    sub: &str,
    key: &str,
) -> Option<&'a str> {
    config
        .iter()
        .find(|(s, b, k, _)| s == section && b == sub && k == key)
        .map(|(.., value)| value.as_str())
}

/// The remote that names the repository: origin, else its default branch's
/// upstream remote.
pub fn remote_name(common: &Path) -> Option<String> {
    let config = entries(&read(&common.join("config")).unwrap_or_default());
    if get(&config, "remote", "origin", "url").is_some() {
        return Some("origin".into());
    }
    let head = read(&common.join("HEAD"))?;
    let branch = head.trim().strip_prefix("ref: refs/heads/")?;
    let remote = get(&config, "branch", branch, "remote")?;
    get(&config, "remote", remote, "url").map(|_| remote.to_owned())
}

type GitFileStamp = (u64, u64, i64, i64);

fn git_file_stamp(path: &Path) -> Option<GitFileStamp> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::metadata(path).ok()?;
        Some((meta.ino(), meta.len(), meta.mtime(), meta.mtime_nsec()))
    }
    #[cfg(not(unix))]
    {
        let meta = std::fs::metadata(path).ok()?;
        let mtime = meta
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?;
        Some((
            0,
            meta.len(),
            mtime.as_secs() as i64,
            mtime.subsec_nanos() as i64,
        ))
    }
}

type RemoteUrlCache = std::collections::HashMap<
    PathBuf,
    (Option<GitFileStamp>, Option<GitFileStamp>, Option<String>),
>;

vendetta_instance::instance_local! {
    static REMOTE_URLS: std::sync::Mutex<Option<RemoteUrlCache>> = std::sync::Mutex::new(None);
}

/// The URL of [`remote_name`]'s remote, cached by `.git/config` and `HEAD`
/// stamps so listing projects does not re-read `.git/config` for every repo.
pub fn remote_url(common: &Path) -> Option<String> {
    let config_path = common.join("config");
    let head_path = common.join("HEAD");
    let config_stamp = git_file_stamp(&config_path);
    let head_stamp = git_file_stamp(&head_path);
    {
        let cache = REMOTE_URLS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((was_cfg, was_head, url)) = cache.as_ref().and_then(|c| c.get(common))
            && *was_cfg == config_stamp
            && *was_head == head_stamp
        {
            return url.clone();
        }
    }
    let config = entries(&read(&config_path).unwrap_or_default());
    let url = get(&config, "remote", "origin", "url")
        .or_else(|| {
            let head = read(&head_path)?;
            let branch = head.trim().strip_prefix("ref: refs/heads/")?;
            let remote = get(&config, "branch", branch, "remote")?;
            get(&config, "remote", remote, "url")
        })
        .map(str::to_owned);
    let mut cache = REMOTE_URLS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let cache = cache.get_or_insert_with(std::collections::HashMap::new);
    if cache.len() >= 512 && !cache.contains_key(common) {
        cache.clear();
    }
    cache.insert(
        common.to_path_buf(),
        (config_stamp, head_stamp, url.clone()),
    );
    url
}

/// A small file of the repository's, such as a ref, bounded.
pub fn read_small(path: &Path) -> Option<String> {
    read(path)
}

/// Where the user info ends in `after`, what follows a URL's `://`: at its `@`.
/// A password typed with a plain `/` in it counts too: what then reads as the
/// port is no number.
pub fn user_info(after: &str) -> Option<usize> {
    /// The most bytes of a URL such a password is looked for in.
    const FAR: usize = 4096;
    let host = after
        .split(|c: char| c == '/' || c.is_whitespace())
        .next()
        .unwrap_or_default();
    if let Some(at) = host.rfind('@') {
        return Some(at);
    }
    let port = host
        .split_once(':')
        .filter(|_| !host.starts_with('['))
        .map(|(_, port)| port)?;
    if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let near = &after.as_bytes()[..after.len().min(FAR)];
    let word = near.split(u8::is_ascii_whitespace).next()?;
    word.iter().rposition(|byte| *byte == b'@')
}

/// `text`, a URL or a message naming some, each `SCHEME://` URL in it without
/// the login in its user info: `https://USER:SECRET@HOST/PATH` is
/// `https://HOST/PATH`. An SSH URL keeps its user, which its server needs, and
/// drops a password; `USER@HOST:PATH` is left as it is. A repository's URL
/// goes through here wherever it leaves that repository's own config: into a
/// sandbox, an answer, a record, a log, or an error.
pub fn without_login(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (before, after) = rest.split_at(at + 3);
        clean.push_str(before);
        rest = after;
        let Some(end) = user_info(after) else {
            continue;
        };
        let scheme = before[..at]
            .rsplit(|c: char| !c.is_ascii_alphanumeric() && !"+-.".contains(c))
            .next()
            .unwrap_or_default();
        if scheme.to_ascii_lowercase().contains("ssh") {
            let user = after[..end].split(':').next().unwrap_or_default();
            if !user.is_empty() {
                clean.push_str(user);
                clean.push('@');
            }
        }
        rest = &after[end + 1..];
    }
    clean.push_str(rest);
    clean
}

/// A remote on another host, its URL read.
struct Remote<'a> {
    /// Written `[USER@]HOST:PATH`, not as a URL.
    scp: bool,
    /// Its user, over SSH on SSH's own port.
    ssh_user: Option<&'a str>,
    /// Lower-cased, no port.
    host: String,
    /// As written, without a query or fragment.
    path: &'a str,
}

/// `url`, already without its login, as a [`Remote`]; `None` for one that
/// names a folder on this host.
fn remote(url: &str) -> Option<Remote<'_>> {
    let (scheme, authority, path) = match url.split_once("://") {
        Some((scheme, _)) if scheme.eq_ignore_ascii_case("file") => return None,
        Some((scheme, rest)) => {
            let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
            (Some(scheme), authority, path)
        }
        // scp form, `[user@]host:path`, never a path with a slash before the colon.
        None => {
            let (authority, path) = url.split_once(':')?;
            if authority.is_empty() || authority.contains('/') {
                return None;
            }
            (None, authority, path)
        }
    };
    let (user, host) = match authority.rsplit_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, authority),
    };
    let (host, port) = match host.rsplit_once(':') {
        Some((host, port)) if port.bytes().all(|b| b.is_ascii_digit()) => (host, Some(port)),
        _ => (host, None),
    };
    let ssh = port.is_none() && scheme.is_none_or(|scheme| scheme.eq_ignore_ascii_case("ssh"));
    let path = path.split(['?', '#']).next().unwrap_or_default();
    if host.is_empty()
        || path.trim_matches('/').is_empty()
        || path.split('/').any(|part| part == "..")
    {
        return None;
    }
    Some(Remote {
        scp: scheme.is_none(),
        ssh_user: user.filter(|_| ssh),
        host: host.to_ascii_lowercase(),
        path,
    })
}

/// A remote URL as an id's: host lower-cased, no scheme, credentials, port,
/// query, or `.git`, so a repository's https, ssh, and `git@HOST:` remotes are
/// one. `None` for one that names a folder on this host.
pub fn normalize(url: &str) -> Option<String> {
    let url = without_login(url.trim());
    let Remote { host, path, .. } = remote(&url)?;
    let path = path.trim_matches('/');
    let path = path
        .strip_suffix(".git")
        .unwrap_or(path)
        .trim_end_matches('/');
    (!path.is_empty()).then(|| format!("{host}/{path}"))
}

/// The host of the remote `url`, and that remote as a git proxy's `gitconfig`
/// rewrites it: `git@HOST:PATH` and `ssh://git@HOST/PATH` as they are, any
/// other as `https://HOST/PATH`. The path is as written but for empty parts, a
/// query, and a fragment, which the proxy takes none of. `None` for a remote
/// that names a folder on this host.
pub fn proxied(url: &str) -> Option<(String, String)> {
    let url = without_login(url.trim());
    let remote = remote(&url)?;
    let parts: Vec<&str> = remote.path.split('/').filter(|p| !p.is_empty()).collect();
    let (host, path) = (remote.host, parts.join("/"));
    let url = match (remote.ssh_user, remote.scp) {
        (Some("git"), true) => format!("git@{host}:{path}"),
        (Some("git"), false) => format!("ssh://git@{host}/{path}"),
        _ => format!("https://{host}/{path}"),
    };
    Some((host, url))
}

/// The project id of the repository at `root`, on `place`.
pub fn id(root: &Root, place: &str) -> String {
    let mut common = root.common.clone();
    for _ in 0..MAX_HOPS {
        let Some(url) = remote_url(&common) else {
            break;
        };
        if let Some(normalized) = normalize(&url) {
            return format!("git:{normalized}");
        }
        // Another repository on this host: the project is that one's.
        let folder = PathBuf::from(url.strip_prefix("file://").unwrap_or(&url));
        let Some(next) = folder
            .is_absolute()
            .then(|| self::root(&folder).map(|root| root.common))
            .flatten()
            .or_else(|| folder.join("HEAD").is_file().then(|| folder.clone()))
        else {
            break;
        };
        let next = next.canonicalize().unwrap_or(next);
        if next == common {
            break;
        }
        common = next;
    }
    local(&common, place)
}

/// The id of a repository with no remote, by its common folder: what
/// [`id`] gives one, and a sandbox's clone keeps once its folder here is
/// no repository any more.
pub fn local(common: &Path, place: &str) -> String {
    let digest = Sha256::digest(common.to_string_lossy().as_bytes());
    let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    format!("local:{place}:{hex}")
}

/// The sandbox whose own project `id` is: `local:PLACE:DIGEST`, its clone's
/// id, PLACE never `host`.
pub fn sandbox_of(id: &str) -> Option<&str> {
    let (place, digest) = id.strip_prefix("local:")?.split_once(':')?;
    (!place.is_empty() && place != vendetta_protocol::rpc::projects::HOST && !digest.is_empty())
        .then_some(place)
}

/// Whether `id` is sandbox `place`'s own project: a made own container is a
/// place of that project only (owner, 2026-12-04).
pub fn sandbox_own(id: &str, place: &str) -> bool {
    sandbox_of(id) == Some(place)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sandboxs_own_project_is_its_clones_local_id() {
        assert_eq!(sandbox_of("local:web:0a1b"), Some("web"));
        assert!(sandbox_own("local:web:0a1b", "web"));
        assert!(!sandbox_own("local:web:0a1b", "we"));
        assert!(!sandbox_own("local:webs:0a1b", "web"));
        assert_eq!(sandbox_of("local:host:0a1b"), None);
        assert_eq!(sandbox_of("git:github.com/a/b"), None);
        assert_eq!(sandbox_of("local:web:"), None);
        assert_eq!(sandbox_of("local:web"), None);
    }

    #[test]
    fn a_repositorys_remotes_normalize_to_one_id() {
        let same = [
            "https://git.Example.dev/owner/repo.git",
            "https://user:secret@git.example.dev/owner/repo",
            "ssh://git@git.example.dev:2222/owner/repo.git",
            "git@git.example.dev:owner/repo.git",
            "git.example.dev:owner/repo/",
        ];
        for url in same {
            assert_eq!(
                normalize(url).as_deref(),
                Some("git.example.dev/owner/repo"),
                "{url}"
            );
        }
        for local in [
            "/home/u/repo",
            "file:///home/u/repo",
            "../repo",
            "x/y:z",
            "https://h/",
            "https://h/../x",
        ] {
            assert_eq!(normalize(local), None, "{local}");
        }
    }

    #[test]
    fn a_url_keeps_its_ssh_user_and_no_login() {
        for (written, clean) in [
            ("https://me:pw@h.dev/o/r.git", "https://h.dev/o/r.git"),
            ("https://token@h.dev/o/r", "https://h.dev/o/r"),
            ("HTTP://me:p%40w@h.dev:8080/o/r", "HTTP://h.dev:8080/o/r"),
            ("https://me@corp:p@w@h.dev/o/r", "https://h.dev/o/r"),
            // A password with a plain `/`: no port reads as one.
            ("https://me:p/w@h.dev/o/r", "https://h.dev/o/r"),
            ("https://me:1p/w@h.dev/o/r", "https://h.dev/o/r"),
            ("https://me:p[/w@h.dev/o/r", "https://h.dev/o/r"),
            ("https://me:/w@h.dev/o/r", "https://h.dev/o/r"),
            ("https://me:a//b@h.dev/o/r", "https://h.dev/o/r"),
            ("https://me:pw@[::1]:80/o/r", "https://[::1]:80/o/r"),
            ("ssh://git:pw@h.dev/o/r", "ssh://git@h.dev/o/r"),
            ("git+ssh://:pw@h.dev/o/r", "git+ssh://h.dev/o/r"),
            // Nothing to drop.
            ("ssh://git@h.dev:22/o/r", "ssh://git@h.dev:22/o/r"),
            ("git@h.dev:o/r.git", "git@h.dev:o/r.git"),
            ("https://h.dev:443/@o/r@2", "https://h.dev:443/@o/r@2"),
            ("https://[::1]/@o/r", "https://[::1]/@o/r"),
            ("file:///srv/r@2", "file:///srv/r@2"),
            ("/srv/r", "/srv/r"),
            // Every URL a message names.
            (
                "Cloning 'https://a:b@h.dev/x' failed:\nno Password for 'https://t@h.dev': off, me@h.dev",
                "Cloning 'https://h.dev/x' failed:\nno Password for 'https://h.dev': off, me@h.dev",
            ),
        ] {
            assert_eq!(without_login(written), clean);
        }
        assert_eq!(
            normalize("https://me:p/w@h.dev/o/r").as_deref(),
            Some("h.dev/o/r")
        );
        assert_eq!(
            normalize("https://h.dev/o/r.git?private_token=x#y").as_deref(),
            Some("h.dev/o/r")
        );
    }

    /// A job's output goes through it line by line, however long one is.
    #[test]
    fn a_long_line_without_spaces_is_read_once() {
        for piece in ["https://h.dev/o/r,", "https://me:pw@h.dev/"] {
            let line = piece.repeat((1 << 19) / piece.len()) + "@";
            let started = std::time::Instant::now();
            let clean = without_login(&line);
            assert!(started.elapsed() < std::time::Duration::from_secs(5));
            assert!(!clean.contains("pw"));
        }
    }

    #[test]
    fn a_proxied_remote_keeps_its_path_in_a_form_a_gitconfig_rewrites() {
        for (written, host, url) in [
            ("git@h.dev:o/r.git", "h.dev", "git@h.dev:o/r.git"),
            ("git@h.dev:/o/r.git", "h.dev", "git@h.dev:o/r.git"),
            ("ssh://git:pw@H.dev/o/r", "h.dev", "ssh://git@h.dev/o/r"),
            (
                "ssh://git@h.dev:2222/o/r.git",
                "h.dev",
                "https://h.dev/o/r.git",
            ),
            ("git+ssh://git@h.dev/o/r", "h.dev", "https://h.dev/o/r"),
            ("me@h.dev:o/r.git", "h.dev", "https://h.dev/o/r.git"),
            ("h.dev:o/r", "h.dev", "https://h.dev/o/r"),
            (
                "http://me:pw@H.dev//o/r.git",
                "h.dev",
                "https://h.dev/o/r.git",
            ),
            (
                "https://h.dev:8443/o/r.git?t=x#y",
                "h.dev",
                "https://h.dev/o/r.git",
            ),
        ] {
            assert_eq!(
                proxied(written),
                Some((host.into(), url.into())),
                "{written}"
            );
        }
        for folder in [
            "/srv/r",
            "file:///srv/r",
            "../r",
            "https://h.dev",
            "https://h.dev/../r",
            "",
        ] {
            assert_eq!(proxied(folder), None, "{folder}");
        }
    }

    #[test]
    fn a_local_repositorys_id_is_its_common_folders_so_it_can_be_kept_without_it() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().canonicalize().unwrap().join("solo");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        let found = id(&root(&repo).unwrap(), "host");
        assert!(found.starts_with("local:host:"), "{found}");
        // What a sandbox's clone keeps once this folder is no repository.
        assert_eq!(found, local(&repo.join(".git"), "host"));
    }

    fn git(dir: &Path, args: &[&str]) {
        let status = vendetta_instance::command("git")
            .args([
                "-c",
                "init.defaultBranch=main",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
            ])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(status.status.success(), "{args:?}: {status:?}");
    }

    #[test]
    fn worktrees_and_folder_remotes_are_one_project() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let repo = base.join("repo");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        git(&repo, &["init", "-q"]);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "one"]);
        git(&repo, &["worktree", "add", "-q", "-b", "side", "../side"]);
        let main = root(&repo.join("src")).unwrap();
        let side = root(&base.join("side")).unwrap();
        assert_eq!(main.top, repo);
        assert_eq!(side.top, base.join("side"));
        assert_eq!(side.common, main.common);
        assert_eq!(side.main_top(), repo);
        // Each has its own branch out, read from its own HEAD.
        assert_eq!(branch(&side).as_deref(), Some("side"));
        let main_branch = branch(&main).unwrap();
        assert!(
            main_branch == "main" || main_branch == "master",
            "{main_branch}"
        );
        git(&base.join("side"), &["checkout", "-q", "--detach"]);
        let detached = branch(&side).unwrap();
        assert_eq!(detached.len(), 7);
        assert!(
            detached.chars().all(|c| c.is_ascii_hexdigit()),
            "{detached}"
        );
        // No remote: local to its place, the same for both worktrees.
        let local = id(&main, "host");
        assert!(local.starts_with("local:host:"), "{local}");
        assert_eq!(id(&side, "host"), local);
        // A clone of it, by folder, joins it; with an origin, both are that.
        git(&base, &["clone", "-q", repo.to_str().unwrap(), "copy"]);
        let copy = root(&base.join("copy")).unwrap();
        assert_eq!(id(&copy, "host"), local);
        git(
            &repo,
            &[
                "remote",
                "add",
                "origin",
                "git@git.example.dev:owner/repo.git",
            ],
        );
        assert_eq!(id(&main, "host"), "git:git.example.dev/owner/repo");
        assert_eq!(id(&copy, "host"), "git:git.example.dev/owner/repo");
        // No origin, but the default branch's upstream.
        let other = base.join("other");
        std::fs::create_dir_all(&other).unwrap();
        git(&other, &["init", "-q"]);
        git(&other, &["remote", "add", "up", "https://h.dev/a/b"]);
        git(&other, &["config", "branch.main.remote", "up"]);
        assert_eq!(id(&root(&other).unwrap(), "host"), "git:h.dev/a/b");
        assert!(root(Path::new("relative")).is_none());
    }
}
