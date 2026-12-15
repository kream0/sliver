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
| `crates/ui-dsl` (`sliver-ui-dsl`) | Layer 2 | Zero-copy line lexer, fault-tolerant streaming parser, forward-reference placeholder resolution, fuzzy alias autofix, 31-primitive catalog, `@shader` GLSL blocks, A2UI v1.0 manifest, BPE token analyzer |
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

### Native GPU Catalog (31 primitives)

- **Layout & Surfaces (6):** `Stack`, `Grid`, `Split`, `Tabs`, `Scroll`, `Card`
- **Typography & Structure (5):** `Title`, `Text`, `Badge`, `Divider`, `Spacer`
- **Zero-Latency Controls (6):** `Button`, `Input`, `Slider`, `Toggle`, `Select`, `Checkbox`
- **Telemetry & Vector Data (7):** `Progress`, `Stat`, `VirtualTable`, `Chart`, `Sparkline`, `Canvas2D`, `Shader`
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
# ... or edit a saved workspace, as Enter does in the window
./target/release/sliver stream --from ~/.sliver/workspaces/3d-car-game.openui "add a speed gauge next to the score"

# 6. Launch Live HTTP + Vulkan GPU Studio API (it listens on all network interfaces)
./target/release/sliver studio --port 7878

# 7. Open the desktop app (see section 5)
./target/release/sliver gui
```

---

## 5. Desktop App (`sliver gui`)

`sliver gui` opens a native window. You describe an interface in the command bar, the AI streams it in OpenUI Lang, and the window runs it locally.

### Install and run

```bash
# Rust stable (edition 2024), then install the binary into ~/.cargo/bin
cargo install --path crates/os-shell --locked --target-dir target

# An AI key in the environment (or in the OS keychain, service `dev.sliver.runtime`).
# Order: OPENROUTER_API_KEY (meta/muse-ember-1.1:free), DEEPSEEK_API_KEY (deepseek-flash),
# GEMINI_API_KEY, ANTHROPIC_API_KEY, OPENAI_API_KEY, GROQ_API_KEY, XAI_API_KEY, then OLLAMA_HOST.
# Without a key, a local offline generator answers. `sliver` does not read `.env` itself:
set -a; source .env; set +a

