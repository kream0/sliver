# Edit formats for LLM edits to an existing artifact: reliability, measurements, and "what to keep" instructions

Labels used in every finding:
- **[Measured]**: a number from a benchmark or a log. The model generation is given.
- **[Vendor claim]**: a number from the seller of the tool. The metric is often not defined.
- **[Spec]**: a description of a format, a tool or a prompt.
- **[Opinion]**: an explanation or a recommendation without a number.

Terms used from start to end:
- **whole-file rewrite**: the model re-emits the full artifact.
- **search/replace**: the model gives an exact old block and a new block. Aider calls this format `diff`.
- **unified diff (udiff)**: `-` and `+` lines with context lines, as `git diff` prints them.
- **line-number edit**: the edit names lines by number.
- **named-statement patch**: the model re-emits only the changed top-level units, and the system applies them by name.
- **structured edit ops**: JSON Patch or a JSON function call that carries the edit.
- **apply model**: a second, fast model that merges a lazy snippet into the file (Cursor Apply, Morph, Relace).
- **well-formed rate**: the share of model responses that the parser can apply.

---

## 1. Aider's edit-format benchmarks and leaderboards: success rates, laziness, and which format suits which model

### Takeaway
Aider's data show a shift by model generation. In 2023, whole-file rewrite was the most reliable format for GPT-3.5. With `gpt-4-1106-preview` (GPT-4 Turbo), unified diff cut lazy outputs about 3X. On the 2025 polyglot leaderboard, all top-25 entries use search/replace (`diff`/`diff-fenced`) or architect mode, and well-formed rates are 86.7%-100%.

### Cited Findings

