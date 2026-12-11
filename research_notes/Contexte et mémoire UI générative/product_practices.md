# Product practices: context, edit formats, versions and history UI in LLM artifact editors (2023-2026)

Scope: products that generate an artifact with an LLM and let the user change it with follow-up prompts. Access date for all sources: 2026-12-11.

Source tags used on each finding:
- **[official]**: vendor documentation, vendor blog or vendor help page.
- **[code]**: public source code that I read (GitHub, default branch `main`).
- **[leak]**: unofficial mirror of a system prompt or tool spec. The mirror commit date is the date the mirror last changed. It is not the date of the prompt.
- **[3P]**: third party or community source (forum, blog, user thread).
- **[snip]**: a search-result summary only. I did not fetch the page itself.
- Quotes in quotation marks are verbatim from the source, or verbatim as returned by a page-fetch tool. Unquoted text is a paraphrase.
- **"Claude Dec 2026 Artifact-tool mirror"**: a leaked file named `Anthropic/claude-sonnet-4.6.md` in [asgeirtj/system_prompts_leaks](https://github.com/asgeirtj/system_prompts_leaks/blob/main/Anthropic/claude-sonnet-4.6.md) (mirror 2026-12-03). It describes a file-based "Artifact" tool and the `mcp__claude-artifacts__*` tools. Its first identity line says "You are Claude Code, Anthropic's official CLI for Claude, running within the Claude Agent SDK", so it probably describes an agent surface of the Claude apps, not necessarily the plain claude.ai chat. I use this label wherever I cite it.

---

## Q1. On an edit turn, does the model receive the CURRENT artifact state, or a history/log of earlier versions? Any documented failures from stale versions?

### Takeaway
The products use two families of designs. In the "log replay" family, the model receives the full chat. The chat holds every earlier full copy or edit command, and the model must infer the current state (open-source bolt.new 2024 and Claude Artifacts 2024, documented in prompts and code; Claude Artifacts 2025, probably). In the "canonical state" family, the harness re-sends the current state on each turn and tells the model to trust it over the history (aider, tldraw make-real, Thesys C1, Lovable's `current-code` block, bolt.diy's context buffer, A2UI `sendDataModel`). Alternatively, the agent reads the current files with tools just before it edits (v0 2026, Cursor, Claude Code, Lovable Build mode). Many products add guards against stale versions. I found no public incident report or postmortem that describes a failure caused by a stale version.

### Cited Findings

**bolt.new, open-source repo (stackblitz/bolt.new, last commit 2024-12-17): log replay plus a diff of user edits**
- [code] The client uses the AI SDK `useChat` hook with `api: '/api/chat'`. The server route reads `{ messages }` from the request and passes them unchanged to `streamText` with the system prompt. — [Chat.client.tsx](https://github.com/stackblitz/bolt.new/blob/main/app/components/chat/Chat.client.tsx), [api.chat.ts](https://github.com/stackblitz/bolt.new/blob/main/app/routes/api.chat.ts), [stream-text.ts](https://github.com/stackblitz/bolt.new/blob/main/app/lib/.server/llm/stream-text.ts)
- [code] When the user edits files in the editor, the client puts a `<bolt_file_modifications>` block before the next user message (`append({ role: 'user', content: \`${diff}\n\n${_input}\` })`). — [Chat.client.tsx](https://github.com/stackblitz/bolt.new/blob/main/app/components/chat/Chat.client.tsx), [constants.ts](https://github.com/stackblitz/bolt.new/blob/main/app/utils/constants.ts)
- [code] The system prompt describes the block: "It will contain either `<diff>` or `<file>` elements for each modified file" and "The system chooses `<file>` if the diff exceeds the new content size, otherwise `<diff>`." The diff is GNU unified format without the header. — [prompts.ts](https://github.com/stackblitz/bolt.new/blob/main/app/lib/.server/llm/prompts.ts)
- [code] In `diff.ts`, the comment says: "if there are lots of changes we simply grab the current file content since it's smaller than the diff". The header is omitted "to avoid the extra characters we send back to the llm". — [diff.ts](https://github.com/stackblitz/bolt.new/blob/main/app/utils/diff.ts)
- [code] Guard against stale versions: "IMPORTANT: When receiving file modifications, ALWAYS use the latest file modifications and make any edits to the latest content of a file. This ensures that all changes are applied to the most up-to-date version of the file." The prompt also says: "Review ALL previous file changes and user modifications". — [prompts.ts](https://github.com/stackblitz/bolt.new/blob/main/app/lib/.server/llm/prompts.ts)

**bolt.diy (community fork stackblitz-labs/bolt.diy, last commit 2026-12-04): summary plus selected current files**
- [code] With "context optimization" on in build mode, the server makes two extra LLM calls before the main call. `createSummary` writes a structured chat summary and merges the earlier summary into it. `selectContext` picks files with `<includeFile path="..."/>` and `<excludeFile path="..."/>` tags. Its prompt says: "Only 5 files can be placed in the context buffer at a time." — [create-summary.ts](https://github.com/stackblitz-labs/bolt.diy/blob/main/app/lib/.server/llm/create-summary.ts), [select-context.ts](https://github.com/stackblitz-labs/bolt.diy/blob/main/app/lib/.server/llm/select-context.ts), [api.chat.ts](https://github.com/stackblitz-labs/bolt.diy/blob/main/app/routes/api.chat.ts)
- [code] The main call appends the current content of the selected files to the system prompt under "CONTEXT BUFFER:". It also appends "CHAT SUMMARY:" and then slices the message list (`processedMessages.slice(props.messageSliceId ?? 0)`). — [stream-text.ts](https://github.com/stackblitz-labs/bolt.diy/blob/main/app/lib/.server/llm/stream-text.ts)
- [code] `getRecentChatStart` keeps the last 3 messages (`Math.max(0, messages.length - 3)`), or more if the last user message is earlier. The optimization is off for agent-loop runs and for the first template request. — [context-optimization.ts](https://github.com/stackblitz-labs/bolt.diy/blob/main/app/lib/.server/llm/context-optimization.ts)

**Bolt (commercial bolt.new, support docs, undated)**
- [official] "Context includes your project's files and everything you send Bolt in the chat." The page does not say whether Bolt sends whole files or a selection. — [Manage context](https://support.bolt.new/best-practices/manage-context)
- [snip] A `.bolt/ignore` file lists files or folders to exclude from the AI context window. — [Troubleshooting guide](https://support.bolt.new/troubleshooting/guide)

**aider: canonical state re-sent, history marked as possibly stale**
- [code] Each request has this order: system, examples, read-only files, repo map, `done` (past messages, maybe summarized), `chat_files` (current file contents), `cur` (current exchange), reminder. The current files come after the old history. — [chat_chunks.py `all_messages`](https://github.com/Aider-AI/aider/blob/main/aider/coders/chat_chunks.py)
- [code] Guard against stale versions. The current files come with this text: "I have *added these files to the chat* so you can go ahead and edit them. *Trust this message as the true contents of these files!* Any other messages in the chat may contain outdated versions of the files' contents." — [base_prompts.py](https://github.com/Aider-AI/aider/blob/main/aider/coders/base_prompts.py)
- [official] The repo map is "a concise map of your whole git repository" with "the most important classes and functions along with their types and call signatures". It uses "a graph ranking algorithm". `--map-tokens` "defaults to 1k tokens", and "Aider adjusts the size of the repo map dynamically based on the state of the chat." If the LLM needs more code, it "can ask to see these specific files, and aider will offer to add them to the chat context." — [Repo map docs](https://aider.chat/docs/repomap.html)

**tldraw make-real: stateless, one message with the current HTML**
- [code] `getMessages` builds a single user message. It holds the screenshot of the selection and, for each selected earlier preview, the text `prompts.user(preview.props.html)`. The code that adds the image of the earlier preview is commented out. There is no chat history. — [getMessages.ts](https://github.com/tldraw/make-real/blob/main/app/lib/getMessages.ts)
- [code] The `NOVEMBER_19_2025` prompt (repo last commit 2026-02-18) sends: "CONTEXT: Here is the existing code:\n\n${sourceCode}\n\nINSTRUCTIONS: The user has drawn changes on the canvas. Apply these changes to the code above." The system prompt says: "Code = absolute source of truth for fonts, colors, logic, variable names", "Canvas image = shows user's NEW changes/annotations" and "Only modify what the new annotations indicate - don't break existing features". — [prompt.ts](https://github.com/tldraw/make-real/blob/main/app/prompt.ts)
- [code] An earlier prompt in the same file sent earlier outputs as screenshots: "We have run their code through an 'HTML to screenshot' library to generate a screenshot of the page. The generated screenshot may have some inaccuracies". — [prompt.ts](https://github.com/tldraw/make-real/blob/main/app/prompt.ts)

**Thesys C1 Artifacts API: the current artifact only, no history**
- [official] For prompt-based editing, the `messages` array has two messages in a fixed order (paraphrase). First comes an `assistant` message whose content "must be the full artifact content string of the document you want to edit". Then comes a `user` message with the edit instruction. The model is `c1/artifact/v-20251030`. The `metadata` carries `c1_artifact_type` and the artifact `id`. "The response contains the new, modified artifact content string". — [Thesys legacy docs, prompt-based editing (undated)](https://docs.thesys.dev/legacy/guides/artifacts/editing/prompt-based)
- [official] The current docs.thesys.dev URLs redirect to openui.com. OpenUI is "the open standard for Generative UI". The OpenUI page does not describe multi-turn or edit handling. — [OpenUI docs](https://www.openui.com/docs)

**Lovable: injected current code plus reads on demand**
- [leak] The Lovable agent prompt (mirror 2025-09-16) names a "useful-context" section and a "current-code block": "NEVER READ FILES ALREADY IN CONTEXT: Always check "useful-context" section FIRST and the current-code block before using tools to view or search files." It adds: "If a file is not in your context (neither in "useful-context" nor in the files you've read), you must read the file before writing to it". — [Lovable Agent Prompt (unofficial)](https://github.com/x1xhlol/system-prompts-and-models-of-ai-tools/blob/main/Lovable/Agent%20Prompt.txt)
- [official] Build mode "explores the codebase for context". It can read "relevant code, files, assets, and project chat history from other projects" in the workspace, read-only. — [Lovable docs: Agent/Build mode (undated)](https://docs.lovable.dev/features/agent-mode)

**v0 (Vercel): from injected history to a tool-reading agent**
- [official, 2025-06-01] "We also include recent messages from your chat to maintain continuity, and summaries of older ones…". Retrieval adds "…pulling from documentation, UI examples, your uploaded project sources, internal Vercel knowledge…". The post does not say that the current project files go into each request. — [Introducing the v0 composite model family](https://vercel.com/blog/v0-composite-model-family)
- [leak] The v0 prompt (mirror 2026-05-10) describes an agent with Read, Edit, Write, Move and Delete tools: "the dedicated tools (Edit, Write, Move, Delete) are strongly preferred because they provide streaming visibility, optimistic concurrency checks, and auto-formatting." — [v0 Prompt.txt (unofficial)](https://github.com/x1xhlol/system-prompts-and-models-of-ai-tools/blob/main/v0%20Prompts%20and%20Tools/Prompt.txt)
- [leak] The v0 tool spec (mirror 2025-11-08, older than the prompt) describes `ReadFile` with "**Before editing** - Always read files before making changes". Files of 2000 lines or fewer come back whole. For larger files, the tool "Uses AI to find and return relevant chunks". — [v0 Tools.json (unofficial)](https://github.com/x1xhlol/system-prompts-and-models-of-ai-tools/blob/main/v0%20Prompts%20and%20Tools/Tools.json)

**Claude Artifacts (claude.ai): three generations**
- [leak, June 2024] The artifact is written inline in the assistant message as `<antartifact identifier=...>`. "For updates, reuse the prior identifier." "Include the complete and updated content of the artifact, without any truncation or minimization. Don't use "// rest of the code remains the same..."". Each version therefore stays in the chat as a full copy. — [claude-artifacts_20240620 (unofficial)](https://github.com/jujumilk3/leaked-system-prompts/blob/main/claude-artifacts_20240620.md)
- [leak, Sept 2025] The model edits with `update` (`old_str`/`new_str`) or `rewrite`. "old_str must be perfectly unique (i.e. appear EXACTLY once) in the artifact and must match exactly, including whitespace." — [Claude Sonnet 4.5 prompt, 2025-09-29 (unofficial)](https://github.com/jujumilk3/leaked-system-prompts/blob/main/anthropic-claude-sonnet-4.5-full_20250929.md)
- [official] The help page calls artifacts made before 2026-09-16 "legacy artifacts". — [What are artifacts (updated about 2026-12-10)](https://support.claude.com/en/articles/9487310-what-are-artifacts-and-how-do-i-use-them)
- [leak, Claude Dec 2026 Artifact-tool mirror] The file describes a file-based Artifact tool: "To revise an artifact of either kind, Claude edits its files and calls Artifact again for the same artifact; an artifact from an earlier conversation is revised by passing its URL". Its `mcp__claude-artifacts__edit_version` tool says: "The server reads the live index.html, applies every edit in order, and publishes the result as one new version". It also says: "base_version must name the live version ... if it is no longer live the call is rejected with a conflict that names the live version: read what you are changing again and retry." See the legend for the caveat on the surface. — [claude-sonnet-4.6.md (unofficial)](https://github.com/asgeirtj/system_prompts_leaks/blob/main/Anthropic/claude-sonnet-4.6.md)

**ChatGPT Canvas**
- [leak] The `canmore` tool has `create_textdoc`, `update_textdoc` ("Updates the current textdoc. Never use this function unless a textdoc has already been created.") and `comment_textdoc`. The mirror file sits in `OpenAI/Old/` and was first committed there on 2026-07-17. — [tool-canvas-canmore.md (unofficial)](https://github.com/asgeirtj/system_prompts_leaks/blob/main/OpenAI/Old/tool-canvas-canmore.md)
- [official, 2024-10-03] The launch post does not describe what the model receives about the canvas on each turn. — [Introducing canvas](https://openai.com/index/introducing-canvas/)

**Cursor**
- [official, 2024-05-14] By default, models generate "the fully rewritten file conditioned on the current file, the conversation history, and the current code block." — [Instant Apply](https://cursor.com/blog/instant-apply)

**Claude Code**
- [official] The context window "holds your conversation history, file contents, command outputs, CLAUDE.md, auto memory, loaded skills, and system instructions". Guard against stale versions: Claude Code adds "A note that a file Claude edited earlier has since changed on disk". — [How Claude Code works](https://code.claude.com/docs/en/how-claude-code-works)
- [official, 2025-09-29] Agents keep "lightweight identifiers" such as file paths and load data at runtime with tools ("just-in-time" retrieval). Claude Code uses this approach. — [Effective context engineering for AI agents](https://www.anthropic.com/engineering/effective-context-engineering-for-ai-agents)

**Generative-UI frameworks**
- [official] Vercel AI SDK RSC: "AI State refers to the state of your application in a serialisable format". "The LLM reads this history so it can generate the next message." "Components generated by the model would be represented in a JSON format as a tool alongside any necessary props." "AI SDK RSC is currently experimental", and Vercel recommends AI SDK UI "for production". — [AI SDK RSC: Generative UI state (undated)](https://ai-sdk.dev/docs/ai-sdk-rsc/generative-ui-state)
- [official] AG-UI (used by CopilotKit): `STATE_SNAPSHOT` "delivers a complete representation of an agent's current state". `STATE_DELTA` "delivers incremental updates to the state using JSON Patch format (RFC 6902)". On a snapshot, the frontend should "replace its existing state model entirely". If the frontend detects inconsistencies, it can request a new snapshot. CopilotKit "leverages AG-UI's state management system through its "shared state" feature". — [AG-UI: State (undated)](https://docs.ag-ui.com/concepts/state)
- [official] Google A2UI v1.0 ("Status: Current", created 2025-11-20, updated 2026-06-08): when `sendDataModel` is true, "the renderer will send the full data model of this surface in the metadata of every message sent to the agent." "Passive data changes (like typing in a text field) do not trigger a network request on their own." — [A2UI v1.0 specification](https://a2ui.org/specification/v1.0-a2ui/)

**Guards against stale versions (summary of the above; no incident reports)**
- aider: "Trust this message as the true contents of these files!" — [base_prompts.py](https://github.com/Aider-AI/aider/blob/main/aider/coders/base_prompts.py)
- bolt.new: "ALWAYS use the latest file modifications" — [prompts.ts](https://github.com/stackblitz/bolt.new/blob/main/app/lib/.server/llm/prompts.ts)
- make-real: "Code = absolute source of truth" — [prompt.ts](https://github.com/tldraw/make-real/blob/main/app/prompt.ts)
- v0 2026: "optimistic concurrency checks" — [v0 Prompt.txt (unofficial)](https://github.com/x1xhlol/system-prompts-and-models-of-ai-tools/blob/main/v0%20Prompts%20and%20Tools/Prompt.txt)
- Claude Dec 2026 Artifact-tool mirror: `base_version` conflict, then "read what you are changing again and retry" — [claude-sonnet-4.6.md (unofficial)](https://github.com/asgeirtj/system_prompts_leaks/blob/main/Anthropic/claude-sonnet-4.6.md)
- Claude Code: note on a file "changed on disk" — [How Claude Code works](https://code.claude.com/docs/en/how-claude-code-works)
- Lovable: read before write if the file is not in context — [Lovable Agent Prompt (unofficial)](https://github.com/x1xhlol/system-prompts-and-models-of-ai-tools/blob/main/Lovable/Agent%20Prompt.txt)
- AG-UI: the client requests a new snapshot on inconsistency — [AG-UI: State](https://docs.ag-ui.com/concepts/state)

### Inferences
- In open-source bolt.new, every earlier assistant message holds a full copy of each changed file, because rule 11 requires "the FULL, updated content". The `messages` array goes to the model unchanged. The model therefore sees all earlier full versions and must pick the last one. I inferred this from the code. I did not observe a request at runtime.
- In Claude Artifacts 2025 (`update`/`rewrite`), no leaked text injects the current artifact content. The model probably rebuilds the current state from the `create` call and all later `update` calls in the chat. The exact-match rule for `old_str` makes this fragile when many updates pile up. This is an inference.
- The guards (aider, bolt.new, make-real, v0, Claude Code) exist because the designers expected the model to edit an outdated copy. This shows a known risk, not a measured failure rate.
- The industry moved from log replay (2024) to canonical state or tool reads (2025-2026). Products that are now agents read files with tools (v0 2026, Lovable) and protect writes with version checks (v0 "optimistic concurrency checks"; `base_version` in the Claude Dec 2026 Artifact-tool mirror).

### Gaps
- I found no public incident report, postmortem or bug with numbers that names a stale-version failure. My GitHub issue searches in stackblitz/bolt.new ("reverts old version", "overwrites previous changes") and Aider-AI/aider ("outdated file contents chat history") returned nothing.
- Related anecdote, not a stale-version failure: a forum user reports that several edits in one prompt made Stitch drop earlier work and start over. — [3P][snip] [Stitch Prompt Guide thread](https://discuss.ai.google.dev/t/stitch-prompt-guide/83844)
- ChatGPT Canvas: no source says whether the current canvas text is injected on each turn.
- Replit Agent, Windsurf/Cascade, Google Stitch: no official source describes the per-turn payload.
- Claude Artifacts 2025: no official or leaked text says whether claude.ai injects the current artifact state.

---

## Q2. How much of the prior conversation is kept, and how is it trimmed or summarized?

### Takeaway
Almost every product keeps a recent window and replaces older turns with an LLM summary. The trigger is the context limit (Claude Code, Cline, Roo Code, Cursor, commercial Bolt) or a fixed small budget (aider: 1/16 of the input window, capped at 8,192 tokens). bolt.diy summarizes on each turn. Some designs remove code from the summary (aider) or let the agent search the full history file after a summary (Cursor). Several tools make the summary reversible through checkpoints (Cline, Roo Code, Claude Code). Single-shot designs (make-real, Thesys C1) keep no history at all.

### Cited Findings
- [code] **aider**: `ChatSummary` uses the weak model first, then the main model. The budget is `max_chat_history_tokens = min(max(max_input_tokens / 16, 1024), 8192)`. The summarizer keeps a tail of recent messages up to half the budget and summarizes the head, with a recursion depth of 3 at most. — [history.py](https://github.com/Aider-AI/aider/blob/main/aider/history.py), [models.py](https://github.com/Aider-AI/aider/blob/main/aider/models.py), [base_coder.py](https://github.com/Aider-AI/aider/blob/main/aider/coders/base_coder.py)
- [code] **aider** summary prompt: "*Briefly* summarize this partial conversation about programming." "The summaries *MUST NOT* include ```...``` fenced code blocks!" "Phrase the summary with the USER in first person". "Start the summary with "I asked you..."". — [prompts.py](https://github.com/Aider-AI/aider/blob/main/aider/prompts.py)
- [code] **aider** commands: `/clear` "Clear the chat history". `/reset` "Drop all files and clear the chat history". — [commands.py](https://github.com/Aider-AI/aider/blob/main/aider/commands.py)
- [code] **bolt.diy**: one summary per request (it merges the earlier summary) plus the last 3 messages. — [create-summary.ts](https://github.com/stackblitz-labs/bolt.diy/blob/main/app/lib/.server/llm/create-summary.ts), [context-optimization.ts](https://github.com/stackblitz-labs/bolt.diy/blob/main/app/lib/.server/llm/context-optimization.ts)
- [code] **bolt.new OSS**: no trimming. When the output hits the token limit, the server appends the partial answer and a `CONTINUE_PROMPT`, up to `MAX_RESPONSE_SEGMENTS`. — [api.chat.ts](https://github.com/stackblitz/bolt.new/blob/main/app/routes/api.chat.ts)
- [official] **Bolt (commercial)**: "In a long conversation, Bolt summarizes earlier parts of the chat so it can keep going." After "Clear context", "Bolt no longer holds earlier chat messages in context, so it evaluates your project as if seeing it for the first time", but "Bolt still has access to your codebase and files". Earlier messages stay visible in the chat. Clearing cannot be undone, and in a shared project it clears context for everyone. — [Manage context](https://support.bolt.new/best-practices/manage-context)
- [official, 2025-06-01] **v0**: "We also include recent messages from your chat to maintain continuity, and summaries of older ones…" — [v0 composite model family](https://vercel.com/blog/v0-composite-model-family)
- [leak, 2026] **v0**: "To save context, tool results from previous turns may be compressed. When this happens, the original content is replaced with a short summary and the message "Content omitted to save context."" The model gets the full content again with Read or by running the tool again. — [v0 Prompt.txt (unofficial)](https://github.com/x1xhlol/system-prompts-and-models-of-ai-tools/blob/main/v0%20Prompts%20and%20Tools/Prompt.txt)
- [official] **Claude Code**: the auto-compaction summary "keeps your requests and key code snippets, but detailed instructions from early in the conversation may be lost". Users can add a "Compact Instructions" section to CLAUDE.md or run `/compact` with a focus. If one large output refills the context after each summary, Claude Code stops auto-compacting after a few attempts and shows a thrashing error. — [How Claude Code works](https://code.claude.com/docs/en/how-claude-code-works)
- [official] **Claude Code**: the rewind menu offers "Summarize from here" and "Summarize up to here". "Summarizing doesn't change files on disk, and the original messages stay in the session transcript". — [Checkpointing](https://code.claude.com/docs/en/checkpointing)
- [leak] **Claude Code** compaction prompt sections: "Primary Request and Intent", "Key Technical Concepts", "Files and Code Sections" (with "full code snippets where applicable"), "Errors and fixes". Security constraints "MUST be preserved verbatim in the summary". — [compact.md (unofficial)](https://github.com/asgeirtj/system_prompts_leaks/blob/main/Anthropic/claude-code/prompts/compact.md)
- [official, 2025-09-29] **Anthropic**: in compaction, "The model preserves architectural decisions, unresolved bugs, and implementation details". The agent then continues "with this compressed context plus the five most recently accessed files". "Tool result clearing" is "One of the safest lightest touch forms of compaction". — [Effective context engineering](https://www.anthropic.com/engineering/effective-context-engineering-for-ai-agents)
- [official, 2026-01-06] **Cursor**: after a summary, the agent gets "a reference to the history file" and can "search through the history to recover" details. Long shell or MCP outputs go to files instead of being truncated. MCP tool descriptions in folders reduced total agent tokens by 46.9% in runs that called an MCP tool (A/B test). — [Dynamic context discovery](https://cursor.com/blog/dynamic-context-discovery)
- [official] **Cline** Auto Compact: near the limit, Cline "Replaces the conversation history with the summary". The summary "leverages your existing prompt cache", so it "costs about the same as any other tool call". Unsupported models fall back to "standard rule-based context truncation". — [Cline docs: Auto Compact](https://docs.cline.bot/features/auto-compact)
- [official] **Roo Code** Intelligent Context Condensing (page updated 2026-05-15): on by default, with a percentage threshold slider (the page gives 100% as the default) and a manual "Condense Context" button. The prompt is editable (`customSupportPrompts.CONDENSE`). Condensing uses the active provider and model. — [Roo Code docs](https://roocodeinc.github.io/Roo-Code/features/intelligent-context-condensing)
- [code] **Roo Code**: old messages are tagged with `condenseParent`, not deleted. The comment says this enables "non-destructive condensing and truncation where messages are tagged but not deleted, enabling accurate rewind operations while still sending condensed/truncated history to the API." The minimum threshold is 5%. — [condense/index.ts](https://github.com/RooCodeInc/Roo-Code/blob/main/src/core/condense/index.ts)
- [leak, mirror 2025-07-21] **Windsurf Cascade**: "Remember that you have a limited context window and ALL CONVERSATION CONTEXT, INCLUDING checkpoint summaries, will be deleted. Therefore, you should create memories liberally to preserve key context." "Relevant memories will be automatically retrieved from the database and presented to you when needed." — [Windsurf Prompt Wave 11 (unofficial)](https://github.com/x1xhlol/system-prompts-and-models-of-ai-tools/blob/main/Windsurf/Prompt%20Wave%2011.txt)
- [official] **Windsurf**: the docs now live under Devin (docs.windsurf.com redirects to docs.devin.ai). The redirected "memories" page covers only rules (AGENTS.md, `.devin/rules`, triggers `always_on`, `glob`, `model_decision`, `manual`). "They are injected into the agent's context at the start of every session." — [Devin docs (redirect target)](https://docs.devin.ai/desktop/cascade/memories)
- [3P, undated] **Replit Agent**: Replit uses dynamic prompt construction for token limits. It condenses and truncates long memory trajectories, and it compresses memories with LLMs to keep the most relevant information (paraphrase of a LangChain case study). — [LangChain Breakout Agents: Replit](https://www.langchain.com/breakoutagents/replit)
- [snip] **Replit**: `replit.md` gives the agent persistent project context. — [Replit docs: Context management](https://docs.replit.com/learn/foundations/context-management)
- [official] **Lovable**: "the conversation carries across all three" modes (Chat, Plan, Build). One Build message can run up to 10 hours. In the final half hour, Lovable "summarizes what is done and what remains". — [Lovable docs: Agent mode](https://docs.lovable.dev/features/agent-mode)
- [code] **make-real**: no history. Each call holds one user message. — [getMessages.ts](https://github.com/tldraw/make-real/blob/main/app/lib/getMessages.ts)
- [official] **Thesys C1 Artifacts**: no history. Each edit call holds the artifact plus one instruction. — [Thesys legacy docs](https://docs.thesys.dev/legacy/guides/artifacts/editing/prompt-based)

### Inferences
- aider's rule to remove fenced code from summaries works with its design (current files re-sent after the history). Old code versions leave the history, so they cannot compete with the current files.
- Products that summarize on each turn (bolt.diy) pay one or two extra LLM calls on each prompt. Products that summarize at the limit (Claude Code, Cline, Roo Code, Cursor) pay rarely, but lose detail suddenly. Cline says prompt caching makes the summary call cheap.
- "Reversible compaction" is a recent pattern (2025-2026). The UI keeps the full transcript and checkpoints, and only the API payload uses the summary.

### Gaps
- v0, Lovable, commercial Bolt: no source gives the size of the recent window or the summary trigger.
- ChatGPT Canvas and Claude Artifacts (claude.ai): no source describes chat trimming specific to artifacts.
- Google Stitch: no source on history handling. A forum bug report says chat and history were truncated after the session closed. — [snip] [AI Dev Forum](https://discuss.ai.google.dev/t/tried-stitch-to-create-screen-mocks-feedback-and-a-bug/86250)
- The Replit case study on langchain.com shows no date.

---

## Q3. Which edit/return format is used, and why?

### Takeaway
Four formats exist. (1) Full rewrite: early bolt.new, Claude Artifacts 2024, make-real, Thesys C1, and Canvas for code. (2) Exact search/replace: Claude Artifacts 2025, the Claude Dec 2026 Artifact-tool mirror, Canvas for small document edits, aider `diff`, Lovable `lov-line-replace`, Claude Code Edit. (3) Unified diff: aider `udiff`, and bolt.new for user edits sent to the model. (4) A "lazy sketch" with `// ... existing code ...` markers that a second, fast "apply" model merges (Cursor, Morph, Continue, Relace). v0 is a separate case: a router sends narrow edits to a fast "Quick Edit" model, and post-processing models fix the output stream; v0 does not document the edit format itself. Vendors cite three reasons: output tokens and speed, "laziness" (the model drops code behind placeholders), and model skill (models count lines badly, and full files are in-distribution). Generative-UI specs use ID-based component updates or JSON Patch instead of text diffs.

### Cited Findings
**Full rewrite**
- [code] bolt.new OSS: "CRITICAL: Always provide the FULL, updated content of the artifact." "NEVER use placeholders like "// rest of the code remains the same..." or "<- leave original code here ->"". — [prompts.ts](https://github.com/stackblitz/bolt.new/blob/main/app/lib/.server/llm/prompts.ts)
- [leak, June 2024] Claude Artifacts: "Include the complete and updated content of the artifact, without any truncation or minimization." — [claude-artifacts_20240620 (unofficial)](https://github.com/jujumilk3/leaked-system-prompts/blob/main/claude-artifacts_20240620.md)
- [code] make-real: the output is one full HTML file. "The last line MUST be `</html>`." The client streams the text and updates the preview shape from `<!DOCTYPE html>` onward. — [prompt.ts](https://github.com/tldraw/make-real/blob/main/app/prompt.ts), [useMakeReal.ts](https://github.com/tldraw/make-real/blob/main/app/hooks/useMakeReal.ts)
- [leak] ChatGPT Canvas: `update_textdoc` takes `{pattern, multiple, replacement}` items, with Python regular expressions. "ALWAYS REWRITE CODE TEXTDOCS (type="code/*") USING A SINGLE UPDATE WITH ".*" FOR THE PATTERN." "Document textdocs (type="document") should typically be rewritten using ".*", unless the user has a request to change only an isolated, specific, and small section that does not affect other parts of the content." — [canmore tool (unofficial)](https://github.com/asgeirtj/system_prompts_leaks/blob/main/OpenAI/Old/tool-canvas-canmore.md)
- [official, 2024-10-03] Canvas: the model was trained to make targeted edits when users select text and otherwise to favor rewrites. Targeted edits performed 18% better than the prompted GPT-4o baseline. Training used synthetic data, including outputs distilled from o1-preview (paraphrase of the fetch result). — [Introducing canvas](https://openai.com/index/introducing-canvas/)

**Exact search/replace**
- [leak, Sept 2025] Claude Artifacts: "Use update when changing fewer than 20 lines and fewer than 5 distinct locations." "Use rewrite when structural changes are needed or when modifications would exceed the above thresholds." "You can call update at most 4 times in a message. If there are many updates needed, please call rewrite once for better user experience." — [Claude Sonnet 4.5 prompt (unofficial)](https://github.com/jujumilk3/leaked-system-prompts/blob/main/anthropic-claude-sonnet-4.5-full_20250929.md)
- [leak, Claude Dec 2026 Artifact-tool mirror] `mcp__claude-artifacts__edit_version`: "Each old_text must occur exactly once in the document as it stands when that edit is applied". It is meant "for a small change instead of sending the whole page to publish_version". — [claude-sonnet-4.6.md (unofficial)](https://github.com/asgeirtj/system_prompts_leaks/blob/main/Anthropic/claude-sonnet-4.6.md)
- [leak, mirror 2025-09-16] Lovable: `lov-line-replace` is "the PREFERRED and PRIMARY tool for editing existing files". It takes `search` (with an ellipsis "..." for large sections), `first_replaced_line`, `last_replaced_line` and `replace`. `lov-write` is "mainly meant for creating new files or as fallback if lov-line-replace fails" and should "MAXIMIZE use of "// ... keep existing code"". — [Lovable Agent Tools.json (unofficial)](https://github.com/x1xhlol/system-prompts-and-models-of-ai-tools/blob/main/Lovable/Agent%20Tools.json)
- [official] aider `diff`: "asks the LLM to specify file edits as a series of search/replace blocks". It is efficient because the model returns only the changed parts. aider `whole`: "The LLM is instructed to return a full, updated copy of each source file that needs changes", which is slow and costly. — [aider edit formats](https://aider.chat/docs/more/edit-formats.html)
- [leak, mirror 2025-07-26] Replit **Assistant** (not Agent; the prompt starts "You are an AI programming assistant called Replit Assistant"): "Each edit to an existing file should use a <proposed_file_replace_substring> tag". — [Replit Prompt.txt (unofficial)](https://github.com/x1xhlol/system-prompts-and-models-of-ai-tools/blob/main/Replit/Prompt.txt)
- [3P, undated] Replit Agent calls its 30+ tools through generated code in a restricted Python-based DSL, not standard function calling. For file edits, fine-tuning gave no breakthrough, and gains came from Claude 3.5 Sonnet (paraphrase). — [LangChain: Replit](https://www.langchain.com/breakoutagents/replit)

**Unified diff**
- [official] aider `udiff` is "based on the widely used unified diff format, but modified and simplified". It was used mainly with GPT-4 Turbo, and it reduced the model's habit of skipping code behind placeholder comments (paraphrase). — [aider edit formats](https://aider.chat/docs/more/edit-formats.html)
- [code] bolt.new uses unified diffs only for the opposite direction, to tell the model about user edits. It sends the whole file when the diff is larger. — [diff.ts](https://github.com/stackblitz/bolt.new/blob/main/app/utils/diff.ts)

**Lazy sketch plus apply model**
- [official, 2024-05-14] Cursor gives reasons to prefer a full-file rewrite over diffs: "With more output tokens, the model has more forward passes to determine the correct solution. Diffs force the model to think in fewer tokens." "In pretraining and especially post-training, models have likely seen more full-files of code than diffs of code." Also "models are notoriously bad at counting line numbers". The apply model is a 70b model at "~1000 tokens (around 3500 char/s)". Speculative edits are "equivalent to a full-file-rewrite, while being up to 9x faster", and "we can speculate on future tokens using a deterministic algorithm rather than a draft model." — [Cursor: Instant Apply](https://cursor.com/blog/instant-apply)
- [leak, mirror 2025-11-07] Cursor agent `edit_file`: "This will be read by a less intelligent model, which will quickly apply the edit." "specify each edit in sequence, with the special comment `// ... existing code ...` to represent unchanged lines." "If you omit the existing code comment, the model may inadvertently delete these lines." — [Cursor Agent Prompt 2.0 (unofficial)](https://github.com/x1xhlol/system-prompts-and-models-of-ai-tools/blob/main/Cursor%20Prompts/Agent%20Prompt%202.0.txt)
- [official, undated] Morph Fast Apply takes `<instruction>`, `<code>` and `<update>`. The update is "changed lines + `// ... existing code ...` markers". "The `instructions` parameter must be generated by the model, not hardcoded." Claims: "10,500 tok/s" and "98% accuracy, sub-second latency". — [Morph quickstart](https://docs.morphllm.com/quickstart)
- [official, undated] Continue: "A model with the `apply` role is used to generate a more precise diff to apply changes to a file". It recommends "Morph Fast Apply or Relace's Instant Apply model for the fastest Apply experience". — [Continue: Apply role](https://docs.continue.dev/customize/model-roles/apply)
**Router plus stream post-processing models (v0; edit format not documented)**
- [official, 2025-06-01] v0: "For smaller edits, parts of your request are routed to our Quick Edit model that is optimized for speed." "Quick Edit is optimal for tasks with narrow scope, like updating text, fixing syntax errors, or reordering components." AutoFix is a "custom streaming post-processing model". `vercel-autofixer-01` reaches 8,130.01 chars/sec. — [v0 composite model family](https://vercel.com/blog/v0-composite-model-family)
- [official, 2026-01-07] v0 "LLM Suspense" rewrites the output stream (for example wrong imports, icon names, long blob URLs). The icon fix "completes within 100 milliseconds and requires no further model calls". Autofixers use deterministic fixes plus "a small, fast, fine tuned model trained on data from a large volume of real generations" and run in under 250 ms. LLM code can have errors "as often as 10% of the time". — [How we made v0 an effective coding agent](https://vercel.com/blog/how-we-made-v0-an-effective-coding-agent)
**Planner plus editor (aider)**
- [official] aider architect mode: "The architect model resolves the coding task and provides plain text instructions". An editor model turns them into edits with `editor-diff` or `editor-whole`. — [aider edit formats](https://aider.chat/docs/more/edit-formats.html)

**Generative-UI specs**
- [official] A2UI v1.0 defines four message types: `createSurface`, `updateComponents`, `updateDataModel`, `deleteSurface`. "Relationships between components are defined by ID references in an adjacency list", which "allows the agent to send component definitions in any order". `updateComponents` gives definitions "to be added to or updated in a specific surface". `updateDataModel` is an upsert: "If the path exists, the value is updated." — [A2UI v1.0](https://a2ui.org/specification/v1.0-a2ui/)
- [snip] A2UI v0.8 used `beginRendering`, `surfaceUpdate` and `dataModelUpdate`. v0.9 renamed them to `createSurface`, `updateComponents` and `updateDataModel`. The v0.8 URL now redirects to the v1.0 page, so this comes from the search summary only. — [A2UI v0.8 spec](https://a2ui.org/specification/v0.8-a2ui/)
- [official] AG-UI deltas use JSON Patch (RFC 6902) and are "bandwidth-efficient, sending only what has changed rather than the entire state." — [AG-UI: State](https://docs.ag-ui.com/concepts/state)
- [official] OpenUI Lang is "a compact language that lets models respond with live, interactive interfaces built from your own components", generated "in less than half the tokens of JSON-based formats". — [OpenUI docs](https://www.openui.com/docs)

### Inferences
- The trend from 2024 to 2026 goes from full rewrites to targeted edits. The thresholds in Claude Artifacts 2025 (fewer than 20 lines, fewer than 5 places, at most 4 updates) are an explicit cost-versus-risk rule. Small edits use search/replace, and large edits use a rewrite.
- Search/replace formats need the exact current text. They therefore work best with canonical state or tool reads (Q1). With log replay, the `old_str` match can fail.
- A separate apply model removes the "laziness" risk of placeholders. The big model writes a sketch, and a small deterministic-speed model rebuilds the full file. Cursor's reasons (more tokens to think, full files are in-distribution, line numbers are hard) explain why the apply model outputs the full file, not a diff.
- Canvas is the clearest documented case where the UI selection (highlighted text) drives the edit format (targeted versus rewrite). Claude's "Edit with Claude" on highlighted text is a similar entry point, but its edit format is not documented.

### Gaps
- Commercial Bolt: a "Diffs" preview feature appears only in a user thread and in a support-page snippet. I could not confirm its current format. — [snip][3P] [thread](https://threadreaderapp.com/thread/1874138077016535057), [Bolt release notes](https://support.bolt.new/release-notes.md)
- v0 2025 Quick Edit: no source gives its output format (diff, sketch or full file) or how the router decides.
- Google Stitch, Windsurf (current version): no source gives the edit format.
- Thesys C1: the docs suggest, but do not confirm, that the edit response is the full revised artifact.

---

## Q4. How are versions, undo and "go back to version N" implemented?

### Takeaway
v0, Lovable and Claude Code document one version or checkpoint per AI turn (per prompt). Cursor saves a checkpoint "before making significant changes". Replit and Bolt do not document the granularity. Replit (git commits), Cursor (local, separate from Git) and Claude Code (file snapshots) document storage outside the chat. Restore works in one of three ways. (a) Linear append: the restored code becomes a new latest version (v0, Lovable). (b) Rewind with an alternate branch if new work starts (Replit). (c) Files only, transcript kept (Cursor), or a choice between code, conversation, or both (Claude Code). Databases are mostly excluded (Lovable, Bolt; opt-in for the Replit dev database). Agent harnesses make compaction reversible by keeping the original messages for rewind.

### Cited Findings
- [official] **v0**: v0 makes a version each time it updates code from a message. "Non-message actions (such as editing code or modifying files directly) do not generate new versions." "Restoring an old version creates a new, most recent version using the restored code to maintain a linear version history." — [v0 docs: Versions (updated 2026-12-10)](https://v0.app/docs/versions)
- [snip] **v0** API: fork creates a new chat from a given version (the latest by default). It works only for chats made through the v1 API. For web chats, the docs point to "Duplicate Chat". — [v0 Platform API: fork](https://v0.app/docs/api/platform/reference/chats/fork)
- [official] **Bolt (commercial)**: a "Version history" list lets the user preview a version and then "Restore this version". Users can rename and bookmark versions. "Restoring to an earlier project version will not change your current Bolt or Supabase databases." — [Bolt: Rollback & backup](https://support.bolt.new/building/using-bolt/rollback-backup)
- [official] **Lovable**: every change creates a version. Restoring creates a new edit card, similar to a git revert, instead of rewinding (paraphrase). — [Versioning 2.0 blog, 2025-03-03](https://lovable.dev/en/blog/versioning-with-lovable-two-point-zero)
- [official] **Lovable**: Revert "is not destructive to your chat: the conversation continues from where you are". Later edits "stay in the project chat and can be reapplied anytime". Revert "does not restore or roll back your database data". "Undo latest edit" under a response removes its changes. — [Lovable docs: History](https://docs.lovable.dev/features/projects/history.md), [Lovable docs: Agent mode](https://docs.lovable.dev/features/agent-mode)
- [official] **Replit Agent**: a checkpoint captures files, AI conversation context, environment config, Agent memory and the database. Each checkpoint is also a Git commit. Rollback "removes all changes made after that point". New work after a rollback makes later checkpoints "part of an alternate branch of history". The dev database is restored only if the user ticks "Database". — [Replit docs: Checkpoints and rollbacks](https://docs.replit.com/references/version-control/checkpoints-and-rollbacks.md)
- [3P, undated] **Replit Agent** automatically commits changes at each major step, so users can go back to an earlier point (paraphrase). — [LangChain: Replit](https://www.langchain.com/breakoutagents/replit)
- [official] **Claude Code**: "Every prompt you send that starts a turn creates a new checkpoint". Claude Code keeps file snapshots for "the 100 most recent checkpoints in a session". The rewind menu offers "Restore code and conversation", "Restore conversation" and "Restore code". Bash-only changes and most subagent edits are not tracked. "Checkpoints are designed for quick, session-level recovery." `/branch` or `--fork-session` copies the history into a new session. — [Checkpointing](https://code.claude.com/docs/en/checkpointing), [How Claude Code works](https://code.claude.com/docs/en/how-claude-code-works)
- [official] **Cursor**: "Restoring a checkpoint reverts files only; it does not remove messages from the conversation." Checkpoints are "stored locally and separate from Git". (The cursor.com checkpoint URL now redirects to a page branded "Grok Build".) — [Agent overview](https://docs.grok.com/build/agents-window/agent/overview)
- [official] **Cline**: "You can use checkpoints to restore your task state from before a summarization occurred." "Editing a message before a summarization tool call works similarly, restoring the conversation to that point." — [Cline: Auto Compact](https://docs.cline.bot/features/auto-compact)
- [code] **Roo Code**: condensing tags messages and does not delete them, so rewind stays exact. — [condense/index.ts](https://github.com/RooCodeInc/Roo-Code/blob/main/src/core/condense/index.ts)
- [code] **aider**: `/undo` will "Undo the last git commit if it was done by aider". — [commands.py](https://github.com/Aider-AI/aider/blob/main/aider/commands.py)
- [official] **Claude Artifacts (current)**: after an edit inside the artifact, "Claude makes the edit and saves a new version. To reverse it, select 'Undo.'" Editing an earlier message creates "a different version of the chat, with its own artifacts". — [What are artifacts](https://support.claude.com/en/articles/9487310-what-are-artifacts-and-how-do-i-use-them)
- [leak, Claude Dec 2026 Artifact-tool mirror] **Claude Artifacts**: the server keeps versions. Each publish names a `base_version`, and a stale base is rejected with a conflict. — [claude-sonnet-4.6.md (unofficial)](https://github.com/asgeirtj/system_prompts_leaks/blob/main/Anthropic/claude-sonnet-4.6.md)
- [official, 2024-10-03] **ChatGPT Canvas**: users can "restore previous versions of your work by using the back button in canvas". — [Introducing canvas](https://openai.com/index/introducing-canvas/)
- [official] **AG-UI**: a snapshot replaces the client state entirely. Deltas are applied in order. — [AG-UI: State](https://docs.ag-ui.com/concepts/state)

### Inferences
- In log-replay designs (bolt.new OSS, Claude Artifacts 2024), every version already sits in the chat, so "go back to version N" needs no extra storage. The model then sees several versions, which leads to the stale-version risk of Q1.
- When restore appends a new version (v0, Lovable), the model sees a consistent "latest" state. When restore truncates (Replit), the transcript and the state stay aligned because the conversation context is rolled back too.
- A restore that keeps the transcript but reverts the files (Cursor) creates a mismatch: the chat still describes edits that no longer exist. The harness must then re-send or re-read the current files.

### Gaps
- Bolt and Canvas: no source says whether a restore appends a new version or truncates later ones.
- Thesys C1, A2UI: no versioning is documented.
- Google Stitch: no version list or restore is documented.

---

## Q5. How is the "new artifact" vs "edit the current one" intent decided?

### Takeaway
Three mechanisms exist. (1) The model decides from the prompt, guided by rules or by training: Claude Artifacts (identifier reuse), ChatGPT Canvas (trained trigger), bolt.new (identifier reuse). v0 2025 routes narrow edits to Quick Edit, but the routing mechanism is not documented. (2) An explicit UI mode or button: Lovable Chat/Plan/Build, bolt.diy discuss/build, aider `/ask` `/code` `/architect`, Duplicate/Fork/Copy buttons, and Canvas text selection. (3) The structure of the input: make-real edits when the selection contains an earlier preview, Thesys C1 has separate generate and edit calls, and A2UI separates `createSurface` from `updateComponents` on an existing `surfaceId`. I found no documented separate classifier model.

### Cited Findings
- [leak, June 2024] **Claude Artifacts**: "Briefly before invoking an artifact, think for one sentence in <antthinking> tags about how it evaluates against the criteria for a good and bad artifact. Consider if the content would work just fine without an artifact. If it's artifact-worthy, in another sentence determine if it's a new artifact or an update to an existing one (most common). For updates, reuse the prior identifier." "If unsure whether the content qualifies as an artifact, if an artifact should be updated, or which type to assign to an artifact, err on the side of not creating an artifact." — [claude-artifacts_20240620 (unofficial)](https://github.com/jujumilk3/leaked-system-prompts/blob/main/claude-artifacts_20240620.md)
- [leak, Sept 2025] **Claude Artifacts**: "IMPORTANT: Generate only ONE artifact per response. If you realize there's an issue with your artifact after creating it, use the update mechanism instead of creating a new one." — [Claude Sonnet 4.5 prompt (unofficial)](https://github.com/jujumilk3/leaked-system-prompts/blob/main/anthropic-claude-sonnet-4.5-full_20250929.md)
- [leak, Claude Dec 2026 Artifact-tool mirror] **Claude Artifacts**: to revise, Claude "calls Artifact again for the same artifact". An artifact from an earlier conversation "is revised by passing its URL". — [claude-sonnet-4.6.md (unofficial)](https://github.com/asgeirtj/system_prompts_leaks/blob/main/Anthropic/claude-sonnet-4.6.md)
- [official] **Claude Artifacts (current UI)**: to build on a published artifact, the user clicks "Copy" and pastes it into a new chat. "Your version is separate." — [What are artifacts](https://support.claude.com/en/articles/9487310-what-are-artifacts-and-how-do-i-use-them)
- [official, 2024-10-03] **ChatGPT Canvas**: canvas opens "automatically when ChatGPT detects a scenario in which it could be helpful", or when the user writes "use canvas". Correct triggering reached 83% for writing and 94% for coding. For coding, the model was intentionally biased against triggering (paraphrase). — [Introducing canvas](https://openai.com/index/introducing-canvas/)
- [leak] **ChatGPT Canvas**: `create_textdoc`: "ONLY use if you are 100% SURE the user wants to iterate on a long document or code file, or if they explicitly ask for canvas." `update_textdoc`: "Never use this function unless a textdoc has already been created." — [canmore tool (unofficial)](https://github.com/asgeirtj/system_prompts_leaks/blob/main/OpenAI/Old/tool-canvas-canmore.md)
- [code] **bolt.new OSS**: "Add a unique identifier to the `id` attribute of the of the opening `<boltArtifact>`. For updates, reuse the prior identifier." — [prompts.ts](https://github.com/stackblitz/bolt.new/blob/main/app/lib/.server/llm/prompts.ts)
- [code] **bolt.diy**: an explicit `chatMode: 'discuss' | 'build'` selects the discuss prompt or the build prompt. — [stream-text.ts](https://github.com/stackblitz-labs/bolt.diy/blob/main/app/lib/.server/llm/stream-text.ts)
- [official, 2025-06-01] **v0**: new generations and large changes go to the base model, and narrow edits go to Quick Edit. The post does not say how the router decides. — [v0 composite model family](https://vercel.com/blog/v0-composite-model-family)
- **Lovable, conflict between sources**:
  - [leak, mirror 2025-09-16] "DEFAULT TO DISCUSSION MODE: Assume the user wants to discuss and plan rather than implement code. Only proceed to implementation when they use explicit action words like "implement," "code," "create," "add," etc." — [Lovable Agent Prompt (unofficial)](https://github.com/x1xhlol/system-prompts-and-models-of-ai-tools/blob/main/Lovable/Agent%20Prompt.txt)
  - [official, 2026 docs] A mode picker offers Chat, Plan and Build. Build mode is the active mode unless the user switches to Chat or Plan (paraphrase). Chat mode is for discussion "without a plan or code changes". — [Lovable docs: Agent mode](https://docs.lovable.dev/features/agent-mode)
  - The leak says the model decides by default (discussion). The current docs say an explicit UI mode decides, with Build as the default. The leak is probably older than the current UI.
- [code] **make-real**: the hook filters the selected shapes for earlier preview shapes (`previousPreviews`). If there are some, their HTML goes into the prompt as "existing code" (edit). If not, the prompt asks to "Create a working prototype" (new). — [useMakeReal.ts](https://github.com/tldraw/make-real/blob/main/app/hooks/useMakeReal.ts), [prompt.ts](https://github.com/tldraw/make-real/blob/main/app/prompt.ts)
- [official] **Thesys C1**: the edit is a separate API call that carries the existing artifact and its `id`. — [Thesys legacy docs](https://docs.thesys.dev/legacy/guides/artifacts/editing/prompt-based)
- [official] **A2UI**: the protocol has separate `createSurface` and `updateComponents` messages for a given surface. — [A2UI v1.0](https://a2ui.org/specification/v1.0-a2ui/)
- [code] **aider**: `/ask` "Ask questions about the code base without editing any files". `/code` "Ask for changes to your code". `/architect` "Enter architect/editor mode using 2 different models". — [commands.py](https://github.com/Aider-AI/aider/blob/main/aider/commands.py)
- [3P][snip] **Google Stitch**: the community prompt guide says to shift-click several screens for global changes, to use "Annotate" for one screen, and to make "one major change at a time". — [Stitch Prompt Guide](https://discuss.ai.google.dev/t/stitch-prompt-guide/83844)

### Inferences
- In code builders (bolt.new, v0, Lovable, Replit), one chat equals one project. "New artifact" then means "new chat" or "Duplicate". The model only decides between "edit" and "discuss".
- In chat assistants (Claude, ChatGPT), one chat can hold several artifacts. The model must decide, and the vendors push it toward "update" and away from "create" (identifier reuse, "ONLY ... 100% SURE", one artifact per response).
- Products that use a selection or a structural signal (make-real, Canvas text selection, Stitch screen selection, A2UI surface IDs) remove the ambiguity without a classifier.

### Gaps
- I found no product that documents a separate classifier model for new-versus-edit intent. OpenAI describes a trained trigger inside the main model, not a separate classifier.
- v0 Quick Edit routing: the mechanism is not documented.

---

## Chat and history UI

Note: a sub-researcher collected most of this section from vendor docs and help pages. No retrieved source says on which side of the screen the chat sits, except Lovable's leaked prompt.

### Takeaway
The builders show the artifact beside the chat, and they show versions in two places: a control on each turn in the chat and a separate history list. Restore is usually non-destructive (append or branch). Editing an earlier prompt is the main point of difference: some products revert and truncate (Lovable, Cursor), and Claude branches the chat. "New artifact" is mostly implicit (the model decides) or a copy-or-branch button (Duplicate, Fork, Copy).

### Cited Findings

**v0 (Vercel)**
- Chat position: not documented.
- [official] Each generated message carries "version controls" to inspect that version, view its diff, or restore it. — [v0 docs: Versions (updated 2026-12-10)](https://v0.app/docs/versions)
- [official] Restore creates a new latest version ("linear version history"). Deploys use the latest version, so the user restores first and then deploys. — [v0 docs: Versions](https://v0.app/docs/versions)
- [3P][snip] "Duplicate" was previously named "Fork" in the UI. A moderator said restore now creates a new version instead of erasing later ones. — [Vercel Community: Forking is gone in the UI](https://community.vercel.com/t/forking-is-gone-in-the-ui/21832)
- Editing or re-running an earlier prompt: not documented.
- New versus edit: one chat is one project. The explicit "new" control is "Duplicate Chat" (formerly "Fork"), which branches a new chat. — [snip] [v0 Platform API: fork](https://v0.app/docs/api/platform/reference/chats/fork); [3P][snip] [Vercel Community: Forking is gone in the UI](https://community.vercel.com/t/forking-is-gone-in-the-ui/21832)

**Bolt.new (commercial)**
- Chat position: not documented.
- [official] A "Version history" button (clock icon) in the top menu opens a list. A click on a version makes "Bolt load a preview of that version". The user then clicks "Restore this version" and confirms. A pencil icon renames a version, and "Bookmark" adds it to "Bookmarked Versions". The user can also restore from the chat with an eye icon (preview) and a return-arrow icon. After a restore, "A success message appears in the chat history". On mobile, restore has no preview. — [Bolt: Rollback & backup](https://support.bolt.new/building/using-bolt/rollback-backup)
- Editing or re-running an earlier prompt, and "new versus edit" controls: not documented.

**Lovable**
- [leak] "On the left hand side of the interface, there's a chat window where users chat with you. On the right hand side, there's a live preview window (iframe)". — [Lovable Agent Prompt (unofficial)](https://github.com/x1xhlol/system-prompts-and-models-of-ai-tools/blob/main/Lovable/Agent%20Prompt.txt)
- [official] Each finished change shows as an "activity card" in the chat, with "Bookmark in history". A History panel (History and Bookmarks tabs) opens a snapshot view with "Open preview in new tab", a "Published" badge and "Go to message in chat". — [Lovable docs: History](https://docs.lovable.dev/features/projects/history.md)
- [official] History groups edits by date. Restore cards appear in the chat history. — [Versioning 2.0, 2025-03-03](https://lovable.dev/en/blog/versioning-with-lovable-two-point-zero)
- [official] To edit an earlier prompt, the user hovers a message, clicks "Edit message" and confirms "Revert and resend". Lovable reverts to that point and continues with the new text. — [Lovable docs: History](https://docs.lovable.dev/features/projects/history.md)
- [official] Build mode shows each change as file diffs and summaries, and a Changes tab in the Details view lists the file changes. — [Lovable docs: Agent mode](https://docs.lovable.dev/features/agent-mode)
- [official] New versus edit: a mode picker (Chat, Plan, Build) decides whether a prompt changes code. In Plan mode, the user approves a plan before any code changes. — [Lovable docs: Agent mode](https://docs.lovable.dev/features/agent-mode). I did not fetch the Remix (copy project) page.

**Claude Artifacts (claude.ai)**
- [official] "An artifact opens in its own window beside your conversation." The user can click "the Claude icon in the corner" of an editable artifact (beta), or highlight text and click "Edit with Claude". After an edit, "Claude makes the edit and saves a new version. To reverse it, select 'Undo.'" — [What are artifacts (updated about 2026-12-10)](https://support.claude.com/en/articles/9487310-what-are-artifacts-and-how-do-i-use-them)
- [official] "Edit an earlier message to create a different version of the chat, with its own artifacts, so you can explore another direction without losing previous work." — same page
- [official] For "new": an arrow next to "New chat" (or "Create"), or "New" in the Library, starts from a template. "Copy" plus a new chat builds on a published artifact. — same page
- [snip] An older copy of the help page described a "version selector at the bottom left of the Artifact". The current page does not contain it. — [older help page](https://support.anthropic.com/en/articles/9487310-what-are-artifacts-and-how-do-i-use-them)

**ChatGPT Canvas**
- [official] "Canvas opens in a separate window, allowing you and ChatGPT to collaborate." The user highlights a section to focus an edit or uses a shortcuts menu (suggest edits, adjust length, reading level, final polish, emojis; review code, add logs, add comments, fix bugs, port to a language). A back button restores earlier versions. — [Introducing canvas, 2024-10-03](https://openai.com/index/introducing-canvas/)
- [snip] Arrows in the top toolbar step through versions with a restore option. A "Show changes" button shows additions and deletions. — [OpenAI Help: Canvas](https://help.openai.com/en/articles/9930697-what-is-the-canvas-feature-in-chatgpt)
- New versus edit: the model opens the canvas when it judges it useful, or the user writes "use canvas". — [Introducing canvas](https://openai.com/index/introducing-canvas/)
- Editing an earlier prompt inside Canvas: not documented.

**Cursor (Agent)**
- [official] The Agent is "in sidepane with Cmd+I / Ctrl+I". Checkpoints appear in the "chat timeline". The agent "leaves its changes tinted for review" in the editor. The user restores with "Restore Checkpoint" or "+" on message hover. Restore reverts files only. — [Agent overview (Grok Build docs page that cursor.com redirects to)](https://docs.grok.com/build/agents-window/agent/overview)
- [3P, staff reply 2025-10-17] "editing a previous message reverts all code changes from that point" (intentional). To branch instead, the user picks "Duplicate Chat" in a message's menu, which "will branch from that point and preserve your current conversation and code". — [Cursor forum](https://forum.cursor.com/t/editing-a-previous-chat-message-in-agent-mode-wipes-work-without-warning/137786)

**Replit Agent**
- Chat position: not documented.
- [official] Checkpoints appear in the Agent tab "with descriptions and rollback options". A history icon in the Agent chat opens "a complete timeline of all checkpoints". Rollback restores files, Agent conversations, configuration and environment. The dev database is restored only with the "Database" option. — [Replit docs: Checkpoints and rollbacks](https://docs.replit.com/references/version-control/checkpoints-and-rollbacks.md)
- Editing an earlier prompt, and "new versus edit" controls: not documented.

**Google Stitch**
- [official, 2026-03-18] Stitch has an "AI-native, infinite canvas", voice input, and an "Agent manager" that "tracks your progress and helps you to work on multiple ideas in parallel". — [Introducing "vibe design" with Stitch](https://blog.google/innovation-and-ai/models-and-research/google-labs/stitch-ai-ui-design/)
- [official, 2025-05-20] The launch mentions an "interactive chat", theme selectors, and the ability to "generate multiple variants" of a design. — [Google Developers Blog: Stitch](https://developers.googleblog.com/en/stitch-a-new-way-to-design-uis/)
- [3P][snip] The 2026 redesign groups the chat history into threads. Selecting a thread highlights the related screens. — [Medium hands-on](https://medium.com/design-bootcamp/my-hands-on-walkthrough-of-google-stitchs-biggest-upgrades-yet-b8cb921ccee8)
- Version list, restore, and editing an earlier prompt: not documented.

**Patterns (comparison; synthesis of the findings above, sources cited there)**
- Layout: the artifact sits beside the chat (Claude "beside your conversation", Canvas "separate window", Cursor side pane, Lovable chat on the left and preview on the right). Stitch is the exception, with an infinite canvas and an agent manager for parallel ideas.
- In-artifact prompting supplements the chat: Claude "Edit with Claude" on highlighted text, Canvas highlight plus shortcuts, Stitch "Annotate" plus multi-select of screens.
- Version granularity: one version or checkpoint per AI turn is documented for v0, Lovable and Claude Code. Cursor saves a checkpoint "before making significant changes". Bolt and Replit do not document the granularity. Manual edits do not create versions in v0.
- Two version surfaces: a control on each turn in the chat (v0 version controls, Bolt eye and return-arrow icons, Lovable activity cards, Replit checkpoints in the Agent tab) plus a history list (Bolt clock icon, Lovable History and Bookmarks, Replit timeline). Bolt and Lovable add bookmarks and names.
- Restore semantics: linear append (v0, Lovable); rewind with an alternate branch once new work starts (Replit); files only with the transcript kept (Cursor); a user choice of code, conversation or both (Claude Code). Not documented for Bolt and Canvas.
- Restore scope: the database is excluded in Lovable and Bolt, and opt-in for the dev database in Replit. The transcript stays in Lovable and Cursor, and rolls back in Replit.
- Editing an earlier prompt: "revert and resend", which truncates (Lovable, Cursor), or "branch without loss" (Claude, each branch with its own artifacts; Claude Code fork). Not documented for v0, Bolt, Replit, Canvas and Stitch.
- New versus edit: mostly implicit (the model decides: Canvas trigger, Claude artifact rules). The explicit controls are copy or branch buttons (v0 "Duplicate", formerly "Fork"; Cursor "Duplicate Chat"; Claude "Copy" plus a new chat), templates and "New chat".

### Inferences
- The per-turn version chip in the chat and the history list probably map to the same store (one snapshot or commit per AI turn). The docs of v0, Lovable and Replit tie versions to messages.
- "Revert and resend" (Lovable, Cursor) keeps the model context simple: the truncated transcript matches the restored code. "Branch" (Claude, Claude Code fork, v0 Duplicate) keeps both paths but creates separate contexts.
- A restore that keeps the transcript but reverts the files (Cursor) can leave the model with a chat that describes code that no longer exists. Lovable shows the revert as a new card in the chat, which probably tells the model about the revert.

### Gaps
- No retrieved official source states the chat side (left or right) for v0, Bolt, Claude, Canvas, Cursor or Replit. Lovable's side comes from a leaked prompt.
- Editing or re-running an earlier prompt is not documented for v0, Bolt, Replit, Canvas and Stitch.
- The OpenAI help article on Canvas returned 404 at two URLs. Its toolbar and "Show changes" details come from a search summary only.
- The cursor.com checkpoint URL redirects to a "Grok Build" docs page. I could not explain this redirect, so I treat that page with caution.
- Not covered: Cursor Composer (the 2025 model) and Windsurf/Cascade checkpoints and revert UI. I did not fetch sources for them.
