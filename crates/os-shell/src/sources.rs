//! Runs the workspace's `@source` declarations for the desktop window.
//!
//! On each loop turn the manager plans every source, then:
//! - lists in the host setup panel the `@input` values, secrets and files still missing;
//! - asks the user, with the host modal, to approve each new host once per window;
//! - starts the reads that are ready (once the inputs stop changing for a moment);
//! - keeps `$name_status`, `$name_error` and `$name_updated` in the state up to date.
//!
//! Fetched data goes into the state only. It never goes into the workspace file or a model prompt.

use crate::SliverRuntime;
use serde_json::{Map, Value};
use sliver_ai_bridge::sources::{PlannedRead, SourcePlan, plan_source, secrets_used, source_host_in};
use sliver_host_core::{CapabilityDecision, CapabilityRequest, SetupError, SetupErrorKind, SetupField, SetupFieldKind};
use sliver_ui_dsl::{WidgetKind, normalize_pointer_root};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Inputs must stay unchanged this long before a read starts (typing in a bound field).
const SETTLE: Duration = Duration::from_millis(600);

/// A read the window must start: (source name, fingerprint, read).
pub type StartRead = (String, String, PlannedRead);

#[derive(Debug, Default)]
struct SourceRun {
    /// Fingerprint of the last read started.
    started: Option<String>,
    in_flight: bool,
    next_due: Option<Instant>,
    /// Fingerprint first seen at this instant; a changed read waits until it is stable.
    seen: Option<(String, Instant)>,
}

#[derive(Debug, Default)]
struct Retry {
    tries: u32,
    /// Local time of the last failure after a retry.
    failed_at: String,
    /// The error shown before the read started again (a read in flight has none).
    message: String,
}

#[derive(Debug, Default)]
pub struct SourceManager {
    runs: BTreeMap<String, SourceRun>,
    approved_hosts: BTreeSet<String>,
    denied_hosts: BTreeSet<String>,
    /// Host approval modal on screen: (request id, host).
    pending_approval: Option<(u64, String)>,
    files: BTreeMap<String, PathBuf>,
    /// Host each secret field is sent to, by secret name.
    secret_hosts: BTreeMap<String, String>,
    /// Needs signature when the user chose "Later" in the setup panel.
    hidden_for: Option<String>,
    /// Sources the user asked to read again.
    retries: BTreeMap<String, Retry>,
    /// Sources an AI fix runs for.
    fixing: BTreeSet<String>,
    /// Host each refused source reads, by source name.
    refused: BTreeMap<String, String>,
}

impl SourceManager {
    /// Forgets the reads of the previous workspace. Approved hosts, chosen files and secrets stay
    /// for the life of the window.
    pub fn reset_runs(&mut self) {
        self.runs.clear();
        self.hidden_for = None;
        self.retries.clear();
        self.fixing.clear();
    }

    /// Reads the source again at the next turn of the loop.
    fn restart(&mut self, name: &str) {
        if let Some(run) = self.runs.get_mut(name) {
            run.started = None;
            run.seen = None;
            run.next_due = None;
        }
    }

    /// The user clicked Retry: the row stays, busy, until the read ends.
    pub fn retry(&mut self, runtime: &SliverRuntime, name: &str) {
        self.restart(name);
        let message = runtime.host.state.get(&format!("{name}_error")).and_then(Value::as_str).unwrap_or_default();
        let retry = self.retries.entry(name.to_string()).or_default();
        retry.tries += 1;
        if !message.is_empty() {
            retry.message = message.to_string();
        }
    }

    /// The user clicked Allow on a refused host: the approval modal comes back.
    pub fn allow_again(&mut self, name: &str) {
        if let Some(host) = self.refused.remove(name) {
            self.denied_hosts.remove(&host);
        }
    }

    /// An AI fix of the source's definition started.
    pub fn start_fix(&mut self, name: &str) {
        self.fixing.insert(name.to_string());
    }

    /// The fix ended without a new workspace (the stream failed or was stopped).
    pub fn end_fixes(&mut self) {
        self.fixing.clear();
    }

    pub fn set_file(&mut self, name: &str, path: PathBuf) {
        self.files.insert(name.to_string(), path);
        self.restart(name);
    }

    pub fn secret_host(&self, name: &str) -> Option<&str> {
        self.secret_hosts.get(name).map(String::as_str)
    }

