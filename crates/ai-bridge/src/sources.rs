//! `@source` data sources: HTTPS JSON (or CSV) endpoints and local files the user chooses.
//!
//! The host, not the generated workspace, performs every request. The rules:
//! - HTTPS and GET only. A host must be approved by the user once per window (host modal).
//! - The host name must resolve to public addresses only: loopback, private, link-local and
//!   carrier-grade NAT ranges are refused, so a workspace cannot reach the local network.
//!   The connection goes to the address that was checked (no second DNS answer).
//! - Redirects are followed by hand (3 at most), each target checked again. Headers, secrets
//!   included, are dropped when a redirect leaves the host.
//! - `{secret:name}` is allowed only in headers, and only for the host the secret was given for.
//! - Answers above 4 MiB and requests above 15 s fail.

use reqwest::Url;
use serde_json::{Map, Value};
use sliver_host_core::ScopedSecrets;
use sliver_ui_dsl::SourceDef;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_REDIRECTS: usize = 3;

/// What a source needs before the host can read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourcePlan {
    Ready(PlannedRead),
    /// State keys used in the URL or headers that are still empty.
    NeedsValues(Vec<String>),
    /// `@input` secrets the headers use that the user has not given.
    NeedsSecrets(Vec<String>),
    /// A file source the user has not chosen a file for.
    NeedsFile,
    /// The declaration cannot work (not HTTPS, secret in the URL, secret for another host...).
    Invalid(String),
}

/// A read the host can perform now.
#[derive(Clone, PartialEq, Eq)]
pub enum PlannedRead {
    Http {
        url: Url,
        host: String,
        headers: Vec<(String, String)>,
        pick: Option<String>,
    },
    File {
        path: PathBuf,
        pick: Option<String>,
    },
    /// A reading of this computer (`"stats"`): no network, no approval.
    System {
        kind: String,
        pick: Option<String>,
    },
}

impl std::fmt::Debug for PlannedRead {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Http { url, headers, .. } => {
                let names: Vec<&str> = headers.iter().map(|(k, _)| k.as_str()).collect();
                write!(f, "GET {url} (headers: {names:?})")
            }
            Self::File { path, .. } => write!(f, "file {}", path.display()),
            Self::System { kind, .. } => write!(f, "system {kind}"),
        }
    }
}

impl PlannedRead {
    /// Changes when the read would return other data: the URL with its header values, or the path.
    /// Secret values enter only as a hash.
    pub fn fingerprint(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        match self {
            Self::Http { url, headers, pick, .. } => {
                h.update(url.as_str());
                for (k, v) in headers {
                    h.update(k.as_bytes());
                    h.update(b"=");
                    h.update(v.as_bytes());
                }
                h.update(pick.as_deref().unwrap_or(""));
            }
            Self::File { path, pick } => {
                h.update(path.to_string_lossy().as_bytes());
                h.update(pick.as_deref().unwrap_or(""));
            }
            Self::System { kind, pick } => {
                h.update(b"system:");
                h.update(kind.as_bytes());
                h.update(pick.as_deref().unwrap_or(""));
            }
        }
        hex::encode(&h.finalize()[..12])
    }

    pub fn host(&self) -> Option<&str> {
        match self {
            Self::Http { host, .. } => Some(host),
            Self::File { .. } | Self::System { .. } => None,
        }
    }
}

