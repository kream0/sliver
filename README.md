# SLIVER — Native GPU Generative AI-OS Runtime

**SLIVER** (*Sub-Millisecond Line-Streamed Vector Execution Runtime*) compiles streamed declarative UI statements (**OpenUI Lang** / **A2UI v1.0** convergence dialect) straight into arena-allocated memory structures (`SlotMap`), dirty-subtree Flexbox/CSS Grid layout (`Taffy`), and native GPU draw calls (`wgpu` over **Vulkan 1.4**, **DirectX 12**, **Metal**, and **Linux DRM/KMS**) — eliminating Chromium, WebView2, V8, and the HTML DOM completely.

---

## 1. Architecture & 5-Stage Execution Pipeline

```text
User Input / Shortcut ──► [1. Local EventBus & HostCore] ──► < 1 ms (0 API calls)
                                │                             ├─ Tier-1 QuickJS-NG Worker Isolate
                                │ (New Synthesis / Evolution) └─ Tier-2 Wasmtime Fuel-Metered Kernel
                                ▼
                    [2. Warm HTTP/2 AI Bridge] (genai + Immutable KV-Cached Prefix + 2-Tier Router)
                                │  Line-oriented OpenUI Lang stream (~68% fewer tokens than JSON)
                                ▼
                    [3. Self-Healing Streaming Parser] (O(1) forward-ref SlotMap placeholders + Topological @compute DAG)
                                │
                                ▼
                    [4. Native GPU Vector & Glyph Pass] (Taffy Dirty-Subtree + WGSL SDF/Vector/Atlas + AccessKit A11y)
                                │  Hardware Scissor Pass 1: Guest UI  |  Pass 2: Non-Spoofable Host Chrome
                                ▼
                    [5. Zero-Trust Capability Broker] (3-Tier Gate + HMAC Portal Handles + OS Keyring + MCP Hub)
```

### Performance Budget & Design Invariants

| Metric | Target Budget | SLIVER Mechanism |
| --- | --- | --- |
| **Cold Start** | `< 150 ms` | Single LTO-stripped Rust binary, zero Electron/V8/JVM bootstrap |
| **Idle Memory (RSS)** | `25–45 MB` | Generational `SlotMap` UI arena + `wgpu` surface + `1024×1024` R8 glyph atlas |
| **Frame Pacing** | `120 FPS (< 8.33 ms)` | Instanced WGSL SDF/Vector/Glyph Uber-Shader + dirty-subtree `Taffy` invalidation + `O(visible)` `VirtualTable` |
| **First Visual Feedback** | `250–500 ms` | Shared warm HTTP/2 pool + SHA-256 immutable KV-cached catalog prefix + `\n` line commits |
| **Local Interaction Latency** | `< 1 ms (0 API calls)` | Topological `@compute` Dirty-DAG + persistent worker-isolated QuickJS-NG (`rquickjs` v0.15) |
| **App Reopen Latency** | `< 1 ms (0 API calls)` | Embedded SQLite WAL local workspace snapshotting (*"Compile Once, Run Forever"*) |

---

## 2. Monorepo Crate Layout

| Crate | Layer | Responsibilities |
| --- | --- | --- |
| `crates/ui-dsl` (`sliver-ui-dsl`) | Layer 2 | Zero-copy line lexer, fault-tolerant streaming parser, forward-reference placeholder resolution, fuzzy alias autofix, strict 30-primitive catalog, A2UI v1.0 manifest, BPE token analyzer |
| `crates/host-core` (`sliver-host-core`) | Layer 1 & 5 | Reactive JSON-Pointer state store (`$var` & `/rfc6901/ptr`), topological `@compute` Dirty-DAG, `<50 µs` Undo/Redo ring, 3-Tier Zero-Trust Capability Broker, HMAC portal handles, SHA-256 hash-chained audit ledger, OS Keychain `HostSecretVault`, SQLite WAL snapshots |
| `crates/sandbox` (`sliver-sandbox`) | Layer 3 | **Tier 1:** Worker-thread-isolated QuickJS-NG (`rquickjs` v0.15) with mandatory `set_max_stack_size`, heap limit, watchdog isolate recreation, and zero ambient globals. **Tier 2:** Fuel-metered `wasmtime` v51 native engine + AOT `.cwasm` serialization |
| `crates/renderer` (`sliver-renderer`) | Layer 1 | `SurfaceHost` trait, `Taffy` v0.16 Flexbox/Grid dirty-subtree layout, `ab_glyph` dynamic `1024×1024` GPU glyph atlas (`Inter` + `JetBrains Mono` + bare-metal fallback), WGSL instanced SDF/Vector/Glyph shader, hardware-scissor Trusted Host Chrome overlay, `AccessKit` v0.25 tree |
| `crates/ai-bridge` (`sliver-ai-bridge`) | Layer 4 | Shared HTTP/2 `reqwest` + `rustls` pool, `genai` v0.7 multi-provider streaming (Gemini, Anthropic `CacheControl::Ephemeral1h`, OpenAI, Groq, DeepSeek, xAI, Ollama), `<20 µs` 2-Tier Model Router, embedded MCP JSON-RPC 2.0 client (`stdio` + Streamable HTTP + Built-in System Telemetry) |
| `crates/os-shell` (`sliver-os-shell`) | OS Shell | `sliver` binary: Linux DRM/KMS + `libinput` / `cage`, Desktop/Kiosk `winit` v0.30 swapchain, Headless Vulkan appliance, hardware benchmark runner, PNG frame exporter, and live Axum GPU Studio server |

