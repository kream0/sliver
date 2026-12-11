# Provider guidance on context engineering and prompt structure for long sessions that repeatedly edit one artifact

All pages fetched on 2026-12-11. Most provider pages show no publication date. Each section gives the version markers that the page showed. A small summarizer model read most pages (WebFetch). Text in quotation marks is the wording that the summarizer returned as a quote. Two pages were read raw and verbatim: the Claude prompting guide (saved to disk and searched with grep) and the DeepSeek caching guide (downloaded as `kv_cache.md` with curl).

## DeepSeek (most important for sliver): context caching, model names, multi-turn rules, JSON and tool limits

### Takeaway
The DeepSeek model names in sliver are stale. DeepSeek announced on 2026-04-24 that `deepseek-chat` and `deepseek-reasoner` "will be discontinued in three months (2026-07-24)". The current pricing page lists only `deepseek-flash` and `deepseek-v4-pro`. Caching is automatic, prefix-based and best-effort. It now stores "cache prefix units" at request boundaries, so a byte-stable prefix and an append-only message list are the keys to cache hits.

### Cited Findings
**Local code check (sliver; source is the local file, not a web page)**
- `crates/ai-bridge/src/router.rs:205-206` maps DeepSeek Fast to `deepseek-chat` and DeepSeek Deep to `deepseek-reasoner`. The code has no environment override for the model name; `.env` defines only `DEEPSEEK_API_KEY`. — `crates/ai-bridge/src/router.rs`
- `crates/ai-bridge/src/prompt_cache.rs` defines `build_openai_cached_payload`. It builds one user message `Current OpenUI Workspace:\n{ctx}\n\nEvolve Workspace: {user_intent}` (artifact first, request last) after a `system` message with a frozen prefix, and it sends `prompt_cache_key` (an OpenAI parameter). A grep of the Rust sources found no call site of this function and no `"tools"` key. I did not trace which code builds the actual DeepSeek request. — `crates/ai-bridge/src/prompt_cache.rs`

