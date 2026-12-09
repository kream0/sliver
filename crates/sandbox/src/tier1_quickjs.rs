use crossbeam_channel::{Receiver, Sender, bounded};
use parking_lot::Mutex;
use rquickjs::{Context, Function, Runtime};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use thiserror::Error;

/// Configuration for the Tier-1 Hardened QuickJS-NG (`rquickjs` v0.15) Micro-Logic Sandbox.
#[derive(Debug, Clone)]
pub struct QuickJsConfig {
    /// Mandatory stack cap (`Runtime::set_max_stack_size`) to prevent stack-overflow traps.
    pub max_stack_bytes: usize,
    /// Hard JS heap allocation cap per worker isolate.
    pub max_memory_bytes: usize,
    /// Hard host-side watchdog timeout; exceeding it trips interrupt + recreates the worker isolate.
    pub watchdog_timeout: Duration,
}

impl Default for QuickJsConfig {
    fn default() -> Self {
        Self {
            max_stack_bytes: 256 * 1024,       // 256 KiB stack cap
            max_memory_bytes: 16 * 1024 * 1024, // 16 MiB heap cap
            watchdog_timeout: Duration::from_millis(35),
        }
    }
}

#[derive(Debug, Error, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MicroSandboxError {
    #[error("QuickJS runtime initialization failed: {0}")]
    InitError(String),
    #[error("JavaScript evaluation error: {0}")]
    EvalError(String),
    #[error("Watchdog timeout ({0} ms) exceeded; worker isolate dropped and recreated")]
    WatchdogTimeout(u64),
    #[error("Result serialization error: {0}")]
    SerializationError(String),
}

/// Telemetry returned for every Tier-1 local `@compute` or `@action` execution.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MicroExecOutcome {
    pub value: Value,
    pub mutated_state: Option<Map<String, Value>>,
    pub elapsed_us: u64,
    pub isolate_generation: u64,
}

enum WorkerRequest {
    EvalCompute {
        expression: String,
        state_json: String,
        reply: Sender<Result<String, String>>,
    },
    EvalAction {
        script: String,
        state_json: String,
        args_json: String,
        reply: Sender<Result<String, String>>,
    },
    Shutdown,
}

struct WorkerHandle {
    tx: Sender<WorkerRequest>,
    abort_flag: Arc<AtomicBool>,
    generation: u64,
    _join: Option<JoinHandle<()>>,
}

/// Dedicated worker-isolated QuickJS-NG sandbox (never blocks the 120 FPS UI render thread).
pub struct QuickJsWorkerSandbox {
    config: QuickJsConfig,
    worker: Mutex<WorkerHandle>,
}

impl Default for QuickJsWorkerSandbox {
    fn default() -> Self {
        Self::new(QuickJsConfig::default())
    }
}

impl QuickJsWorkerSandbox {
    pub fn new(config: QuickJsConfig) -> Self {
        let handle = spawn_isolated_worker(&config, 1);
        Self {
            config,
            worker: Mutex::new(handle),
        }
    }

    pub fn isolate_generation(&self) -> u64 {
        self.worker.lock().generation
    }

