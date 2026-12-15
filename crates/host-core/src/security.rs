use hmac::{Hmac, Mac};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

type HmacSha256 = Hmac<Sha256>;

/// Layer 5: 3-Tier Zero-Trust Capability Classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CapabilityTier {
    /// Tier 1: Rendering UI, scoped workspace `$state` read/write, pure `@compute` math.
    SilentSafe,
    /// Tier 2: Per-file / per-directory access granted via opaque host OS portal handle.
    ScopedPortal,
    /// Tier 3: Destructive writes, outbound HTTP POSTs to unseen domains, shell exec, sensitive MCP actions.
    ExplicitUserGate,
}

/// Requested side-effect passing through the Zero-Trust Capability Broker.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapabilityRequest {
    pub capability: String,
    pub resource: String,
    pub parameters: Value,
    pub origin: String,
}

/// Outcome returned synchronously by `CapabilityBroker::evaluate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CapabilityDecision {
    Allowed {
        tier: CapabilityTier,
        audit_hash: String,
    },
    Denied {
        reason: String,
        audit_hash: String,
    },
    /// Execution suspended pending synchronous user approval in Non-Spoofable Trusted Host Chrome.
    RequiresUserApproval {
        request_id: u64,
        param_sha256: String,
    },
}

/// Opaque HMAC-authenticated portal handle so guest UIs/scripts never touch raw `/` paths directly.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortalGrant {
    pub handle: String,
    pub host_path: PathBuf,
    pub writable: bool,
    pub mac_tag: String,
}

/// Non-spoofable synchronous approval modal owned strictly by the host overlay GPU pass.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingCapabilityModal {
    pub request_id: u64,
    pub tier: CapabilityTier,
    pub capability: String,
    pub resource: String,
    pub parameters_pretty: String,
    pub param_sha256: String,
    pub origin: String,
    pub warning_banner: String,
}

/// Hash-chained tamper-evident security audit record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditEntry {
    pub seq: u64,
    pub timestamp_ms: u64,
    pub tier: CapabilityTier,
    pub capability: String,
    pub resource: String,
    pub decision: String,
    pub prev_hash: String,
    pub entry_hash: String,
}

/// Caret and selection of the focused text field, in characters. `anchor == caret`: no selection.
/// `first`: the first character shown, so the caret stays in view.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TextCursor {
    pub caret: usize,
    pub anchor: usize,
    pub first: usize,
}

impl TextCursor {
    pub fn at(index: usize) -> Self {
        Self { caret: index, anchor: index, first: 0 }
    }

    /// The selected range, start first.
    pub fn selection(&self) -> std::ops::Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }
}

/// Mouse, drag and zoom of one `Shader` widget, in logical pixels from its bottom left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShaderPointer {
    pub x: f32,
    pub y: f32,
    pub pressed: bool,
    pub drag_x: f32,
    pub drag_y: f32,
    pub zoom: f32,
}

impl Default for ShaderPointer {
    fn default() -> Self {
        Self { x: 0.0, y: 0.0, pressed: false, drag_x: 0.0, drag_y: 0.0, zoom: 1.0 }
    }
}