sliver gui                                  # empty workspace, the command bar has the focus
sliver gui --prompt "3d cube I can rotate"  # open the window and stream this intent into it
sliver gui workspace.openui                 # open a saved workspace (or a preset: quant, security, ai-os)
sliver gui ~/.sliver/history/<session>.json # reopen a session with its versions
```

### Keys

| Key | Action |
| --- | --- |
| `Enter` | Change the workspace on screen with the prompt in the bar |
| `Cmd+Enter` | Start a new workspace from the prompt |
| `Cmd+K` | Focus the command bar |
| `Esc` | Leave the field; during build rounds, no new round after the one running |
| `Cmd+Y` | Show or hide the history column |
| `Cmd+[` / `Cmd+]` (or `Cmd+Option+←` / `→`) | Show the previous or next version |
| Wheel, `Page Up` / `Page Down`, `Home` / `End` | Scroll a workspace taller than the window. A canvas that zooms with the wheel takes it after a click inside it, until the pointer leaves it; a pinch always goes to the canvas |
| `Cmd+Z` / `Cmd+Shift+Z` | Undo or redo a change of the workspace state (in a text field: undo the typing) |
| `Cmd+S` | Save the workspace to `~/.sliver/workspaces/` |

Text fields (the command bar, the setup panel and the workspace inputs) edit like macOS fields: click to place the caret, drag or `Shift`+arrows to select, double-click for a word, triple-click for all, `Cmd+A`, `Cmd+C`, `Cmd+X`, `Cmd+V`, `Option`+arrows by word, `Cmd`+arrows to the start or the end, `Option`/`Cmd`+`Backspace` to delete a word or up to the start, `Cmd+Z` / `Cmd+Shift+Z` inside the field. A secret field never copies its value.

Every control answers the pointer, the host's own and the generated ones alike: it lightens under the pointer and darkens while the button is down, and the cursor says what a click does (a hand, a text caret, a grab hand over a shader or a canvas). A control with `disabled: $key` fades, shows a not-allowed cursor and ignores clicks; the playtest and `sliver check` do not click it either. A button whose work takes time (Retry, Fix with AI) shows a moving bar until it ends.

**Providers and fallback:** each request goes to the first configured provider. When it fails before its first line (HTTP error, rate limit, empty answer, 60 s without data), the next configured provider gets the same request, and a toast says so. When every provider fails, a red toast shows each error, and the prompt stays in the bar: `Enter` sends it again.

**Game keys:** when the workspace reads `$keys`, the keys held down outside a text field go to it: `$keys.ArrowLeft`, `$keys.ArrowRight`, `$keys.ArrowUp`, `$keys.ArrowDown`, `$keys.Space`, `$keys.Enter`, `$keys.Shift` and the letters in lower case (`$keys.w`). A key is `true` while it is held. Keys pressed with `Cmd` stay shortcuts. The window clears `$keys` when it loses the focus.

A chip at the left of the bar shows what `Enter` does: `Edit · <title> · v3`, or `New workspace` while `Cmd` is held.

### Prompts, versions and history

- **Context of an edit:** the model gets the current workspace, with one statement per name (`sliver fold` prints it), a description of the screen, and the new request. It does not get the earlier prompts or the earlier versions. The model answers with the statements it changes or adds; the others stay.
- **Description of the screen:** the host lays the workspace out at the size of the window and writes what the user sees, as text, in a `<screen>` block. No image leaves the computer.
  - Each visible widget gets one line: its kind, its name, its box in logical pixels, its label, and its state (open tab, disabled control, number of rows or chart points, source status, setup panel).
  - Values from the state are masked: a digit becomes `9`, a word that the workspace source does not contain becomes `x`. A typed value shows only its length (`filled (14 chars)`).
  - The block ends with what the host measures as wrong: a text cut by its box, a widget past the right edge, a child that overflows its card, `NaN` or `undefined` on screen, and, once every source has answered, a value still at `—` or a chart or table left empty. The values are checked on the closed tabs too. Only values computed from the sources count: an empty `_error`, or a value that waits for the user (an `@state` or `@input` key), is not a problem.
  - The same problems go into the repair and build rounds, so the model corrects the interface too, not only its code. Problems that need the data wait for the sources: the window sends them in its one repair round on loaded data.
  - **Image of the workspace (`SLIVER_IMAGES=on`, off by default):** a build round of a workspace that draws with a `Shader` or a `Canvas2D` also carries a PNG of the workspace: the window size (1440×900 at most), shaders at 2 s or later, without the history column. The model judges the look on it. The host sends it only when the workspace has no `@source`, no `@input` and no typed text, so no data of the user is in the picture, and only when every shader compiles. In one test, a 512×512 picture cost DeepSeek about 180 input tokens; a 1440×900 picture was not measured alone. One comparison on `3d car game` (one run with pictures, one without) was inconclusive: in the run with pictures, the shader did not compile for three rounds, so the pictures showed an empty box. The text description stays the default.
  - `sliver check` prints the description (`screen`) and its problems (`screen_problems`). `SLIVER_SCREEN=1120x800` describes another size (the window with the history column is about that).
- **Versions:** each prompt makes one version. The history column shows one card per version: the prompt, the mode (`New`, `Edit`, `Restore`), a summary of the changed statements, the model and the duration.
- **Navigation:** a click on a card shows that version. `Restore` adds a copy of an older version as the newest one. Nothing is deleted. A prompt sent from an older version uses that version as its base.
- **Re-run / Edit:** `Re-run` sends the prompt of a card again from the same base. `Edit` puts the prompt in the bar first.
- **Draft first:** a request the router gives to the deep tier (a game, a simulation, a dashboard, a long prompt) starts with a fast draft, written without reasoning. Its first lines show within seconds. The next round, `Full version`, goes to the deep tier and rewrites the workspace over the draft, statement by statement, so the screen improves while the model writes. A request on the fast tier (`make the button red`) streams once, as before.
- **Live progress:** while the model writes, the bar shows the round, the elapsed time and a moving segment. While it thinks, the bar shows the end of its reasoning text. The window log gives the time to the first line on screen, and each `SLIVER ai` line gives the reasoning tokens and the time to the first text.
- **Follow-ups:** the model puts 2 to 4 follow-ups in `@meta next`, and a question in `@meta ask` when a choice is open (style, rules, data). When the answer ends, the idle bar shows the question and one button per follow-up. A click sends that follow-up as an edit of the version on screen. A click elsewhere in the bar gives the field back.
- **Repairs:** after a generation, the host checks the workspace (parse errors, failing scripts, missing widgets) and sends one repair round to the model. The repair belongs to the same version.
- **Build rounds for complex requests:** for a game or a simulation, the model writes `goals` in `@meta` (3 to 6 checks a user can see). After each answer, the host plays a copy of the workspace (see the playtest below) and sends the model a round: the goals, what it saw, and the problems to fix first. The model fixes them, improves the weakest goal, or answers `@done`.
  - The rounds stop when the model says `@done` with nothing left to fix, when a round changes nothing, after 4 rounds, or after `Esc`.
  - When the last round scored worse than an earlier one, the earlier one comes back.
  - A game without `goals` whose playtest fails gets the rounds too, with the prompt as its only goal.
  - Rounds go to the deep tier. The status shows `Draft`, `Full version (round 1 of N)` or `Round k of N`, and the history card counts the automatic rounds.
  - A request without `goals` and without problems costs one call, or two after a draft (the draft and the full version). A workspace with `@source` or `@input` gets one repair round at most, because the copy the host plays has none of their values.
- **Playtest:** the host loads a copy of the workspace with a simulated clock (`Date.now()` and a seeded `Math.random`). It runs the `@every` timers, clicks each button, then holds each key the code reads, from the same state with and without the key. It reports the state key names that changed, never their values, and these failures:
  - nothing moves over time, but the workspace reads `$keys` or has a `Start` button;
  - holding the keys changes no state;
  - a timer or an action fails during play.

  It also reports a button that calls an action with parameters (a button passes no argument).

  Failures of a workspace with `@source` or `@input` are reported as facts only: the copy has no loaded data and no typed values. A failing playtest escalates to build rounds only when the workspace reads `$keys`.

### Data sources

A workspace reads real data with `@source` and asks the user for missing values with `@input`:

```text
@input base = { label: "Base currency", placeholder: "EUR" }
@source rates = { url: "https://api.frankfurter.app/latest?from={$base}", pick: "rates", every: 600 }
@source tx = { file: "csv", label: "Bank export (CSV)" }
@source sys = { system: "stats", every: 1, keep: 60 }
@input gh = { label: "GitHub token", secret: true, host: "api.github.com" }
@source repos = { url: "https://api.github.com/user/repos", headers: { Authorization: "Bearer {secret:gh}" } }
```

- **This computer:** four readings, on the machine, without network or approval. `keep: N` keeps the last N reads in `$name_history` for charts over time.
  - `system: "stats"`: the CPU (total and per core), the memory (used as Activity Monitor counts it) and the load average.
  - `system: "processes"`: up to 100 processes (the 50 largest in memory and the 50 busiest in CPU), sorted by memory, read with `ps`.
  - `system: "disk"`: the start volume and the other local volumes (total, used, free, percent).
  - `system: "gpu"`: the GPU's model, cores, load (`util`, renderer, tiler) and memory in use, read from the `IOAccelerator` statistics with `ioreg` (macOS, no privilege).
- **Setup panel:** the host draws a panel for each empty `@input` and each file source. A file can be dropped on the window.
- **Failed sources:** the same panel lists them, each with the button its failure needs:
  - **Retry** for a failed read: the row shows "Reading again…" while it reads, then "Failed again at 16:58:03" if it fails again;
  - **Allow…** for a host you refused: the approval comes back;
  - **Fix with AI** for a source the workspace defines wrong (an unknown `system:` reading, an `http://` URL): a retry cannot help, so the model gets the problem and fixes the definition.

  **Hide** closes the panel until the list of failures changes.