    /// Evaluates a pure `@compute` expression against a snapshot of `$state` in sub-millisecond time.
    pub fn eval_compute(
        &self,
        expression: &str,
        state_map: &Map<String, Value>,
    ) -> Result<MicroExecOutcome, MicroSandboxError> {
        let t0 = Instant::now();
        let state_json = serde_json::to_string(state_map)
            .map_err(|e| MicroSandboxError::SerializationError(e.to_string()))?;

        let (reply_tx, reply_rx) = bounded(1);
        let (abort_flag, generation) = {
            let guard = self.worker.lock();
            guard.abort_flag.store(false, Ordering::SeqCst);
            let send_res = guard.tx.send(WorkerRequest::EvalCompute {
                expression: expression.to_string(),
                state_json,
                reply: reply_tx,
            });
            if send_res.is_err() {
                drop(guard);
                self.recreate_worker();
                return Err(MicroSandboxError::InitError(
                    "Worker channel closed; recreated".to_string(),
                ));
            }
            (Arc::clone(&guard.abort_flag), guard.generation)
        };

        match reply_rx.recv_timeout(self.config.watchdog_timeout) {
            Ok(Ok(raw_json)) => {
                let value: Value = if raw_json == "undefined" || raw_json.is_empty() {
                    Value::Null
                } else {
                    serde_json::from_str(&raw_json)
                        .map_err(|e| MicroSandboxError::SerializationError(e.to_string()))?
                };
                Ok(MicroExecOutcome {
                    value,
                    mutated_state: None,
                    elapsed_us: t0.elapsed().as_micros() as u64,
                    isolate_generation: generation,
                })
            }
            Ok(Err(js_err)) => Err(MicroSandboxError::EvalError(js_err)),
            Err(_) => {
                // Hardening Rule #3: Trip interrupt atomic AND drop/recreate the worker isolate!
                abort_flag.store(true, Ordering::SeqCst);
                self.recreate_worker();
                Err(MicroSandboxError::WatchdogTimeout(
                    self.config.watchdog_timeout.as_millis() as u64,
                ))
            }
        }
    }

    /// Executes an inline `@action` state-mutation micro-script and returns the updated state delta.
    pub fn eval_action(
        &self,
        script: &str,
        state_map: &Map<String, Value>,
        args: &Value,
    ) -> Result<MicroExecOutcome, MicroSandboxError> {
        let t0 = Instant::now();
        let state_json = serde_json::to_string(state_map)
            .map_err(|e| MicroSandboxError::SerializationError(e.to_string()))?;
        let args_json = serde_json::to_string(args)
            .map_err(|e| MicroSandboxError::SerializationError(e.to_string()))?;

        let (reply_tx, reply_rx) = bounded(1);
        let (abort_flag, generation) = {
            let guard = self.worker.lock();
            guard.abort_flag.store(false, Ordering::SeqCst);
            let _ = guard.tx.send(WorkerRequest::EvalAction {
                script: script.to_string(),
                state_json,
                args_json,
                reply: reply_tx,
            });
            (Arc::clone(&guard.abort_flag), guard.generation)
        };

        match reply_rx.recv_timeout(self.config.watchdog_timeout) {
            Ok(Ok(raw_json)) => {
                let mutated: Map<String, Value> = serde_json::from_str(&raw_json)
                    .map_err(|e| MicroSandboxError::SerializationError(e.to_string()))?;
                Ok(MicroExecOutcome {
                    value: Value::Bool(true),
                    mutated_state: Some(mutated),
                    elapsed_us: t0.elapsed().as_micros() as u64,
                    isolate_generation: generation,
                })
            }
            Ok(Err(js_err)) => Err(MicroSandboxError::EvalError(js_err)),
            Err(_) => {
                abort_flag.store(true, Ordering::SeqCst);
                self.recreate_worker();
                Err(MicroSandboxError::WatchdogTimeout(
                    self.config.watchdog_timeout.as_millis() as u64,
                ))
            }
        }
    }

    fn recreate_worker(&self) {
        let mut guard = self.worker.lock();
        guard.abort_flag.store(true, Ordering::SeqCst);
        let next_gen = guard.generation + 1;
        *guard = spawn_isolated_worker(&self.config, next_gen);
    }
}

impl Drop for QuickJsWorkerSandbox {
    fn drop(&mut self) {
        let guard = self.worker.lock();
        guard.abort_flag.store(true, Ordering::SeqCst);
        let _ = guard.tx.try_send(WorkerRequest::Shutdown);
    }
}

fn spawn_isolated_worker(config: &QuickJsConfig, generation: u64) -> WorkerHandle {
    let (tx, rx) = bounded::<WorkerRequest>(64);
    let abort_flag = Arc::new(AtomicBool::new(false));
    let worker_abort = Arc::clone(&abort_flag);
    let cfg = config.clone();

    let join = thread::Builder::new()
        .name(format!("sliver-qjs-iso-{generation}"))
        .spawn(move || run_qjs_worker_loop(cfg, rx, worker_abort))
        .ok();

    WorkerHandle {
        tx,
        abort_flag,
        generation,
        _join: join,
    }
}