/// Privileged host-owned chrome state rendered in a hardware-scissor-isolated GPU pass.
/// Generated OpenUI layouts are scissor-clipped below `TRUSTED_CHROME_BAR_HEIGHT` and cannot draw over modals.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrustedHostChromeState {
    pub workspace_title: String,
    pub command_input: String,
    pub active_provider: String,
    pub active_model_tier: String,
    pub stream_active: bool,
    pub last_ttft_ms: f64,
    pub stream_tok_per_sec: f64,
    pub last_local_latency_us: u64,
    pub last_frame_ms: f64,
    pub active_portal_grants: usize,
    pub pending_modal: Option<PendingCapabilityModal>,
    /// Keyboard focus is on the host AI command bar (`command_input`).
    #[serde(default)]
    pub command_focused: bool,
    /// State pointer (`$query`) of the guest `Input` or `CommandBar` that has the keyboard focus.
    #[serde(default)]
    pub focused_pointer: Option<String>,
    /// Last host message shown in the command bar: stream result, error, saved file.
    #[serde(default)]
    pub command_status: String,
    /// `command_status` needs attention: 1 a warning, 2 an error. The host then shows it in a
    /// toast over the workspace, where the prompt being typed cannot hide it.
    #[serde(skip)]
    pub status_alert: u8,
    #[serde(skip)]
    pub edit: TextCursor,
    /// How far the workspace is scrolled down, in pixels; the renderer keeps it within the page.
    #[serde(skip)]
    pub scroll_y: f32,
    /// Seconds given to `Shader` widgets as `iTime`.
    #[serde(skip)]
    pub shader_time: f32,
    /// Pointer state of each `Shader` widget, by its `@shader` name.
    #[serde(skip)]
    pub shader_pointer: std::collections::BTreeMap<String, ShaderPointer>,
    /// AST patches committed by the stream in progress, shown while `stream_active`.
    #[serde(default)]
    pub stream_lines: usize,
    /// seconds since the stream in progress started
    #[serde(skip)]
    pub stream_secs: f32,
    /// "Round 2 of 4" while a build round streams
    #[serde(skip)]
    pub stream_round: String,
    /// end of the model's reasoning text while it thinks
    #[serde(skip)]
    pub stream_thought: String,
    /// follow-ups from the model's `@meta next`, as buttons in the bar
    #[serde(skip)]
    pub suggestions: Vec<String>,
    /// the model's question from `@meta ask`
    #[serde(skip)]
    pub ask: String,
    /// Pointer in logical pixels; `None` outside the window. Controls under it look hovered.
    #[serde(skip)]
    pub pointer: Option<(f32, f32)>,
    /// Where the left button went down, while it stays down: the control there looks pressed.
    #[serde(skip)]
    pub pointer_down: Option<(f32, f32)>,
    /// Seconds since the window opened, for the busy marks.
    #[serde(skip)]
    pub ui_time: f32,
    /// Panel where the host asks for the data the workspace needs. Never serialised: it can hold
    /// a secret being typed.
    #[serde(skip)]
    pub setup: SetupPanel,
    /// The history column: one card per turn (prompt, version, change summary).
    #[serde(skip)]
    pub history: HistoryPanel,
    /// What Enter does, shown at the left of the command bar ("Edit · Pyramid viewer · v3").
    #[serde(skip)]
    pub target_label: String,
}

/// One turn in the history column. The window builds the cards from its version list.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HistoryCard {
    pub version: usize,
    /// "New", "Edit", "Restore", "Opened".
    pub mode: String,
    pub prompt: String,
    /// What changed against the base version: "+2 ~1 −0 · scene".
    pub summary: String,
    /// Model, duration, repairs, base version when it is not the previous one.
    pub detail: String,
    /// This version is on screen.
    pub current: bool,
}

#[derive(Debug, Clone, Default)]
pub struct HistoryPanel {
    pub visible: bool,
    pub cards: Vec<HistoryCard>,
    /// Index of the first card shown; the mouse wheel moves it.
    pub first: usize,
    /// (version on screen, latest version) when the screen shows an older version.
    pub viewing_old: Option<(usize, usize)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupFieldKind {
    /// A plain `@input`: its value goes to the workspace state.
    Text,
    /// A secret `@input`: kept by the host for one host name, never in the state.
    Secret,
    /// A `@source` that reads a local file: the value is a path.
    File,
}

/// One value the host asks for in the setup panel.
#[derive(Clone, PartialEq, Eq)]
pub struct SetupField {
    /// `@input` name, or `@source` name for a file.
    pub key: String,
    pub kind: SetupFieldKind,
    pub label: String,
    pub placeholder: String,
    /// Shown under the field: the `help` text, and for a secret where it goes.
    pub note: String,
    /// What the user typed so far (masked on screen for a secret).
    pub value: String,
}

impl std::fmt::Debug for SetupField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let value = if self.kind == SetupFieldKind::Secret && !self.value.is_empty() {
            "[REDACTED]"
        } else {
            self.value.as_str()
        };
        f.debug_struct("SetupField")
            .field("key", &self.key)
            .field("kind", &self.kind)
            .field("value", &value)
            .finish()
    }
}