---

## 3. OpenUI Lang + A2UI v1.0 Dialect

```text
@meta { title: "Quant Execution Desk", capabilities: ["mcp.telemetry_read"] }
@state { query: "", min_price: 50, rows: [{ ticker: "NVDA", price: 142.8, status: "LIVE" }] }

root = Split(0.28, [sidebar, main])
sidebar = Card("Filter", [Input($query, "Search..."), Slider($min_price, 0, 500, label: "Min Price")])
main = VirtualTable($filtered_rows, ["ticker", "price", "status"])

@compute filtered_rows = rows.filter(r => r.price >= min_price && r.ticker.toLowerCase().includes(query.toLowerCase()))
@action reset() = query = ""; min_price = 0
```

### Strict 30-Primitive Native GPU Catalog

- **Layout & Surfaces (6):** `Stack`, `Grid`, `Split`, `Tabs`, `Scroll`, `Card`
- **Typography & Structure (5):** `Title`, `Text`, `Badge`, `Divider`, `Spacer`
- **Zero-Latency Controls (6):** `Button`, `Input`, `Slider`, `Toggle`, `Select`, `Checkbox`
- **Telemetry & Vector Data (6):** `Progress`, `Stat`, `VirtualTable`, `Chart`, `Sparkline`, `Canvas2D`
- **Rich Content & Navigation (7):** `Markdown`, `CodeView`, `CommandBar`, `List`, `Tree`, `Avatar`, `MediaView`

---

## 4. Quickstart & CLI Commands

```bash
# 1. Run full unit + integration test suite across all 6 crates
cargo test --workspace

# 2. Build LTO-stripped native release binary
cargo build --release -p sliver-os-shell

# 3. Run live hardware & sandbox benchmark suite (Vulkan wgpu + QuickJS-NG + Wasmtime + SQLite WAL)
./target/release/sliver bench

# 4. Render 1920x1080 native Vulkan GPU workspaces directly to PNG
./target/release/sliver render quant --out renders/quant_desk.png
./target/release/sliver render security --trigger-gate --out renders/zero_trust_modal.png
./target/release/sliver render ai-os --out renders/ai_os_inspector.png

# 5. Stream an intent through the 2-Tier Model Router & persist to local SQLite
./target/release/sliver stream "architect a multi-panel security incident triage workspace"

# 6. Launch Live HTTP + Vulkan GPU Studio API
./target/release/sliver studio --port 7878
```

---

## 5. Three OS Appliance Deployment Modes

- **Linux Bare-Metal DRM/KMS (`deploy/linux-kms/`):** `buildroot-sliver.defconfig` + `init-sliver-kms.sh` boots a `<45 MB` SquashFS appliance straight into `sliver boot --drm` (or single-app `cage` Wayland kiosk) with zero X11 overhead.
- **Windows Shell Appliance (`deploy/windows-shell/Install-SliverShell.ps1`):** Configures Windows Shell Launcher v2 (`WESL_UserSetting`) to launch `sliver.exe boot --kiosk` on Win32 + DirectX 12 in place of `explorer.exe`.
- **macOS Metal Kiosk (`deploy/macos-kiosk/Info.plist`):** Bundles `sliver` with `LSUIPresentationMode = 4` borderless Metal fullscreen presentation atop Apple's signed `WindowServer`.