/// Fills the `{$key}` and `{secret:name}` placeholders of a source and checks the result.
pub fn plan_source(
    def: &SourceDef,
    state: &Map<String, Value>,
    secrets: &ScopedSecrets,
    chosen_file: Option<&Path>,
) -> SourcePlan {
    if let Some(kind) = def.system.as_deref().filter(|_| def.url.trim().is_empty()) {
        return match kind {
            "stats" | "processes" | "disk" | "gpu" => SourcePlan::Ready(PlannedRead::System {
                kind: kind.to_string(),
                pick: def.pick.clone(),
            }),
            other => SourcePlan::Invalid(format!(
                "unknown system reading \"{other}\": the readings are \"stats\", \"processes\", \"disk\" and \"gpu\""
            )),
        };
    }
    if def.file.is_some() && def.url.trim().is_empty() {
        return match chosen_file {
            Some(path) => SourcePlan::Ready(PlannedRead::File {
                path: path.to_path_buf(),
                pick: def.pick.clone(),
            }),
            None => SourcePlan::NeedsFile,
        };
    }
    if def.url.contains("{secret:") {
        return SourcePlan::Invalid(
            "a secret cannot go in the URL: put it in a header".to_string(),
        );
    }
    let mut missing = Vec::new();
    let raw_url = match def.url.strip_prefix('$') {
        // `url: $full_url`: a compute builds the whole URL; it is used as it is.
        Some(key) => match state.get(key) {
            // A compute may still hold `{$key}` placeholders: they are filled like in a template.
            // `latitude=null`: the compute ran before its inputs existed; the read waits.
            Some(Value::String(s)) if ["=null", "=undefined", "=NaN"].iter().any(|bad| {
                s.match_indices(bad).any(|(i, _)| matches!(s[i + bad.len()..].chars().next(), None | Some('&' | '#')))
            }) => {
                missing.push(key.to_string());
                "https://x.invalid/".to_string()
            }
            Some(Value::String(s)) if !s.trim().is_empty() => fill_state_placeholders(s.trim(), state, true, &mut missing),
            _ => {
                missing.push(key.to_string());
                "https://x.invalid/".to_string()
            }
        },
        None => fill_state_placeholders(&def.url, state, true, &mut missing),
    };
    let mut headers = Vec::new();
    let mut header_templates = Vec::new();
    for (name, template) in &def.headers {
        let lower = name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "host" | "content-length" | "transfer-encoding" | "connection" | "upgrade"
        ) {
            return SourcePlan::Invalid(format!("the header `{name}` is set by the host"));
        }
        header_templates.push((name.clone(), fill_state_placeholders(template, state, false, &mut missing)));
    }
    if !missing.is_empty() {
        missing.sort();
        missing.dedup();
        return SourcePlan::NeedsValues(missing);
    }

    let url = match Url::parse(&raw_url) {
        Ok(u) => u,
        Err(e) => return SourcePlan::Invalid(format!("invalid URL: {e}")),
    };
    if url.scheme() != "https" {
        return SourcePlan::Invalid("only https:// sources are allowed".to_string());
    }
    let Some(host) = url.host_str().map(|h| h.trim_matches(['[', ']']).to_ascii_lowercase()) else {
        return SourcePlan::Invalid("the URL has no host".to_string());
    };
    if let Ok(ip) = host.parse::<IpAddr>() {
        if !is_public_ip(ip) {
            return SourcePlan::Invalid(format!("{host} is not a public address"));
        }
    }
    if !url.username().is_empty() || url.password().is_some() {
        return SourcePlan::Invalid("credentials in the URL are not allowed".to_string());
    }

    let mut needs_secrets = Vec::new();
    for (name, template) in header_templates {
        match fill_secrets(&template, &host, secrets, &mut needs_secrets) {
            Ok(value) => headers.push((name, value)),
            Err(reason) => return SourcePlan::Invalid(reason),
        }
    }
    if !needs_secrets.is_empty() {
        needs_secrets.sort();
        needs_secrets.dedup();
        return SourcePlan::NeedsSecrets(needs_secrets);
    }
    SourcePlan::Ready(PlannedRead::Http {
        url,
        host,
        headers,
        pick: def.pick.clone(),
    })
}

/// Names of the secrets a source's headers use.
pub fn secrets_used(def: &SourceDef) -> Vec<String> {
    let mut out = Vec::new();
    for template in def.headers.values() {
        let mut rest = template.as_str();
        while let Some(start) = rest.find("{secret:") {
            let after = &rest[start + 8..];
            let Some(end) = after.find('}') else { break };
            out.push(after[..end].trim().to_string());
            rest = &after[end + 1..];
        }
    }
    out
}