/// Why a source shows in the panel as failed; each kind has its own button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupErrorKind {
    /// The read failed (network, HTTP, file): Retry reads again.
    Read,
    /// The user refused the host: Allow asks again.
    Refused,
    /// The workspace defines the source wrong: only the AI can fix it.
    Definition,
}

/// A failed source in the setup panel.
#[derive(Debug, Clone, PartialEq)]
pub struct SetupError {
    pub name: String,
    pub message: String,
    pub kind: SetupErrorKind,
    /// The button's action runs (read again, AI fix): the row says so and the button waits.
    pub busy: bool,
    /// Second line: what happened last ("Failed again at 16:58:03").
    pub note: String,
}

impl SetupError {
    pub fn new(name: &str, message: &str, kind: SetupErrorKind) -> Self {
        Self { name: name.to_string(), message: message.to_string(), kind, busy: false, note: String::new() }
    }

    pub fn button_label(&self) -> &'static str {
        match (self.kind, self.busy) {
            (SetupErrorKind::Read, false) => "Retry",
            (SetupErrorKind::Read, true) => "Reading…",
            (SetupErrorKind::Refused, _) => "Allow…",
            (SetupErrorKind::Definition, false) => "Fix with AI",
            (SetupErrorKind::Definition, true) => "Fixing…",
        }
    }

    /// The second line when no note says more.
    pub fn explanation(&self) -> &'static str {
        match self.kind {
            SetupErrorKind::Read => "The read failed.",
            SetupErrorKind::Refused => "You refused this host for this window.",
            SetupErrorKind::Definition => "The workspace defines this source wrong: a retry cannot help.",
        }
    }
}

/// Host-drawn panel listing the values, secrets and files the workspace's sources need, and the
/// sources that failed.
#[derive(Debug, Clone, Default)]
pub struct SetupPanel {
    pub fields: Vec<SetupField>,
    /// Failed sources, each with the button its kind needs.
    pub errors: Vec<SetupError>,
    pub focused: Option<usize>,
    /// The user chose "Later": the panel stays closed until the list of needs changes.
    pub hidden: bool,
}

impl SetupPanel {
    pub fn is_visible(&self) -> bool {
        !self.hidden && (!self.fields.is_empty() || !self.errors.is_empty())
    }
}

impl Default for TrustedHostChromeState {
    fn default() -> Self {
        Self {
            workspace_title: "Sliver".to_string(),
            command_input: String::new(),
            active_provider: "Local Snapshot (0 Cloud Calls)".to_string(),
            active_model_tier: "Fast Tier".to_string(),
            stream_active: false,
            last_ttft_ms: 0.0,
            stream_tok_per_sec: 0.0,
            last_local_latency_us: 0,
            last_frame_ms: 0.0,
            active_portal_grants: 0,
            pending_modal: None,
            command_focused: false,
            focused_pointer: None,
            command_status: String::new(),
            status_alert: 0,
            edit: TextCursor::default(),
            scroll_y: 0.0,
            shader_time: 0.0,
            shader_pointer: Default::default(),
            stream_lines: 0,
            stream_secs: 0.0,
            stream_round: String::new(),
            stream_thought: String::new(),
            suggestions: Vec::new(),
            ask: String::new(),
            pointer: None,
            pointer_down: None,
            ui_time: 0.0,
            setup: SetupPanel::default(),
            history: HistoryPanel::default(),
            target_label: String::new(),
        }
    }
}

/// Layer 5 Zero-Trust Capability Broker with HMAC portal handles and hash-chained audit ledger.
pub struct CapabilityBroker {
    session_hmac_key: [u8; 32],
    portals: BTreeMap<String, PortalGrant>,
    approved_once_requests: BTreeMap<u64, (CapabilityRequest, bool)>,
    pending_requests: BTreeMap<u64, CapabilityRequest>,
    allowed_get_domains: Vec<String>,
    audit_chain: Vec<AuditEntry>,
    next_request_id: u64,
}

impl Default for CapabilityBroker {
    fn default() -> Self {
        Self::new()
    }
}