- **Network:** a source reads HTTPS `GET` JSON or CSV. The host refuses private and loopback addresses, and asks before the first request to each host.
- **Secrets:** a `secret: true` value stays in memory. The host sends it only in a header, and only to its `host`.
- **Automatic repairs:** when an API refuses a request (HTTP 4xx), the model gets the source name and the status code, once per source. When loaded data makes a widget fail, the model gets the error messages without their quoted parts, once per window.

### Shaders: visuals the model writes on the GPU

For 3D scenes, fractals, organic or generative views, the model writes its own fragment shader in Shadertoy GLSL. A `Shader` widget runs it on the GPU in its box:

```text
@source sys = { system: "stats", every: 1, keep: 60 }
@compute cpu = ($sys || {}).cpu || 0
@compute cores = ($sys || {}).cores || []
@shader cell = """
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = (fragCoord - 0.5 * iResolution.xy) / iResolution.y;
    float r = 0.25 + 0.002 * cpu() + 0.02 * sin(atan(uv.y, uv.x) * float(cores_len()) + iTime);
    fragColor = vec4(vec3(0.1, 0.8, 0.6) * (1.0 - smoothstep(0.0, 0.01, abs(length(uv) - r))), 1.0);
}
"""
root = Shader(name: "cell", inputs: {cpu: $cpu}, series: {cores: $cores}, height: 520)
```

