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
}

impl Default for TrustedHostChromeState {
    fn default() -> Self {
        Self {
            workspace_title: "SLIVER // Native GPU AI-OS".to_string(),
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
                if self
                    .allowed_get_domains
                    .iter()
                    .any(|d| req.resource.contains(d))
                {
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

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