**2023, GPT-3.5 and GPT-4 (page undated; model IDs `0301` and `0613`)**
- [Measured] GPT-3.5 with whole-file rewrite, first attempt: "46% for the February model and only 39% for the June models". — [aider benchmarks](https://aider.chat/docs/benchmarks.html)
- [Measured] GPT-3.5 with search/replace (`diff`), first attempt: the score fell "from 30% down to about 19%" between the February and June models. — [aider benchmarks](https://aider.chat/docs/benchmarks.html)
- [Measured] GPT-4 "gets comparable results with the `whole` and `diff` edit formats". The page gives no GPT-4 percentages in the text. — [aider benchmarks](https://aider.chat/docs/benchmarks.html)
- [Measured] Structured edit ops through the OpenAI functions API (`whole-func`, `diff-func`) "performed worse than the above whole file method, for all the models." GPT-3.5 often ignored the JSON Schema. — [aider benchmarks](https://aider.chat/docs/benchmarks.html)
- [Opinion] "Plain text edit formats worked best." Aider kept `whole` for GPT-3.5 and `diff` for GPT-4, because `whole` "significantly increases costs and latency compared to `diff`". — [aider benchmarks](https://aider.chat/docs/benchmarks.html)

**Unified diff and laziness (page undated; models `gpt-4-1106-preview` and `gpt-4-0613`)**
- [Measured] Refactoring benchmark: 89 Python refactoring tasks from 9 open-source repositories. — [aider unified diffs](https://aider.chat/docs/unified-diffs.html)
- [Measured] GPT-4 Turbo (`gpt-4-1106-preview`): search/replace scored 20%, with lazy comments on 12 tasks. Unified diff scored 61%, with lazy comments on 4 tasks. Aider reports about 3X less laziness. — [aider unified diffs](https://aider.chat/docs/unified-diffs.html)
- [Measured] June GPT-4 (`gpt-4-0613`): search/replace 26%, unified diff 59%. 28% of the benchmark files exceed the 8k context window, so this model can score 72% at most. — [aider unified diffs](https://aider.chat/docs/unified-diffs.html)
- [Measured] Aider detected laziness by counting new comments that contain "…". Quoted examples: "…add logic here…" and "…include original method body…". — [aider unified diffs](https://aider.chat/docs/unified-diffs.html)
- [Measured] Without the "high level diff" prompt (edit whole functions or blocks, not single lines), editing errors increased by 30-50%. — [aider unified diffs](https://aider.chat/docs/unified-diffs.html)
- [Measured] With flexible patching disabled, editing errors increased 9X on the Exercism benchmark. — [aider unified diffs](https://aider.chat/docs/unified-diffs.html)
- [Measured] Emotional appeals in the prompt (blind user, tip) gave worse scores for both search/replace and unified diff. — [aider unified diffs](https://aider.chat/docs/unified-diffs.html)
- [Opinion] Aider's explanation: the rigid `patch` program seems to encourage rigor. GPT then acts as if it writes data for a program, not text for a person. — [aider unified diffs](https://aider.chat/docs/unified-diffs.html)
- [Spec] Aider's udiff design: familiar (`git diff`), no JSON escaping (aider calls it error-prone for source code), no line numbers (aider says GPT is poor at line numbers), each hunk treated as a search-and-replace, flexible patching (normalize hunks, relative indentation, split large hunks, vary context). — [aider unified diffs](https://aider.chat/docs/unified-diffs.html)

**Edit-format list (current docs page)**
- [Spec] `whole` is "the simplest possible editing format" but "can be slow and costly because the LLM has to return the entire file even if just a few lines are edited." — [aider edit formats](https://aider.chat/docs/more/edit-formats.html)
- [Spec] `diff` (search/replace with merge-conflict-like markers) is efficient because "the model only needs to return parts of the file which have changes." — [aider edit formats](https://aider.chat/docs/more/edit-formats.html)
- [Spec] `diff-fenced` is "primarily used with the Gemini family of models, which often fail to conform to the fencing approach specified in the diff format." — [aider edit formats](https://aider.chat/docs/more/edit-formats.html)
- [Spec] `udiff` "was mainly used to the GPT-4 Turbo family of models, because it reduced their 'lazy coding' tendencies", that is, elided sections replaced by comments like "# … original code here …". — [aider edit formats](https://aider.chat/docs/more/edit-formats.html)
- [Spec] `editor-diff` and `editor-whole` serve architect mode: the architect describes the change in plain text, and "the editor interprets those instructions to produce the syntactically correct diff or whole edits." — [aider edit formats](https://aider.chat/docs/more/edit-formats.html)

**Architect/editor (2024-09-26; o1, GPT-4o, Claude 3.5 Sonnet, DeepSeek)**
- [Measured] o1-preview as architect with o1-mini or DeepSeek as editor, `whole` format: 85.0%. o1-preview alone with `diff`: 79.7%. — [aider architect](https://aider.chat/2024/09/26/architect.html)
- [Measured] claude-3.5-sonnet as architect and editor, `diff`: 80.5%, against 77.4% alone. gpt-4o paired with itself, `diff`: 75.2%, against 71.4% alone. o1-mini with DeepSeek editor, `whole`: 71.4%, against 61.1% alone. gpt-4o-mini with itself, `whole`: 60.2%, against 55.6% alone. — [aider architect](https://aider.chat/2024/09/26/architect.html)
- [Opinion] One prompt that asks for a solution and for well-formed edits splits the model's attention. Reasoning models such as o1-preview often fail to produce well-formatted edit instructions (paraphrase). — [aider architect](https://aider.chat/2024/09/26/architect.html)
- [Opinion] The `whole` editor gave the top scores but is slow, and probably not practical for interactive use (paraphrase). — [aider architect](https://aider.chat/2024/09/26/architect.html)

**Polyglot leaderboard (225 Exercism exercises in C++, Go, Java, JavaScript, Python, Rust; page undated; newest entries are GPT-5 and DeepSeek-V3.2-Exp, so 2025)**
- [Measured] Percent correct / edit format / well-formed rate:
  - gpt-5 (high): 88.0%, `diff`, 91.6%. gpt-5 (medium): 86.7%, `diff`, 88.4%. gpt-5 (low): 81.3%, `diff`, 86.7%.
  - o3-pro (high): 84.9%, `diff`, 97.8%. o3 (high): 81.3%, `diff`, 94.7%.
  - o3 (high) + gpt-4.1 as editor: 78.2%, architect, 100.0%.
  - gemini-2.5-pro-preview-06-05 (32k think): 83.1%, `diff-fenced`, 99.6%. Same model, default think: 79.1%, `diff-fenced`, 100.0%.
  - claude-opus-4-20250514: 72.0% (32k thinking) and 70.7% (no think), `diff`, well-formed 97.3% and 98.7%.
  - claude-3-7-sonnet-20250219 (no thinking): 60.4%, `diff`, 93.3%.
  - DeepSeek-V3.2-Exp: Reasoner 74.2% (`diff`, 97.3%); Chat 70.2% (`diff`, 98.2%). DeepSeek R1 (0528): 71.4%, `diff`, 94.6%.
  - Source for all rows: [aider leaderboards](https://aider.chat/docs/leaderboards/)
- [Measured] No top-25 entry uses `whole`. The leaderboard lists four formats: `diff`, `diff-fenced`, `whole`, `architect`. — [aider leaderboards](https://aider.chat/docs/leaderboards/)
- [Spec] Aider's whole-file prompt says: "To suggest changes to a file you MUST return the entire content of the updated file." and "*NEVER* skip, omit or elide content from a *file listing* using "..." or by adding comments like "... rest of code..."!" — [aider wholefile_prompts.py](https://raw.githubusercontent.com/Aider-AI/aider/main/aider/coders/wholefile_prompts.py)
- [Measured, secondary] Can Bölük cites aider for a GPT-4 Turbo gain from 26% to 59% by format change alone. Aider's own page gives 26%→59% to `gpt-4-0613` and 20%→61% to `gpt-4-1106-preview` (GPT-4 Turbo). Cite aider, not the secondary source. — [Stencil / Bölük](https://blog.can.ac/2026/02/12/the-harness-problem); [aider unified diffs](https://aider.chat/docs/unified-diffs.html)

### Inferences
- The best format depends on the model generation. Whole-file rewrite won for weak 2023 models. Search/replace is the default for strong 2025 models.
- Laziness ("... rest unchanged") was a strong problem for GPT-4 Turbo. The format and the prompt both changed it. No newer aider laziness benchmark exists in the sources I read.
- A well-formed rate under 100% stays common in 2025. GPT-5 (high) produced malformed edits in about 8% of cases (91.6% well-formed). An edit pipeline needs a parse check and a retry path.
- Architect mode helped 2024 models a lot. For o3 (high) in 2025, architect (78.2%) scored lower than solo `diff` (81.3%). This is one data point, and the cost differs.
- High-level edits (whole functions or blocks) reduced errors by 30-50% for GPT-4 Turbo. This supports edits by whole named unit, not by single line.

### Gaps
- The leaderboard does not compare formats for the same 2025 model. I found no 2025 head-to-head of `whole` against `diff` in aider's data.
- The two aider benchmark pages show no publication date on the page. I give the model IDs instead.
- Aider's current edit-formats page does not mention a `patch` (V4A) format. I did not check whether aider supports it.

---

## 2. Vendor guidance: OpenAI (apply_patch, V4A), Anthropic (text editor tool), Google (Gemini)

### Takeaway
OpenAI and Anthropic both anchor edits on content, not on line numbers. OpenAI says GPT-4.1 was extensively trained on its V4A patch format. OpenAI says GPT-5.1 was post-trained on coding tools, and reports a 35% lower failure rate for the named `apply_patch` tool. Anthropic's `str_replace` needs an exact, unique match and gives no reliability number. I found no official Google guidance; aider's data show Gemini needs a fence variant.

### Cited Findings

**OpenAI, GPT-4.1 prompting guide (GPT-4.1 generation)**
- [Opinion] "accurate and well-formed diff generation is a critical capability to power coding-related tasks." The GPT-4.1 family has better diff capability than earlier GPT models. — [OpenAI GPT-4.1 prompting guide](https://developers.openai.com/cookbook/examples/gpt4-1_prompting_guide)
- [Spec] OpenAI open-sources one format "on which the model has been extensively trained" (V4A). A patch sits between `*** Begin Patch` and `*** End Patch`. Each file section starts with `*** [ACTION] File: [path]`, where ACTION is Add, Update or Delete. Removed lines start with `-`, new lines with `+`. — [OpenAI GPT-4.1 prompting guide](https://developers.openai.com/cookbook/examples/gpt4-1_prompting_guide)
- [Spec] Context: "By default, show 3 lines of code immediately above and 3 lines immediately below each change." The `@@` line names the class or function of the snippet. Several `@@` lines can narrow down repeated code. — [OpenAI GPT-4.1 prompting guide](https://developers.openai.com/cookbook/examples/gpt4-1_prompting_guide)
- [Spec] "we do not use line numbers in this diff format, as the context is enough to uniquely identify code." — [OpenAI GPT-4.1 prompting guide](https://developers.openai.com/cookbook/examples/gpt4-1_prompting_guide)
- [Opinion, no number] Two other formats "had high success rates": aider's SEARCH/REPLACE and a pseudo-XML format (`<edit>`, `<file>`, `<old_code>`, `<new_code>`, no escaping). Both use no line numbers and give the exact old code and the exact new code between clear delimiters. The appendix gives no measured numbers. — [OpenAI GPT-4.1 prompting guide](https://developers.openai.com/cookbook/examples/gpt4-1_prompting_guide)

**OpenAI, GPT-5.1 prompting guide (GPT-5.1 generation)**
- [Vendor claim] "In testing, the named function decreased apply_patch failure rates by 35%." This is a relative reduction. The guide states no baseline rate. — [OpenAI GPT-5.1 prompting guide](https://developers.openai.com/cookbook/examples/gpt-5/gpt-5-1_prompting_guide)
- [Spec] GPT-5.1 "has been post-trained on specific tools that are commonly used in coding use cases." The developer passes `tools=[{"type": "apply_patch"}]`. The tool runs as a freeform function call, not a JSON call. Operations are `create_file`, `update_file`, `delete_file`. The app answers with `apply_patch_call_output` and a status of `completed` or `failed`. — [OpenAI GPT-5.1 prompting guide](https://developers.openai.com/cookbook/examples/gpt-5/gpt-5-1_prompting_guide)
- [Spec, from search snippet only] The apply_patch guide says the developer's harness parses and applies the V4A diff; reference code is in the Agents SDKs. I did not fetch the page body. — [OpenAI apply_patch guide](https://developers.openai.com/api/docs/guides/tools-apply-patch)

**Anthropic, text editor tool (current docs, Claude 4 and later)**
- [Spec] Commands: `view`, `str_replace`, `create`, `insert`. For `str_replace`, `old_str` "must match exactly, including whitespace and indentation". `insert` takes `insert_line`: "The line number after which to insert the text (0 for beginning of file)". — [Anthropic text editor tool](https://platform.claude.com/docs/en/agents-and-tools/tool-use/text-editor-tool)
- [Spec] Recommended error results: "Error: Found 3 matches for replacement text. Please provide more context to make a unique match." and "Error: No match found for replacement. Please check your text and try again." — [Anthropic text editor tool](https://platform.claude.com/docs/en/agents-and-tools/tool-use/text-editor-tool)
- [Opinion] Implementation warnings: create backups, validate inputs, and "Unique matching: Make sure replacements match exactly one location to avoid unintended edits." — [Anthropic text editor tool](https://platform.claude.com/docs/en/agents-and-tools/tool-use/text-editor-tool)
- [Spec] The `view` result prepends line numbers ("1: def is_prime(n):"). The docs say line numbers "are not required, but they are essential" for `view_range` and `insert_line`. — [Anthropic text editor tool](https://platform.claude.com/docs/en/agents-and-tools/tool-use/text-editor-tool)
- [Spec] Versions: `text_editor_20241022` (Claude Sonnet 3.5, with `undo_edit`); `text_editor_20250124` ("optimized for Claude Sonnet 3.7"); `text_editor_20250429` for Claude 4 "removes the `undo_edit` command"; `text_editor_20250728` adds `max_characters` and is the type "for Claude 4 and later models". The tool adds 745 input tokens (Claude 4.6 and earlier) or 974 input tokens (Claude 4.7 and later). — [Anthropic text editor tool](https://platform.claude.com/docs/en/agents-and-tools/tool-use/text-editor-tool)
- [Gap in source] The Anthropic page gives no success rate or failure rate for `str_replace`. — [Anthropic text editor tool](https://platform.claude.com/docs/en/agents-and-tools/tool-use/text-editor-tool)

**Google / Gemini (indirect evidence only)**
- [Spec] Aider uses `diff-fenced` for Gemini because Gemini models "often fail to conform to the fencing approach specified in the diff format." — [aider edit formats](https://aider.chat/docs/more/edit-formats.html)
- [Measured, 2025] With `diff-fenced`, Gemini 2.5 Pro previews reach 92.4% (03-25), 97.3% (05-06), 99.6% and 100.0% (06-05) well-formed rates. — [aider leaderboards](https://aider.chat/docs/leaderboards/)
- [Measured, 2025] Gemini 2.5 Flash with search/replace on Diff-XYZ: Apply 0.95, Anti-Apply 0.85, Diff Generation 0.88 exact match. — [Diff-XYZ, arXiv 2510.12487v2](https://arxiv.org/html/2510.12487v2)

### Inferences
- The vendors converge on content anchors (context lines, exact old text) and away from line numbers. Anthropic shows line numbers only as a reading aid and for insertion.
- OpenAI says it trained GPT-4.1 on V4A. A model probably performs best on the edit format it was trained on. Bölük's patch failure rates for non-OpenAI models (section 4) support this inference.
- Both tool formats target files in a workspace. An app that edits an in-memory DSL document must implement the matching and the error messages itself.

### Gaps
- I did not check the Gemini CLI edit tool or any Google prompting guide. I found no official Google guidance on edit formats.
- OpenAI gives no absolute apply_patch failure rate. The "35%" has no stated baseline.
- I did not fetch the canonical V4A grammar file in the Codex repository.

---

## 3. Fast-apply models (Cursor Apply, Morph, Relace): why a separate apply step, and accuracy

### Takeaway
Cursor split editing into "planning" (a frontier model) and "applying" (a fine-tuned fast model). The reasons: diffs give the model fewer tokens to think, models saw fewer diffs than full files, and models count lines badly. The apply step is a whole-file rewrite done fast through speculative decoding. Accuracy figures exist only as vendor claims without a defined metric.

### Cited Findings

**Cursor, "Editing Files at 1000 Tokens per Second" (Aman Sanger, 2024-05-14; GPT-4 Turbo, GPT-4o, Claude 3 family, Llama-3-70b)**
- [Opinion] "Difficult code edits can be broken down into two stages: **planning**, and **applying**." — [Cursor blog](https://cursor.com/blog/instant-apply)
- [Opinion] Three reasons why models struggle with diffs: "Diffs force the model to think in fewer tokens"; models likely saw more full files than diffs; "Models are notoriously bad at counting line numbers." — [Cursor blog](https://cursor.com/blog/instant-apply)
- [Spec] For its diff baselines, Cursor used search/replace hunks based on aider's format, with redundant `-` and `+` markers for robust parsing. — [Cursor blog](https://cursor.com/blog/instant-apply)
- [Measured, no exact percentages] Eval: about 450 full-file edits on files under 400 lines, graded by Claude 3 Opus. "Most models fail to output accurate diffs, with the exception of Claude Opus." Claude 3 Sonnet beat GPT-4 Turbo. GPT-4o scored about the same as GPT-4 Turbo. The fine-tuned Llama-3-70b "almost matches claude-3-opus-diff and outperforms gpt-4-turbo and gpt-4o." — [Cursor blog](https://cursor.com/blog/instant-apply)
- [Measured] Speculative edits: "It is equivalent to a full-file-rewrite, while being up to 9x faster." About 1,000 tokens/s (about 3,500 chars/s) on the 70B model. That is about 13x faster than vanilla Llama-3-70b and about 9x faster than Cursor's earlier GPT-4 speculative-edits deployment. — [Cursor blog](https://cursor.com/blog/instant-apply)
- [Spec] The 400-line limit is the scope of the eval set, not a threshold. Long-context training up to 2,500 lines was in progress. — [Cursor blog](https://cursor.com/blog/instant-apply)

**Morph Fast Apply (current docs, 2025-2026)**
- [Spec] Inputs: an instruction, the original code, and an update snippet, wrapped in `<instruction>`, `<code>`, `<update>`. Unchanged sections use `// ... existing code ...`. The instruction should be first person ("I will add async/await error handling."), not "Change this function." — [Morph apply docs](https://docs.morphllm.com/models/apply)
- [Vendor claim] The model is "a 7B model trained specifically on code merging, served on custom CUDA kernels with speculative decoding." morph-v3-fast: 10,500+ tok/s, 96% accuracy. morph-v3-large: 2,500+ tok/s, 98%. `auto`: about 98%. The page does not define "accuracy". — [Morph apply docs](https://docs.morphllm.com/models/apply)
- [Opinion] Search/replace "requires a separate tool call for each edit chunk"; full-file rewrites are "slow and expensive"; "Fast Apply handles all edits to a file in a single call." — [Morph apply docs](https://docs.morphllm.com/models/apply)
- [Opinion] "Full-file rewrites waste tokens and introduce unrelated changes." — [Morph llms-full.txt](https://www.morphllm.com/llms-full.txt)
- [Vendor claim] Morph's best-practices post says the apply model "is correct 98% of the time", with no baseline. — [Morph llms-full.txt](https://www.morphllm.com/llms-full.txt)

**Relace**
- No verified source. The Continue blog post on Relace returned HTTP 404. See Gaps.

### Inferences
- The apply model does not remove the whole-file rewrite. It moves the rewrite from the expensive model to a cheap fast model. The expensive model then writes a lazy snippet.
- The apply model must guess where an ambiguous snippet goes. Morph's "reapply" retry path suggests that mis-merges occur in practice.
- For a DSL whose own semantics merge statements by name, the merge is deterministic. Such a DSL does not need an apply model.

### Gaps
- Relace accuracy (search snippets gave "~98%") and speed ("10,000 tok/s") are unverified. The Continue post returned 404, and I did not fetch the Relace docs.
- Morph's "92% to 98% with the instruction field" figure appeared only in a search snippet of its glossary. I could not confirm it.
- A Continue/Morph figure "<1% failure for lazy snippet + apply model, against 25%+ for a structured diff format" appeared only in a search snippet. The page returned 404. Treat it as unverified.
- I did not read the critique "Fast Apply Models are Already Dead" (pashpashpash Substack).
- No independent benchmark of apply models exists in the sources I read.

---

## 4. Evidence on edit-format failure modes

### Takeaway
In 2026 measurements, search/replace failures come mostly from anchor text that the model did not reproduce (hallucinated content, or line numbers pasted into the anchor). Whitespace near-misses were rare. Bölük measured Codex-style patch failure rates of 46.2% (GLM-4.7) and 50.7% (Grok 4). Line-ID formats (hashline) help some models and hurt others. The gap between models is larger than the gap between formats.

### Cited Findings

**Wrong anchor text (search/replace, str_replace)**
- [Measured, 2026; gpt-4.1-mini, gemini-3-flash-preview, qwen3.5-397b-a17b; 20 tasks per language; small sample] Of 20 failed replace-mode edits: 1 had trailing whitespace, about 8 included line numbers in `old_string`, about 11 had hallucinated content. — [nwyin, dev.to](https://dev.to/nwyin/hashline-vs-replace-does-the-edit-format-matter-15n2)
- [Measured, same study] Across 114 successful and 20 failed replace edits, the fuzzy-matching (trim) cascade never fired. The author concludes that current models either reproduce the text exactly or produce unrelated content. — [nwyin, dev.to](https://dev.to/nwyin/hashline-vs-replace-does-the-edit-format-matter-15n2)
- [Measured, GPT-4 Turbo era] Contrast: disabling aider's flexible patching gave 9X more editing errors. — [aider unified diffs](https://aider.chat/docs/unified-diffs.html)
- [Opinion] str_replace "must reproduce every character perfectly, including whitespace and indentation". The common error is "String to replace not found in file". — [Stencil / Bölük](https://blog.can.ac/2026/02/12/the-harness-problem)

**Ambiguous anchors (multiple matches)**
- [Spec] Anthropic recommends an error result for multiple matches and asks for "a unique match". — [Anthropic text editor tool](https://platform.claude.com/docs/en/agents-and-tools/tool-use/text-editor-tool)
- [Spec] V4A uses `@@` class or function lines to disambiguate repeated code. — [OpenAI GPT-4.1 prompting guide](https://developers.openai.com/cookbook/examples/gpt4-1_prompting_guide)
- [Opinion + Measured] Aider says whole-function hunks are less likely to match unrelated code. Without this prompt, editing errors rose by 30-50% (GPT-4 Turbo). — [aider unified diffs](https://aider.chat/docs/unified-diffs.html)

**Format not followed, or not trained**
- [Measured, 2026] "Grok 4's patch failure rate in our benchmark was 50.7%" and "GLM-4.7's was 46.2%" (Codex-style patch format). — [Stencil / Bölük](https://blog.can.ac/2026/02/12/the-harness-problem)
- [Measured, 2025] Well-formed rates on aider polyglot range from 86.7% (gpt-5 low) to 100% (see section 1). — [aider leaderboards](https://aider.chat/docs/leaderboards/)
- [Measured, 2023] JSON function-call edit formats scored worse than whole-file rewrite for all GPT-3.5 and GPT-4 models. — [aider benchmarks](https://aider.chat/docs/benchmarks.html)
- [Opinion] Aider calls JSON escaping error-prone for source code. — [aider unified diffs](https://aider.chat/docs/unified-diffs.html)

**Line numbers and diff headers**
- [Opinion, 2024] "Models are notoriously bad at counting line numbers." — [Cursor blog](https://cursor.com/blog/instant-apply)
- [Opinion, GPT-4 era] Aider says GPT is poor at line numbers, so its udiff omits them. — [aider unified diffs](https://aider.chat/docs/unified-diffs.html)
- [Measured, 2025; Diff-XYZ, JetBrains Research, 1,000 commits, 5 languages] Exact-match scores (Apply / Anti-Apply / Diff Generation):
  - GPT-4.1: udiff 0.90 / 0.88 / 0.81; search/replace 0.96 / 0.93 / 0.95.
  - Claude 4 Sonnet: udiff 0.95 / 0.82 / 0.82; search/replace 0.97 / 0.87 / 0.94.
  - GPT-4.1 nano: udiff 0.37 / 0.02 / 0.50; search/replace 0.54 / 0.01 / 0.07.
  - Qwen2.5-Coder-32B: udiff 0.84 / 0.87 / 0.23; search/replace 0.92 / 0.85 / 0.68.
  - Qwen2.5-Coder-7B: search/replace 0.75 / 0.71 / 0.28.
  - Source: [Diff-XYZ, arXiv 2510.12487v2](https://arxiv.org/html/2510.12487v2)
- [Measured, 2025] The verbose `udiff-l` variant (ADD/DEL/CON markers) performs poorly, for example 0.01 exact match for GPT-4o on Diff Generation. — [Diff-XYZ](https://arxiv.org/html/2510.12487v2)
- [Opinion, paper conclusion] "search-replace is the most effective representation overall, especially for larger models." Small open models "still struggle regardless of representation." The best format depends on model scale and on the task. — [Diff-XYZ](https://arxiv.org/html/2510.12487v2)
- [Opinion, paper hypothesis] Standard `@@ -a,b +c,d @@` headers may act as scaffolding that helps the model order hunks. Search/replace avoids global constraints such as line numbers and hunk lengths, so an error in one edit does not invalidate the others (paraphrase). — [Diff-XYZ](https://arxiv.org/html/2510.12487v2)

**Line-ID anchors (hashline): conflicting results**
- [Spec] Hashline tags each line with a 2-3 character content hash, for example `1:a3|function hello() {`. Edits reference the tags. If the file changed, the edit is "rejected before anything gets corrupted." The author argues that a model should not have to "reproduce content it already saw". — [Stencil / Bölük](https://blog.can.ac/2026/02/12/the-harness-problem)
- [Measured, 2026-02-12; JavaScript (React files), mutation-based bug fixes, 180 tasks × 3 runs per model, 16 models] "Grok Code Fast 1 went from 6.7% to 68.3%"; "largest gain GPT-5.1 Codex Mini, 60.0% → 77.5%"; "+15pts avg over patch, 16 models". — [Stencil / Bölük](https://blog.can.ac/2026/02/12/the-harness-problem)
- [Measured, same post; column headers reconstructed by the fetch tool; the post does not define the meaning of Δ] Δ vs patch / Δ vs replace / output tokens: Claude Sonnet 4.5 +14.4 / +3.3 / −24%; Claude Haiku 4.5 +13 / +11.3 / −22%; Gemini 3 Flash +8 / +11.3 / −21%; GPT-5.2 Codex +4.6 / −0.4 / +26%; DeepSeek V3.2 −5 / −8.3 / +20%; Grok Code Fast 1 +64.6 / +4.6 / −49%. — [Stencil / Bölük](https://blog.can.ac/2026/02/12/the-harness-problem)
- [Data-quality note] The post's numbers do not agree with each other. 6.7%→68.3% is +61.6 points, but the table prints +64.6. The text calls GPT-5.1 Codex Mini (+17.5 points in the text, +20.3 in the table) the "largest gain", but the table shows larger gains. The post does not define the baseline of the Δ columns. — [Stencil / Bölük](https://blog.can.ac/2026/02/12/the-harness-problem)
- [Measured, 2026 (post dated "Mar 23", year inferred); Python, TypeScript, Rust; 20 tasks per language; one-shot; no LSP feedback. The author says Bölük's setup used LSP feedback and suspects that it confounds those results] Replace against hashline: gemini-3-flash Python 95% vs 70%, TypeScript 80% vs 85%, Rust 95% vs 90%. qwen3.5-397b Python 90% vs 85%, TypeScript 85% vs 85%, Rust 85% vs 90%. gpt-4.1-mini Python 65% vs 50%, TypeScript 75% vs 70%, Rust 45% vs 55%. — [nwyin, dev.to](https://dev.to/nwyin/hashline-vs-replace-does-the-edit-format-matter-15n2)
- [Opinion] The replication author concludes that neither format is clearly better. He also says the model gap (about 90%+ for gemini-3-flash against 55-65% for gpt-4.1-mini) is much larger than the format gap. — [nwyin, dev.to](https://dev.to/nwyin/hashline-vs-replace-does-the-edit-format-matter-15n2)

**Edits applied to a stale copy**
- [Spec] Hashline rejects an edit when the file changed since the model read it. — [Stencil / Bölük](https://blog.can.ac/2026/02/12/the-harness-problem)
- [Opinion] Morph's sample prompt: "Read the target file (or a slice) before editing unless you're creating it from scratch." — [Morph llms-full.txt](https://www.morphllm.com/llms-full.txt)
- [Spec] Anthropic's documented workflow has Claude `view` the file before `str_replace`. — [Anthropic text editor tool](https://platform.claude.com/docs/en/agents-and-tools/tool-use/text-editor-tool)

**Partial rewrites that drop parts (elision, laziness)**
- [Measured, GPT-4 Turbo] Lazy comments on 12 of 89 tasks with search/replace, 4 of 89 with unified diff. — [aider unified diffs](https://aider.chat/docs/unified-diffs.html)
- [Spec] Aider's whole-file prompt forbids "..." and "... rest of code..." placeholders. — [aider wholefile_prompts.py](https://raw.githubusercontent.com/Aider-AI/aider/main/aider/coders/wholefile_prompts.py)
- [Opinion] Full-file rewrites "introduce unrelated changes". — [Morph llms-full.txt](https://www.morphllm.com/llms-full.txt)

### Inferences
- Exact-anchor formats now fail mostly on content that the model did not copy, not on whitespace. A format that needs no copied anchor text removes the largest failure class. Line-ID anchors and name anchors both do this.
- Line numbers in the model's view can leak into its anchors (about 8 of 20 failures in one small study). If the app shows the document with line numbers, the format must accept or strip them.
- Fuzzy matching was useful for 2023-2024 models (9X fewer errors). One small 2026 study saw it never fire. Its value probably decreased with newer models.
- A format choice measured on one model does not transfer. In Bölük's table, DeepSeek V3.2 is the only model with a negative Δ against patch (−5). Three others are slightly negative against replace (Grok 4 Fast −0.4, Qwen Turbo −1.7, GPT-5.2 Codex −0.4).

### Gaps
- I found no measurement of **duplicated definitions** (an edit that inserts a second copy of a function instead of replacing it).
- I found no measurement of how often edits hit a **stale copy**. Only design defences exist (hashline rejection, read-before-edit rules).
- I did not check Cline's published diff-edit failure statistics. I did not check CanItEdit, EditEval or CodeEditorBench; these are "not checked", not "no evidence".
- I found no LLM measurement for RFC 6902 JSON Patch. The only structured-edit evidence is aider's 2023 function-call result (GPT-3.5/GPT-4).

---

## 5. Best format for a line-based declarative DSL (`name = expression`, later statements override earlier ones by name), and size thresholds

### Takeaway
No source measures edit formats on such a DSL. The indirect evidence points to **named-statement patches**: they need no copied anchor text, no line numbers and no escaping, they edit whole units, and their errors stay local. Full rewrite stays a valid fallback for short documents and weak models. No source gives a size threshold.

### Cited Findings
- [Measured, GPT-4 Turbo] Edits at the level of whole functions or blocks cut editing errors: without this prompt, errors rose by 30-50%. — [aider unified diffs](https://aider.chat/docs/unified-diffs.html)
- [Measured, 2025] Search/replace beats unified diff for large models (GPT-4.1 Diff Generation 0.95 against 0.81). For GPT-4.1 nano, search/replace Diff Generation fell to 0.07, against 0.50 for udiff. — [Diff-XYZ](https://arxiv.org/html/2510.12487v2)
- [Opinion, paper] Formats without global constraints keep errors local: an error in one edit does not invalidate the others. — [Diff-XYZ](https://arxiv.org/html/2510.12487v2)
- [Measured, 2026] Most replace failures come from hallucinated anchor content and from line numbers in the anchor. — [nwyin, dev.to](https://dev.to/nwyin/hashline-vs-replace-does-the-edit-format-matter-15n2)
- [Opinion] A model should not have to "reproduce content it already saw". — [Stencil / Bölük](https://blog.can.ac/2026/02/12/the-harness-problem)
- [Spec, from search summaries of a2ui.org; pages not read verbatim] Google's A2UI generative-UI protocol keeps components in a flat list that references children by ID. An agent adds a component with a new ID, updates one by sending an existing ID with new properties, and removes one by dropping its ID from the parent's children list. The message is `surfaceUpdate` in v0.8 and `updateComponents` in v0.9. The `/concepts/components/` page now redirects to `/concepts/catalogs/`. — [A2UI components (redirects)](https://a2ui.org/concepts/components/); [A2UI messages v0.9](https://a2ui.org/reference/messages/)
- [Spec, from search summary] A Rust A2UI crate implements upsert by ID: a component with an existing ID replaces the old one; a removal deletes by ID. — [a2ui-base crate](https://docs.rs/crate/a2ui-base/0.2.0/source/src/model/components_model.rs)
- [Measured, vendor benchmark] OpenUI Lang, "a compact, streaming-first language for model-generated UI", used 4,800 tokens across seven scenarios, against 10,180 for Vercel JSON-Render and 9,948 for Thesys C1 JSON (−52.8% and −51.7%; tiktoken GPT-5 encoder). — [OpenUI README](https://raw.githubusercontent.com/thesysdev/openui/main/README.md)
- [Measured, 2023] Whole-file rewrite was the most reliable format for GPT-3.5. — [aider benchmarks](https://aider.chat/docs/benchmarks.html)
- [Measured, 2024] With 2024 models, a `whole` editor gave the top architect score (85.0%), but aider calls it slow for interactive use. — [aider architect](https://aider.chat/2024/09/26/architect.html)

### Comparison of the formats (each cell cites its source)

| Format | Anchor | Best measured evidence (model generation) | Main failure modes | Source |
|---|---|---|---|---|
| Whole-file rewrite | none | Most reliable for GPT-3.5 (2023); top architect editor score 85.0% (o1 era, 2024); absent from the 2025 polyglot top 25 | Elision ("... rest of code..."), unrelated changes, cost and latency grow with file size | [aider benchmarks](https://aider.chat/docs/benchmarks.html); [aider architect](https://aider.chat/2024/09/26/architect.html); [aider leaderboards](https://aider.chat/docs/leaderboards/); [Morph](https://www.morphllm.com/llms-full.txt) |
| Search/replace | exact old text | Diff Generation 0.95 (GPT-4.1), 0.94 (Claude 4 Sonnet), 0.07 (GPT-4.1 nano); default for 2025 polyglot leaders, well-formed 86.7-100% | Hallucinated anchor, line numbers in anchor, multiple matches | [Diff-XYZ](https://arxiv.org/html/2510.12487v2); [aider leaderboards](https://aider.chat/docs/leaderboards/); [nwyin](https://dev.to/nwyin/hashline-vs-replace-does-the-edit-format-matter-15n2) |
| Unified diff | context lines (aider drops line numbers) | 3X less lazy than search/replace on GPT-4 Turbo (61% vs 20%); below search/replace on 2025 large models | Rigid syntax; needs flexible patching (9X more errors without, GPT-4 Turbo) | [aider unified diffs](https://aider.chat/docs/unified-diffs.html); [Diff-XYZ](https://arxiv.org/html/2510.12487v2) |
| Line-number edit | line numbers | No positive measurement found | "notoriously bad at counting line numbers" (opinion) | [Cursor](https://cursor.com/blog/instant-apply) |
| Line-ID (hashline) | per-line content hash | +15 points avg over patch on 16 models (JavaScript only); mixed results in a replication | Inconsistent numbers in the source; hurt Python in replication | [Stencil / Bölük](https://blog.can.ac/2026/02/12/the-harness-problem); [nwyin](https://dev.to/nwyin/hashline-vs-replace-does-the-edit-format-matter-15n2) |
| Named-unit patch | the unit's name | No direct measurement; closest prior art is A2UI upsert by ID (search summary, not read) | Not measured (see Inferences) | [A2UI](https://a2ui.org/concepts/components/) |
| JSON Patch / function-call ops | JSON paths or fields | Worse than whole-file rewrite for all GPT-3.5/GPT-4 models (2023) | JSON escaping, schema not followed | [aider benchmarks](https://aider.chat/docs/benchmarks.html); [aider unified diffs](https://aider.chat/docs/unified-diffs.html) |
| Vendor tools (str_replace, apply_patch/V4A) | exact old text / context lines with `@@` | apply_patch: −35% failures with the named tool (GPT-5.1, no baseline); Codex-style patch failure 50.7% (Grok 4) and 46.2% (GLM-4.7) | Exact match needed; untrained models fail on the patch syntax | [OpenAI GPT-5.1 guide](https://developers.openai.com/cookbook/examples/gpt-5/gpt-5-1_prompting_guide); [Anthropic](https://platform.claude.com/docs/en/agents-and-tools/tool-use/text-editor-tool); [Stencil / Bölük](https://blog.can.ac/2026/02/12/the-harness-problem) |
| Apply model (Cursor, Morph, Relace) | lazy snippet with `// ... existing code ...` | Vendor claims 96-98% (metric undefined); Cursor: fine-tuned Llama-3-70b "almost matches" Claude 3 Opus diffs (2024) | Snippet ambiguity, mis-merge ("reapply") | [Morph](https://docs.morphllm.com/models/apply); [Cursor](https://cursor.com/blog/instant-apply) |

### Inferences
These points are my reasoning from the findings above. No source tests them on this DSL.
- **The DSL's own semantics are the apply step.** "Later statements override earlier ones by name" means a patch is a list of normal statements. The system applies it deterministically. The model copies no anchor text, counts no lines and escapes no JSON. This removes the main 2026 failure classes (hallucinated anchors, line numbers in anchors).
- **A named-statement patch is a "high-level" edit.** Each statement is a whole unit, like a whole function in aider's prompt. Each statement stands alone, so one bad statement does not invalidate the others (Diff-XYZ's "local errors" point).
- **A2UI shows the same design in a generative-UI protocol.** It uses flat units with IDs, upsert by ID, and removal by dropping a reference.
- **Risks specific to named-statement patches, with checks:**
  - A misspelled name creates a new statement instead of an override. Check: flag any new name that no other statement references. Flag any reference to a name that does not exist.
  - Omission cannot express a deletion. Use an explicit deletion marker, or deletion by removing the reference (section 6).
  - The model may re-emit unchanged statements. This is safe under override semantics but costs tokens and can carry silent drift. Check: compare each emitted statement to the current one, and log no-op statements.
  - The model may read a stale copy. An append-only override log grows. Show the model the folded current document (one statement per name, in final form) after each turn, not the raw log.
- **Full rewrite of a short document is a valid fallback.** It was the safest format for GPT-3.5 in 2023. Diff-XYZ shows that small models fail at diff generation; it does not test whole-file rewrite. It needs an elision check and a check for dropped names (section 6).
- **Search/replace adds nothing when every unit has a name.** It re-introduces exact-anchor failures. It helps only for a change inside a very long expression.
- **Size threshold.** The output cost of a full rewrite grows with document length. The cost of a named-statement patch grows with the size of the change. I found no number for the crossover. A practical rule: patch by name when the change touches a few statements; rewrite when it touches most statements or reorders the document. Measure the crossover on the target model.
- **Model choice matters more than format.** The model gap was larger than the format gap in the 2026 replication. Results differ between model families (for example DeepSeek V3.2 scored lower with hashline than with patch or replace in Bölük's table). Test the chosen format on the model that will run in production.

### Gaps
- No study measures named-unit patches (applied by name) against search/replace or full rewrite.
- No source gives a document-size threshold where full rewrite becomes worse than targeted edits. Cursor's "under 400 lines" is the scope of its eval set, not a threshold.
- I could not read the A2UI pages verbatim (redirect, 404 on GitHub raw). The A2UI rules above come from search summaries of a2ui.org.
- I could not confirm the exact OpenUI Lang grammar (whether it is `identifier = Expression`) from an official spec.

---

## 6. How to tell the model what to keep, and how to detect deletions

### Takeaway
The sources give three patterns. (1) Forbid elision outright in whole-file mode. (2) Allow elision only through one explicit marker (`// ... existing code ...`) and a short first-person instruction. (3) Express deletions as explicit operations (`-` lines, `Delete File`, `delete_file`) or as the removal of a reference (A2UI). No source measures deletion markers against other choices.

### Cited Findings
- [Spec] Whole-file mode: "*NEVER* skip, omit or elide content from a *file listing* using "..." or by adding comments like "... rest of code..."!" — [aider wholefile_prompts.py](https://raw.githubusercontent.com/Aider-AI/aider/main/aider/coders/wholefile_prompts.py)
- [Measured, GPT-4 Turbo] Elision detection: aider counted new comments containing "…" as the laziness signal. Unified diff cut lazy tasks from 12 to 4 of 89. — [aider unified diffs](https://aider.chat/docs/unified-diffs.html)
- [Measured, GPT-4 Turbo] Emotional pressure in the prompt did not help; scores got worse. — [aider unified diffs](https://aider.chat/docs/unified-diffs.html)
- [Spec] Morph's sample prompt: "Show only the minimal diff; use `// ... existing code ...` to collapse unchanged blocks." It also says: include imports and dependencies, read the target file before editing, one logical change per call, "If the apply step mis-renders, retry with `reapply`." — [Morph llms-full.txt](https://www.morphllm.com/llms-full.txt)
- [Spec] Morph's instruction field: one first-person sentence that "disambiguate[s] uncertainty in the edit". — [Morph apply docs](https://docs.morphllm.com/models/apply)
- [Spec] V4A expresses deletions with `-` lines and a `*** Delete File` action. The GPT-5.1 tool has a `delete_file` operation with no diff. — [OpenAI GPT-4.1 prompting guide](https://developers.openai.com/cookbook/examples/gpt4-1_prompting_guide); [OpenAI GPT-5.1 prompting guide](https://developers.openai.com/cookbook/examples/gpt-5/gpt-5-1_prompting_guide)
- [Spec, from search summary] A2UI removes a component by dropping its ID from the parent's children list. It updates a component by re-sending the same ID with new properties. — [A2UI](https://a2ui.org/concepts/components/)
- [Spec] Anthropic's `str_replace` requires a unique exact match. The app should return an error on zero or several matches, so the model can retry with more context. — [Anthropic text editor tool](https://platform.claude.com/docs/en/agents-and-tools/tool-use/text-editor-tool)

### Inferences
These points are my reasoning from the findings above. No source tests them.
- **Output contract for a named-statement patch:** "Output only the statements you add or change. Never re-emit an unchanged statement. To delete a statement, emit an explicit deletion marker for its name." An explicit marker is needed because in patch mode an absent name means "unchanged".
- **Deletion by reference removal**, as in A2UI: the model re-emits the parent without the child's name. The system then removes statements that nothing reachable from the root references. This needs no new syntax. It assumes that unreachable statements have no effect.
- **Deletion detection in full-rewrite mode:** compare the set of names before and after. A name that disappeared is either a deletion or a lazy drop. Accept it only if the user's request implies a removal, or ask the model to confirm.
- **Elision detection** in any mode: scan the output for placeholder text ("...", "existing", "unchanged", "rest of"), as aider did with "…". Reject or retry.
- **No-op detection:** an emitted statement identical to the current one signals that the model ignored "never re-emit unchanged". Log it; it is harmless under override semantics.
- **Frame the patch as data for a program, not as a message to a person.** Aider's explanation of the 3X laziness drop suggests that a strict machine-checked format encourages complete output. This is an opinion-based inference from GPT-4 Turbo data.

### Gaps
- No source measures explicit deletion markers (tombstones) against deletion by omission or by reference removal.
- Morph's docs I read give no explicit rule for how to express deletions in a lazy snippet.
- No source measures "never re-emit unchanged lines" instructions, or how often models still re-emit unchanged units.
- The claim that Morph's instruction field raises accuracy from 92% to 98% comes only from a search snippet. I could not verify it.