/// Host of a source URL, before its placeholders are filled (for showing where a secret goes).
/// The host a source reads now: for `url: $full_url`, the host of the URL the state holds.
pub fn source_host_in(def: &SourceDef, state: &Map<String, Value>) -> Option<String> {
    match def.url.strip_prefix('$') {
        Some(key) => state
            .get(key)
            .and_then(Value::as_str)
            .and_then(|u| Url::parse(u.trim()).ok())
            .and_then(|u| u.host_str().map(str::to_ascii_lowercase)),
        None => source_host(def),
    }
}

pub fn source_host(def: &SourceDef) -> Option<String> {
    let mut ignored = Vec::new();
    let probe = fill_state_placeholders(&def.url, &Map::new(), true, &mut ignored);
    Url::parse(&probe)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
}

fn fill_state_placeholders(
    template: &str,
    state: &Map<String, Value>,
    url_encode: bool,
    missing: &mut Vec<String>,
) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{$") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let key = after[..end].trim();
        let text = match state.get(key) {
            Some(Value::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
            Some(Value::Number(n)) => n.to_string(),
            Some(Value::Bool(b)) => b.to_string(),
            _ => {
                missing.push(key.to_string());
                // A probe value keeps the URL parseable for `source_host`.
                "x".to_string()
            }
        };
        if url_encode {
            out.push_str(&percent_encode(&text));
        } else {
            out.push_str(&text.replace(['\r', '\n'], " "));
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn fill_secrets(
    template: &str,
    host: &str,
    secrets: &ScopedSecrets,
    needs: &mut Vec<String>,
) -> Result<String, String> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{secret:") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 8..];
        let Some(end) = after.find('}') else {
            return Err("unclosed {secret:...} placeholder".to_string());
        };
        let name = after[..end].trim();
        match secrets.get_for_host(name, host) {
            Some(value) => out.push_str(value),
            None => match secrets.host_of(name) {
                Some(other) => {
                    return Err(format!(
                        "the secret `{name}` was given for {other}, not for {host}"
                    ));
                }
                None => needs.push(name.to_string()),
            },
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

pub fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// True for addresses on the public internet.
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                || v4.is_multicast()
                || a == 0
                || (a == 100 && (64..128).contains(&b)) // carrier-grade NAT, also used by VPN agents
                || (a == 192 && b == 0)
                || (a == 198 && (b == 18 || b == 19))
                || a >= 240)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public_ip(IpAddr::V4(v4));
            }
            let first = v6.segments()[0];
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (first & 0xfe00) == 0xfc00 // unique local
                || (first & 0xffc0) == 0xfe80) // link local
        }
    }
}

async fn resolve_public(host: &str) -> Result<SocketAddr, String> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return if is_public_ip(ip) {
            Ok(SocketAddr::new(ip, 443))
        } else {
            Err(format!("{host} is not a public address"))
        };
    }
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, 443))
        .await
        .map_err(|e| format!("cannot resolve {host}: {e}"))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("cannot resolve {host}"));
    }
    if let Some(bad) = addrs.iter().find(|a| !is_public_ip(a.ip())) {
        return Err(format!(
            "{host} resolves to a non-public address ({}): refused",
            bad.ip()
        ));
    }
    Ok(addrs[0])
}

/// Performs a planned read and returns the picked JSON value.
pub async fn read_source(plan: PlannedRead) -> Result<Value, String> {
    match plan {
        PlannedRead::System { kind, pick } => {
            let value = match kind.as_str() {
                "processes" => crate::system_stats::read_processes().await?,
                "disk" => crate::system_stats::read_disks().await?,
                "gpu" => crate::system_stats::read_gpu().await?,
                _ => crate::system_stats::read_system_stats().await?,
            };
            Ok(pick_path(value, pick.as_deref()))
        }
        PlannedRead::File { path, pick } => {
            let meta = tokio::fs::metadata(&path)
                .await
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            if meta.len() as usize > MAX_BODY_BYTES * 2 {
                return Err(format!("{} is larger than 8 MB", path.display()));
            }
            let bytes = tokio::fs::read(&path)
                .await
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            let ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            let ctype = match ext.as_str() {
                "json" | "geojson" => "application/json",
                "csv" => "text/csv",
                "tsv" => "text/tab-separated-values",
                _ => "",
            };
            Ok(pick_path(decode_body(&bytes, ctype)?, pick.as_deref()))
        }
        PlannedRead::Http {
            url,
            headers,
            pick,
            ..
        } => {
            let value = http_get(url, headers).await?;
            Ok(pick_path(value, pick.as_deref()))
        }
    }
}