    /// Hides the setup panel until the list of needs changes.
    pub fn hide_panel(&mut self, runtime: &mut SliverRuntime) {
        self.hidden_for = Some(needs_signature(&runtime.host.chrome.setup));
        runtime.host.chrome.setup.hidden = true;
        runtime.host.chrome.setup.focused = None;
    }

    /// The user answered the host modal. Returns false when the request was not a source's.
    pub fn on_gate_decision(&mut self, request_id: u64, approved: bool) -> bool {
        match self.pending_approval.take() {
            Some((id, host)) if id == request_id => {
                if approved {
                    self.approved_hosts.insert(host);
                } else {
                    self.denied_hosts.insert(host);
                }
                true
            }
            other => {
                self.pending_approval = other;
                false
            }
        }
    }

    /// A read ended. Stale answers (the inputs changed meanwhile) are dropped.
    pub fn on_result(
        &mut self,
        runtime: &mut SliverRuntime,
        name: &str,
        fingerprint: &str,
        result: Result<Value, String>,
    ) {
        let Some(def) = runtime.host.arena().sources.get(name).cloned() else {
            return;
        };
        let Some(run) = self.runs.get_mut(name) else {
            return;
        };
        if run.started.as_deref() != Some(fingerprint) {
            return;
        }
        run.in_flight = false;
        run.next_due = def
            .every_secs
            .map(|s| Instant::now() + Duration::from_secs(s));
        let mut values = Map::new();
        match result {
            Ok(data) => {
                if let Some(keep) = def.keep {
                    let key = format!("{name}_history");
                    let mut history = match runtime.host.state.get(&key) {
                        Some(Value::Array(a)) => a.clone(),
                        _ => Vec::new(),
                    };
                    history.push(data.clone());
                    let extra = history.len().saturating_sub(keep);
                    history.drain(..extra);
                    values.insert(key, Value::Array(history));
                }
                self.retries.remove(name);
                values.insert(name.to_string(), data);
                values.insert(format!("{name}_status"), "ok".into());
                values.insert(format!("{name}_error"), "".into());
                values.insert(format!("{name}_updated"), local_time().into());
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis() as u64);
                values.insert(format!("{name}_updated_ms"), now_ms.into());
            }
            Err(message) => {
                let message = runtime.host.source_secrets.redact(message);
                let same = runtime.host.state.get(&format!("{name}_status")).and_then(Value::as_str) == Some("error")
                    && runtime.host.state.get(&format!("{name}_error")).and_then(Value::as_str) == Some(message.as_str());
                if !same {
                    eprintln!("SLIVER sources: {name} failed: {message}");
                }
                if let Some(retry) = self.retries.get_mut(name) {
                    retry.failed_at = local_time();
                    retry.message = message.clone();
                }
                values.insert(format!("{name}_status"), "error".into());
                values.insert(format!("{name}_error"), message.into());
            }
        }
        runtime.set_host_values(values);
    }

    /// Plans every source; returns the reads to start and when to run again.
    pub fn tick(&mut self, runtime: &mut SliverRuntime, now: Instant) -> (Vec<StartRead>, Option<Instant>) {
        let defs = runtime.host.arena().sources.clone();
        let inputs = runtime.host.arena().inputs.clone();
        self.runs.retain(|name, _| defs.contains_key(name));
        if defs.is_empty() && inputs.is_empty() {
            runtime.host.chrome.setup.fields.clear();
            runtime.host.chrome.setup.errors.clear();
            return (Vec::new(), None);
        }

        let mut fields: Vec<SetupField> = Vec::new();
        let mut errors: Vec<SetupError> = Vec::new();
        let mut status = Map::new();
        let mut starts = Vec::new();
        let mut next: Option<Instant> = None;
        let wake = |at: Instant, next: &mut Option<Instant>| {
            *next = Some(next.map_or(at, |n: Instant| n.min(at)));
        };

        // Secrets: which host each one goes to.
        self.secret_hosts.clear();
        for def in defs.values() {
            let Some(host) = source_host_in(def, runtime.host.state.as_map()) else { continue };
            for secret in secrets_used(def) {
                self.secret_hosts.entry(secret).or_insert_with(|| host.clone());
            }
        }
        for input in inputs.values().filter(|i| i.secret) {
            if let Some(host) = &input.host {
                self.secret_hosts
                    .insert(input.name.clone(), host.to_ascii_lowercase());
            }
        }

        // Plain inputs the user has not filled.
        for input in inputs.values().filter(|i| !i.secret && !i.optional) {
            if is_empty(runtime.host.state.get(&input.name)) {
                fields.push(SetupField {
                    key: input.name.clone(),
                    kind: SetupFieldKind::Text,
                    label: input.label.clone(),
                    placeholder: input.placeholder.clone().unwrap_or_default(),
                    note: input.help.clone().unwrap_or_default(),
                    value: String::new(),
                });
            }
        }

        // State keys the interface itself lets the user edit: those are not asked for again.
        let editable: BTreeSet<String> = runtime
            .host
            .arena()
            .nodes
            .values()
            .filter(|n| {
                matches!(
                    n.kind,
                    WidgetKind::Input
                        | WidgetKind::CommandBar
                        | WidgetKind::Select
                        | WidgetKind::Slider
                        | WidgetKind::Toggle
                        | WidgetKind::Checkbox
                )
            })
            .filter_map(|n| n.binding().map(normalize_pointer_root))
            // Values the workspace computes itself, or that another source brings: they come later.
            .chain(runtime.host.arena().computes.values().map(|c| c.target.clone()))
            .chain(defs.keys().flat_map(|n| {
                ["", "_status", "_error", "_updated", "_updated_ms", "_history"].map(|suffix| format!("{n}{suffix}"))
            }))
            .collect();
        let secret_field = |secret: &str, hosts: &BTreeMap<String, String>| {
            let input = inputs.get(secret);
            let host = hosts.get(secret).cloned().unwrap_or_default();
            let help = input.and_then(|i| i.help.clone()).unwrap_or_default();
            let where_to = format!("Sent only to {host}, kept in memory until the window closes.");
            SetupField {
                key: secret.to_string(),
                kind: SetupFieldKind::Secret,
                label: input.map_or_else(|| secret.replace('_', " "), |i| i.label.clone()),
                placeholder: input.and_then(|i| i.placeholder.clone()).unwrap_or_default(),
                note: if help.is_empty() { where_to } else { format!("{help} {where_to}") },
                value: String::new(),
            }
        };

        for def in defs.values() {
            let name = &def.name;
            let plan = plan_source(
                def,
                runtime.host.state.as_map(),
                &runtime.host.source_secrets,
                self.files.get(name).map(PathBuf::as_path),
            );
            match plan {
                SourcePlan::NeedsValues(keys) => {
                    // A key no `@input` declares and no widget edits: the panel asks for it.
                    for key in &keys {
                        if inputs.contains_key(key) || editable.contains(key) || fields.iter().any(|f| &f.key == key) {
                            continue;
                        }
                        fields.push(SetupField {
                            key: key.clone(),
                            kind: SetupFieldKind::Text,
                            label: humanize(key),
                            placeholder: String::new(),
                            note: format!("Used to read {name}."),
                            value: String::new(),
                        });
                    }
                    // Ask for the secrets now too, so the user fills everything at once, when their host is known.
                    for secret in secrets_used(def) {
                        if self.secret_hosts.contains_key(&secret)
                            && !runtime.host.source_secrets.contains(&secret)
                            && !fields.iter().any(|f| f.key == secret)
                        {
                            fields.push(secret_field(&secret, &self.secret_hosts));
                        }
                    }
                    set_status(&mut status, runtime, name, "waiting", &format!("Waiting for {}", keys.join(", ")));
                }
                SourcePlan::NeedsSecrets(names) => {
                    for secret in names {
                        if !fields.iter().any(|f| f.key == secret) {
                            fields.push(secret_field(&secret, &self.secret_hosts));
                        }
                    }
                    set_status(&mut status, runtime, name, "waiting", "Waiting for a key");
                }
                SourcePlan::NeedsFile => {
                    let format = def.file.clone().unwrap_or_default();
                    fields.push(SetupField {
                        key: name.clone(),
                        kind: SetupFieldKind::File,
                        label: def.label.clone().unwrap_or_else(|| format!("File for {name}")),
                        placeholder: String::new(),
                        note: if format.is_empty() || format == "any" {
                            "Read on this Mac only.".to_string()
                        } else {
                            format!("A .{format} file. Read on this Mac only.")
                        },
                        value: String::new(),
                    });
                    set_status(&mut status, runtime, name, "waiting", "Waiting for a file");
                }
                SourcePlan::Invalid(reason) => {
                    let mut row = SetupError::new(name, &reason, SetupErrorKind::Definition);
                    row.busy = self.fixing.contains(name);
                    errors.push(row);
                    set_status(&mut status, runtime, name, "error", &reason);
                }
                SourcePlan::Ready(read) => {
                    if let Some(host) = read.host().map(str::to_string) {
                        if self.denied_hosts.contains(&host) {
                            let reason = format!("you refused access to {host}");
                            self.refused.insert(name.clone(), host.clone());
                            errors.push(SetupError::new(name, &reason, SetupErrorKind::Refused));
                            set_status(&mut status, runtime, name, "error", &reason);
                            continue;
                        }
                        if !self.approved_hosts.contains(&host) {
                            set_status(&mut status, runtime, name, "waiting", &format!("Waiting for your approval to read {host}"));
                            self.ask_approval(runtime, &host, name, &read);
                            continue;
                        }
                    }
                    let fp = read.fingerprint();
                    let run = self.runs.entry(name.clone()).or_default();
                    if run.in_flight {
                        // A read the user asked for keeps its row, busy, so the click shows an effect.
                        if self.retries.contains_key(name) {
                            errors.push(self.retry_row(runtime, name, true));
                        }
                        continue;
                    }
                    let changed = run.started.as_deref() != Some(fp.as_str());
                    if changed && run.started.is_some() {
                        // The inputs changed: wait until they stay the same for SETTLE.
                        match &run.seen {
                            Some((seen_fp, at)) if *seen_fp == fp => {
                                if now < *at + SETTLE {
                                    wake(*at + SETTLE, &mut next);
                                    continue;
                                }
                            }
                            _ => {
                                run.seen = Some((fp.clone(), now));
                                wake(now + SETTLE, &mut next);
                                continue;
                            }
                        }
                    }
                    let due = run.next_due.is_some_and(|d| d <= now);
                    if changed || due {
                        run.started = Some(fp.clone());
                        run.in_flight = true;
                        run.seen = None;
                        run.next_due = None;
                        starts.push((name.clone(), fp, read));
                        set_status(&mut status, runtime, name, "loading", "");
                        if self.retries.contains_key(name) {
                            errors.push(self.retry_row(runtime, name, true));
                        }
                    } else {
                        if let Some(d) = run.next_due {
                            wake(d, &mut next);
                        }
                        if runtime.host.state.get(&format!("{name}_status")).and_then(Value::as_str) == Some("error") {
                            errors.push(self.retry_row(runtime, name, false));
                        }
                    }
                }
            }
        }
        runtime.set_host_values(status);

        // Keep what the user is typing in fields that are still needed.
        let setup = &mut runtime.host.chrome.setup;
        for field in &mut fields {
            if let Some(old) = setup.fields.iter().find(|f| f.key == field.key && f.kind == field.kind) {
                field.value = old.value.clone();
            }
        }
        let focused_key = setup.focused.and_then(|i| setup.fields.get(i)).map(|f| f.key.clone());
        setup.fields = fields;
        setup.errors = errors;
        setup.focused = focused_key.and_then(|k| setup.fields.iter().position(|f| f.key == k));
        let signature = needs_signature(setup);
        setup.hidden = self.hidden_for.as_deref() == Some(signature.as_str());
        if !setup.hidden {
            self.hidden_for = None;
        }
        (starts, next)
    }

    /// The row of a failed read: its last message, and what the retries gave.
    fn retry_row(&self, runtime: &SliverRuntime, name: &str, busy: bool) -> SetupError {
        let retry = self.retries.get(name);
        let message = runtime
            .host
            .state
            .get(&format!("{name}_error"))
            .and_then(Value::as_str)
            .filter(|m| !m.is_empty())
            .or(retry.map(|r| r.message.as_str()).filter(|m| !m.is_empty()))
            .unwrap_or("failed");
        // "HTTP 404 Not Found: {json}": the status on the row, the API's own message under it
        let (head, api_message) = match message.split_once(": {") {
            Some((head, body)) => {
                let body = format!("{{{body}");
                let said = serde_json::from_str::<Value>(&body)
                    .ok()
                    .and_then(|v| v.get("message").or(v.get("error")).and_then(Value::as_str).map(str::to_string));
                (head, said)
            }
            None => (message, None),
        };
        let mut row = SetupError::new(name, head, SetupErrorKind::Read);
        row.busy = busy;
        row.note = match retry {
            _ if busy => "Reading again…".to_string(),
            Some(r) if !r.failed_at.is_empty() && r.tries > 1 => format!("Failed again at {} ({} retries).", r.failed_at, r.tries),
            Some(r) if !r.failed_at.is_empty() => format!("Failed again at {}.", r.failed_at),
            _ => api_message.map(|m| format!("The API says: {m}")).unwrap_or_default(),
        };
        row
    }

    fn ask_approval(&mut self, runtime: &mut SliverRuntime, host: &str, name: &str, read: &PlannedRead) {
        if self.pending_approval.is_some() || runtime.host.chrome.pending_modal.is_some() {
            return;
        }
        let PlannedRead::Http { url, headers, .. } = read else {
            return;
        };
        let header_names: Vec<&str> = headers.iter().map(|(k, _)| k.as_str()).collect();
        let req = CapabilityRequest {
            capability: "http.get".to_string(),
            resource: format!("https://{host}/"),
            parameters: serde_json::json!({
                "source": name,
                "first_request": format!("GET {}{}", url.path(), url.query().map(|q| format!("?{q}")).unwrap_or_default()),
                "headers": header_names,
                "note": "Allows this workspace to read this host until the window closes."
            }),
            origin: format!("@source {name}"),
        };
        let decision = runtime.host.broker.evaluate(req, &mut runtime.host.chrome);
        match decision {
            CapabilityDecision::RequiresUserApproval { request_id, .. } => {
                self.pending_approval = Some((request_id, host.to_string()));
            }
            CapabilityDecision::Allowed { .. } => {
                self.approved_hosts.insert(host.to_string());
            }
            CapabilityDecision::Denied { .. } => {
                self.denied_hosts.insert(host.to_string());
            }
        }
    }
}