**Model names and status (most urgent)**
- Changelog history of the legacy names: 2025-08-21 both moved to DeepSeek-V3.1, with `deepseek-chat` on non-thinking mode and `deepseek-reasoner` on thinking mode; 2025-09-22 V3.1-Terminus; 2025-09-29 V3.2-Exp; 2025-12-01 V3.2. — [DeepSeek Change Log](https://api-docs.deepseek.com/updates)
- 2026-04-24 (DeepSeek-V4 launch): the legacy names "will be discontinued in three months (2026-07-24)". During the transition, "these two model names point to the non-thinking mode and thinking mode of `deepseek-v4-flash`, respectively." — [DeepSeek Change Log](https://api-docs.deepseek.com/updates)
- 2026-09-10: "Change the model name to `deepseek-flash` to call the latest V4.1 Flash model." The V4 Flash models were retired. 2026-10-17: `deepseek-flash` moved to DeepSeek-V4.1-Flash-1017, with no change to calling method or price. — [DeepSeek Change Log](https://api-docs.deepseek.com/updates)
- The current pricing page lists two models: `deepseek-flash` (DeepSeek-V4.1-Flash-1017) and `deepseek-v4-pro` (DeepSeek-V4-Pro-0813). Both have a 1M context, a maximum output of 384K, JSON output, tool calls, the Responses API, the Anthropic API, and Chat Prefix Completion (beta). FIM is available in non-thinking mode only. Both models default to thinking mode. The page names `deepseek-v4-flash` as a retired name that is still accepted, but it does not mention `deepseek-chat` or `deepseek-reasoner`. — [DeepSeek Models & Pricing](https://api-docs.deepseek.com/quick_start/pricing)
- Prices per 1M tokens (peak / off-peak; "Off-peak rates are half of the peak rates"):
  - `deepseek-flash`: input cache hit $0.006 / $0.003, cache miss $0.3 / $0.15, output $1.2 / $0.6.
  - `deepseek-v4-pro`: cache hit $0.044 / $0.022, cache miss $1.32 / $0.66, output $3.96 / $1.98.
  - So a cache hit costs 2% of a cache miss on Flash and about 3.3% on Pro.
  - Peak hours: 01:00–04:00 and 06:00–10:00 UTC, Monday to Friday.
  — [DeepSeek Models & Pricing](https://api-docs.deepseek.com/quick_start/pricing)
- 2026-08-13: "The DeepSeek API now natively supports the OpenAI Responses API format". 2026-11-13: `deepseek-flash` supports the Messages, Responses and Chat Completions APIs. — [DeepSeek Change Log](https://api-docs.deepseek.com/updates)

**Context caching (current guide)**
- "The DeepSeek API Context Caching on Disk Technology is enabled by default for all users". No code change is necessary. — [DeepSeek Context Caching](https://api-docs.deepseek.com/guides/kv_cache)
- "A subsequent request can only hit the cache if it fully matches a cache prefix unit." — [DeepSeek Context Caching](https://api-docs.deepseek.com/guides/kv_cache)
- The system persists prefix units in three cases (verbatim from the raw page):
  - "**Persistence at request boundaries**: Each request will produce two **cache prefix units** at the **end position of the user input** and the **end position of the model output**."
  - "**Common prefix detection persistence**: When the system detects a common prefix across multiple requests, it will persist that common prefix as an independent **cache prefix unit**."
  - "**Persistence at fixed token intervals**: For long inputs or long outputs, the system will carve out **cache prefix units** at fixed token intervals".
  The page says that "Due to the Sliding Window Attention mechanism, the storage and matching of cached prefixes differs from before. Each cached prefix is an independent, complete unit." — [DeepSeek Context Caching](https://api-docs.deepseek.com/guides/kv_cache)
- Abstract examples (verbatim): "A user's first-round request is `A + B`, and the second-round request is `A + B + C`. The second request can fully match the **cache prefix unit** `A + B`". And: if the second request is `A + C`, it "cannot hit the cache", but the system will "persist `A` as a **cache prefix unit**", so a third request `A + D` hits the cache for `A`. — [DeepSeek Context Caching](https://api-docs.deepseek.com/guides/kv_cache)
- Multi-round example: the second request repeats system + first user + assistant reply, then adds a new user message. It "can fully reuse the **cache prefix unit** from the first request". Long-document example: three requests put the same report and a different question in one `user` message. "the first two requests will not hit the cache." Then the system identifies "the `system` message + <financial report content> in the `user` message" as a unit, and the third request hits it. So a detected common prefix can end inside one message. — [DeepSeek Context Caching](https://api-docs.deepseek.com/guides/kv_cache)
- Usage fields: `prompt_cache_hit_tokens` and `prompt_cache_miss_tokens`, in `usage`. — [DeepSeek Context Caching](https://api-docs.deepseek.com/guides/kv_cache)
- Cache construction takes a few seconds (summarizer paraphrase). Unused caches are cleared, "usually within a few hours to a few days". "The cache system works on a "best-effort" basis and does not guarantee a 100% cache hit rate." — [DeepSeek Context Caching](https://api-docs.deepseek.com/guides/kv_cache)

**Context caching (historical, 2024-08-02 launch post; the current guide omits these rules)**
- "Only requests with identical prefixes (starting from the 0th token) will be considered duplicates." "Partial matches in the middle of the input will not trigger a cache hit." — [DeepSeek news 2024-08-02](https://api-docs.deepseek.com/news/news0802)
- "The cache system uses 64 tokens as a storage unit; content less than 64 tokens will not be cached." — [DeepSeek news 2024-08-02](https://api-docs.deepseek.com/news/news0802)
- Prices at the time: cache hit $0.014/M, cache miss $0.14/M (a 10x ratio; this is obsolete). — [DeepSeek news 2024-08-02](https://api-docs.deepseek.com/news/news0802)
- Listed use cases include multi-turn ("The next turn can hit the context cache generated by the previous turn"), few-shot, long-document Q&A and "Code analysis and debugging with repeated repository references". — [DeepSeek news 2024-08-02](https://api-docs.deepseek.com/news/news0802)

**Multi-turn and thinking mode**
- The API is "stateless". The client must "concatenate all previous conversation history" and send it with each request. The example appends the assistant reply, then the new user question, to the end of `messages`. — [DeepSeek Multi-round Conversation](https://api-docs.deepseek.com/guides/multi_round_chat)
- Thinking mode is "enabled by default, with the default effort being `high`". You toggle it with `{"thinking": {"type": "enabled/disabled"}}` (OpenAI format, passed in `extra_body` with the OpenAI SDK). The effort parameter is `reasoning_effort` with the values low/high/max. — [DeepSeek Thinking Mode](https://api-docs.deepseek.com/guides/thinking_mode)
- `reasoning_content` comes back at the same level as `content`. Without `tools`, the API does not add earlier `reasoning_content` to the next turn's context, and it ignores the field if you send it. With `tools`, `reasoning_content` "must be fully passed back to the API in all subsequent requests". "If your code does not correctly pass back `reasoning_content`, the API will return a 400 error." The page recommends that you append the full `response.choices[0].message`. — [DeepSeek Thinking Mode](https://api-docs.deepseek.com/guides/thinking_mode)
- In thinking mode, `temperature`, `presence_penalty` and `frequency_penalty` "will not trigger an error but will also have no effect". The `top_p` behavior depends on the model. — [DeepSeek Thinking Mode](https://api-docs.deepseek.com/guides/thinking_mode)

**JSON output**
- Enable it with `response_format: {'type': 'json_object'}`. "Include the word "json" in the system or user prompt" and give an example of the target structure. "Set the `max_tokens` parameter reasonably to prevent the JSON string from being truncated midway." — [DeepSeek JSON Output](https://api-docs.deepseek.com/guides/json_mode)
- If the output is not valid JSON, the API replaces it with spaces (U+0020). `content` can then look empty while `finish_reason` is "stop". The page recommends that you handle blank content, for example with a retry. — [DeepSeek JSON Output](https://api-docs.deepseek.com/guides/json_mode)

**Tool calls (function calling)**
- Strict mode is Beta. Use `base_url="https://api.deepseek.com/beta"`, and "all `function` need to set the `strict` property to `true`". The server validates each JSON Schema and returns an error for unsupported types. Strict mode is "supported by both thinking and non-thinking mode." — [DeepSeek Tool Calls](https://api-docs.deepseek.com/guides/tool_calls/)
- Supported types: object, string, number, integer, boolean, array, enum, anyOf, plus `$ref`/`$def`. Strings support `pattern` and `format`, but not `minLength`/`maxLength`. Arrays do not support `minItems`/`maxItems`. — [DeepSeek Tool Calls](https://api-docs.deepseek.com/guides/tool_calls/)
- "All properties of every `object` must be set as `required`, and the `additionalProperties` attribute of the `object` must be set to `false`." "From DeepSeek-V3.2, the API supports tool use in the thinking mode." — [DeepSeek Tool Calls](https://api-docs.deepseek.com/guides/tool_calls/)

### Inferences
- Sliver's DeepSeek route (`router.rs:205-206`) probably fails or runs on an unannounced fallback today, because the 2026-07-24 discontinuation date has passed. The fix is probably `deepseek-flash` for Fast and `deepseek-v4-pro` (or `deepseek-flash` with thinking on) for Deep. A live call that checks the returned `model` field would confirm this.
- Both current models default to thinking mode. A "Fast" route that wants the old `deepseek-chat` behavior must send `thinking: {type: "disabled"}` explicitly.
- The local grep found no `"tools"` key. If sliver sends no tools, then stripping `reasoning_content` from history is optional under the current rule; stripping it still saves bytes. If sliver adds tool calls, it must send `reasoning_content` back, or the API returns a 400.
- Units form only at the end of a whole request's input and at the end of the model output, not at each message boundary inside one request. So splitting the artifact and the request into two messages of the same request probably creates no extra unit.
- Two layouts get cache hits in a session where each edit changes the artifact:
  - Single-shot layout (`system` + one user message with the current artifact, then the request, as in `prompt_cache.rs`). The full-request units never match again, because the artifact changes. Hits probably come only from common-prefix detection: after two requests, the system persists their shared start (system prompt plus the unchanged beginning of the artifact text). The first two requests of a pattern miss, as in the long-document example.
  - Append-only layout (`system`, user v0 + request 1, assistant v1, user request 2, ...). Each new request fully extends the previous "end of model output" unit, as in the multi-round example. So the whole history is a hit. The cost: the context grows by one artifact version per turn, which works against the "smallest set of high-signal tokens" advice.
- A practical mix is probably to keep the system prompt byte-stable and long (instructions, DSL grammar, examples), so that common-prefix detection caches it quickly. Then send the current artifact and the request after it. This is an inference; DeepSeek does not document a recommended layout for edit sessions.
- A cache hit costs about 2% of a miss on `deepseek-flash`. This makes prefix stability the main cost lever in a long editing session.
- `prompt_cache_key` is an OpenAI parameter. The DeepSeek documents fetched here do not mention it.

### Gaps
- The old `/guides/function_calling` URL returns 404. The current page is `/guides/tool_calls/`. That page does not state a maximum number of tools, `tool_choice` support or limits on parallel tool calls.
- No fetched page says what `deepseek-chat` and `deepseek-reasoner` do after 2026-07-24 (error, alias, or silent remap).
- The current caching guide does not state a minimum unit size or the "0th token" rule. I could not confirm whether the 64-token unit still applies.
- The `max_tokens` default is not listed on the current pricing page.
- The old `/guides/reasoning_model` page returns 404. I found no live page for the older rule that "reasoner content must not be sent back". The current rule (ignored without tools, required with tools) replaces it.

## Anthropic (Claude): context engineering, long-context layout, XML tags, prompt caching, context editing, memory, compaction, Artifacts

### Takeaway
Anthropic recommends four things: long documents at the top, the query at the end ("up to 30 percent" better), XML tags for each content type, and the "smallest possible set of high-signal tokens". Prompt caching is a prefix cache over `tools` → `system` → `messages`, with up to 4 explicit breakpoints or one automatic breakpoint, a 5-minute or 1-hour TTL, and model-specific minimums. For long sessions, Anthropic offers context editing, a memory tool and server-side compaction. It also recommends git-like checkpoints for state.

### Cited Findings
**Context engineering (article dated 2025-09-29)**
- Context engineering is "the set of strategies for curating and maintaining the optimal set of tokens" during inference. Context has an "attention budget", and recall degrades as the window fills ("context rot"). — [Anthropic Engineering: Effective context engineering for AI agents](https://www.anthropic.com/engineering/effective-context-engineering-for-ai-agents)
- Guiding principle: the "smallest possible set of high-signal tokens" that makes the desired outcome likely. — [same](https://www.anthropic.com/engineering/effective-context-engineering-for-ai-agents)
- System prompts should hit "the right altitude", the Goldilocks zone between brittle hard-coded logic and vague guidance. Organize prompts into distinct sections with "XML tagging or Markdown headers". — [same](https://www.anthropic.com/engineering/effective-context-engineering-for-ai-agents)
- Long-horizon techniques:
  - compaction (summarize a conversation that nears the limit and restart from the summary);
  - tool-result clearing, "one of the safest lightest touch forms of compaction";
  - structured note-taking / agentic memory;
  - sub-agents with clean context windows.
  — [same](https://www.anthropic.com/engineering/effective-context-engineering-for-ai-agents)

**Long-context layout and XML (verbatim from the prompting best-practices page)**
- "When working with large documents or data-rich inputs (20k+ tokens), structure your prompt carefully". — [Claude prompting best practices](https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/claude-prompting-best-practices)
- "**Put long-form data at the top:** Place your long documents and inputs near the top of your prompt, above your query, instructions, and examples. This improves performance across all models." — [same](https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/claude-prompting-best-practices)
- "Queries at the end can improve response quality by up to 30 percent in tests, especially with complex, multidocument inputs." — [same](https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/claude-prompting-best-practices)
- "When using multiple documents, wrap each document in `<document>` tags with `<document_content>` and `<source>` (and other metadata) subtags for clarity." — [same](https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/claude-prompting-best-practices)
- "XML tags help Claude parse complex prompts unambiguously, especially when your prompt mixes instructions, context, examples, and variable inputs. Wrapping each type of content in its own tag (for example, `<instructions>`, `<context>`, `<input>`) reduces misinterpretation." "Use consistent, descriptive tag names across your prompts." — [same](https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/claude-prompting-best-practices)
- The page applies to current models from Claude Haiku 4.5 to Claude Fable 5.2 (version marker on the page). — [same](https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/claude-prompting-best-practices)

**State tracking and versioning (verbatim)**
- "**Use structured formats for state data:** When tracking structured information (such as test results or task status), use JSON or other structured formats to make schema requirements explicit to Claude." — [same](https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/claude-prompting-best-practices)
- "**Use git for state tracking:** Git provides a log of what's been done and checkpoints that can be restored." — [same](https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/claude-prompting-best-practices)
- "**Choose between starting fresh and compacting:** When a context window is cleared, consider starting with a brand new context window rather than using compaction. Claude's latest models are extremely effective at discovering state from the local filesystem." — [same](https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/claude-prompting-best-practices)

**Action vs suggestion (verbatim; relevant to intent routing)**
- "If you say "can you suggest some changes," Claude will sometimes provide suggestions rather than implementing them, even if making changes might be what you intended." — [same](https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/claude-prompting-best-practices)
- Sample `<default_to_action>` prompt: "By default, implement changes rather than only suggesting them. If the user's intent is unclear, infer the most useful likely action and proceed, using tools to discover any missing details instead of guessing." — [same](https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/claude-prompting-best-practices)
- Sample `<do_not_act_before_instructions>` prompt: "When the user's intent is ambiguous, default to providing information, doing research, and providing recommendations rather than taking action." — [same](https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/claude-prompting-best-practices)

**Prompt caching (page shows `anthropic-version: 2026-10-21`)**
- "Prompt caching covers the full prefix: `tools`, `system`, and `messages` (in that order), up to and including the block designated with `cache_control`." "Cache hits require 100 percent identical prompt segments". — [Claude prompt caching](https://platform.claude.com/docs/en/build-with-claude/prompt-caching)
- You can set up to 4 explicit breakpoints. Automatic caching uses one top-level `cache_control` that the system "automatically applies ... to the last cacheable block and moves it forward as conversations grow." "The system checks at most 20 positions for each breakpoint". — [same](https://platform.claude.com/docs/en/build-with-claude/prompt-caching)
- TTL: 5 minutes by default ("refreshed for no additional cost each time the cached content is used"), or `"ttl": "1h"`. Multipliers: 5-minute write 1.25x, 1-hour write 2x, read 0.1x (0.05x for Opus 5.5 and Sonnet 5.5; 0.025x for Fable/Mythos 5.1–5.2). — [same](https://platform.claude.com/docs/en/build-with-claude/prompt-caching)
- Minimum cacheable length: 512 tokens (Fable 5.2, Mythos 5.2, Fable 5.1, Mythos 5.1, Opus 5.5, Opus 5, Sonnet 5.5, Fable 5, Mythos 5, Haiku 5.5); 1,024 (Opus 4.8, Sonnet 5, Sonnet 4.6, Opus 4.1, Opus 4, Sonnet 4); 2,048 (Opus 4.7, Mythos Preview); 4,096 (Opus 4.6, Opus 4.5, Haiku 4.5). Shorter prompts run without caching and without error. — [same](https://platform.claude.com/docs/en/build-with-claude/prompt-caching)
- Invalidation follows tools → system → messages: "Changes at each level invalidate that level and all subsequent levels." Changes to tool definitions invalidate everything. Changes to `tool_choice` or images invalidate the messages only. — [same](https://platform.claude.com/docs/en/build-with-claude/prompt-caching)
- "Place cached content at the prompt's beginning for best performance." "Place the breakpoint on the last block that stays identical across requests." For varying suffixes (timestamps, per-request context), put the breakpoint at the end of the static prefix. — [same](https://platform.claude.com/docs/en/build-with-claude/prompt-caching)
- `total_input_tokens = cache_read_input_tokens + cache_creation_input_tokens + input_tokens`. — [same](https://platform.claude.com/docs/en/build-with-claude/prompt-caching)

**Context editing, memory and compaction (beta header `context-management-2025-06-27`)**
- `clear_tool_uses_20250919` clears the oldest tool results above a `trigger` (default 100,000 input tokens) and keeps the last `keep` (default 3) tool uses. `clear_thinking_20251015` clears earlier thinking blocks. — [Claude context editing](https://platform.claude.com/docs/en/build-with-claude/context-editing)
- Clearing "Invalidates cached prompt prefixes when content is cleared". Use `clear_at_least` so that each clearing is large enough to justify the cache loss. — [same](https://platform.claude.com/docs/en/build-with-claude/context-editing)
- The memory tool (`memory_20250818`) lets Claude write information to files before clearing. Claude "receives an automatic warning to preserve important information" near the threshold. — [same](https://platform.claude.com/docs/en/build-with-claude/context-editing)
- "Anthropic recommends server-side compaction over SDK compaction" (edit type `compact_20260112`). The client-side `compaction_control` is deprecated. — [same](https://platform.claude.com/docs/en/build-with-claude/context-editing)

**Artifacts in Claude.ai (official help article)**
- Claude creates an artifact when content is "significant and self-contained, typically over 15 lines", "something you're likely to want to edit, iterate on, or reuse outside the conversation", and "stands on its own without needing extra context from the conversation." — [Claude Help Center: What are artifacts](https://support.claude.com/en/articles/9487310-what-are-artifacts-and-how-do-i-use-them)
- You can highlight text and click "Edit with Claude" to scope an edit. Inside an artifact (beta), Claude "makes the edit and saves a new version", and an "Undo" option exists. To branch, "Edit an earlier message to create a different version of the chat, with its own artifacts." — [same](https://support.claude.com/en/articles/9487310-what-are-artifacts-and-how-do-i-use-them)
- Unofficial leaked Claude 3.5 Sonnet artifacts prompt (dated in the file "June 21, 2024"): "For updates, reuse the prior identifier." "Include the complete and updated content of the artifact, without any truncation or minimization." "One artifact per message unless specifically requested". — [gist dedlim (unofficial leak)](https://gist.github.com/dedlim/6bf6d81f77c19e20cd40594aa09e3ecd)
- Anthropic publishes the system prompts of its chat models, but "It's missing the descriptions of their various tools", so it does not publish the Artifacts tool rules officially. — [Simon Willison, 2025-05-25](https://simonwillison.net/2025/May/25/claude-4-system-prompt/)

### Inferences
- For a session that edits one artifact, Anthropic's guidance gives this order: static instructions (cached) → current artifact in an XML tag (`<document>`/`<current_artifact>`) → user request last. The artifact changes on each turn, so put the cache breakpoint after the static system block, not after the artifact.
- Anthropic's caching uses explicit breakpoints and charges for writes. DeepSeek's cache is free to write and automatic. The two layouts look alike, but on Claude the cost is in where you put the breakpoint.
- The "git for state tracking" advice maps to a client-side version history of the artifact. Keep a list of snapshots that the user can restore, and send only the current version to the model.

### Gaps
- I did not find an official Anthropic source for the `update`/`rewrite` artifact commands or for a threshold such as "fewer than 20 lines and fewer than 5 distinct locations". Two searches found only a paywalled Medium post. These rules stay unconfirmed. The leak archive `github.com/asgeirtj/system_prompts_leaks` appeared in the results, but I did not open it.
- I did not read the last 56k characters of the prompt caching page (examples, possibly the Sonnet 4.5 minimum). Sonnet 4.5 was absent from the minimum-length table that I got.
- I did not fetch the separate server-side compaction page, so this note has no details on `compact_20260112` triggers.

## OpenAI: prompt caching, long-context instruction placement, conversation state, compaction, Canvas

### Takeaway
OpenAI caches the shared prefix automatically and asks for stable content first and dynamic content last. The minimum is 1,024 tokens for GPT-5.6 and later; for earlier models (sliver uses `gpt-4.1`), the page says the minimum varies with request settings. Its GPT-4.1 guide differs from Anthropic and Gemini on placement. It puts instructions at both the start and the end of a long context, or above the context if they appear only once. It recommends XML or ID/TITLE/CONTENT delimiters, not JSON. Both GPT-4.1 and GPT-5 prompting guides are now marked "archived".

### Cited Findings
**Prompt caching (page shows GPT-5.6 / GPT-6.2 version markers)**
- "Prompt caching is enabled by default for supported OpenAI models." "Cache reuse requires the entire rendered prefix to match." — [OpenAI prompt caching](https://developers.openai.com/api/docs/guides/prompt-caching)
- "Put stable developer instructions and shared reference material first." Timestamps or user-specific content: "place those at the end rather than the beginning." — [same](https://developers.openai.com/api/docs/guides/prompt-caching)
- For GPT-5.6 and later, "The minimum cacheable prompt length is 1,024 tokens." Earlier models report cached tokens "rounding down to the nearest multiple of 128". — [same](https://developers.openai.com/api/docs/guides/prompt-caching)
- `prompt_cache_key`: "Keys influence routing; they do not pin requests to a machine or guarantee a cache hit." The page advises that you "aim for about 15 requests per minute in total across all prefixes using each key". On GPT-5.6 and later, the key is optional and mainly serves cache accounting. — [same](https://developers.openai.com/api/docs/guides/prompt-caching)
- Retention: in-memory entries "typically remain active for around 5 to 10 minutes of inactivity, up to one hour". Extended `24h` retention keeps entries for "around 30 minutes and can retain them for up to 24 hours". On GPT-5.6 and later, `prompt_cache_options.ttl` defaults to 30 minutes (12 hours in the Responses API). — [same](https://developers.openai.com/api/docs/guides/prompt-caching)
- The cacheable prefix includes tools, developer messages and history with images. `text.format` (structured output) is part of the prefix. Usage field: `usage.input_tokens_details.cached_tokens`. Cached input is discounted "up to 95%". On GPT-5.6 and later, a read costs 0.1x and a 30-minute write costs 1.25x. — [same](https://developers.openai.com/api/docs/guides/prompt-caching)

**Long-context placement and delimiters (GPT-4.1 guide; examples use `gpt-4.1-2025-04-14`; marked "archived")**
- "ideally place your instructions at both the beginning and end of the provided context." If instructions appear only once, "above the provided context works better than below." — [OpenAI GPT-4.1 prompting guide](https://developers.openai.com/cookbook/examples/gpt4-1_prompting_guide)
- XML "is convenient to precisely wrap a section including start and end". `<doc id='1' title='The Fox'>...</doc>` performed well. The ID/TITLE/CONTENT format "also performed well in our long context testing". JSON "performed particularly poorly." Pick delimiters that "stand out". XML is less effective when the documents themselves contain much XML. — [same](https://developers.openai.com/cookbook/examples/gpt4-1_prompting_guide)
- Suggested order: Role and Objective → Instructions → Reasoning Steps → Output Format → Examples → Context → Final instructions. — [same](https://developers.openai.com/cookbook/examples/gpt4-1_prompting_guide)
- Diff formats: V4A `apply_patch` is "one recommended diff format, on which the model has been extensively trained". SEARCH/REPLACE and pseudo-XML also had high success. Both formats use no line numbers and give the exact old and new code. — [same](https://developers.openai.com/cookbook/examples/gpt4-1_prompting_guide)

**GPT-5 guide (marked "archived")**
- For autonomy: "Do not ask the human to confirm or clarify assumptions, as you can always adjust later." Cursor: "you should almost never ask the user whether to proceed with a plan." — [OpenAI GPT-5 prompting guide](https://developers.openai.com/cookbook/examples/gpt-5/gpt-5_prompting_guide)
- "poorly-constructed prompts containing contradictory or vague instructions can be more damaging" for GPT-5, which spends reasoning effort to reconcile them. — [same](https://developers.openai.com/cookbook/examples/gpt-5/gpt-5_prompting_guide)
- Code edits: "Changes should be minimal and focused on the task." "Keep changes consistent with the style of the existing codebase." "we highly recommend using `apply_patch` for file edits to match the training distribution." — [same](https://developers.openai.com/cookbook/examples/gpt-5/gpt-5_prompting_guide)
- Passing earlier reasoning with `previous_response_id` raised Tau-Bench Retail from 73.9% to 78.2%. — [same](https://developers.openai.com/cookbook/examples/gpt-5/gpt-5_prompting_guide)
- XML-like spec tags (for example `<[instruction]_spec>`) "improved instruction adherence" in Cursor's prompts. — [same](https://developers.openai.com/cookbook/examples/gpt-5/gpt-5_prompting_guide)

**Conversation state and compaction**
- Requests are stateless unless you chain them. The options are manual history, `previous_response_id`, or the Conversations API. With chaining, "all previous input tokens for responses in the chain are billed as input tokens in the API." For reasoning models, replay the full `output` array. — [OpenAI conversation state](https://developers.openai.com/api/docs/guides/conversation-state)
- Compaction: server-side through `context_management` / `compact_threshold` on `/responses`, or a standalone `/responses/compact` endpoint. "Response objects are saved for 30 days by default". — [same](https://developers.openai.com/api/docs/guides/conversation-state)

**Canvas (product launch post, 2024-10-03)**
- "A key challenge was defining when to trigger a canvas." Trigger accuracy reached 83% (writing) and 94% (coding). For coding, OpenAI intentionally biased the model against triggering. — [OpenAI: Introducing canvas](https://openai.com/index/introducing-canvas/)
- "We trained the model to perform targeted edits when users explicitly select text through the interface, otherwise favoring rewrites." Targeted edits beat a prompted GPT-4o baseline by 18%. — [same](https://openai.com/index/introducing-canvas/)
- "You can also restore previous versions of your work by using the back button in canvas." — [same](https://openai.com/index/introducing-canvas/)

### Inferences
- The placement advice conflicts. Anthropic and Gemini say "query last". GPT-4.1 says "instructions at both ends, or above". A layout that satisfies both: static instructions at the top (cached), then the artifact, then a short restatement of the key rules with the user request at the end. This "sandwich" layout keeps the cacheable prefix intact.
- If the artifact is an XML/HTML-like DSL, XML tags may not "stand out". In that case a distinct wrapper (ID/TITLE/CONTENT, or unique fenced markers) is probably safer.
- Canvas made targeted edits depend on an explicit UI selection, otherwise it rewrote the whole content. This is the only provider statement on edit-vs-rewrite policy that I found.

### Gaps
- I did not fetch the dedicated OpenAI compaction guide. The fetched page does not describe the format of compaction items.
- I found no OpenAI API documentation on Canvas internals (prompts, diff format). The launch post is a product description.

## Google Gemini: long-context query placement and context caching

### Takeaway
Gemini puts the query at the end, after all context. It calls context caching "the primary optimization for long-context workloads". Implicit caching is on by default for Gemini 2.5 and newer, with minimum prefixes of 2,048 or 4,096 tokens and discounts of 90–95%.

### Cited Findings
- Put "your query / question at the end of the prompt (after all the other context)". — [Gemini long context](https://aistudio.google.com/docs/long-context)
- "The primary optimization for long-context workloads is context caching." With multiple needles, the model "does not perform with the same accuracy". — [same](https://aistudio.google.com/docs/long-context)
- Context windows: Gemini 4 shares 1M tokens across input, thinking and output. Gemini 3 and 2.5 have 1M input and 64K output. — [same](https://aistudio.google.com/docs/long-context)
- "Implicit caching is enabled by default on all Gemini 2.5 and newer models." Minimum prefix: 4,096 tokens (Gemini 4 and 3), 2,048 (Gemini 2.5). "Implicit caching is opportunistic and offers no guaranteed retention window or cost savings." — [Gemini context caching](https://aistudio.google.com/docs/caching)
- To raise hit rates: "keep static fields at the top and volatile fields at the end", and "Send requests with shared prefixes close together in time." — [same](https://aistudio.google.com/docs/caching)
- Discounts: "Cached input tokens cost 95% less on Gemini 4 models". Gemini 3.8 and 3.6 Flash get 90%. Usage field: `usage_metadata.cached_content_token_count` (GenerateContent). — [same](https://aistudio.google.com/docs/caching)

### Inferences
- Gemini, Anthropic, OpenAI and DeepSeek all use the same base rule: a stable prefix first, volatile content last, and requests close together in time.
- Sliver still routes Gemini to `gemini-2.5-flash` and `gemini-2.5-pro` (`router.rs`). Implicit caching on those models needs a prefix of at least 2,048 tokens.

### Gaps
- The fetched caching page did not give the explicit-cache default TTL, its minimum size or its storage price. Only an example `ttl="300s"` appeared.
- Neither Gemini page shows a last-updated date.

## Intent routing (new artifact vs edit of the current one; clarifying questions) and version history

### Takeaway
No provider publishes API-level guidance on how to classify a follow-up as "edit the current artifact" or "start a new one". The only material comes from product descriptions (ChatGPT Canvas, Claude Artifacts) and from coding-agent prompting guides about "ask vs proceed". Both products expose version history to the user (Canvas back button; Artifacts new version, undo and branching).

### Cited Findings
- Canvas: post-trained on synthetic data to decide when to trigger. Targeted edits when the user selects text, "otherwise favoring rewrites". Version restore through the back button. — [OpenAI: Introducing canvas](https://openai.com/index/introducing-canvas/)
- Claude Artifacts creation criteria: "significant and self-contained, typically over 15 lines"; likely to be edited or reused; stands on its own. Edits save "a new version"; "Undo" exists; branching works by editing an earlier message. — [Claude Help Center](https://support.claude.com/en/articles/9487310-what-are-artifacts-and-how-do-i-use-them)
- Leaked 2024 Artifacts prompt (unofficial): "For updates, reuse the prior identifier." The identifier is "used consistently throughout the artifact's lifecycle, even when updating or iterating on the artifact." — [gist dedlim (unofficial)](https://gist.github.com/dedlim/6bf6d81f77c19e20cd40594aa09e3ecd)
- Anthropic's two sample prompts for ambiguous intent: `<default_to_action>` ("infer the most useful likely action and proceed") or `<do_not_act_before_instructions>` ("default to providing information ... rather than taking action"). — [Claude prompting best practices](https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/claude-prompting-best-practices)
- OpenAI GPT-5 guide: for autonomous agents, "Do not ask the human to confirm or clarify assumptions, as you can always adjust later." It sets confirmation thresholds per action (for example, a delete needs more confirmation than a search). — [OpenAI GPT-5 prompting guide](https://developers.openai.com/cookbook/examples/gpt-5/gpt-5_prompting_guide)
- Anthropic: "Use git for state tracking: Git provides a log of what's been done and checkpoints that can be restored." — [Claude prompting best practices](https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/claude-prompting-best-practices)

### Inferences
- The guidance favours "default to edit the current artifact, and do not ask". The reason: undo is cheap when the client keeps versions ("you can always adjust later"). A clarifying question is worth it only when a wrong guess would destroy work, which a version history prevents.
- A UI selection (Canvas) or "point at it" (Artifacts beta) is the providers' main signal for a targeted edit. Without a selection, Canvas rewrites the whole content.
- The versions should probably live client-side, as a stack of snapshots with the last one sent to the model. Sending all versions to the model would break the "smallest set of high-signal tokens" rule. It would also grow the prefix on every turn.
- If the router is an LLM call, it is a short classification. It can run on the cached static prefix plus the new request and probably does not need the full artifact. This is an inference; no provider documents it.

### Gaps
- I found no official provider document with rules or prompts to classify "new artifact vs edit". I found no official threshold for patch vs full rewrite (the "20 lines / 5 locations" rule is unconfirmed).
- I found no provider guidance on how many artifact versions to keep in context, or on how to describe a version history to the model.
