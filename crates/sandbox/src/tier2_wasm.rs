use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Instant;
use wasmtime::{Config, Engine, Linker, Module, Store};

/// Built-in WAT heavy-compute analytics kernel compiled into native machine code by Wasmtime.
/// Exposes deterministic linear-memory vector aggregations (`sum_f64`, `sum_sq_dev_f64`, `spin_forever`).
pub const BUILTIN_ANALYTICS_WAT: &str = r#"
(module
  (memory (export "memory") 4 16)

  ;; Computes sum of `len` f64 values stored at byte offset `ptr`
  (func (export "sum_f64") (param $ptr i32) (param $len i32) (result f64)
    (local $i i32)
    (local $acc f64)
    (local.set $acc (f64.const 0.0))
    (local.set $i (i32.const 0))
    (block $done
      (loop $loop
        (br_if $done (i32.ge_u (local.get $i) (local.get $len)))
        (local.set $acc
          (f64.add
            (local.get $acc)
            (f64.load (i32.add (local.get $ptr) (i32.mul (local.get $i) (i32.const 8))))
          )
        )
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $loop)
      )
    )
    (local.get $acc)
  )

  ;; Computes sample variance * len (sum of squared deviations from `mean`) for `len` f64s at `ptr`
  (func (export "sum_sq_dev_f64") (param $ptr i32) (param $len i32) (param $mean f64) (result f64)
    (local $i i32)
    (local $diff f64)
    (local $acc f64)
    (local.set $acc (f64.const 0.0))
    (local.set $i (i32.const 0))
    (block $done
      (loop $loop
        (br_if $done (i32.ge_u (local.get $i) (local.get $len)))
        (local.set $diff
          (f64.sub
            (f64.load (i32.add (local.get $ptr) (i32.mul (local.get $i) (i32.const 8))))
            (local.get $mean)
          )
        )
        (local.set $acc (f64.add (local.get $acc) (f64.mul (local.get $diff) (local.get $diff))))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $loop)
      )
    )
    (local.get $acc)
  )

  ;; Pathological infinite loop used to prove deterministic Wasmtime fuel metering traps cleanly
  (func (export "spin_forever") (result i32)
    (loop $forever
      (br $forever)
    )
    (i32.const 0)
  )
)
"#;

/// Summary statistics produced by the Tier-2 Wasmtime heavy analytics sandbox.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WasmSeriesSummary {
    pub count: usize,
    pub sum: f64,
    pub mean: f64,
    pub std_dev: f64,
    pub min: f64,
    pub max: f64,
    pub fuel_consumed: u64,
    pub elapsed_us: u64,
}

/// Tier-2 Persistent & Heavy Compute Sandbox backed by `wasmtime` v51 with deterministic fuel metering.
pub struct WasmHeavySandbox {
    engine: Engine,
    modules: BTreeMap<String, Module>,
    default_fuel_budget: u64,
}

impl WasmHeavySandbox {
    pub fn new(default_fuel_budget: u64) -> Result<Self> {
        let mut config = Config::new();
        config.consume_fuel(true);
        let engine = Engine::new(&config)
            .map_err(|e| anyhow!("Failed to initialize fuel-metered Wasmtime engine: {e}"))?;

        let mut sandbox = Self {
            engine,
            modules: BTreeMap::new(),
            default_fuel_budget,
        };
        sandbox.register_wat_module("analytics", BUILTIN_ANALYTICS_WAT)?;
        Ok(sandbox)
    }

    /// Compiles and caches a `.wat` or `.wasm` guest module with zero ambient host imports.
    pub fn register_wat_module(
        &mut self,
        name: impl Into<String>,
        wat_or_wasm: impl AsRef<[u8]>,
    ) -> Result<()> {
        let module = Module::new(&self.engine, wat_or_wasm.as_ref())
            .map_err(|e| anyhow!("Failed to compile Wasm module: {e}"))?;
        self.modules.insert(name.into(), module);
        Ok(())
    }

    /// Serializes a compiled module to precompiled `.cwasm` AOT bytes for sub-millisecond cold reloads.
    pub fn precompile_aot(&self, module_name: &str) -> Result<Vec<u8>> {
        let module = self
            .modules
            .get(module_name)
            .with_context(|| format!("Unknown Wasm module `{module_name}`"))?;
        module.serialize().map_err(|e| anyhow!("{e}"))
    }