impl CapabilityBroker {
    pub fn new() -> Self {
        let nanos = now_epoch_ms();
        let mut hasher = Sha256::new();
        hasher.update(b"sliver-zero-trust-session:");
        hasher.update(nanos.to_le_bytes());
        hasher.update(std::process::id().to_le_bytes());
        let digest = hasher.finalize();
        let mut key = [0u8; 32];
        key.copy_from_slice(&digest);

        Self {
            session_hmac_key: key,
            portals: BTreeMap::new(),
            approved_once_requests: BTreeMap::new(),
            pending_requests: BTreeMap::new(),
            allowed_get_domains: vec!["localhost".to_string(), "127.0.0.1".to_string()],
            audit_chain: Vec::new(),
            next_request_id: 1,
        }
    }

    pub fn active_portal_count(&self) -> usize {
        self.portals.len()
    }

    pub fn audit_log(&self) -> &[AuditEntry] {
        &self.audit_chain
    }

    /// Cryptographically verifies that no entry in the capability audit ledger was tampered with.
    pub fn verify_audit_chain(&self) -> bool {
        let mut expected_prev = "0".repeat(64);
        for entry in &self.audit_chain {
            if entry.prev_hash != expected_prev {
                return false;
            }
            let computed = compute_audit_hash(
                &entry.prev_hash,
                entry.seq,
                entry.timestamp_ms,
                entry.tier,
                &entry.capability,
                &entry.resource,
                &entry.decision,
            );
            if computed != entry.entry_hash {
                return false;
            }
            expected_prev = entry.entry_hash.clone();
        }
        true
    }

    /// Simulates a native OS file/directory picker portal grant, returning an opaque `portal://...` handle.
    pub fn grant_scoped_portal(&mut self, host_path: impl AsRef<Path>, writable: bool) -> PortalGrant {
        let canonical = host_path.as_ref().to_path_buf();
        let path_str = canonical.to_string_lossy();
        let mut id_hasher = Sha256::new();
        id_hasher.update(path_str.as_bytes());
        let short_id = &hex::encode(id_hasher.finalize())[..16];
        let handle = format!("portal://{short_id}");

        let mut mac =
            HmacSha256::new_from_slice(&self.session_hmac_key).expect("32-byte HMAC key is valid");
        mac.update(handle.as_bytes());
        mac.update(path_str.as_bytes());
        mac.update(&[u8::from(writable)]);
        let mac_tag = hex::encode(mac.finalize().into_bytes());

        let grant = PortalGrant {
            handle: handle.clone(),
            host_path: canonical,
            writable,
            mac_tag,
        };
        self.portals.insert(handle.clone(), grant.clone());
        self.append_audit(
            CapabilityTier::ScopedPortal,
            "portal.grant",
            &handle,
            "GRANTED_VIA_HOST_PICKER",
        );
        grant
    }

    /// Resolves an opaque `portal://...` handle back to its verified host `PathBuf` after HMAC verification.
    pub fn resolve_portal_path(&self, handle: &str, require_write: bool) -> Result<PathBuf, String> {
        let grant = self
            .portals
            .get(handle)
            .ok_or_else(|| format!("Unknown or ungranted portal handle `{handle}`"))?;

        if require_write && !grant.writable {
            return Err(format!("Portal `{handle}` is read-only"));
        }

        let path_str = grant.host_path.to_string_lossy();
        let mut mac =
            HmacSha256::new_from_slice(&self.session_hmac_key).expect("32-byte HMAC key is valid");
        mac.update(grant.handle.as_bytes());
        mac.update(path_str.as_bytes());
        mac.update(&[u8::from(grant.writable)]);
        let expected = hex::encode(mac.finalize().into_bytes());
        if expected != grant.mac_tag {
            return Err("Portal handle HMAC integrity check failed".to_string());
        }

        Ok(grant.host_path.clone())
    }

