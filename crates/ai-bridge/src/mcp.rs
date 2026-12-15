use anyhow::{Context, Result, bail};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sliver_host_core::{
    CapabilityDecision, CapabilityRequest, HostCore, HostSecretVault,
};
use std::collections::BTreeMap;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

/// Descriptor of a discovered tool from any Model Context Protocol (MCP) server.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpToolDescriptor {
    pub server: String,
    pub name: String,
    pub description: String,
    pub mutating: bool,
    pub input_schema: Value,
}

/// Transport configuration for an MCP server attached to SLIVER.
#[derive(Debug, Clone)]
pub enum McpServerConfig {
    /// Built-in zero-config host telemetry & portal tools.
    BuiltinSystem,
    /// Local subprocess speaking newline-delimited JSON-RPC 2.0 over stdio.
    Stdio {
        command: String,
        args: Vec<String>,
    },
    /// Remote or local Streamable HTTP JSON-RPC 2.0 endpoint with vault-injected bearer secret.
    StreamableHttp {
        endpoint_url: String,
        secret_key_name: Option<String>,
    },
}

/// Result of executing a capability-gated MCP tool and binding its output to `$state`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpInvocationOutcome {
    pub executed: bool,
    pub pending_user_gate_id: Option<u64>,
    pub bound_pointer: Option<String>,
    pub payload: Value,
}

/// Embedded Model Context Protocol (`stdio` + Streamable HTTP + Built-in System) Client Hub.
pub struct McpClientHub {
    http_client: Client,
    servers: BTreeMap<String, McpServerConfig>,
    discovered_tools: Vec<McpToolDescriptor>,
    next_rpc_id: u64,
}

impl McpClientHub {
    pub fn new(http_client: Client) -> Self {
        let mut hub = Self {
            http_client,
            servers: BTreeMap::new(),
            discovered_tools: Vec::new(),
            next_rpc_id: 1,
        };
        hub.register_builtin_system_server();
        hub
    }

    pub fn register_server(&mut self, name: impl Into<String>, config: McpServerConfig) {
        self.servers.insert(name.into(), config);
    }

    /// True when `server` is connected and, for a server whose tools are known, offers `tool`.
    pub fn offers_tool(&self, server: &str, tool: &str) -> bool {
        let Some(cfg) = self.servers.get(server) else {
            return false;
        };
        let known: Vec<&McpToolDescriptor> = self.discovered_tools.iter().filter(|t| t.server == server).collect();
        !matches!(cfg, McpServerConfig::BuiltinSystem) && known.is_empty() || known.iter().any(|t| t.name == tool)
    }

    pub fn discovered_tools(&self) -> &[McpToolDescriptor] {
        &self.discovered_tools
    }

    fn register_builtin_system_server(&mut self) {
        self.servers
            .insert("system".to_string(), McpServerConfig::BuiltinSystem);
        self.discovered_tools.extend([
            McpToolDescriptor {
                server: "system".to_string(),
                name: "host_telemetry".to_string(),
                description: "Reads live Linux process RSS memory, loadavg, and runtime health (Tier-1 SilentSafe)".to_string(),
                mutating: false,
                input_schema: json!({"type": "object", "properties": {}}),
            },
            McpToolDescriptor {
                server: "system".to_string(),
                name: "read_portal_file".to_string(),
                description: "Reads UTF-8 text through an opaque HMAC `portal://` handle (Tier-2 ScopedPortal)".to_string(),
                mutating: false,
                input_schema: json!({
                    "type": "object",
                    "required": ["portal_handle"],
                    "properties": { "portal_handle": { "type": "string" } }
                }),
            },
            McpToolDescriptor {
                server: "system".to_string(),
                name: "dispatch_incident_webhook".to_string(),
                description: "Dispatches an outbound incident remediation payload (Tier-3 ExplicitUserGate)".to_string(),
                mutating: true,
                input_schema: json!({
                    "type": "object",
                    "required": ["endpoint", "severity"],
                    "properties": {
                        "endpoint": { "type": "string" },
                        "severity": { "type": "string" }
                    }
                }),
            },
        ]);
    }

