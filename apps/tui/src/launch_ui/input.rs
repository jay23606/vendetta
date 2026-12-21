//! Launch dialog argument construction, dispatch, outcome polling, paste, and key handling.

use super::*;

impl Dialog {
    pub(super) fn arguments(&self) -> anyhow::Result<serde_json::Value> {
        if let Some(shared) = &self.shared {
            let provider = &self.provider;
            let mut value = serde_json::json!({"provider": provider,
                "person": shared.person, "project": shared.project});
            if let Some(model) = checked_model(&self.model)? {
                value["model"] = model.into();
            }
            if let Some(effort) = effort_name(provider, self.effort) {
                value["effort"] = effort.into();
            }
            return Ok(value);
        }
        anyhow::ensure!(
            !(self.manager && self.window),
            "A manager starts in its project's Agents tab, not a terminal window"
        );
        if let Some(reason) = self.harness_denied() {
            anyhow::bail!(harness_denied_words(
                &crate::harnesses::name(&self.provider),
                &reason
            ));
        }
        if let Some(login) = self.login()
            && let Some(reason) = &login.denied
        {
            anyhow::bail!(login_denied_words(&login.label, reason));
        }
        // Elsewhere: by the project's id, in its checkout there or a clone.
        if let Some((record, choice)) = self.place() {
            if let Some(reason) = &choice.reason {
                anyhow::bail!("It cannot start on {}: {}", choice.place, refusal(reason));
            }
            // A worktree the owner typed: by its folder, which the worker
            // files under the record; a name would route to a sandbox sharing it.
            if choice.place == HOST && self.typed_other_checkout() {
                let value = serde_json::json!({"provider": self.provider, "cwd": self.cwd.trim()});
                return self.launch_options(value);
            }
            // Here too in its checkout: a folder launch by a name its sandbox
            // shares would start in that sandbox. Here with none, in a clone.
            if self.elsewhere().is_some()
                || self.in_checkout_here()
                || self.here_instead().is_some()
            {
                let mut value = serde_json::json!({"provider": self.provider,
                    "project_id": record.record.id, "place": choice.place});
                if let Some(subdir) = self.subdir() {
                    value["subdir"] = subdir.into();
                }
                return self.launch_options(value);
            }
        }
        // Neither a project nor a folder: the worker starts a chat in Chats.
        let chat = self.chat();
        anyhow::ensure!(
            chat || self.window || !self.project.trim().is_empty(),
            "Enter a project name, or clear the folder to start a chat"
        );
        // A sandbox project's agent starts in its sandbox's clone, which
        // the worker chooses: a folder here is not needed.
        let in_sandbox = self.sandbox().is_some();
        anyhow::ensure!(
            chat || in_sandbox || std::path::Path::new(&self.cwd).is_absolute(),
            "Give the folder's full path, starting with /"
        );
        anyhow::ensure!(
            chat || in_sandbox || std::path::Path::new(&self.cwd).is_dir(),
            "{} is not an existing folder",
            self.cwd
        );
        let value = if chat {
            serde_json::json!({"provider": self.provider})
        } else if self.window {
            serde_json::json!({"provider": self.provider, "cwd": self.cwd, "placement": "terminal"})
        } else {
            serde_json::json!({"provider": self.provider, "project": self.project, "cwd": self.cwd})
        };
        self.launch_options(value)
    }