    /// Classifies any capability string and target resource into one of the 3 Zero-Trust tiers.
    pub fn classify(&self, req: &CapabilityRequest) -> CapabilityTier {
        match req.capability.as_str() {
            "ui.render" | "state.read" | "state.write" | "compute.eval" | "mcp.telemetry_read" => {
                CapabilityTier::SilentSafe
            }
            "fs.read" => {
                if req.resource.starts_with("portal://") && self.portals.contains_key(&req.resource)
                {
                    CapabilityTier::ScopedPortal
                } else {
                    CapabilityTier::ExplicitUserGate
                }
            }
            "fs.write" => {
                if req.resource.starts_with("portal://")
                    && self
                        .portals
                        .get(&req.resource)
                        .is_some_and(|p| p.writable)
                {
                    CapabilityTier::ScopedPortal
                } else {
                    CapabilityTier::ExplicitUserGate
                }
            }
            "http.get" => {
                // Compare the parsed host, not a substring: `https://evil.tld/?x=localhost` is not localhost.
                let host = url_host(&req.resource);
                if host.is_some_and(|h| {
                    self.allowed_get_domains
                        .iter()
                        .any(|d| h == *d || h.ends_with(&format!(".{d}")))
                }) {
                    CapabilityTier::SilentSafe
                } else {
                    CapabilityTier::ExplicitUserGate
                }
            }
            // Destructive writes, arbitrary HTTP POSTs, shell commands, or mutating MCP actions ALWAYS hit Tier 3!
            "fs.delete" | "http.post" | "shell.exec" | "mcp.mutating_call" | _ => {
                CapabilityTier::ExplicitUserGate
            }
        }
    }

    /// Evaluates a capability request and populates the Non-Spoofable Host Chrome approval modal if Tier 3.
    pub fn evaluate(
        &mut self,
        req: CapabilityRequest,
        chrome: &mut TrustedHostChromeState,
    ) -> CapabilityDecision {
        // Raw `/` path defense: reject direct root traversal attempts unless escalated to Tier-3 explicit modal
        let tier = self.classify(&req);
        match tier {
            CapabilityTier::SilentSafe => {
                let hash =
                    self.append_audit(tier, &req.capability, &req.resource, "ALLOWED_SILENT");
                CapabilityDecision::Allowed {
                    tier,
                    audit_hash: hash,
                }
            }
            CapabilityTier::ScopedPortal => {
                let need_write = req.capability.contains("write");
                match self.resolve_portal_path(&req.resource, need_write) {
                    Ok(_) => {
                        let hash = self.append_audit(
                            tier,
                            &req.capability,
                            &req.resource,
                            "ALLOWED_SCOPED_PORTAL",
                        );
                        CapabilityDecision::Allowed {
                            tier,
                            audit_hash: hash,
                        }
                    }
                    Err(reason) => {
                        let hash =
                            self.append_audit(tier, &req.capability, &req.resource, "DENIED");
                        CapabilityDecision::Denied {
                            reason,
                            audit_hash: hash,
                        }
                    }
                }
            }
            CapabilityTier::ExplicitUserGate => {
                let request_id = self.next_request_id;
                self.next_request_id += 1;

                let pretty = serde_json::to_string_pretty(&req.parameters)
                    .unwrap_or_else(|_| req.parameters.to_string());
                let mut hasher = Sha256::new();
                hasher.update(req.capability.as_bytes());
                hasher.update(b":");
                hasher.update(req.resource.as_bytes());
                hasher.update(b":");
                hasher.update(pretty.as_bytes());
                let param_sha256 = hex::encode(hasher.finalize());

                self.append_audit(
                    tier,
                    &req.capability,
                    &req.resource,
                    &format!("PAUSED_FOR_USER_GATE#{request_id}"),
                );

                chrome.pending_modal = Some(PendingCapabilityModal {
                    request_id,
                    tier,
                    capability: req.capability.clone(),
                    resource: req.resource.clone(),
                    parameters_pretty: pretty,
                    param_sha256: param_sha256.clone(),
                    origin: req.origin.clone(),
                    warning_banner:
                        "HOST ZERO-TRUST GATE // Generated UI cannot click or spoof this overlay"
                            .to_string(),
                });
                self.pending_requests.insert(request_id, req);

                CapabilityDecision::RequiresUserApproval {
                    request_id,
                    param_sha256,
                }
            }
        }
    }

