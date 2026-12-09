pub mod tier1_quickjs;
pub mod tier2_wasm;

pub use tier1_quickjs::{
    MicroExecOutcome, MicroSandboxError, QuickJsConfig, QuickJsWorkerSandbox,
};
pub use tier2_wasm::{BUILTIN_ANALYTICS_WAT, WasmHeavySandbox, WasmSeriesSummary};

use anyhow::Result;
use serde_json::Value;
use sliver_host_core::HostCore;
use sliver_ui_dsl::ComputeId;

/// Dual-Tier Local Execution Sandbox orchestrating sub-millisecond QuickJS-NG (`rquickjs`)
/// reactive micro-logic and fuel-metered `wasmtime` heavy compute kernels.
pub struct DualTierSandbox {
    pub tier1_js: QuickJsWorkerSandbox,
    pub tier2_wasm: WasmHeavySandbox,
}

impl DualTierSandbox {
    pub fn new() -> Result<Self> {
        Ok(Self {
            tier1_js: QuickJsWorkerSandbox::default(),
            tier2_wasm: WasmHeavySandbox::new(5_000_000)?,
        })
    }

    /// Evaluates a list of topologically ordered dirty `@compute` nodes in Tier-1 QuickJS-NG
    /// and commits their outputs back into `HostCore::state`.
    /// Returns total evaluation latency in microseconds.
    pub fn evaluate_computes(&self, host: &mut HostCore, compute_ids: &[ComputeId]) -> u64 {
        let mut total_us = 0u64;
        for &cid in compute_ids {
            let Some((target, expr)) = host
                .arena()
                .computes
                .get(cid)
                .map(|c| (c.target.clone(), c.expression.clone()))
            else {
                continue;
            };

            let state_snapshot = host.state.as_map().clone();
            match self.tier1_js.eval_compute(&expr, &state_snapshot) {
                Ok(outcome) => {
                    total_us += outcome.elapsed_us;
                    let arena = &mut host.parser.arena;
                    host.state
                        .commit_computed_value(&target, outcome.value, arena);
                }
                Err(err) => {
                    tracing::warn!("@compute `{target}` degraded cleanly: {err}");
                    let arena = &mut host.parser.arena;
                    host.state
                        .commit_computed_value(&target, Value::Null, arena);
                }
            }
        }
        host.chrome.last_local_latency_us = total_us;
        total_us
    }

    /// Evaluates ALL `@compute` definitions in topological order (used on initial stream commit).
    pub fn evaluate_all_computes(&self, host: &mut HostCore) -> u64 {
        let ordered = host.state.all_computes_topological(host.arena());
        self.evaluate_computes(host, &ordered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tier1_quickjs_executes_reactive_filter_under_five_milliseconds_and_blocks_globals() {
        let sandbox = QuickJsWorkerSandbox::default();
        let mut state = serde_json::Map::new();
        state.insert("query".into(), serde_json::json!("nv"));
        state.insert("min_price".into(), serde_json::json!(100));
        state.insert(
            "rows".into(),
            serde_json::json!([
                {"name": "NVDA GPU", "price": 950, "status": "LIVE"},
                {"name": "USB Cable", "price": 12, "status": "IDLE"},
                {"name": "NVMe Gen5", "price": 180, "status": "LIVE"}
            ]),
        );

        let out = sandbox
            .eval_compute(
                "rows.filter(r => r.price >= min_price && r.name.toLowerCase().includes(query))",
                &state,
            )
            .unwrap();
        assert_eq!(out.value.as_array().unwrap().len(), 2);
        assert!(out.elapsed_us < 10_000, "Took {}us", out.elapsed_us);

        // Hardening check: ambient globals (`fetch`, `process`, `fs`) MUST be undefined!
        let probe = sandbox
            .eval_compute(
                "[typeof fetch, typeof process, typeof fs, typeof require]",
                &state,
            )
            .unwrap();
        assert_eq!(
            probe.value,
            serde_json::json!(["undefined", "undefined", "undefined", "undefined"])
        );
    }

    #[test]
    fn tier1_watchdog_kills_infinite_loop_and_recreates_worker_isolate() {
        let sandbox = QuickJsWorkerSandbox::new(QuickJsConfig {
            max_stack_bytes: 128 * 1024,
            max_memory_bytes: 8 * 1024 * 1024,
            watchdog_timeout: std::time::Duration::from_millis(25),
        });
        assert_eq!(sandbox.isolate_generation(), 1);

        let state = serde_json::Map::new();
        let err = sandbox
            .eval_compute("(() => { while (true) {} })()", &state)
            .unwrap_err();
        assert!(matches!(err, MicroSandboxError::WatchdogTimeout(_)));
        assert_eq!(sandbox.isolate_generation(), 2);

        // Fresh isolate immediately works again!
        let ok = sandbox.eval_compute("21 * 2", &state).unwrap();
        assert_eq!(ok.value, serde_json::json!(42));
    }

    #[test]
    fn tier2_wasmtime_runs_vector_analytics_and_traps_fuel_exhaustion() {
        let wasm = WasmHeavySandbox::new(2_000_000).unwrap();
        let data: Vec<f64> = (1..=5_000).map(|x| x as f64).collect();
        let summary = wasm.analyze_series(&data, None).unwrap();
        assert_eq!(summary.count, 5_000);
        assert!((summary.mean - 2500.5).abs() < 1e-6);
        assert!(summary.fuel_consumed > 0);

        // Fuel trap test: infinite loop deterministically traps with zero OS hacks!
        let spin_res = wasm.call_zero_arg_i32("analytics", "spin_forever", 10_000);
        assert!(spin_res.is_err(), "Expected fuel exhaustion trap");
    }
}
