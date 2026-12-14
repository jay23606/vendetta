//! Pure data model for the Usage plugin: provider quotas, account limits,
//! proxy login shares, and per-agent / per-project / per-team token consumers.

use serde::{Deserialize, Serialize};

/// Complete usage snapshot built from worker data and local caches.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageSnapshot {
    pub as_of_ms: i64,
    pub claude_accounts: Vec<ClaudeAccount>,
    pub proxy_sources: Vec<ProxySourceStatus>,
    pub agy: AgyUsage,
    pub codex: CodexUsage,
    pub omp_accounts: Vec<OmpAccount>,
    pub shares: Vec<LoginShare>,
    pub agents: Vec<AgentConsumer>,
}

/// One rate-limit window on a provider account.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LimitWindow {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    pub used_percent: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_minutes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of_ms: Option<i64>,
}

/// One Claude account's plan and limits (owner's own, coordinator/proxy, or a person's).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ClaudeAccount {
    pub id: String,
    pub label: String,
    pub source: AccountSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    pub limits: Vec<LimitWindow>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountSource {
    #[default]
    Own,
    Coordinator,
    Person,
}

/// Status of a proxy login source (`this worker` or `coordinator`) from `claude_login`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxySourceStatus {
    pub id: String,
    pub label: String,
    pub provider: String,
    pub present: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refreshed_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub synced: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Antigravity (Google) quota from `agy usage --json` or `agent_info`, per model tier.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AgyUsage {
    pub state: SourceState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub tiers: Vec<AgyTier>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceState {
    #[default]
    Unchecked,
    Ready,
    Unavailable,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AgyTier {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<String>,
    pub limits: Vec<LimitWindow>,
}

/// Codex / ChatGPT plan, credits, and rate limits recorded by Codex rollouts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CodexUsage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credits_balance: Option<String>,
    pub credits_unlimited: bool,
    pub limits: Vec<LimitWindow>,
}

/// One provider account recorded in `omp-limits.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OmpAccount {
    pub provider: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of_ms: Option<i64>,
    pub limits: Vec<LimitWindow>,
}

/// One person's or sandbox's share of the owner's proxied logins (`claude_login` + `people_overview`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginShare {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<String>,
    pub login_source: String,
    pub state: String,
    pub requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl LoginShare {
    pub fn total_tokens(&self) -> u64 {
        self.input_tokens.saturating_add(self.output_tokens)
    }
}

/// Token totals for a session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TokenTotals {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    pub responses: u64,
}

impl TokenTotals {
    pub fn total(&self) -> u64 {
        self.input
            .saturating_add(self.output)
            .saturating_add(self.cache_read)
            .saturating_add(self.cache_write)
    }

    pub fn add(&mut self, other: &Self) {
        self.input = self.input.saturating_add(other.input);
        self.output = self.output.saturating_add(other.output);
        self.cache_read = self.cache_read.saturating_add(other.cache_read);
        self.cache_write = self.cache_write.saturating_add(other.cache_write);
        self.responses = self.responses.saturating_add(other.responses);
        self.reasoning = match (self.reasoning, other.reasoning) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0).saturating_add(b.unwrap_or(0))),
        };
        self.cost_usd = match (self.cost_usd, other.cost_usd) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0.0) + b.unwrap_or(0.0)),
        };
    }
}

/// Context window reading for one agent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextSummary {
    pub used: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<u64>,
}

impl ContextSummary {
    pub fn percent(&self) -> Option<u64> {
        let window = self.window.filter(|w| *w > 0)?;
        Some(((self.used as f64 / window as f64) * 100.0).round() as u64)
    }
}

/// One live or today's agent/session consumer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentConsumer {
    pub id: String,
    pub conversation_key: String,
    pub title: String,
    pub provider: String,
    pub project: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    pub state: String,
    pub live: bool,
    pub updated_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_resets_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_vendor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_source: Option<String>,
    pub supported: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<ContextSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<TokenTotals>,
}

impl AgentConsumer {
    pub fn total_tokens(&self) -> u64 {
        self.session.as_ref().map_or(0, TokenTotals::total)
    }
}