async fn http_get(mut url: Url, mut headers: Vec<(String, String)>) -> Result<Value, String> {
    for _ in 0..=MAX_REDIRECTS {
        let host = url
            .host_str()
            .map(|h| h.trim_matches(['[', ']']).to_string())
            .ok_or("the URL has no host")?;
        let addr = resolve_public(&host).await?;
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(REQUEST_TIMEOUT)
            .connect_timeout(CONNECT_TIMEOUT)
            .resolve(&host, addr)
            .user_agent("sliver-data-source/0.1")
            .build()
            .map_err(|e| format!("HTTP client: {e}"))?;
        let mut req = client
            .get(url.clone())
            .header("Accept", "application/json, text/csv;q=0.9, */*;q=0.5");
        for (k, v) in &headers {
            req = req.header(k.as_str(), v.as_str());
        }
        let mut resp = req.send().await.map_err(|e| short_reqwest_error(&e))?;
        let status = resp.status();
        if status.is_redirection() {
            let Some(location) = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
            else {
                return Err(format!("HTTP {} without a Location", status.as_u16()));
            };
            let next = url
                .join(location)
                .map_err(|e| format!("bad redirect: {e}"))?;
            if next.scheme() != "https" {
                return Err("redirect to a non-https URL refused".to_string());
            }
            if next.host_str() != url.host_str() {
                // Secrets were given for the first host only.
                headers.clear();
            }
            url = next;
            continue;
        }
        let ctype = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|e| short_reqwest_error(&e))? {
            if body.len() + chunk.len() > MAX_BODY_BYTES {
                return Err("the answer is larger than 4 MB".to_string());
            }
            body.extend_from_slice(&chunk);
        }
        if !status.is_success() {
            let snippet: String = String::from_utf8_lossy(&body)
                .chars()
                .filter(|c| !c.is_control())
                .take(140)
                .collect();
            let reason = status.canonical_reason().unwrap_or("");
            return Err(if snippet.trim().is_empty() {
                format!("HTTP {} {reason}", status.as_u16())
            } else {
                format!("HTTP {} {reason}: {}", status.as_u16(), snippet.trim())
            });
        }
        return decode_body(&body, &ctype);
    }
    Err("too many redirects".to_string())
}

fn short_reqwest_error(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "the request timed out".to_string()
    } else if e.is_connect() {
        "cannot connect to the server".to_string()
    } else {
        let mut msg = e.to_string();
        msg.truncate(160);
        msg
    }
}

/// JSON, CSV/TSV (a list of records, numbers parsed) or plain text.
pub fn decode_body(bytes: &[u8], ctype: &str) -> Result<Value, String> {
    let text = String::from_utf8_lossy(bytes);
    let trimmed = text.trim_start_matches('\u{feff}').trim();
    let looks_json = trimmed.starts_with('{') || trimmed.starts_with('[');
    if ctype.contains("json") || (looks_json && !ctype.contains("csv")) {
        return serde_json::from_str(trimmed).map_err(|e| format!("the answer is not valid JSON: {e}"));
    }
    if ctype.contains("csv") || ctype.contains("tab-separated") || looks_like_table(trimmed) {
        let sep = if ctype.contains("tab-separated") || trimmed.lines().next().is_some_and(|l| l.contains('\t')) {
            '\t'
        } else if trimmed.lines().next().is_some_and(|l| l.matches(';').count() > l.matches(',').count()) {
            ';'
        } else {
            ','
        };
        return Ok(parse_table(trimmed, sep));
    }
    Ok(Value::String(trimmed.chars().take(200_000).collect()))
}

