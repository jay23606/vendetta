//! What the coordinator keeps (`library.json`, no credential in it) and
//! what it pushes to workers: the manifest, with no server's URL, headers,
//! or tokens.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Live {
    /// The worker that holds the folder, as the coordinator names it.
    pub worker: String,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillEntry {
    pub name: String,
    pub hash: String,
    pub bytes: u64,
    #[serde(default)]
    pub description: String,
    /// As the owner gave it, which `update` fetches again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub git_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live: Option<Live>,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default)]
    pub installed_ms: i64,
}

/// An MCP server: a URL, header values holding `vendetta secret`
/// references only, and whether it signs in with OAuth.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpEntry {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub oauth: bool,
    /// The OAuth client the owner gave, for a server that registers none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<OauthClient>,
    #[serde(default)]
    pub installed_ms: i64,
}

/// An OAuth client of the owner's: its id, and a secret reference (never a secret).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OauthClient {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Library {
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub skills: Vec<SkillEntry>,
    #[serde(default)]
    pub mcp: Vec<McpEntry>,
}

/// What a worker is told: names, hashes, and sizes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub revision: u64,
    pub skills: Vec<ManifestSkill>,
    pub mcp: Vec<String>,
    #[serde(default)]
    pub skip: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestSkill {
    pub name: String,
    pub hash: String,
    pub bytes: u64,
    #[serde(default)]
    pub description: String,
}

impl Library {
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).with_context(|| path.display().to_string()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error).with_context(|| path.display().to_string()),
        }
    }

    /// Written whole through a file beside it, private.
    pub fn save(&self, path: &Path) -> Result<()> {
        vendetta_protocol::write_private(path, &serde_json::to_vec_pretty(self)?)
    }

    pub fn skill(&self, name: &str) -> Option<&SkillEntry> {
        self.skills.iter().find(|skill| skill.name == name)
    }

    /// Adds or replaces a skill entry, the revision moving.
    pub fn put_skill(&mut self, entry: SkillEntry) {
        match self
            .skills
            .iter_mut()
            .find(|skill| skill.name == entry.name)
        {
            Some(slot) => *slot = entry,
            None => self.skills.push(entry),
        }
        self.skills.sort_by(|a, b| a.name.cmp(&b.name));
        self.revision += 1;
    }

    pub fn remove_skill(&mut self, name: &str) -> Result<SkillEntry> {
        let at = self
            .skills
            .iter()
            .position(|skill| skill.name == name)
            .with_context(|| format!("No skill {name}"))?;
        self.revision += 1;
        Ok(self.skills.remove(at))
    }

    /// A server's name is unique: one that exists is refused.
    pub fn add_mcp(&mut self, entry: McpEntry) -> Result<()> {
        ensure!(
            self.mcp.iter().all(|server| server.name != entry.name),
            "{} is already in the library",
            entry.name
        );
        self.mcp.push(entry);
        self.mcp.sort_by(|a, b| a.name.cmp(&b.name));
        self.revision += 1;
        Ok(())
    }

    pub fn remove_mcp(&mut self, name: &str) -> Result<McpEntry> {
        let Some(at) = self.mcp.iter().position(|server| server.name == name) else {
            bail!("No server {name}");
        };
        self.revision += 1;
        Ok(self.mcp.remove(at))
    }

    pub fn manifest(&self, skip: &[String]) -> Manifest {
        Manifest {
            revision: self.revision,
            skills: self
                .skills
                .iter()
                .map(|skill| ManifestSkill {
                    name: skill.name.clone(),
                    hash: skill.hash.clone(),
                    bytes: skill.bytes,
                    description: skill.description.clone(),
                })
                .collect(),
            mcp: self.mcp.iter().map(|server| server.name.clone()).collect(),
            skip: skip.to_vec(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(name: &str, hash: &str) -> SkillEntry {
        SkillEntry {
            name: name.into(),
            hash: hash.into(),
            bytes: 1,
            description: String::new(),
            source: None,
            git_ref: None,
            commit: None,
            live: None,
            builtin: false,
            installed_ms: 0,
        }
    }

    #[test]
    fn every_change_moves_the_revision_and_the_manifest_holds_no_url() {
        let mut library = Library::default();
        library.put_skill(skill("b", "sha256:1"));
        library.put_skill(skill("a", "sha256:2"));
        library.put_skill(skill("b", "sha256:3"));
        library
            .add_mcp(McpEntry {
                name: "brave".into(),
                url: "https://secret.example/mcp".into(),
                headers: BTreeMap::new(),
                oauth: false,
                client: None,
                installed_ms: 0,
            })
            .unwrap();
        assert!(library.add_mcp(library.mcp[0].clone()).is_err());
        let manifest = library.manifest(&["mcp:brave".into()]);
        assert_eq!(manifest.revision, 4);
        assert_eq!(manifest.skills[1].hash, "sha256:3");
        let text = serde_json::to_string(&manifest).unwrap();
        assert!(!text.contains("secret.example"), "{text}");
        library.remove_skill("a").unwrap();
        assert!(library.remove_skill("a").is_err());
    }

    #[test]
    fn a_library_is_kept_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.json");
        assert_eq!(Library::load(&path).unwrap(), Library::default());
        let mut library = Library::default();
        library.put_skill(skill("a", "sha256:2"));
        library.save(&path).unwrap();
        assert_eq!(Library::load(&path).unwrap(), library);
    }
}
