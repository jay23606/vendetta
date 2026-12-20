//! Vendetta's own skills, built into the plugin: library entries that are
//! always present and change with Vendetta.
use vendetta_library::File;

/// Each built-in skill: its name and `SKILL.md`.
const SKILLS: [(&str, &str); 4] = [
    (
        "vendetta",
        include_str!("../../../../integrations/skills/vendetta/SKILL.md"),
    ),
    (
        "vendetta-teams",
        include_str!("../../../../integrations/skills/vendetta-teams/SKILL.md"),
    ),
    (
        "vendetta-alerts",
        include_str!("../../../../integrations/skills/vendetta-alerts/SKILL.md"),
    ),
    (
        "vendetta-pages",
        include_str!("../../../../integrations/skills/vendetta-pages/SKILL.md"),
    ),
];

pub fn names() -> impl Iterator<Item = &'static str> {
    SKILLS.iter().map(|(name, _)| *name)
}

pub fn is(name: &str) -> bool {
    names().any(|built| built == name)
}

/// The built-in skills: name and files.
pub fn skills() -> Vec<(&'static str, Vec<File>)> {
    SKILLS
        .iter()
        .map(|(name, text)| {
            (
                *name,
                vec![File {
                    path: "SKILL.md".into(),
                    mode: vendetta_library::files::PLAIN,
                    bytes: text.as_bytes().to_vec(),
                }],
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_built_in_is_a_skill_named_as_its_entry() {
        for (name, files) in skills() {
            vendetta_library::files::check(&files).unwrap();
            let text = String::from_utf8(files[0].bytes.clone()).unwrap();
            let (named, description) = vendetta_library::discover::frontmatter(&text);
            assert_eq!(named.as_deref(), Some(name));
            assert!(!description.is_empty(), "{name}");
            assert!(vendetta_library::discover::valid_name(name));
        }
    }
}