    /// Resolves a pending Tier-3 modal exclusively from a Trusted Host Chrome user click/shortcut.
    pub fn resolve_user_gate(
        &mut self,
        request_id: u64,
        approved: bool,
        chrome: &mut TrustedHostChromeState,
    ) -> Option<(CapabilityRequest, CapabilityDecision)> {
        let req = self.pending_requests.remove(&request_id)?;
        if chrome
            .pending_modal
            .as_ref()
            .is_some_and(|m| m.request_id == request_id)
        {
            chrome.pending_modal = None;
        }
        let decision = if approved {
            let hash = self.append_audit(
                CapabilityTier::ExplicitUserGate,
                &req.capability,
                &req.resource,
                &format!("USER_APPROVED#{request_id}"),
            );
            self.approved_once_requests
                .insert(request_id, (req.clone(), true));
            CapabilityDecision::Allowed {
                tier: CapabilityTier::ExplicitUserGate,
                audit_hash: hash,
            }
        } else {
            let hash = self.append_audit(
                CapabilityTier::ExplicitUserGate,
                &req.capability,
                &req.resource,
                &format!("USER_DENIED#{request_id}"),
            );
            self.approved_once_requests
                .insert(request_id, (req.clone(), false));
            CapabilityDecision::Denied {
                reason: "Explicitly denied by user in Trusted Host Chrome".to_string(),
                audit_hash: hash,
            }
        };
        Some((req, decision))
    }

    fn append_audit(
        &mut self,
        tier: CapabilityTier,
        capability: &str,
        resource: &str,
        decision: &str,
    ) -> String {
        let seq = self.audit_chain.len() as u64 + 1;
        let timestamp_ms = now_epoch_ms();
        let prev_hash = self
            .audit_chain
            .last()
            .map(|e| e.entry_hash.clone())
            .unwrap_or_else(|| "0".repeat(64));
        let entry_hash = compute_audit_hash(
            &prev_hash,
            seq,
            timestamp_ms,
            tier,
            capability,
            resource,
            decision,
        );
        self.audit_chain.push(AuditEntry {
            seq,
            timestamp_ms,
            tier,
            capability: capability.to_string(),
            resource: resource.to_string(),
            decision: decision.to_string(),
            prev_hash,
            entry_hash: entry_hash.clone(),
        });
        entry_hash
    }
}

fn compute_audit_hash(
    prev_hash: &str,
    seq: u64,
    timestamp_ms: u64,
    tier: CapabilityTier,
    capability: &str,
    resource: &str,
    decision: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(prev_hash.as_bytes());
    hasher.update(b"|");
    hasher.update(seq.to_le_bytes());
    hasher.update(timestamp_ms.to_le_bytes());
    hasher.update(format!("{tier:?}|{capability}|{resource}|{decision}").as_bytes());
    hex::encode(hasher.finalize())
}

/// Host-Only Secret Vault backed by the OS Keychain (`keyring` crate) with isolated host-only memory fallback.
/// Generated UIs, `$state`, `rquickjs`, and `wasmtime` NEVER receive access to `HostSecretVault`.
#[derive(Clone, Default)]
pub struct HostSecretVault {
    service_namespace: String,
    isolated_host_cache: Arc<RwLock<BTreeMap<String, String>>>,
}

impl std::fmt::Debug for HostSecretVault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let keys: Vec<String> = self
            .isolated_host_cache
            .read()
            .keys()
            .map(|k| format!("{k}: [REDACTED]"))
            .collect();
        f.debug_struct("HostSecretVault")
            .field("service", &self.service_namespace)
            .field("keys", &keys)
            .finish()
    }
}

impl HostSecretVault {
    pub fn new(service_namespace: impl Into<String>) -> Self {
        Self {
            service_namespace: service_namespace.into(),
            isolated_host_cache: Arc::new(RwLock::new(BTreeMap::new())),
        }
    }

    /// Stores a secret in the OS Keychain (`keyring`) and isolated host transport cache.
    pub fn store_secret(&self, key_name: &str, secret_value: &str) {
        if let Ok(entry) = keyring::Entry::new(&self.service_namespace, key_name) {
            let _ = entry.set_password(secret_value);
        }
        self.isolated_host_cache
            .write()
            .insert(key_name.to_string(), secret_value.to_string());
    }

