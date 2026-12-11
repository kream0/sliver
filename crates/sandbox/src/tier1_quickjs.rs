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
        params_json: String,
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
        self.eval_action_with_params(script, state_map, args, &[])
    }

    /// Runs an `@action` script. Each name in `params` is bound for the script: a single parameter
    /// receives `args` itself (or `args[name]` when `args` is an object with that key), several
    /// parameters receive `args[name]`.
    pub fn eval_action_with_params(
        &self,
        script: &str,
        state_map: &Map<String, Value>,
        args: &Value,
        params: &[String],
    ) -> Result<MicroExecOutcome, MicroSandboxError> {
        let t0 = Instant::now();
        let params_json = serde_json::to_string(params)
            .map_err(|e| MicroSandboxError::SerializationError(e.to_string()))?;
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
                params_json,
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

            // QuickJS has no `Intl`: models format with `toLocaleString(undefined, {...})`,
            // `Intl.NumberFormat` and `toLocaleTimeString([], {...})` all the time. This covers
            // the options they use (fraction digits, grouping, percent, currency, date parts).
            if (typeof Intl === "undefined") {
                const pad2 = (n) => String(n).padStart(2, "0");
                const SYM = { USD: "$", EUR: "€", GBP: "£", JPY: "¥", CNY: "¥", INR: "₹", CHF: "CHF ", CAD: "CA$", AUD: "A$" };
                const fmtNumber = (n, o) => {
                    o = o || {};
                    if (typeof n !== "number" || !isFinite(n)) return String(n);
                    const style = o.style || "decimal";
                    const v = style === "percent" ? n * 100 : n;
                    let minF = o.minimumFractionDigits, maxF = o.maximumFractionDigits;
                    if (style === "currency") {
                        if (minF === undefined) minF = maxF === undefined ? 2 : Math.min(2, maxF);
                        if (maxF === undefined) maxF = Math.max(2, minF);
                    }
                    if (minF === undefined) minF = 0;
                    if (maxF === undefined) maxF = Math.max(minF, style === "percent" ? 0 : 3);
                    if (maxF < minF) maxF = minF;
                    let s;
                    if (o.maximumSignificantDigits) {
                        s = String(Number(Math.abs(v).toPrecision(o.maximumSignificantDigits)));
                    } else {
                        s = Math.abs(v).toFixed(Math.min(maxF, 20));
                        if (s.indexOf(".") >= 0) {
                            let [i, f] = s.split(".");
                            f = f.replace(/0+$/, "");
                            while (f.length < minF) f += "0";
                            s = f.length ? i + "." + f : i;
                        }
                    }
                    let [ip, fp] = s.split(".");
                    if (o.useGrouping !== false) ip = ip.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
                    let out = fp !== undefined ? ip + "." + fp : ip;
                    if (style === "currency") {
                        const code = String(o.currency || "").toUpperCase();
                        out = (code in SYM ? SYM[code] : code + " ") + out;
                    }
                    if (style === "percent") out += "%";
                    if (o.style === "unit" && o.unit) out += " " + o.unit;
                    return (v < 0 && Number(s) !== 0 ? "-" : "") + out;
                };
                const DAYS = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
                const MONTHS = ["January", "February", "March", "April", "May", "June", "July",
                    "August", "September", "October", "November", "December"];
                const timePart = (d, o) => {
                    const h12 = o.hour12 === true || o.hourCycle === "h12";
                    const withSec = o.second !== undefined || (o.hour === undefined && o.minute === undefined);
                    let h = d.getHours();
                    const suffix = h12 ? (h < 12 ? " AM" : " PM") : "";
                    if (h12) h = h % 12 || 12;
                    const hh = o.hour === "numeric" || h12 ? String(h) : pad2(h);
                    if (o.hour !== undefined && o.minute === undefined) return hh + suffix;
                    return hh + ":" + pad2(d.getMinutes()) + (withSec ? ":" + pad2(d.getSeconds()) : "") + suffix;
                };
                const datePart = (d, o) => {
                    const hasParts = o.weekday || o.year || o.month || o.day;
                    if (!hasParts) return d.getFullYear() + "-" + pad2(d.getMonth() + 1) + "-" + pad2(d.getDate());
                    const name = (list, i, style) => style === "long" ? list[i] : style === "narrow" ? list[i][0] : list[i].slice(0, 3);
                    const out = [];
                    if (o.weekday) out.push(name(DAYS, d.getDay(), o.weekday));
                    let md = "";
                    if (o.month === "numeric" || o.month === "2-digit") {
                        md = [o.day ? (o.day === "2-digit" ? pad2(d.getDate()) : d.getDate()) : null,
                              o.month === "2-digit" ? pad2(d.getMonth() + 1) : d.getMonth() + 1,
                              o.year ? (o.year === "2-digit" ? String(d.getFullYear()).slice(2) : d.getFullYear()) : null]
                            .filter((x) => x !== null).join("/");
                        out.push(md);
                        return out.join(", ");
                    }
                    if (o.month) md = name(MONTHS, d.getMonth(), o.month);
                    if (o.day) md = (md ? md + " " : "") + (o.day === "2-digit" ? pad2(d.getDate()) : d.getDate());
                    const year = o.year ? (o.year === "2-digit" ? String(d.getFullYear()).slice(2) : String(d.getFullYear())) : "";
                    // "February 2026", but "Feb 2, 2026".
                    if (md && year && !o.day) md = md + " " + year;
                    else if (year) out.push(md, year), md = "";
                    if (md) out.push(md);
                    return out.filter(Boolean).join(", ");
                };
                const hasTime = (o) => o.hour !== undefined || o.minute !== undefined || o.second !== undefined;
                const hasDate = (o) => !!(o.weekday || o.year || o.month || o.day);
                const fmtDate = (d, o, kind) => {
                    o = o || {};
                    if (!(d instanceof Date) || isNaN(d.getTime())) return "Invalid Date";
                    if (o.timeStyle || o.dateStyle) {
                        const t = o.timeStyle ? timePart(d, o.timeStyle === "short" ? { hour: "2-digit", minute: "2-digit" } : {}) : "";
                        const ds = o.dateStyle === "short" ? { month: "numeric", day: "numeric", year: "2-digit" }
                            : o.dateStyle === "medium" ? { month: "short", day: "numeric", year: "numeric" }
                            : o.dateStyle ? { weekday: "long", month: "long", day: "numeric", year: "numeric" } : null;
                        return [ds ? datePart(d, ds) : "", t].filter(Boolean).join(", ");
                    }
                    if (kind === "time") return timePart(d, o);
                    if (kind === "date") return datePart(d, o);
                    if (kind === "auto" && !hasTime(o) && !hasDate(o)) return datePart(d, o);
                    if (hasTime(o) && !hasDate(o)) return timePart(d, o);
                    if (hasDate(o) && !hasTime(o)) return datePart(d, o);
                    return datePart(d, o) + ", " + timePart(d, o);
                };
                Number.prototype.toLocaleString = function (_l, o) { return fmtNumber(Number(this), o); };
                Date.prototype.toLocaleString = function (_l, o) { return fmtDate(this, o, "both"); };
                Date.prototype.toLocaleDateString = function (_l, o) { return fmtDate(this, o, "date"); };
                Date.prototype.toLocaleTimeString = function (_l, o) { return fmtDate(this, o, "time"); };
                globalThis.Intl = {
                    NumberFormat: function (_l, o) {
                        return { format: (n) => fmtNumber(Number(n), o), resolvedOptions: () => Object.assign({ locale: "en-US" }, o) };
                    },
                    DateTimeFormat: function (_l, o) {
                        return {
                            format: (d) => fmtDate(d === undefined ? new Date() : new Date(d), o, "auto"),
                            resolvedOptions: () => Object.assign({ locale: "en-US", timeZone: "local" }, o),
                        };
                    },
                };
            }

            // The state is JSON: a Date a compute returns comes back as an ISO string, and models
            // then call `r.date.getFullYear()` on it. A date string answers the Date getters.
            for (const m of ["getFullYear", "getMonth", "getDate", "getDay", "getHours", "getMinutes",
                    "getSeconds", "getMilliseconds", "getTime", "getTimezoneOffset", "getUTCFullYear",
                    "getUTCMonth", "getUTCDate", "getUTCDay", "getUTCHours", "getUTCMinutes",
                    "toISOString", "toDateString", "toTimeString", "toLocaleDateString", "toLocaleTimeString"]) {
                if (!(m in String.prototype)) {
                    Object.defineProperty(String.prototype, m, {
                        value: function (...a) { return Date.prototype[m].apply(new Date(String(this)), a); },
                        writable: true,
                        configurable: true,
                    });
                }
            }

            // Models write state keys as `tasks` or as `$tasks`: bind both. A key that is not a JS
            // identifier would make `new Function` throw for every compute, so it is left out.
            const __sliverIdent = /^[A-Za-z_][A-Za-z0-9_]*$/;
            const __sliverReserved = new Set([
                "break", "case", "catch", "class", "const", "continue", "debugger", "default",
                "delete", "do", "else", "enum", "export", "extends", "false", "finally", "for",
                "function", "if", "implements", "import", "in", "instanceof", "interface", "let",
                "new", "null", "package", "private", "protected", "public", "return", "static",
                "super", "switch", "this", "throw", "true", "try", "typeof", "var", "void",
                "while", "with", "yield", "eval", "arguments", "await"
            ]);

            globalThis.__sliverEvalCompute = function(stateJson, exprSrc) {
                const state = JSON.parse(stateJson);
                const keys = Object.keys(state).filter(k => __sliverIdent.test(k));
                const names = [];
                const vals = [];
                for (const k of keys) {
                    if (!__sliverReserved.has(k)) { names.push(k); vals.push(state[k]); }
                    names.push("$" + k);
                    vals.push(state[k]);
                }
                const fn = new Function(...names, `"use strict"; return (${exprSrc});`);
                const out = fn(...vals);
                return out === undefined ? "null" : JSON.stringify(out);
            };

            globalThis.__sliverEvalAction = function(stateJson, argsJson, scriptSrc, paramsJson) {
                const state = JSON.parse(stateJson);
                const event = JSON.parse(argsJson);
                const params = (paramsJson ? JSON.parse(paramsJson) : [])
                    .filter(p => __sliverIdent.test(p) && !__sliverReserved.has(p));
                const isRecord = event !== null && typeof event === "object" && !Array.isArray(event);
                const paramVals = params.length === 1
                    ? [isRecord && params[0] in event ? event[params[0]] : event]
                    : params.map(p => (isRecord ? event[p] : undefined));
                // `$selected = x` and `selected = x` both write the state key `selected`.
                const key = (prop) =>
                    typeof prop === "string" && prop.length > 1 && prop[0] === "$" ? prop.slice(1) : prop;
                const proxy = new Proxy(state, {
                    has(target, prop) {
                        if (prop === "event") return true;
                        if (params.includes(prop)) return false;
                        return key(prop) in target || !(prop in globalThis);
                    },
                    get(target, prop) {
                        if (prop === Symbol.unscopables) return undefined;
                        if (prop === "event") return event;
                        const k = key(prop);
                        if (k in target) return target[k];
                        return globalThis[prop];
                    },
                    set(target, prop, value) {
                        target[key(prop)] = value;
                        return true;
                    }
                });
                const runner = new Function("scope", ...params, `with (scope) { ${scriptSrc} }`);
                runner(proxy, ...paramVals);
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
                params_json,
                reply,
            } => {
                let res = ctx.with(|ctx| -> Result<String, String> {
                    let func: Function = ctx
                        .globals()
                        .get("__sliverEvalAction")
                        .map_err(|e| format!("{e}"))?;
                    func.call((state_json, args_json, script, params_json))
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