    /// The rest of a launch's arguments: its terminal, profile, model,
    /// effort, and a manager's team and request or an agent's first message.
    pub(super) fn launch_options(
        &self,
        mut value: serde_json::Value,
    ) -> anyhow::Result<serde_json::Value> {
        if let Some(terminal) = &self.terminal {
            value["terminal"] = terminal.clone().into();
        }
        if self.profile > 0 {
            let profile = self.profiles().nth(self.profile - 1).ok_or_else(|| {
                anyhow::anyhow!("Selected profile is unavailable for this provider")
            })?;
            anyhow::ensure!(
                profile.model.is_none() || self.model.trim().is_empty(),
                "The profile {} names its model; leave Model on the default",
                profile.name
            );
            value["session_profile"] = serde_json::to_value(profile)?;
        }
        let provider = &self.provider;
        if let Some(model) = checked_model(&self.model)? {
            value["model"] = model.into();
        }
        if let Some(effort) = effort_name(provider, self.effort) {
            value["effort"] = effort.into();
        }
        // The login it runs on, as the Login row shows it; a sandbox's is its Sharing's.
        if let Some(login) = self.login() {
            value["login"] = serde_json::to_value(login.pick)?;
        }
        if self.manager {
            value["manager"] = true.into();
            // Only what was chosen; the rest stays the config's.
            let mut team = serde_json::Map::new();
            if let Some(model) = checked_model(&self.team_model)
                .map_err(|error| anyhow::anyhow!("Team model: {error}"))?
            {
                team.insert("model".into(), model.into());
            }
            if let Some(effort) = effort_name(provider, self.team_effort) {
                team.insert("effort".into(), effort.into());
            }
            if !team.is_empty() {
                value["team"] = serde_json::json!({provider: team});
            }
            if !self.members.is_empty() {
                value["members"] = self
                    .members
                    .iter()
                    .map(|member| member.key.as_str())
                    .collect::<Vec<_>>()
                    .into();
            }
            let task = self.task.trim();
            if !task.is_empty() {
                anyhow::ensure!(
                    task.len() <= MAX_TASK,
                    "The request is at most {} KiB",
                    MAX_TASK / 1024
                );
                value["task"] = task.into();
            }
        } else if self.prompts() {
            let prompt = self.task.trim();
            if !prompt.is_empty() {
                anyhow::ensure!(
                    prompt.len() <= MAX_TASK,
                    "The first message is at most {} KiB",
                    MAX_TASK / 1024
                );
                value["prompt"] = prompt.into();
            }
        }
        Ok(value)
    }

    /// A launch is out, other than one waiting for its clone, which goes on
    /// without the dialog.
    pub(crate) fn busy(&self) -> bool {
        self.receiver.is_some() && !self.cloning()
    }

    pub(super) fn cloning(&self) -> bool {
        self.receiver.is_some() && self.cloning.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    pub(crate) fn set_pending_for_test(
        &mut self,
        receiver: mpsc::Receiver<Result<Launched, String>>,
    ) {
        self.dispatched = true;
        self.receiver = Some(receiver);
    }

    /// The launch outcome once known; `Ok(None)` started in a terminal window.
    /// A manager that started without its brief keeps the dialog open to say so.
    pub fn outcome(&mut self) -> Option<Result<Option<LaunchReceipt>, String>> {
        let result = match self.receiver.as_ref()?.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err("Launch worker disconnected".into()),
        };
        self.receiver = None;
        Some(match result {
            Ok(launched) => {
                if let Some(warning) = launched.warning {
                    self.warning = warning;
                }
                Ok(launched.receipt)
            }
            // A refusal started nothing: its message, without its code.
            Err(error) => {
                self.error = match refused(&error) {
                    Some(said) => said.to_owned(),
                    None => {
                        format!("{error}\nLaunch may have started. Inspect before trying again.")
                    }
                };
                Err(error)
            }
        })
    }

    pub fn paste(&mut self, text: &str) {
        if self.dispatched || self.confirming {
            return;
        }
        self.provisional = false;
        match self.input() {
            Input::Project if !self.window => self.project.push_str(&dialog::pasted_line(text)),
            Input::Folder => {
                self.folder_edited = true;
                self.cwd.push_str(&dialog::pasted_line(text));
            }
            Input::Model => self.model.push_str(dialog::pasted_line(text).trim()),
            Input::TeamModel => self.team_model.push_str(dialog::pasted_line(text).trim()),
            // A request may span lines; other control characters never reach it.
            Input::Request => self.task.extend(
                text.replace("\r\n", "\n")
                    .replace('\r', "\n")
                    .chars()
                    .map(|c| {
                        if c.is_control() && c != '\n' && c != '\t' {
                            ' '
                        } else {
                            c
                        }
                    }),
            ),
            _ => {}
        }
    }