- **Inputs:** each `inputs` key becomes a GLSL function (`cpu()`), each `series` key two functions (`cores(i)`, `cores_len()`). The shader also gets `iResolution`, `iTime`, `iMouse`, `iDrag` (pixels dragged in the box) and `iZoom` (the wheel). `overlay` draws Canvas2D commands over the shader.
- **Helpers:** the prelude gives tested GLSL functions, so the model calls them instead of rewriting distance formulas:
  - shapes: `slSphere`, `slBox`, `slRoundBox`, `slTorus`, `slCylinder`, `slCapsule`, `slOctahedron`, `slPyramid`, `slCone`;
  - operations: `slSmoothUnion`, `slRot`;
  - noise: `slNoise`, `slFbm`;
  - camera: `slOrbitCamera(fragCoord, target, distance, ro, rd)`, turned by a drag and moved closer by the wheel;
  - light: `slSky(rd, sunDir)` (a sky with a sun, linear color) and `slTonemap(col)` (filmic curve and gamma, the last step of `mainImage`).
- **Look:** the prompt asks for the best image the model can write: detailed models, varied materials, soft shadows, ambient occlusion, specular light, fog and tone mapping. Its two 3D examples (a cube on a floor, a lane racer) use this lighting, because the model copies the style of the examples.
- **Resolution:** a shader box renders into its own texture of at most about 1.3 million pixels, then the window scales it to the box. A full-window scene on a Retina screen draws about 3 times fewer pixels. In one test the GPU time of a 2880×1846 frame went from 132 ms to 60 ms.
- **Dynamic resolution:** while frames take more than 45 ms, the window lowers that budget step by step, down to 0.25 million pixels. Under 18 ms, it raises it again, up to the default. The log prints each change.
- **Cost check:** after a generation, the host times each shader offscreen, as generated and again after the scripted play (a running game draws more objects). Above 40 ms a frame for a million pixels, it reports the shader as slow, and the next round asks the model for a cheaper scene with the same look (bounding volumes, fewer march and shadow steps). A game with random spawns gives a different figure on each play: one car game measured 26 to 42 ms.
- **While the answer streams:** a `Shader` box whose `@shader` block has not arrived yet shows "Writing the scene…", not an error.
- **Compile checks:** naga compiles the GLSL before the GPU sees it. A compile error, a missing `@shader` or a GPU refusal becomes a workspace problem with the line in the shader and the cause naga gives. The repair round sends it to the model.
- **Pixel checks:** after a generation, the host renders each shader offscreen, then again with other input values and after a drag and a wheel step. It reports these cases as problems, and the repair round sends them to the model:
  - the shader draws one flat color;
  - the shader gets data, but its pixels do not change when the data changes;
  - the shader reads the mouse, but a drag or the wheel does not change its pixels;
  - a ray-marched 3D scene (`slOrbitCamera`, or `ro` and `rd` rays) shows no object outline, only a smooth background.

  A shader box below the fold is scrolled into view for its checks. The window, `sliver stream`, `sliver chain` and `sliver check --live` run them.
- **Window:** a visible shader is redrawn about every 16 ms. When frames take more than 150 ms four times in a row, the window stops the animation; a click in the shader starts it again. The window log gives the frame time every 10 s while a shader runs.
- **Headless:** `sliver render` draws shaders at `iTime` = 2 s (`--time <s>` to change it).

### What leaves the machine, and what is stored