fn looks_like_table(text: &str) -> bool {
    let mut lines = text.lines().take(3);
    let Some(first) = lines.next() else { return false };
    let cols = |l: &str| l.matches([',', ';', '\t']).count();
    cols(first) > 0 && lines.all(|l| cols(l) == cols(first))
}

/// A delimited table with a header row -> records; quoted fields and numbers handled.
pub fn parse_table(text: &str, sep: char) -> Value {
    let mut rows = split_rows(text, sep).into_iter();
    let Some(header) = rows.next() else {
        return Value::Array(Vec::new());
    };
    let header: Vec<String> = header
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let h = h.trim();
            if h.is_empty() { format!("col{}", i + 1) } else { h.to_string() }
        })
        .collect();
    Value::Array(
        rows.filter(|r| r.iter().any(|c| !c.trim().is_empty()))
            .take(50_000)
            .map(|r| {
                let mut rec = Map::new();
                for (i, name) in header.iter().enumerate() {
                    let cell = r.get(i).map(|c| c.trim()).unwrap_or("");
                    rec.insert(name.clone(), cell_value(cell));
                }
                Value::Object(rec)
            })
            .collect(),
    )
}

fn cell_value(cell: &str) -> Value {
    if cell.is_empty() {
        return Value::Null;
    }
    let numeric = cell.replace(['\u{a0}', '\''], "");
    if let Ok(n) = numeric.parse::<f64>() {
        if let Some(num) = serde_json::Number::from_f64(n) {
            return Value::Number(num);
        }
    }
    match cell.to_ascii_lowercase().as_str() {
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        _ => Value::String(cell.to_string()),
    }
}

fn split_rows(text: &str, sep: char) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            c if c == sep && !quoted => row.push(std::mem::take(&mut field)),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            c => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