    // Returns true only when the dialog can be dismissed. Dispatch is one-shot:
    // errors may be uncertain and must never turn Enter into a duplicate launch.
    pub fn key(&mut self, key: KeyEvent, keys: &Keys, terminals: &Terminals) -> bool {
        let action = keys.action(key);
        if self.receiver.is_some() {
            return self.cloning() && matches!(action, Some(Action::Cancel | Action::Abort));
        }
        if matches!(action, Some(Action::Cancel | Action::Abort)) {
            return true;
        }
        if self.dispatched {
            return false;
        }
        // Anything but moving between fields is the owner's choice.
        if !matches!(action, Some(Action::NextProject | Action::PreviousProject)) {
            self.provisional = false;
        }
        if self.confirming {
            if action == Some(Action::Confirm) {
                match self.arguments() {
                    Ok(arguments) => {
                        let (sender, receiver) = mpsc::channel();
                        let terminals = terminals.clone();
                        // A first message waits for the agent to take input too.
                        let manager = self.manager || arguments.get("prompt").is_some();
                        let server = self.server.clone();
                        let cloning = self.cloning.clone();
                        let open: Weak<()> = Arc::downgrade(&self.open);
                        self.dispatched = true;
                        self.receiver = Some(receiver);
                        std::thread::spawn(move || {
                            // A manager's launch waits for it to take its brief, on a
                            // connection of its own so the chooser's calls never wait.
                            // One on a place with no checkout clones it first: it
                            // follows the clone's job, and the dialog may close.
                            let create = |server: &crate::server::Server| {
                                vendetta_protocol::rpc::projects::create_after_clone(
                                    |method, arguments| {
                                        if method == "jobs" {
                                            cloning.store(true, Ordering::Relaxed);
                                        }
                                        server.call(method, arguments)
                                    },
                                    arguments,
                                    CLONE_POLL,
                                )
                            };
                            let value = if manager {
                                crate::server::dedicated(terminals.socket())
                                    .and_then(|server| create(&server))
                            } else {
                                crate::server::shared(terminals.socket())
                                    .and_then(|server| create(&server))
                            };
                            let result = value
                                .and_then(|value| {
                                    launched(&value, |key| {
                                        // Closed while it cloned: nothing opens under the owner.
                                        anyhow::ensure!(
                                            open.upgrade().is_some(),
                                            "The dialog closed"
                                        );
                                        crate::sandboxes_ui::focus(terminals.socket(), &server, key)
                                    })
                                })
                                .map_err(|error| error.to_string());
                            let _ = sender.send(result);
                        });
                    }
                    Err(error) => {
                        self.error = error.to_string();
                        self.confirming = false;
                    }
                }
            }
            return false;
        }
        let input = self.input();
        let editing = matches!(
            input,
            Input::Project | Input::Folder | Input::Model | Input::TeamModel | Input::Request
        );
        if editing
            && let KeyCode::Char(c) = key.code
            && crate::keys::plain(&key)
        {
            self.paste(&c.to_string());
            return false;
        }
        let count = self.inputs().len();
        match action {
            Some(Action::NextProject) => self.field = (self.field + 1) % count,
            Some(Action::PreviousProject) => self.field = (self.field + count - 1) % count,
            Some(Action::Backspace) if editing => match input {
                Input::Folder => {
                    self.folder_edited = true;
                    self.cwd.pop();
                }
                Input::Model => {
                    self.model.pop();
                }
                Input::TeamModel => {
                    self.team_model.pop();
                }
                Input::Request => {
                    self.task.pop();
                }
                _ if !self.window => {
                    self.project.pop();
                }
                _ => {}
            },
            Some(Action::ClearInput) if editing => match input {
                Input::Folder => {
                    self.folder_edited = true;
                    self.cwd.clear();
                }
                Input::Model => self.model.clear(),
                Input::TeamModel => self.team_model.clear(),
                Input::Request => self.task.clear(),
                _ if !self.window => self.project.clear(),
                _ => {}
            },
            Some(Action::Expand | Action::Down | Action::Collapse | Action::Up) => {
                let backwards = matches!(action, Some(Action::Collapse | Action::Up));
                match input {
                    Input::Type if self.window => {
                        self.error = "A manager starts in its project's Agents tab, so this chooser, which starts agents in a new terminal window, cannot start one.".into();
                    }
                    Input::Type => {
                        self.manager = !self.manager;
                        self.error.clear();
                    }
                    Input::Provider => self.switch_provider(backwards),
                    Input::Place => {
                        self.cycle_place(backwards);
                        self.settle_place();
                    }
                    Input::Login => self.cycle_login(backwards),
                    Input::Model => {
                        let login = self.model_login();
                        self.model = cycled_model(&self.provider, login, &self.model, backwards);
                    }
                    Input::TeamModel => {
                        let login = self.model_login();
                        self.team_model =
                            cycled_model(&self.provider, login, &self.team_model, backwards);
                    }
                    Input::Effort => {
                        self.effort = cycled(self.effort, self.efforts().len() + 1, backwards);
                    }
                    Input::TeamEffort => {
                        self.team_effort =
                            cycled(self.team_effort, self.efforts().len() + 1, backwards);
                    }
                    Input::Profile => {
                        self.profile = cycled(self.profile, self.profiles().count() + 1, backwards);
                    }
                    _ => {}
                }
            }
            Some(Action::Confirm) => match self.arguments() {
                Ok(_) => {
                    self.confirming = true;
                    self.error.clear();
                }
                Err(error) => self.error = error.to_string(),
            },
            _ => {}
        }
        false
    }
}
