//! Transcript cursors move on every tick an agent writes, and a running turn's
//! receipt changes around each edit of its message. A save that changes only
//! those delivery fields of a few topics ([`Delivery`]) writes them to a small
//! file beside the state file, `<state>.cursors`, naming the write of the state
//! file it applies to. Any other change writes the whole state file under the
//! next generation, which retires the small file, so what other readers take
//! from the state file (bindings, names, archived and deleted marks) is always
//! there. Each save is still one atomic write of everything it changed.
use super::*;
use sha2::{Digest, Sha256};

/// The most bytes the small file holds before a save writes the state file instead.
const SIDE_BYTES: usize = 64 * 1024;

/// What the state file on disk holds.
#[derive(Default)]
pub(super) struct Written {
    pub(super) generation: u64,
    /// The state file's hash, which the cursors file names.
    file: [u8; 32],
    /// Everything but the topics and idle_observations, hashed; none before the
    /// first read or write, and after a read whose state writes differently from the file.
    rest: Option<[u8; 32]>,
    /// `idle_observations` as the state file on disk holds it.
    base_idle_observations: BTreeMap<String, idle_timeout::Observation>,
    /// Each topic's conversation, delivery fields, and hash as the state file holds them.
    keys: Vec<String>,
    base: Vec<Value>,
    topics: Vec<[u8; 32]>,
    /// The cursors file's bytes for this generation, once written or read.
    cursors: Option<Vec<u8>>,
}

/// A topic's fields that change as its agent writes, transitions, and
/// streams, which only the router reads.
#[derive(Serialize)]
struct Delivery<'a> {
    cursor: &'a Option<String>,
    #[serde(skip_serializing_if = "none")]
    supported: &'a Option<bool>,
    #[serde(skip_serializing_if = "empty")]
    progress: &'a Vec<Progress>,
    #[serde(skip_serializing_if = "none")]
    running: &'a Option<RunningMessage>,
    state: &'a Option<AgentState>,
    observed_ms: &'a Option<i64>,
    latest_reply: &'a Option<String>,
    final_reference: &'a Option<vendetta_protocol::FinalReference>,
}

fn none<T>(value: &&Option<T>) -> bool {
    value.is_none()
}

fn empty<T>(value: &&Vec<T>) -> bool {
    value.is_empty()
}

fn present<'de, D, T>(deserializer: D) -> std::result::Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

fn swap_opt<T>(slot: &mut Option<T>, next: Option<Option<T>>) -> Option<Option<T>> {
    next.map(|value| std::mem::replace(slot, value))
}

#[derive(Deserialize)]
struct DeliveryRead {
    cursor: Option<String>,
    #[serde(default)]
    supported: Option<bool>,
    #[serde(default)]
    progress: Vec<Progress>,
    #[serde(default)]
    running: Option<RunningMessage>,
    #[serde(default, deserialize_with = "present")]
    state: Option<Option<AgentState>>,
    #[serde(default, deserialize_with = "present")]
    observed_ms: Option<Option<i64>>,
    #[serde(default, deserialize_with = "present")]
    latest_reply: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    final_reference: Option<Option<vendetta_protocol::FinalReference>>,
}

impl<'a> Delivery<'a> {
    fn of(topic: &'a Topic) -> Self {
        Self {
            cursor: &topic.cursor,
            supported: &topic.supported,
            progress: &topic.progress,
            running: &topic.running,
            state: &topic.state,
            observed_ms: &topic.observed_ms,
            latest_reply: &topic.latest_reply,
            final_reference: &topic.final_reference,
        }
    }
}

impl DeliveryRead {
    /// Puts these fields in `topic`, and returns the ones it had.
    fn swap(self, topic: &mut Topic) -> DeliveryRead {
        DeliveryRead {
            cursor: std::mem::replace(&mut topic.cursor, self.cursor),
            supported: std::mem::replace(&mut topic.supported, self.supported),
            progress: std::mem::replace(&mut topic.progress, self.progress),
            running: std::mem::replace(&mut topic.running, self.running),
            state: swap_opt(&mut topic.state, self.state),
            observed_ms: swap_opt(&mut topic.observed_ms, self.observed_ms),
            latest_reply: swap_opt(&mut topic.latest_reply, self.latest_reply),
            final_reference: swap_opt(&mut topic.final_reference, self.final_reference),
        }
    }
}

#[derive(Serialize)]
struct Side<'a> {
    generation: u64,
    state: String,
    cursors: Vec<Moved<'a>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    idle_observations: Option<&'a BTreeMap<String, idle_timeout::Observation>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SideRead {
    generation: u64,
    /// The state file it applies to; a file changed by hand since takes none.
    #[serde(default)]
    state: Option<String>,
    cursors: Vec<MovedRead>,
    #[serde(default)]
    idle_observations: Option<BTreeMap<String, idle_timeout::Observation>>,
}

#[derive(Serialize)]
struct Moved<'a> {
    topic: usize,
    conversation_key: &'a str,
    #[serde(flatten)]
    delivery: Delivery<'a>,
}

#[derive(Deserialize)]
struct MovedRead {
    topic: usize,
    conversation_key: String,
    #[serde(flatten)]
    delivery: DeliveryRead,
}