- **Sent to the AI provider:** the system prompt (catalog and rules), the workspace text and your prompt. Never the loaded data, the values you type in the workspace or the secrets.
- **Stored locally:**
  - `~/.sliver/workspaces/<title>.openui`: the latest workspace text, after each generation.
  - `~/.sliver/history/<session>.json`: the versions and the prompts you typed. The file is readable by your account only (`0600`).

### Environment variables

| Variable | Effect |
| --- | --- |
| `SLIVER_WORKSPACE_DIR` | Folder for saved workspaces (default `~/.sliver/workspaces`) |
| `SLIVER_HISTORY_DIR` | Folder for session histories (default `~/.sliver/history`) |
| `SLIVER_HISTORY=off` | Do not write session histories |
| `SLIVER_LOG_DIR` | Folder for the window log `sliver.log`, a copy of what the window prints (default `~/.sliver/logs`, readable by your account only, 2 MB then rotated) |
| `SLIVER_LOG=off` | Do not write the window log |
| `SLIVER_<PROVIDER>_FAST_MODEL`, `SLIVER_<PROVIDER>_DEEP_MODEL` | Model of each tier, e.g. `SLIVER_DEEPSEEK_DEEP_MODEL=deepseek-v4-pro`, `SLIVER_OPENROUTER_FAST_MODEL=meta/muse-ember` |
| `SLIVER_BUILD_ROUNDS` | Most build rounds after an answer (default 4; `0` gives one-shot answers, for A/B tests) |
| `SLIVER_ROUNDS_DIR` | `sliver stream` and `sliver chain` write the source and the host report of each round there |
| `SLIVER_CONTEXT=transcript` | Send the old context (the log of every streamed line) instead of the folded state, for A/B tests |

DeepSeek: the model is `deepseek-flash`, served by DeepSeek-V4.1-Flash-1214 since 2026-12-14 (same name, same API). `deepseek-chat`, `deepseek-reasoner` and `deepseek-v4-flash` are retired aliases of it. The fast tier uses it without reasoning, the deep tier with reasoning.

OpenRouter: `meta/muse-ember-1.1:free` costs nothing, but OpenRouter limits free models (requests per minute and per day), and the free endpoint may keep prompts. Rate-limited requests go to the next provider.

### Checks and evaluations

```bash
sliver check workspace.openui                 # JSON report: content and problems
sliver check workspace.openui --live --fill-default Paris --out shot.png   # after a real read of the sources
sliver fold workspace.openui                  # the workspace with one statement per name
sliver play workspace.openui --out shot.png   # playtest report, then the pixel checks and a PNG after the play
sliver chain --out DIR "3d sphere" "3d cube" "add a cube on top of it"     # multi-turn session: vN.openui + history.json
sliver render --history DIR/history.json --out shot.png                     # a session with its history column
sliver render workspace.openui --pointer 118,128,down --out shot.png        # the hover (or press) look under the pointer

python3 -I scripts/eval-prompts.py --bin ~/.cargo/bin/sliver --out DIR   # 9 single prompts
python3 -I scripts/eval-chains.py --bin ~/.cargo/bin/sliver --out DIR --runs 5   # multi-turn edit chains
```

The evaluations call the AI provider for real and use credit: `eval-chains.py` with 5 runs sends about 70 requests (4 scenarios), `eval-prompts.py` about 15. A request with `goals` can take up to 5 calls (the answer and 4 rounds). Their checks read the workspace text and the pixel checks above; they do not judge how a visual looks, so look at the rendered PNGs too.

`reports/` holds the research on context management behind the version and history design.

---

## 6. Three OS Appliance Deployment Modes

- **Linux Bare-Metal DRM/KMS (`deploy/linux-kms/`):** `buildroot-sliver.defconfig` + `init-sliver-kms.sh` boots a `<45 MB` SquashFS appliance straight into `sliver boot --drm` (or single-app `cage` Wayland kiosk) with zero X11 overhead.
- **Windows Shell Appliance (`deploy/windows-shell/Install-SliverShell.ps1`):** Configures Windows Shell Launcher v2 (`WESL_UserSetting`) to launch `sliver.exe boot --kiosk` on Win32 + DirectX 12 in place of `explorer.exe`.
- **macOS Metal Kiosk (`deploy/macos-kiosk/Info.plist`):** Bundles `sliver` with `LSUIPresentationMode = 4` borderless Metal fullscreen presentation atop Apple's signed `WindowServer`.
