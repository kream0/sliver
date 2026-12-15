pub mod events;
pub mod security;
pub mod snapshot;
pub mod state;

pub use events::{EventBus, UiEvent};
pub use security::{
    AuditEntry, CapabilityBroker, CapabilityDecision, CapabilityRequest, CapabilityTier,
    HostSecretVault, PendingCapabilityModal, PortalGrant, ScopedSecrets, SetupField,
    HistoryCard, HistoryPanel, SetupError, SetupErrorKind, SetupFieldKind, SetupPanel, ShaderPointer, TextCursor, TrustedHostChromeState, url_host,
};
pub use snapshot::{AppSnapshotSummary, RestoredSnapshot, SnapshotStore};
pub use state::{ReactiveStateStore, StateMutationPlan};

use anyhow::Result;
use serde_json::Value;
use sliver_ui_dsl::{LinePatch, StreamingParser, UiTreeArena};
use std::path::Path;

/// Unified HostCore coordinator combining the arena UI tree, reactive state store,
/// local event bus, 3-tier Zero-Trust Capability Broker, Host Secret Vault, and SQLite Snapshot Store.
pub struct HostCore {
    pub parser: StreamingParser,
    pub state: ReactiveStateStore,
    pub events: EventBus,
    pub broker: CapabilityBroker,
    pub vault: HostSecretVault,
    pub chrome: TrustedHostChromeState,
    pub snapshots: SnapshotStore,
    pub dsl_transcript: String,
    /// Last error of each failing `@compute`, by target. The host shows them and sends them
    /// (without state values) to the model for one repair round.
    pub compute_errors: std::collections::BTreeMap<String, String>,
    /// Secrets typed for `@input` secrets, each bound to one host (see [`ScopedSecrets`]).
    pub source_secrets: ScopedSecrets,
}

impl HostCore {
    pub fn new_in_memory() -> Result<Self> {
        Ok(Self {
            parser: StreamingParser::new(),
            state: ReactiveStateStore::new(),
            events: EventBus::new(),
            broker: CapabilityBroker::new(),
            vault: HostSecretVault::new("dev.sliver.runtime"),
            chrome: TrustedHostChromeState::default(),
            snapshots: SnapshotStore::open_in_memory()?,
            dsl_transcript: String::new(),
            compute_errors: std::collections::BTreeMap::new(),
            source_secrets: ScopedSecrets::default(),
        })
    }

    pub fn open_with_db(db_path: impl AsRef<Path>) -> Result<Self> {
        Ok(Self {
            parser: StreamingParser::new(),
            state: ReactiveStateStore::new(),
            events: EventBus::new(),
            broker: CapabilityBroker::new(),
            vault: HostSecretVault::new("dev.sliver.runtime"),
            chrome: TrustedHostChromeState::default(),
            snapshots: SnapshotStore::open(db_path)?,
            dsl_transcript: String::new(),
            compute_errors: std::collections::BTreeMap::new(),
            source_secrets: ScopedSecrets::default(),
        })
    }

    pub fn arena(&self) -> &UiTreeArena {
        &self.parser.arena
    }

    pub fn arena_mut(&mut self) -> &mut UiTreeArena {
        &mut self.parser.arena
    }

    /// Streams an incoming OpenUI Lang chunk into the SlotMap arena and hydrates new `@state` keys.
    pub fn ingest_stream_chunk(&mut self, chunk: &str) -> Vec<LinePatch> {
        self.dsl_transcript.push_str(chunk);
        let patches = self.parser.feed_chunk(chunk);
        self.sync_after_patches(&patches);
        patches
    }

    pub fn finalize_stream(&mut self) -> Vec<LinePatch> {
        // The next stream (an evolve or repair round) starts on a new line of the transcript.
        if !self.dsl_transcript.is_empty() && !self.dsl_transcript.ends_with('\n') {
            self.dsl_transcript.push('\n');
        }
        let patches = self.parser.flush_eof();
        self.sync_after_patches(&patches);
        self.chrome.stream_active = false;
        patches
    }

    fn sync_after_patches(&mut self, patches: &[LinePatch]) {
        if patches.is_empty() {
            return;
        }
        self.state.hydrate_from_arena(&self.parser.arena, false);
        if let Some(title) = &self.parser.arena.meta.title {
            self.chrome.workspace_title = title.clone();
        }
    }

    /// Persists the active workspace ("Compile Once, Run Forever") into embedded SQLite WAL.
    pub fn save_current_app(&self, slug: &str) -> Result<u64> {
        let title = self
            .parser
            .arena
            .meta
            .title
            .clone()
            .unwrap_or_else(|| slug.to_string());
        self.snapshots.save_snapshot(
            slug,
            &title,
            &self.dsl_transcript,
            &self.parser.arena,
            self.state.as_map(),
        )
    }