fn run_qjs_worker_loop(
    config: QuickJsConfig,
    rx: Receiver<WorkerRequest>,
    abort_flag: Arc<AtomicBool>,
) {
    let Ok(rt) = Runtime::new() else {
        return;
    };
    // Hardening Rule #2: Explicit stack cap & memory cap
    rt.set_max_stack_size(config.max_stack_bytes);
    rt.set_memory_limit(config.max_memory_bytes);

    let interrupt_flag = Arc::clone(&abort_flag);
    rt.set_interrupt_handler(Some(Box::new(move || {
        interrupt_flag.load(Ordering::Relaxed)
    })));

    let Ok(ctx) = Context::full(&rt) else {
        return;
    };

    // Hardening Rule #4: Zero ambient I/O globals (`fetch`, `fs`, `process`, `require`, etc. stripped) + pre-compile harness
    let init_ok: Result<(), String> = ctx.with(|ctx| {
        ctx.eval::<(), _>(
            r#"
            "use strict";
            for (const forbidden of [
                "fetch", "XMLHttpRequest", "WebSocket", "process", "fs",
                "require", "Deno", "Bun", "Worker", "SharedArrayBuffer"
            ]) {
                try { delete globalThis[forbidden]; } catch (_) {}
                Object.defineProperty(globalThis, forbidden, {
                    value: undefined,
                    writable: false,
                    configurable: false
                });
            }

            globalThis.__sliverEvalCompute = function(stateJson, exprSrc) {
                const state = JSON.parse(stateJson);
                const keys = Object.keys(state);
                const vals = keys.map(k => state[k]);
                const fn = new Function(...keys, `"use strict"; return (${exprSrc});`);
                const out = fn(...vals);
                return out === undefined ? "null" : JSON.stringify(out);
            };

            globalThis.__sliverEvalAction = function(stateJson, argsJson, scriptSrc) {
                const state = JSON.parse(stateJson);
                const event = JSON.parse(argsJson);
                const proxy = new Proxy(state, {
                    has(target, prop) {
                        if (prop === "event") return true;
                        return prop in target || !(prop in globalThis);
                    },
                    get(target, prop) {
                        if (prop === Symbol.unscopables) return undefined;
                        if (prop === "event") return event;
                        if (prop in target) return target[prop];
                        return globalThis[prop];
                    },
                    set(target, prop, value) {
                        target[prop] = value;
                        return true;
                    }
                });
                const runner = new Function("scope", `with (scope) { ${scriptSrc} }`);
                runner(proxy);
                return JSON.stringify(state);
            };
            "#,
        )
        .map_err(|e| format!("{e}"))
    });

    if init_ok.is_err() {
        return;
    }

    while let Ok(req) = rx.recv() {
        match req {
            WorkerRequest::Shutdown => break,
            WorkerRequest::EvalCompute {
                expression,
                state_json,
                reply,
            } => {
                let res = ctx.with(|ctx| -> Result<String, String> {
                    let func: Function = ctx
                        .globals()
                        .get("__sliverEvalCompute")
                        .map_err(|e| format!("{e}"))?;
                    func.call((state_json, expression))
                        .map_err(|e| format_qjs_error(&ctx, e))
                });
                let _ = reply.send(res);
            }
            WorkerRequest::EvalAction {
                script,
                state_json,
                args_json,
                reply,
            } => {
                let res = ctx.with(|ctx| -> Result<String, String> {
                    let func: Function = ctx
                        .globals()
                        .get("__sliverEvalAction")
                        .map_err(|e| format!("{e}"))?;
                    func.call((state_json, args_json, script))
                        .map_err(|e| format_qjs_error(&ctx, e))
                });
                let _ = reply.send(res);
            }
        }
    }
}

fn format_qjs_error(ctx: &rquickjs::Ctx<'_>, err: rquickjs::Error) -> String {
    if matches!(err, rquickjs::Error::Exception) {
        let caught = ctx.catch();
        if let Some(exc) = caught.as_exception() {
            return exc
                .message()
                .unwrap_or_else(|| "JS Exception".to_string());
        }
        format!("{caught:?}")
    } else {
        format!("{err}")
    }
}