/// `data.items.0.name`: object keys and array indexes.
pub fn pick_path(value: Value, path: Option<&str>) -> Value {
    let Some(path) = path.map(str::trim).filter(|p| !p.is_empty()) else {
        return value;
    };
    let mut cur = value;
    for seg in path.trim_start_matches(['$', '.', '/']).split(['.', '/']) {
        cur = match cur {
            Value::Object(mut m) => m.remove(seg).unwrap_or(Value::Null),
            Value::Array(mut a) => match seg.parse::<usize>() {
                Ok(i) if i < a.len() => a.swap_remove(i),
                _ => Value::Null,
            },
            _ => Value::Null,
        };
    }
    cur
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_system_source_reads_this_computer_without_a_host_to_approve() {
        let mut parser = sliver_ui_dsl::StreamingParser::new();
        parser.parse_document("@source sys = { system: \"stats\", every: 1, keep: 30 }\nroot = Text($sys.cpu)\n");
        let def = parser.arena.sources["sys"].clone();
        assert_eq!((def.every_secs, def.keep), (Some(1), Some(30)));
        assert_eq!(parser.arena.initial_state.get("sys_history"), Some(&json!([])));
        match plan_source(&def, &Map::new(), &ScopedSecrets::default(), None) {
            SourcePlan::Ready(read) => assert_eq!(read.host(), None),
            other => panic!("{other:?}"),
        }
    }

    fn def(url: &str, headers: &[(&str, &str)]) -> SourceDef {
        SourceDef {
            name: "data".into(),
            url: url.into(),
            headers: headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            ..Default::default()
        }
    }

    fn state(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn placeholders_wait_for_values_and_encode_them() {
        let d = def("https://api.example.com/w?city={$city}", &[]);
        let secrets = ScopedSecrets::default();
        assert_eq!(
            plan_source(&d, &state(json!({ "city": "" })), &secrets, None),
            SourcePlan::NeedsValues(vec!["city".into()])
        );
        let SourcePlan::Ready(PlannedRead::Http { url, host, .. }) =
            plan_source(&d, &state(json!({ "city": "São Paulo & co" })), &secrets, None)
        else {
            panic!("ready expected");
        };
        assert_eq!(host, "api.example.com");
        assert_eq!(url.query(), Some("city=S%C3%A3o%20Paulo%20%26%20co"));
    }

    #[test]
    fn secrets_go_only_to_their_host_and_only_in_headers() {
        let st = state(json!({}));
        let mut secrets = ScopedSecrets::default();
        let d = def("https://api.github.com/user/repos", &[("Authorization", "Bearer {secret:gh}")]);
        assert_eq!(
            plan_source(&d, &st, &secrets, None),
            SourcePlan::NeedsSecrets(vec!["gh".into()])
        );
        secrets.set("gh", "api.github.com", "tok123".into());
        let SourcePlan::Ready(PlannedRead::Http { headers, .. }) = plan_source(&d, &st, &secrets, None) else {
            panic!("ready expected");
        };
        assert_eq!(headers, vec![("Authorization".to_string(), "Bearer tok123".to_string())]);

        let other = def("https://evil.example/x", &[("X", "{secret:gh}")]);
        assert!(matches!(plan_source(&other, &st, &secrets, None), SourcePlan::Invalid(_)));
        let in_url = def("https://api.github.com/?t={secret:gh}", &[]);
        assert!(matches!(plan_source(&in_url, &st, &secrets, None), SourcePlan::Invalid(_)));
    }

    #[test]
    fn a_compute_can_build_the_whole_url() {
        let d = def("$full_url", &[]);
        let secrets = ScopedSecrets::default();
        assert_eq!(
            plan_source(&d, &state(json!({ "full_url": "" })), &secrets, None),
            SourcePlan::NeedsValues(vec!["full_url".into()])
        );
        let st = state(json!({ "full_url": "https://api.example.com/f?u=fahrenheit&x=1" }));
        let SourcePlan::Ready(PlannedRead::Http { url, .. }) = plan_source(&d, &st, &secrets, None) else {
            panic!("ready expected");
        };
        assert_eq!(url.as_str(), "https://api.example.com/f?u=fahrenheit&x=1");
        // A compute that ran before its inputs: not read.
        let st = state(json!({ "full_url": "https://api.example.com/f?latitude=null&longitude=null" }));
        assert_eq!(plan_source(&d, &st, &secrets, None), SourcePlan::NeedsValues(vec!["full_url".into()]));
        // Placeholders left in the computed URL are filled and encoded.
        let st = state(json!({ "full_url": "https://api.example.com/f?lat={$lat}", "lat": "48.8 N" }));
        let SourcePlan::Ready(PlannedRead::Http { url, .. }) = plan_source(&d, &st, &secrets, None) else {
            panic!("ready expected");
        };
        assert_eq!(url.as_str(), "https://api.example.com/f?lat=48.8%20N");
    }

    #[test]
    fn only_public_https_urls() {
        let st = state(json!({}));
        let s = ScopedSecrets::default();
        for bad in [
            "http://api.example.com/",
            "https://127.0.0.1/",
            "https://10.1.2.3/",
            "https://192.168.1.10/",
            "https://[::1]/",
            "https://100.64.0.1/",
            "https://user:pw@api.example.com/",
        ] {
            assert!(
                matches!(plan_source(&def(bad, &[]), &st, &s, None), SourcePlan::Invalid(_)),
                "{bad} must be refused"
            );
        }
        assert!(is_public_ip("1.1.1.1".parse().unwrap()));
        assert!(!is_public_ip("::ffff:10.0.0.1".parse().unwrap()));
    }

    #[test]
    fn csv_becomes_records_and_pick_walks_paths() {
        let v = decode_body(b"date,amount,label\n2026-12-01,12.5,\"Rent, flat\"\n2026-12-02,-3,Food\n", "text/csv").unwrap();
        assert_eq!(v[0]["amount"], json!(12.5));
        assert_eq!(v[0]["label"], json!("Rent, flat"));
        assert_eq!(v.as_array().unwrap().len(), 2);
        let semi = decode_body(b"a;b\n1;x\n", "").unwrap();
        assert_eq!(semi[0]["a"], json!(1.0));
        let j = json!({ "data": { "items": [{ "n": 1 }, { "n": 2 }] } });
        assert_eq!(pick_path(j.clone(), Some("data.items.1.n")), json!(2));
        assert_eq!(pick_path(j, Some("data.missing")), Value::Null);
    }
}
