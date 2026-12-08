//! The one budget vocabulary (LANGUAGE §5.54 "Budgets", D150).
//!
//! A budget caps **one invocation of the declaring construct, including
//! everything it transitively calls or spawns**. The same five keys are the
//! only keys everywhere a budget can be written — the `budget` clause of an
//! `agent`, a `circuit`, and a `simulate def`, the `with budget(...)` scope,
//! and the `std.agents` `Budget` record — so this enum is the single schema
//! the checker, the loader, the runtime, and the LSP all read.

use core::fmt;

/// A budget dimension.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BudgetKey {
    ModelCalls,
    Tokens,
    AgentCalls,
    SpawnDepth,
    Time,
}

/// Where a budget is written. Decides which keys can ever be consumed there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BudgetSite {
    /// `agent name(...) -> T by m:` — its tools are ordinary defs, so an
    /// agent can transitively spawn and invoke other agents.
    Agent,
    /// `circuit name(...) -> T:` — durable orchestration; every key applies.
    Circuit,
    /// `simulate def` / `simulate operator` / `def ... by m` — one declarative
    /// model invocation. It can neither spawn nor invoke agents.
    Simulate,
    /// `with budget(...) [as b]:` — a lexical scope; every key applies.
    WithScope,
    /// The `std.agents` `Budget` record carried by `AgentEnvelope`/`AgentSpec`.
    Record,
}

impl BudgetKey {
    pub const ALL: [BudgetKey; 5] = [
        BudgetKey::ModelCalls,
        BudgetKey::Tokens,
        BudgetKey::AgentCalls,
        BudgetKey::SpawnDepth,
        BudgetKey::Time,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            BudgetKey::ModelCalls => "model_calls",
            BudgetKey::Tokens => "tokens",
            BudgetKey::AgentCalls => "agent_calls",
            BudgetKey::SpawnDepth => "spawn_depth",
            BudgetKey::Time => "time",
        }
    }

    pub fn parse(name: &str) -> Option<BudgetKey> {
        BudgetKey::ALL.into_iter().find(|key| key.as_str() == name)
    }

    /// `time` takes a duration; every other key a non-negative integer.
    pub const fn is_duration(self) -> bool {
        matches!(self, BudgetKey::Time)
    }

    /// What one unit of the dimension is.
    pub const fn counts(self) -> &'static str {
        match self {
            BudgetKey::ModelCalls => "model invocations",
            BudgetKey::Tokens => "model tokens, prompt + completion (the model's tokenizer when loaded, else ceil(bytes / 4))",
            BudgetKey::AgentCalls => "agent invocations that execute (a memoized result replayed on resume is free)",
            BudgetKey::SpawnDepth => "maximum `spawn` nesting; the declaring construct is depth 0, its first spawn depth 1",
            BudgetKey::Time => "wall-clock time, checked cooperatively at every effect operation and model/agent call",
        }
    }

    /// LSP hover text for the key inside a `budget` clause.
    pub fn hover(self) -> String {
        let value = if self.is_duration() {
            "a duration literal such as `90s` or `250ms`"
        } else {
            "a non-negative integer constant expression"
        };
        format!(
            "**budget `{}`** — caps {} for one invocation of the declaring construct, including everything it transitively calls or spawns. Value: {value}. Absent = uncapped. Exhaustion raises `BudgetExceeded{{dimension, limit, spent}}` before the operation that would exceed it (LANGUAGE §5.54 Budgets).",
            self.as_str(),
            self.counts()
        )
    }

    /// The `BudgetExceeded.dimension` spelling — the key itself.
    pub const fn dimension(self) -> &'static str {
        self.as_str()
    }
}

impl fmt::Display for BudgetKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl BudgetSite {
    pub const fn label(self) -> &'static str {
        match self {
            BudgetSite::Agent => "agent",
            BudgetSite::Circuit => "circuit",
            BudgetSite::Simulate => "simulate def",
            BudgetSite::WithScope => "with budget(...)",
            BudgetSite::Record => "Budget",
        }
    }

    /// Whether `key` can ever be consumed by an invocation at this site.
    pub const fn allows(self, key: BudgetKey) -> bool {
        match self {
            BudgetSite::Simulate => matches!(
                key,
                BudgetKey::ModelCalls | BudgetKey::Tokens | BudgetKey::Time
            ),
            BudgetSite::Agent
            | BudgetSite::Circuit
            | BudgetSite::WithScope
            | BudgetSite::Record => true,
        }
    }
}

/// A spelling that used to mean a budget key, with its replacement.
pub fn retired_key(name: &str) -> Option<BudgetKey> {
    Some(match name {
        "agents" | "max_children" => BudgetKey::AgentCalls,
        "calls" | "max_model_calls" => BudgetKey::ModelCalls,
        "max_tokens" => BudgetKey::Tokens,
        "max_spawn_depth" => BudgetKey::SpawnDepth,
        "deadline" | "wallclock" | "timeout" => BudgetKey::Time,
        _ => return None,
    })
}

/// The key `name` spells when it is legal at `site`; otherwise the one
/// diagnostic for it: a retired spelling gets its exact replacement, a key the
/// site can never consume says why, anything else lists the vocabulary.
pub fn site_key(site: BudgetSite, name: &str) -> Result<BudgetKey, String> {
    match BudgetKey::parse(name) {
        Some(key) if site.allows(key) => Ok(key),
        Some(key) => Err(format!(
            "`{key}` can never be consumed by a {} — it neither spawns nor invokes agents; remove it (allowed here: {})",
            site.label(),
            allowed_keys(site)
        )),
        None => Err(match retired_key(name) {
            Some(key) if site.allows(key) => {
                format!("budget key `{name}` was renamed: write `{key}=` (LANGUAGE §5.54 Budgets)")
            }
            _ => format!(
                "unknown budget key `{name}`; a {} budget takes only {}",
                site.label(),
                allowed_keys(site)
            ),
        }),
    }
}

/// The one diagnostic for a key that is not legal at `site` ([`site_key`]'s
/// error), or `None` when the key is legal there.
pub fn key_error(site: BudgetSite, name: &str) -> Option<String> {
    site_key(site, name).err()
}

/// `model_calls, tokens, time` — the keys legal at `site`, in schema order.
pub fn allowed_keys(site: BudgetSite) -> String {
    BudgetKey::ALL
        .into_iter()
        .filter(|key| site.allows(*key))
        .map(BudgetKey::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip() {
        for key in BudgetKey::ALL {
            assert_eq!(BudgetKey::parse(key.as_str()), Some(key));
        }
    }

    #[test]
    fn retired_spellings_name_their_replacement() {
        assert_eq!(
            key_error(BudgetSite::Circuit, "agents").unwrap(),
            "budget key `agents` was renamed: write `agent_calls=` (LANGUAGE §5.54 Budgets)"
        );
        assert!(key_error(BudgetSite::WithScope, "calls")
            .unwrap()
            .contains("`model_calls=`"));
        assert!(key_error(BudgetSite::Agent, "tokenz")
            .unwrap()
            .starts_with("unknown budget key `tokenz`"));
    }

    #[test]
    fn simulate_rejects_keys_it_cannot_consume() {
        assert!(key_error(BudgetSite::Simulate, "model_calls").is_none());
        assert!(key_error(BudgetSite::Simulate, "spawn_depth")
            .unwrap()
            .contains("can never be consumed"));
        assert!(key_error(BudgetSite::Simulate, "agents")
            .unwrap()
            .starts_with("unknown budget key"));
    }
}