fn hash(value: &impl Serialize) -> Result<[u8; 32]> {
    Ok(Sha256::digest(serde_json::to_vec(value)?).into())
}

fn hex(hash: &[u8; 32]) -> String {
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Everything in `state` but its topics and idle_observations, hashed.
fn rest(state: &mut State) -> Result<[u8; 32]> {
    let topics = std::mem::take(&mut state.topics);
    let idle_observations = std::mem::take(&mut state.idle_observations);
    let rest = hash(&*state);
    state.topics = topics;
    state.idle_observations = idle_observations;
    rest
}

impl Written {
    /// What `raw`, the state file, holds as `state`; `exact` when `raw` is
    /// `state` as written, else a state that writes differently (one a load
    /// repaired or an older build wrote) is written whole at the next save.
    pub(super) fn loaded(raw: &[u8], state: &mut State, exact: bool) -> Result<Self> {
        let file: [u8; 32] = Sha256::digest(raw).into();
        let same = exact || hash(&*state)? == file;
        Ok(Self {
            generation: state.generation,
            file,
            rest: if same { Some(rest(state)?) } else { None },
            base_idle_observations: state.idle_observations.clone(),
            keys: state
                .topics
                .iter()
                .map(|topic| topic.conversation_key.clone())
                .collect(),
            base: state
                .topics
                .iter()
                .map(|topic| serde_json::to_value(Delivery::of(topic)))
                .collect::<Result<_, _>>()?,
            topics: state.topics.iter().map(hash).collect::<Result<_>>()?,
            cursors: None,
        })
    }

    /// The cursors file for `state` when it differs from the state file on disk
    /// in a few topics' delivery fields alone; none when anything else changed.
    pub(super) fn cursors_only(&self, state: &mut State) -> Result<Option<Vec<u8>>> {
        let Some(base_rest) = self.rest else {
            return Ok(None);
        };
        if state.generation != self.generation
            || state.topics.len() != self.keys.len()
            || state
                .topics
                .iter()
                .zip(&self.keys)
                .any(|(topic, key)| &topic.conversation_key != key)
            || rest(state)? != base_rest
        {
            return Ok(None);
        }
        let mut moved = Vec::new();
        for (index, topic) in state.topics.iter_mut().enumerate() {
            if hash(&*topic)? == self.topics[index] {
                continue;
            }
            let base: DeliveryRead = serde_json::from_value(self.base[index].clone())?;
            let current = base.swap(topic);
            let delivery_only = hash(&*topic)? == self.topics[index];
            current.swap(topic);
            if !delivery_only {
                return Ok(None);
            }
            moved.push(index);
        }
        let side = Side {
            generation: self.generation,
            state: hex(&self.file),
            cursors: moved
                .iter()
                .map(|&index| Moved {
                    topic: index,
                    conversation_key: &state.topics[index].conversation_key,
                    delivery: Delivery::of(&state.topics[index]),
                })
                .collect(),
            idle_observations: (state.idle_observations != self.base_idle_observations)
                .then_some(&state.idle_observations),
        };
        let raw = serde_json::to_vec(&side)?;
        if raw.len() > SIDE_BYTES {
            return Ok(None);
        }
        Ok(Some(raw))
    }
}

impl StateFile {
    pub(super) fn cursors_path(&self) -> PathBuf {
        let mut name = self.path.as_os_str().to_owned();
        name.push(".cursors");
        PathBuf::from(name)
    }

    /// Applies the cursors file written for the state file just read, and
    /// returns its bytes; one left from an earlier write of it no longer applies.
    pub(super) fn apply_cursors(&mut self, state: &mut State) -> Result<Option<Vec<u8>>> {
        let Some(mut file) = private_file(&self.cursors_path())? else {
            return Ok(None);
        };
        let mut raw = Vec::new();
        Read::by_ref(&mut file)
            .take(MAX_STATE_BYTES + 1)
            .read_to_end(&mut raw)?;
        let side: SideRead = serde_json::from_slice(&raw).map_err(|_| {
            anyhow::anyhow!(
                "Messaging cursors are corrupt or incompatible; nothing was overwritten"
            )
        })?;
        if side.generation != state.generation
            || side
                .state
                .is_some_and(|named| named != hex(&self.written.file))
        {
            return Ok(None);
        }
        for moved in side.cursors {
            let topic = state
                .topics
                .get_mut(moved.topic)
                .filter(|topic| topic.conversation_key == moved.conversation_key)
                .context("Messaging cursors name a topic the state does not hold")?;
            moved.delivery.swap(topic);
        }
        if let Some(idle_observations) = side.idle_observations {
            state.idle_observations = idle_observations;
        }
        self.written.cursors = Some(raw.clone());
        Ok(Some(raw))
    }

    pub(super) fn save_cursors(&mut self, raw: Vec<u8>, durable: bool) -> Result<()> {
        if self.written.cursors.as_ref() == Some(&raw) {
            return Ok(());
        }
        self.write(&self.cursors_path(), &raw, durable)?;
        self.written.cursors = Some(raw);
        Ok(())
    }
}