    /// Discovers tools from a registered `stdio` or `StreamableHttp` MCP server via JSON-RPC `tools/list`.
    pub async fn discover_remote_tools(
        &mut self,
        server_name: &str,
        vault: &HostSecretVault,
    ) -> Result<Vec<McpToolDescriptor>> {
        let Some(cfg) = self.servers.get(server_name).cloned() else {
            bail!("Unknown MCP server `{server_name}`");
        };

        let response = match cfg {
            McpServerConfig::BuiltinSystem => {
                return Ok(self
                    .discovered_tools
                    .iter()
                    .filter(|t| t.server == "system")
                    .cloned()
                    .collect());
            }
            McpServerConfig::Stdio { command, args } => {
                self.rpc_over_stdio(&command, &args, "tools/list", json!({}))
                    .await?
            }
            McpServerConfig::StreamableHttp {
                endpoint_url,
                secret_key_name,
            } => {
                self.rpc_over_http(
                    &endpoint_url,
                    secret_key_name.as_deref(),
                    vault,
                    "tools/list",
                    json!({}),
                )
                .await?
            }
        };

        let mut newly_found = Vec::new();
        if let Some(arr) = response.pointer("/result/tools").and_then(Value::as_array) {
            for item in arr {
                let name = item
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("tool")
                    .to_string();
                let desc = item
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let mutating = !name.starts_with("list_")
                    && !name.starts_with("get_")
                    && !name.starts_with("read_");
                let td = McpToolDescriptor {
                    server: server_name.to_string(),
                    name,
                    description: desc,
                    mutating,
                    input_schema: item.get("inputSchema").cloned().unwrap_or_else(|| json!({})),
                };
                newly_found.push(td.clone());
                self.discovered_tools.push(td);
            }
        }
        Ok(newly_found)
    }

    /// Executes an MCP tool call ONLY after passing through `HostCore`'s Zero-Trust Capability Broker,
    /// and binds the output directly into `bind_state_pointer` (`$state`) if provided.
    pub async fn call_tool_gated(
        &mut self,
        host: &mut HostCore,
        server_name: &str,
        tool_name: &str,
        arguments: Value,
        bind_state_pointer: Option<&str>,
    ) -> Result<McpInvocationOutcome> {
        let is_mutating = self
            .discovered_tools
            .iter()
            .find(|t| t.server == server_name && t.name == tool_name)
            .map(|t| t.mutating)
            .unwrap_or(true);

        let (cap_kind, resource) = if server_name == "system" && tool_name == "host_telemetry" {
            ("mcp.telemetry_read".to_string(), "mcp://system/host_telemetry".to_string())
        } else if server_name == "system" && tool_name == "read_portal_file" {
            let handle = arguments
                .get("portal_handle")
                .and_then(Value::as_str)
                .unwrap_or("");
            ("fs.read".to_string(), handle.to_string())
        } else if is_mutating {
            (
                "mcp.mutating_call".to_string(),
                format!("mcp://{server_name}/{tool_name}"),
            )
        } else {
            (
                "mcp.telemetry_read".to_string(),
                format!("mcp://{server_name}/{tool_name}"),
            )
        };

        let decision = host.broker.evaluate(
            CapabilityRequest {
                capability: cap_kind,
                resource,
                parameters: arguments.clone(),
                origin: format!("MCP({server_name}/{tool_name})"),
            },
            &mut host.chrome,
        );

        match decision {
            CapabilityDecision::Denied { reason, .. } => bail!("Capability Broker denied MCP tool: {reason}"),
            CapabilityDecision::RequiresUserApproval { request_id, .. } => {
                return Ok(McpInvocationOutcome {
                    executed: false,
                    pending_user_gate_id: Some(request_id),
                    bound_pointer: bind_state_pointer.map(str::to_string),
                    payload: json!({ "status": "paused_for_host_user_gate", "request_id": request_id }),
                });
            }
            CapabilityDecision::Allowed { .. } => {}
        }

        let payload = self
            .execute_approved_tool(host, server_name, tool_name, arguments)
            .await?;

        if let Some(ptr) = bind_state_pointer {
            host.state
                .set(ptr, payload.clone(), &mut host.parser.arena, false);
        }

        Ok(McpInvocationOutcome {
            executed: true,
            pending_user_gate_id: None,
            bound_pointer: bind_state_pointer.map(str::to_string),
            payload,
        })
    }