    /// Retrieves a secret strictly for outbound host HTTP/MCP transport header injection.
    pub fn get_for_host_transport(&self, key_name: &str) -> Option<String> {
        if let Some(val) = self.isolated_host_cache.read().get(key_name) {
            return Some(val.clone());
        }
        if let Ok(entry) = keyring::Entry::new(&self.service_namespace, key_name) {
            if let Ok(secret) = entry.get_password() {
                self.isolated_host_cache
                    .write()
                    .insert(key_name.to_string(), secret.clone());
                return Some(secret);
            }
        }
        std::env::var(key_name).ok()
    }

    /// Scrubs any accidental secret occurrence from diagnostic strings before surfacing to guest state.
    pub fn redact_text(&self, mut text: String) -> String {
        for secret in self.isolated_host_cache.read().values() {
            if secret.len() >= 6 && text.contains(secret) {
                text = text.replace(secret, "[SLIVER-HOST-REDACTED]");
            }
        }
        text
    }
}

/// Secrets the user typed for `@input` secrets. Each is bound to one host and sent only in the
/// headers of requests to that host. They live in memory: never in the state, the workspace file,
/// the keychain or a model prompt, and they go when the window closes.
#[derive(Default, Clone)]
pub struct ScopedSecrets {
    by_name: BTreeMap<String, (String, String)>,
}

impl std::fmt::Debug for ScopedSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let hosts: Vec<String> = self
            .by_name
            .iter()
            .map(|(name, (host, _))| format!("{name} -> {host}: [REDACTED]"))
            .collect();
        f.debug_struct("ScopedSecrets").field("secrets", &hosts).finish()
    }
}

impl ScopedSecrets {
    pub fn set(&mut self, name: &str, host: &str, value: String) {
        self.by_name
            .insert(name.to_string(), (host.to_ascii_lowercase(), value));
    }

    pub fn contains(&self, name: &str) -> bool {
        self.by_name.contains_key(name)
    }

    pub fn host_of(&self, name: &str) -> Option<&str> {
        self.by_name.get(name).map(|(h, _)| h.as_str())
    }

    /// The secret, only when `host` is the host it was given for.
    pub fn get_for_host(&self, name: &str, host: &str) -> Option<&str> {
        self.by_name
            .get(name)
            .filter(|(h, _)| h.eq_ignore_ascii_case(host))
            .map(|(_, v)| v.as_str())
    }

    /// Replaces every stored secret value in `text` (error messages shown to the user).
    pub fn redact(&self, mut text: String) -> String {
        for (_, value) in self.by_name.values() {
            if value.len() >= 4 && text.contains(value.as_str()) {
                text = text.replace(value.as_str(), "[secret]");
            }
        }
        text
    }

    pub fn clear(&mut self) {
        self.by_name.clear();
    }
}

/// Lowercase host of an `http(s)://` URL, without user info or port. `None` for other strings.
pub fn url_host(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    let host = if let Some(v6) = host_port.strip_prefix('[') {
        v6.split(']').next()?
    } else {
        host_port.split(':').next()?
    };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod url_host_tests {
    use super::*;

    #[test]
    fn get_allow_list_compares_the_parsed_host() {
        assert_eq!(url_host("https://API.example.com:8443/x?y=1").as_deref(), Some("api.example.com"));
        assert_eq!(url_host("https://user@h.io/").as_deref(), Some("h.io"));
        assert_eq!(url_host("ftp://h.io"), None);
        let broker = CapabilityBroker::default();
        let req = |url: &str| CapabilityRequest {
            capability: "http.get".into(),
            resource: url.into(),
            parameters: serde_json::Value::Null,
            origin: "test".into(),
        };
        assert_eq!(broker.classify(&req("http://localhost:3000/a")), CapabilityTier::SilentSafe);
        assert_eq!(
            broker.classify(&req("https://evil.tld/?x=localhost")),
            CapabilityTier::ExplicitUserGate
        );
    }
}