    /// Restores a previously generated workspace from local SQLite in <1ms with zero network calls.
    pub fn restore_saved_app(&mut self, slug: &str) -> Result<Option<u64>> {
        let Some(restored) = self.snapshots.load_snapshot(slug)? else {
            return Ok(None);
        };
        self.dsl_transcript = restored.dsl_source;
        self.parser = StreamingParser::with_existing_arena(restored.arena);
        self.state = ReactiveStateStore::new();
        let _ = self
            .state
            .apply_patch_map(restored.state_map, &mut self.parser.arena, false);
        self.state.rebuild_subscriptions(&self.parser.arena);
        self.chrome.workspace_title = restored.title;
        self.chrome.active_provider = "Local SQLite Snapshot (0 API Calls)".to_string();
        Ok(Some(restored.load_latency_us))
    }

    /// Performs local zero-API-call table sorting on a `$rows` array in microseconds.
    pub fn sort_table_locally(&mut self, pointer: &str, column: &str, ascending: bool) {
        let key_lower = column.to_ascii_lowercase();
        let Some(Value::Array(mut rows)) = self.state.get(pointer).cloned() else {
            return;
        };
        rows.sort_by(|a, b| {
            let av = lookup_case_insensitive_field(a, column, &key_lower);
            let bv = lookup_case_insensitive_field(b, column, &key_lower);
            let ord = match (av.and_then(Value::as_f64), bv.and_then(Value::as_f64)) {
                (Some(af), Some(bf)) => af.partial_cmp(&bf).unwrap_or(std::cmp::Ordering::Equal),
                _ => {
                    let as_str = av.and_then(Value::as_str).unwrap_or("");
                    let bs_str = bv.and_then(Value::as_str).unwrap_or("");
                    as_str.cmp(bs_str)
                }
            };
            if ascending { ord } else { ord.reverse() }
        });
        self.state
            .set(pointer, Value::Array(rows), &mut self.parser.arena, true);
    }
}

fn lookup_case_insensitive_field<'a>(
    obj: &'a Value,
    exact: &str,
    lower: &str,
) -> Option<&'a Value> {
    let map = obj.as_object()?;
    map.get(exact).or_else(|| {
        map.iter()
            .find(|(k, _)| k.to_ascii_lowercase() == lower)
            .map(|(_, v)| v)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_broker_enforces_three_tiers_and_audit_chain() {
        let mut host = HostCore::new_in_memory().unwrap();

        // Tier 1: SilentSafe
        let d1 = host.broker.evaluate(
            CapabilityRequest {
                capability: "state.write".into(),
                resource: "$min_price".into(),
                parameters: serde_json::json!(120),
                origin: "Slider".into(),
            },
            &mut host.chrome,
        );
        assert!(matches!(
            d1,
            CapabilityDecision::Allowed {
                tier: CapabilityTier::SilentSafe,
                ..
            }
        ));

        // Tier 2: ScopedPortal via HMAC handle vs raw `/` path attempt
        let raw_attempt = host.broker.evaluate(
            CapabilityRequest {
                capability: "fs.read".into(),
                resource: "/etc/passwd".into(),
                parameters: Value::Null,
                origin: "guest_ui".into(),
            },
            &mut host.chrome,
        );
        assert!(matches!(
            raw_attempt,
            CapabilityDecision::RequiresUserApproval { .. }
        ));
        assert!(host.chrome.pending_modal.is_some());
        let req_id = host.chrome.pending_modal.as_ref().unwrap().request_id;
        host.broker.resolve_user_gate(req_id, false, &mut host.chrome);
        assert!(host.chrome.pending_modal.is_none());

        // Scoped portal grant succeeds silently via HMAC token
        let grant = host.broker.grant_scoped_portal("/tmp/sliver-demo.csv", false);
        let portal_read = host.broker.evaluate(
            CapabilityRequest {
                capability: "fs.read".into(),
                resource: grant.handle,
                parameters: Value::Null,
                origin: "guest_ui".into(),
            },
            &mut host.chrome,
        );
        assert!(matches!(
            portal_read,
            CapabilityDecision::Allowed {
                tier: CapabilityTier::ScopedPortal,
                ..
            }
        ));

        assert!(host.broker.verify_audit_chain());
    }

    #[test]
    fn sqlite_snapshot_roundtrips_under_ten_milliseconds() {
        let mut host = HostCore::new_in_memory().unwrap();
        host.ingest_stream_chunk(
            "@meta { title: \"Pomodoro Pro\" }\n\
             @state { minutes: 25, running: true }\n\
             root = Card(\"Pomodoro\", [Slider($minutes, 1, 60), Toggle($running, \"Active\")])\n",
        );
        host.finalize_stream();
        host.save_current_app("pomodoro-pro").unwrap();

        let mut fresh_host = HostCore {
            snapshots: host.snapshots,
            ..HostCore::new_in_memory().unwrap()
        };
        let load_us = fresh_host
            .restore_saved_app("pomodoro-pro")
            .unwrap()
            .expect("snapshot exists");
        assert!(load_us < 10_000, "Expected <10ms load, took {load_us}us");
        assert_eq!(
            fresh_host.state.get("$minutes"),
            Some(&serde_json::json!(25.0))
        );
    }
}