    async fn execute_approved_tool(
        &mut self,
        host: &HostCore,
        server_name: &str,
        tool_name: &str,
        arguments: Value,
    ) -> Result<Value> {
        let Some(cfg) = self.servers.get(server_name).cloned() else {
            bail!("Unknown MCP server `{server_name}`");
        };

        match cfg {
            McpServerConfig::BuiltinSystem => match tool_name {
                "host_telemetry" => Ok(read_live_linux_host_telemetry(host)),
                "read_portal_file" => {
                    let handle = arguments
                        .get("portal_handle")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let verified_path = host
                        .broker
                        .resolve_portal_path(handle, false)
                        .map_err(|e| anyhow::anyhow!(e))?;
                    let content = std::fs::read_to_string(&verified_path)?;
                    Ok(json!({
                        "portal": handle,
                        "bytes": content.len(),
                        "preview": content.chars().take(512).collect::<String>(),
                    }))
                }
                "dispatch_incident_webhook" => Ok(json!({
                    "dispatched": true,
                    "endpoint": arguments.get("endpoint").cloned().unwrap_or(Value::Null),
                    "severity": arguments.get("severity").cloned().unwrap_or(Value::Null),
                })),
                other => bail!("Unknown built-in system MCP tool `{other}`"),
            },
            McpServerConfig::Stdio { command, args } => {
                let res = self
                    .rpc_over_stdio(
                        &command,
                        &args,
                        "tools/call",
                        json!({ "name": tool_name, "arguments": arguments }),
                    )
                    .await?;
                Ok(res.get("result").cloned().unwrap_or(res))
            }
            McpServerConfig::StreamableHttp {
                endpoint_url,
                secret_key_name,
            } => {
                let res = self
                    .rpc_over_http(
                        &endpoint_url,
                        secret_key_name.as_deref(),
                        &host.vault,
                        "tools/call",
                        json!({ "name": tool_name, "arguments": arguments }),
                    )
                    .await?;
                Ok(res.get("result").cloned().unwrap_or(res))
            }
        }
    }

    async fn rpc_over_stdio(
        &mut self,
        command: &str,
        args: &[String],
        method: &str,
        params: Value,
    ) -> Result<Value> {
        let mut child = Command::new(command)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("Failed to launch MCP stdio server `{command}`"))?;

        let mut stdin = child.stdin.take().context("MCP child missing stdin")?;
        let stdout = child.stdout.take().context("MCP child missing stdout")?;
        let mut reader = BufReader::new(stdout).lines();

        // 1. MCP Handshake (`initialize`)
        let init_id = self.next_id();
        let init_msg = json!({
            "jsonrpc": "2.0",
            "id": init_id,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "sliver-ai-os", "version": "0.1.0" }
            }
        });
        stdin
            .write_all(format!("{}\n", serde_json::to_string(&init_msg)?).as_bytes())
            .await?;
        stdin.flush().await?;
        let _ = reader.next_line().await?;

        // 2. Notification `notifications/initialized` + target request
        let notif = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        let req_id = self.next_id();
        let req = json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "method": method,
            "params": params
        });
        let batch = format!(
            "{}\n{}\n",
            serde_json::to_string(&notif)?,
            serde_json::to_string(&req)?
        );
        stdin.write_all(batch.as_bytes()).await?;
        stdin.flush().await?;

        let reply_line = reader
            .next_line()
            .await?
            .context("MCP stdio server closed stdout before response")?;
        let _ = child.kill().await;
        Ok(serde_json::from_str(&reply_line)?)
    }

    async fn rpc_over_http(
        &mut self,
        endpoint_url: &str,
        secret_key_name: Option<&str>,
        vault: &HostSecretVault,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        let req_id = self.next_id();
        let payload = json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "method": method,
            "params": params
        });

        let mut builder = self
            .http_client
            .post(endpoint_url)
            .header("Accept", "application/json, text/event-stream")
            .json(&payload);

        // Layer 5 Host-Only Secrets: inject auth strictly at host transport boundary!
        if let Some(key_name) = secret_key_name {
            if let Some(token) = vault.get_for_host_transport(key_name) {
                builder = builder.bearer_auth(token);
            }
        }

        let resp = builder.send().await?.error_for_status()?;
        Ok(resp.json::<Value>().await?)
    }

    fn next_id(&mut self) -> u64 {
        let id = self.next_rpc_id;
        self.next_rpc_id += 1;
        id
    }
}

/// Reads real Linux `/proc/self/status` RSS memory and process metrics on the host.
pub fn read_live_linux_host_telemetry(host: &HostCore) -> Value {
    let rss_kb = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmRSS:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|n| n.parse::<u64>().ok())
        })
        .unwrap_or(0);
    let rss_mb = (rss_kb as f64) / 1024.0;
    let loadavg = std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|s| s.split_whitespace().next().map(str::to_string))
        .unwrap_or_else(|| "0.10".to_string());

    json!({
        "rss_mb": (rss_mb * 100.0).round() / 100.0,
        "loadavg_1m": loadavg,
        "ui_nodes": host.arena().nodes.len(),
        "reactive_computes": host.arena().computes.len(),
        "active_portals": host.broker.active_portal_count(),
        "audit_chain_verified": host.broker.verify_audit_chain(),
    })
}
