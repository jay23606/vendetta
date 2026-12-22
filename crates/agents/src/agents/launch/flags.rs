//! The flags a harness takes a model and an effort as, found among a
//! launch's other arguments.
use anyhow::Result;

/// Each as its harness writes it: `--model`, or `--config=SETTING` for one
/// setting of a flag that takes many.
pub(crate) struct ChoiceFlags(Vec<String>);

impl ChoiceFlags {
    /// Those `provider`'s harness starts a picked model and effort with.
    pub(crate) fn of(provider: &str) -> Result<Self> {
        let effort = vendetta_base::harnesses::get(provider)
            .and_then(|harness| harness.declaration.efforts.first().cloned());
        let model = crate::agents::harnesses::Choice {
            model: Some("model".into()),
            effort: None,
        };
        let effort = crate::agents::harnesses::Choice {
            model: None,
            effort,
        };
        // Apart: a harness may write both as one model.
        let mut written = crate::agents::harnesses::arguments(provider, &model)?;
        written.extend(crate::agents::harnesses::arguments(provider, &effort)?);
        Ok(Self::written(&written))
    }

    /// Those `chosen`, a harness's `--name=value` arguments, are.
    pub(crate) fn written(chosen: &[String]) -> Self {
        Self(
            chosen
                .iter()
                .filter_map(|argument| argument.split_once('='))
                .map(|(name, value)| match value.split_once('=') {
                    Some((setting, _)) => format!("{name}={setting}"),
                    None => name.to_owned(),
                })
                .collect(),
        )
    }

    /// How many of `arguments`' first are one of these flags: `--name=value`,
    /// `--name value`, or the usual short name with its value after it.
    pub(crate) fn leads(&self, arguments: &[String]) -> Option<usize> {
        let first = arguments.first()?;
        self.0.iter().find_map(|flag| {
            let (name, setting) = flag
                .split_once('=')
                .map_or((flag.as_str(), None), |(name, setting)| {
                    (name, Some(setting))
                });
            let short = match name {
                "--model" => "-m",
                "--config" => "-c",
                _ => name,
            };
            let joined = first
                .strip_prefix(name)
                .and_then(|rest| rest.strip_prefix('='));
            let (value, length) = match joined {
                Some(value) => (Some(value), 1),
                None if first == name || first == short => {
                    (arguments.get(1).map(String::as_str), 2)
                }
                None => return None,
            };
            setting
                .is_none_or(|setting| {
                    value
                        .and_then(|value| value.strip_prefix(setting))
                        .is_some_and(|rest| rest.starts_with('='))
                })
                .then_some(length.min(arguments.len()))
        })
    }

    /// `arguments` as these flags, with their values, and all the others.
    pub(crate) fn split(&self, mut arguments: &[String]) -> (Vec<String>, Vec<String>) {
        let (mut flags, mut others) = (Vec::new(), Vec::new());
        while !arguments.is_empty() {
            let found = self.leads(arguments);
            let (taken, rest) = arguments.split_at(found.unwrap_or(1));
            if found.is_some() {
                flags.extend_from_slice(taken);
            } else {
                others.extend_from_slice(taken);
            }
            arguments = rest;
        }
        (flags, others)
    }

    /// `configured` without the flags `own`, a launch's own arguments, gives
    /// too: a harness may refuse a flag given twice.
    pub(crate) fn beside(self, configured: &[String], own: &[String]) -> Vec<String> {
        let given = Self(
            self.0
                .into_iter()
                .filter(|flag| !Self(vec![flag.clone()]).split(own).0.is_empty())
                .collect(),
        );
        given.split(configured).1
    }
}