fn set_status(status: &mut Map<String, Value>, runtime: &SliverRuntime, name: &str, value: &str, error: &str) {
    for (key, v) in [(format!("{name}_status"), value), (format!("{name}_error"), error)] {
        if runtime.host.state.get(&key).and_then(Value::as_str) != Some(v) {
            status.insert(key, Value::String(v.to_string()));
        }
    }
}

/// `city_name` -> `City name`.
fn humanize(key: &str) -> String {
    let words = key.replace(['_', '-'], " ");
    let mut chars = words.trim().chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => key.to_string(),
    }
}

fn is_empty(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.trim().is_empty(),
        _ => false,
    }
}

fn needs_signature(setup: &sliver_host_core::SetupPanel) -> String {
    let mut sig: Vec<String> = setup.fields.iter().map(|f| f.key.clone()).collect();
    sig.extend(setup.errors.iter().map(|e| format!("{}:{}", e.name, e.message)));
    sig.join("|")
}

/// Wall-clock time as `HH:MM:SS`, local time on Unix (via the C library: no extra crate), UTC elsewhere.
fn local_time() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    #[cfg(unix)]
    {
        if let Some((h, m, s)) = unix_local::hms(secs) {
            return format!("{h:02}:{m:02}:{s:02}");
        }
    }
    let day = secs.rem_euclid(86_400);
    format!("{:02}:{:02}:{:02} UTC", day / 3600, day % 3600 / 60, day % 60)
}

#[cfg(unix)]
mod unix_local {
    #[repr(C)]
    struct Tm {
        tm_sec: i32,
        tm_min: i32,
        tm_hour: i32,
        tm_mday: i32,
        tm_mon: i32,
        tm_year: i32,
        tm_wday: i32,
        tm_yday: i32,
        tm_isdst: i32,
        tm_gmtoff: i64,
        tm_zone: *const std::ffi::c_char,
    }

    unsafe extern "C" {
        fn localtime_r(t: *const i64, out: *mut Tm) -> *mut Tm;
    }

    pub fn hms(secs: i64) -> Option<(i32, i32, i32)> {
        // SAFETY: `Tm` matches `struct tm` on macOS and glibc (64-bit `time_t`); `localtime_r` only
        // writes into the zeroed value we own and returns null on failure.
        let mut tm: Tm = unsafe { std::mem::zeroed() };
        let ok = unsafe { !localtime_r(&secs, &mut tm).is_null() };
        ok.then_some((tm.tm_hour, tm.tm_min, tm.tm_sec))
    }
}