    /// Loads a precompiled `.cwasm` AOT module without invoking JIT compilation at boot.
    ///
    /// # Safety
    /// Caller must supply bytes produced by `WasmHeavySandbox::precompile_aot` on the same host target.
    pub unsafe fn load_precompiled_aot(
        &mut self,
        name: impl Into<String>,
        cwasm_bytes: &[u8],
    ) -> Result<()> {
        let module =
            unsafe { Module::deserialize(&self.engine, cwasm_bytes).map_err(|e| anyhow!("{e}"))? };
        self.modules.insert(name.into(), module);
        Ok(())
    }

    /// Runs high-speed columnar statistics over tens of thousands of `f64` samples inside Wasm linear memory
    /// with strict instruction fuel accounting.
    pub fn analyze_series(
        &self,
        samples: &[f64],
        fuel_budget: Option<u64>,
    ) -> Result<WasmSeriesSummary> {
        let t0 = Instant::now();
        let module = self
            .modules
            .get("analytics")
            .context("Built-in analytics Wasm module missing")?;

        let budget = fuel_budget.unwrap_or(self.default_fuel_budget);
        let mut store = Store::new(&self.engine, ());
        store.set_fuel(budget).map_err(|e| anyhow!("{e}"))?;

        // Zero ambient WASI/host imports linked: pure linear memory isolation!
        let linker = Linker::new(&self.engine);
        let instance = linker
            .instantiate(&mut store, module)
            .map_err(|e| anyhow!("{e}"))?;
        let memory = instance
            .get_memory(&mut store, "memory")
            .context("Wasm module missing exported `memory`")?;

        let byte_len = samples.len() * 8;
        let current_bytes = memory.data_size(&store);
        if byte_len + 64 > current_bytes {
            let needed_pages = ((byte_len + 64 - current_bytes) / 65536) as u64 + 1;
            memory
                .grow(&mut store, needed_pages)
                .map_err(|e| anyhow!("{e}"))?;
        }

        let offset: usize = 64;
        for (idx, &val) in samples.iter().enumerate() {
            memory
                .write(&mut store, offset + idx * 8, &val.to_le_bytes())
                .map_err(|e| anyhow!("{e}"))?;
        }

        let sum_fn = instance
            .get_typed_func::<(i32, i32), f64>(&mut store, "sum_f64")
            .map_err(|e| anyhow!("{e}"))?;
        let sq_fn = instance
            .get_typed_func::<(i32, i32, f64), f64>(&mut store, "sum_sq_dev_f64")
            .map_err(|e| anyhow!("{e}"))?;

        let len_i32 = samples.len() as i32;
        let sum = sum_fn
            .call(&mut store, (offset as i32, len_i32))
            .map_err(|e| anyhow!("{e}"))?;
        let mean = if samples.is_empty() {
            0.0
        } else {
            sum / samples.len() as f64
        };
        let sum_sq = sq_fn
            .call(&mut store, (offset as i32, len_i32, mean))
            .map_err(|e| anyhow!("{e}"))?;
        let std_dev = if samples.len() > 1 {
            (sum_sq / (samples.len() - 1) as f64).sqrt()
        } else {
            0.0
        };

        let mut min = f64::INFINITY;
        let mut max = f64::NEG_INFINITY;
        for &v in samples {
            min = min.min(v);
            max = max.max(v);
        }
        if samples.is_empty() {
            min = 0.0;
            max = 0.0;
        }

        let remaining = store.get_fuel().unwrap_or(0);
        let fuel_consumed = budget.saturating_sub(remaining);

        Ok(WasmSeriesSummary {
            count: samples.len(),
            sum,
            mean,
            std_dev,
            min,
            max,
            fuel_consumed,
            elapsed_us: t0.elapsed().as_micros() as u64,
        })
    }

    /// Invokes a named `() -> i32` function inside any registered Wasm module under an explicit fuel ceiling.
    pub fn call_zero_arg_i32(
        &self,
        module_name: &str,
        func_name: &str,
        fuel_budget: u64,
    ) -> Result<(i32, u64)> {
        let Some(module) = self.modules.get(module_name) else {
            bail!("Unknown Wasm module `{module_name}`");
        };
        let mut store = Store::new(&self.engine, ());
        store.set_fuel(fuel_budget).map_err(|e| anyhow!("{e}"))?;
        let linker = Linker::new(&self.engine);
        let instance = linker
            .instantiate(&mut store, module)
            .map_err(|e| anyhow!("{e}"))?;
        let func = instance
            .get_typed_func::<(), i32>(&mut store, func_name)
            .map_err(|e| anyhow!("{e}"))?;
        let out = func.call(&mut store, ()).map_err(|e| anyhow!("{e}"))?;
        let remaining = store.get_fuel().unwrap_or(0);
        Ok((out, fuel_budget.saturating_sub(remaining)))
    }
}
