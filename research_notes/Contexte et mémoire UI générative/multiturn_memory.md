# Conversation memory and context degradation in multi-turn LLM sessions (iterative refinement of a generated artifact)

Scope: how and why LLM output quality falls across turns or with stale or redundant context, and which memory strategies work best. The target use case is an app where the user refines one generated artifact with short follow-ups ("add a cube on top of it", "make it red", "undo that").

Reading guide:
- "Measured" lists results that a study measured.
- "Recommendations / opinions" lists vendor or author advice that no controlled study in these notes supports.
- Some numbers come from a summary of a paper page (WebFetch extraction). The notes mark these cases.

## 1. "LLMs Get Lost In Multi-Turn Conversation" (Laban et al.): setup, size of the degradation, causes, mitigations

### Takeaway
When the user gives the same information over several turns instead of in one prompt, every tested LLM loses on average 39% of its performance. The main cause is unreliability (it more than doubles), not a loss of ability. The model answers too early, then builds on its own wrong attempts. If you put all the information back into one consolidated prompt, the model recovers most of the loss. "Recap" turns and per-turn restatement recover only part of it. Lower temperature does not fix it.

### Cited Findings

#### Paper identity
- Laban, Hayashi, Zhou, Neville (Microsoft Research, Salesforce Research). arXiv:2505.06120, submitted 9 May 2025. — [arXiv HTML](https://arxiv.org/html/2505.06120)
- The paper appears at ICLR 2026. iclr.cc has a poster page and an oral page for it. — [ICLR 2026 poster page](https://iclr.cc/virtual/2026/poster/10009146); [OpenReview PDF](https://openreview.net/pdf/7161cfb10c26ee4c0318bd8d0c4fcb18faf47dda.pdf)
- A Microsoft Research page lists an ICLR 2026 "Best Paper" award, and blogs say "Outstanding Paper". I did not confirm the award on an ICLR page. — [Microsoft Research page](https://www.microsoft.com/en-us/research/?p=1139409); [finisky blog](https://finisky.github.io/en/llms-lost-in-multiturn/)

#### Setup (measured)
- The "sharded simulation" splits single-turn instructions into "shards". A simulated user (GPT-4o-mini) reveals at most one shard per turn. — [arXiv HTML](https://arxiv.org/html/2505.06120)
- There are 6 tasks: Code (Python), Database (text-to-SQL), Actions (API calls), Math (GSM8K), Data-to-text (ToTTo), and multi-document Summary. Each task has 90–120 sharded instructions, 600 in total. — [arXiv HTML](https://arxiv.org/html/2505.06120)
- The study tests 15 LLMs from 8 families, including o3 and DeepSeek-R1. It runs more than 200,000 simulated conversations at temperature 1.0, for about $5,000. — [arXiv HTML](https://arxiv.org/html/2505.06120)
- It compares five settings:
  - FULL: the whole instruction in one turn.
  - CONCAT: all shards as one bulleted single-turn prompt.
  - SHARDED: the multi-turn setting.
  - RECAP: SHARDED plus a final turn that restates all shards.
  - SNOWBALL: every turn restates all the shards revealed so far.
  — [arXiv HTML](https://arxiv.org/html/2505.06120)

#### Size of the degradation (measured)
- Every model degrades from FULL to SHARDED, with an average drop of 39%. FULL averages about 90% and SHARDED about 65%. — [arXiv HTML](https://arxiv.org/html/2505.06120); [ICLR 2026 poster page](https://iclr.cc/virtual/2026/poster/10009146)
- CONCAT keeps 95.1% of FULL. The rephrasing into shards therefore does not explain the drop; the multi-turn delivery does. — [arXiv HTML](https://arxiv.org/html/2505.06120)
- The decomposition from FULL to SHARDED is as follows:
  - Aptitude (best-case score, A90) drops by about 16%.
  - Unreliability (gap between the 90th and 10th percentile runs, U10-90) rises by about 112%.
  — [arXiv HTML](https://arxiv.org/html/2505.06120)
- SHARDED as a percentage of FULL, per model (Table 1, via WebFetch extraction):

  | Model | SHARDED as % of FULL |
  |---|---|
  | Llama 4 Scout | 66.1 |
  | Claude 3.7 Sonnet | 65.9 |
  | Gemini 2.5 Flash | 65.8 |
  | Gemini 2.5 Pro | 64.5 |
  | Llama 3.3-70B | 64.2 |
  | o3 | 64.1 |
  | Llama 3.1-8B | 62.5 |
  | GPT-4.1 | 61.8 |
  | Phi-4 | 61.7 |
  | DeepSeek-R1 | 60.8 |
  | Command-A | 60.4 |
  | GPT-4o | 57.9 |
  | GPT-4o-mini | 56.2 |
  | Claude 3 Haiku | 52.4 |
  | OLMo-2-13B | 50.5 |

  — [arXiv HTML](https://arxiv.org/html/2505.06120)
- Reasoning models (o3, DeepSeek-R1) degrade like non-reasoning models. Their answers are about 33% longer. — [arXiv HTML](https://arxiv.org/html/2505.06120)
- Gradual sharding (31 instructions, 2–8 shards, GPT-4o and GPT-4o-mini): both models get lost as soon as the instruction has 2 or more shards. Only the 1-shard (full) case avoids the drop. — [arXiv HTML](https://arxiv.org/html/2505.06120)

#### Causes (measured, appendix F)
- **Premature answer attempts (F.1, Code and Math, average over models).** The score depends on when the model makes its first answer attempt:

  | First answer attempt in | Score |
  |---|---|
  | First 20% of turns | 30.9 |
  | 20–40% | 40.5 |
  | 40–60% | 51.7 |
  | 60–80% | 60.4 |
  | Last 20% of turns | 64.4 |

  Early attempts score "less than half" of late ones. — [arXiv HTML, appendix](https://arxiv.org/html/2505.06120)
- **Answer bloat and reliance on earlier wrong attempts (F.2).**
  - FULL and CONCAT answers have lengths within 2–10% of each other.
  - In SHARDED, the final attempts are "20–300% longer".
  - Correct Code solutions average 850 characters (SHARDED) against 668 (FULL), +27%. Correct Database solutions average 129 against 113 characters, +14%.
  - The paper explains the bloat by over-reliance on earlier incorrect attempts.
  — [arXiv HTML, appendix](https://arxiv.org/html/2505.06120)
- **Loss of middle turns (F.3, Summary task, 15 models).**
  - At turn 1, summaries cite turn-1 documents 96% of the time.
  - At turn 2, they cite turn 1 at 48% and turn 2 at 49%.
  - At turn 8, they cite turn-8 documents at 20% and turns 2 and 3 at 8% each, a "150% difference".
  - The models over-weight the first and the last turns.
  — [arXiv HTML, appendix](https://arxiv.org/html/2505.06120)
- **Verbosity (F.4).** The score falls as the per-turn response gets longer: shortest quintile 40.7, then 40.8, 40.1, 38.6, longest quintile 35.6.
  - Code falls from 55.3 to 42.5, Database from 43.8 to 31.3, and Summary from 15.4 to 10.3.
  - Actions is the exception.
  - On 5 of 6 tasks, the shortest responses score "10–50% higher" than the longest.
  — [arXiv HTML, appendix](https://arxiv.org/html/2505.06120)

#### Mitigations tested (measured)
- **RECAP** (a final turn restates all shards):
  - GPT-4o: FULL 93.0, SHARDED 59.1, RECAP 76.6.
  - GPT-4o-mini: FULL 86.8, SHARDED 50.4, RECAP 66.5.
  - The paper calls RECAP unrealistic, because it requires knowing which turn is the last one.
  — [arXiv HTML](https://arxiv.org/html/2505.06120) (Table 2 values via WebFetch extraction)
- **SNOWBALL** (each turn restates all previous shards):
  - GPT-4o: from 59.1 to 65.3.
  - GPT-4o-mini: from 50.4 to 61.8.
  - The paper says SNOWBALL recovers about 15–20% of the FULL-to-SHARDED loss. My own computation gives about 18% for GPT-4o and about 31% for GPT-4o-mini.
  — [arXiv HTML](https://arxiv.org/html/2505.06120)
- **Temperature.**
  - In FULL and CONCAT, a lower assistant temperature cuts unreliability by about 50–80%.
  - In SHARDED, GPT-4o-mini gains nothing and GPT-4o gains only about 15–20%.
  - With both temperatures at 0.0, unreliability stays around 30%.
  — [arXiv HTML](https://arxiv.org/html/2505.06120)

#### Recommendations / opinions (authors)
- To users:
  - "If time allows, try again": start a new conversation with the key information rather than continue a derailed one.
  - "Consolidate before retrying": ask the model to consolidate what was said, then paste that summary into a new conversation.
  — [arXiv HTML](https://arxiv.org/html/2505.06120)
- To model builders:
  - Target equal aptitude in single-turn and multi-turn use.
  - Target U10-90 below 15 at the default temperature of 1.0.
  - The authors argue that agent frameworks cannot fully offload multi-turn handling, and that models must support multi-turn natively.
  — [arXiv HTML](https://arxiv.org/html/2505.06120)

#### Follow-up work (2026)
- **Liu et al., "Intent Mismatch Causes LLMs to Get Lost in Multi-Turn Conversation" (arXiv:2602.07338, Feb 2026, preprint).**
  - The authors attribute the loss to an "intent alignment gap", not to a capability deficit.
  - A "Mediator" rewrites the accumulated context into a "fully-specified instruction". The Assistant then answers from that instruction alone.
  - Setup: Laban's Code, Database, Actions and Math tasks. Shards come in a sequential order (not shuffled).
  - Results, average performance:

    | Model | FULL | SHARDED | SHARDED + Mediator |
    |---|---|---|---|
    | GPT-4o-mini | 86.9 | 53.6 | 73.9 |
    | GPT-5.2 | 92.7 | 48.5 | 72.6 |
    | DeepSeek-V3.2-Thinking | 94.7 | 60.8 | 81.9 |

  - The gain is +20 to +24 points, and it still stays below FULL.
  — [arXiv HTML](https://arxiv.org/html/2602.07338v1)
- **Chen, Wu, Leskovec, "Found in Conversation" (arXiv:2605.24432, May 2026).** This is a training-side fix: the single-turn view teaches the multi-turn view (self-distillation). It reaches "92–100% of single-turn performance" on Llama, Qwen, Phi and OLMo models (3B–14B). I read only the search-result abstract, not the full paper. — [arXiv PDF](https://arxiv.org/pdf/2605.24432)

### Inferences
- The artifact-refinement app is the SHARDED setting by construction: each follow-up reveals one more requirement. A 30–40% relative loss is the expected order of magnitude if you replay the raw chat. This is probably an upper bound, because each follow-up in the app is a small edit on a visible artifact, not an underspecified piece of one hidden task.
- CONCAT (95.1% of FULL) and the Mediator (+20 to +24 points) point to the same design: before each generation, turn the dialogue into one consolidated, standalone specification. Do not replay the chat as turns.
- Answer bloat and over-reliance on earlier attempts suggest that you should not replay the previous assistant outputs (earlier versions of the artifact) as history. Show only the current artifact.
- DeepSeek models behave like the others: DeepSeek-R1 keeps 60.8% of FULL in SHARDED, and DeepSeek-V3.2-Thinking falls from 94.7 to 60.8. No model family is immune.

### Gaps
- I did not read Table 2 directly. The RECAP and SNOWBALL figures come from a summary of the HTML page.
- The paper has no numbers for very short edit-style follow-ups on a persistent artifact. Its shards add requirements to one hidden task. A turn that changes an earlier value ("make it red" after "make it blue") is a different pattern.
- I did not verify the ICLR 2026 award status on an ICLR page.

## 2. Context rot, Lost in the Middle, NoLiMa, distractors, and conflicting or stale versions of the same key

### Takeaway
Quality falls as input grows, even when retrieval is perfect. Topically similar distractors hurt more than random filler. When the context holds several values for the same key (old versions of a definition), models do not reliably pick the latest one. Which value they pick depends on repetition, position and model: some studies find primacy, others find recency. Accuracy on "latest value" falls log-linearly as updates accumulate, and prompts such as "ignore earlier values" barely help. The robust fix is to keep only one current version in context.

### Cited Findings

#### Length and position (measured)
- **Liu et al., "Lost in the Middle" (arXiv:2307.03172; TACL 2024).**
  - Setup: multi-document QA with GPT-3.5-Turbo and 20 documents.
  - Accuracy is 75.8% with the answer document first, 53.8% in the middle (position 10) and 63.2% last.
  - The closed-book baseline (no documents) is 56.1%. The middle-position case is therefore worse than giving no documents at all.
  - Extended-context models are "not necessarily better" at using their context.
  — [arXiv HTML](https://arxiv.org/html/2307.03172)
- **Modarressi et al., "NoLiMa" (ICML 2025, arXiv:2502.05167).** The needle and the question share minimal lexical overlap.
  - At 32K tokens, 11 of 13 models fall below 50% of their short-context baseline.
  - GPT-4o falls from 99.3% to 69.7%.
  - The authors blame attention, which struggles to retrieve information without literal matches. CoT and reasoning models still degrade.
  — [arXiv abstract](https://arxiv.org/abs/2502.05167)
- **Du et al., "Context Length Alone Hurts LLM Performance Despite Perfect Retrieval" (Findings of EMNLP 2025, arXiv:2510.05381).**
  - Setup: 5 models; math, QA and coding tasks.
  - Accuracy falls by 13.9% to 85% as input grows, while retrieval stays perfect and inputs stay within the claimed context limits.
  - The drop persists when the irrelevant tokens are whitespace, and even when they are masked.
  - Mitigation: the model first restates the evidence, then solves the task. This gives GPT-4o up to +4% on RULER.
  — [ACL Anthology](https://aclanthology.org/2025.findings-emnlp.1264); [arXiv](https://arxiv.org/abs/2510.05381v1)

#### Distractors and "context rot" (measured)
- **Chroma, "Context Rot" (Hong, Troynikov, Huber; technical report, 14 July 2025).** The report tests 18 models: Claude Opus 4, Sonnet 4, 3.7, 3.5, Haiku 3.5; o3, GPT-4.1 (and mini and nano), GPT-4o, GPT-4 Turbo, GPT-3.5 Turbo; Gemini 2.5 Pro and Flash, 2.0 Flash; Qwen3 235B, 32B and 8B. — [Chroma report](https://www.trychroma.com/research/context-rot)
  - "Even a single distractor reduces performance relative to the baseline". Four distractors compound the drop. Distractors do not all have the same effect.
  - Claude models hallucinate least and often abstain. GPT models hallucinate most, with confident wrong answers.
  - The report gives the exact deltas only in charts.
  — [Chroma report](https://www.trychroma.com/research/context-rot)
- In the same report, a needle with low similarity to the question degrades faster as length grows.
- Shuffled haystacks (incoherent order) beat coherent haystacks in all 18 models: "structural coherence consistently hurts model performance". — [Chroma report](https://www.trychroma.com/research/context-rot)
- **LongMemEval (Chroma report).** All models score "significantly better" on a focused prompt (about 300 tokens of relevant history) than on the full prompt (about 113k tokens). Claude shows the largest gap, mostly by abstaining. Thinking modes reduce the gap but do not close it. — [Chroma report](https://www.trychroma.com/research/context-rot)
- **Wu et al., LongMemEval (ICLR 2025, arXiv:2410.10813).** Commercial chat assistants and long-context LLMs show a 30% accuracy drop on information memorized across sustained interactions. The benchmark has 500 questions, including a "knowledge update" category. I found no update-only figure. — [arXiv](https://arxiv.org/abs/2410.10813v2); [ICLR 2025 poster](https://iclr.cc/virtual/2025/poster/28290)

#### Same key with different values: proactive interference and conflicts (measured)
- **Wang & Sun, "Unable to Forget: Proactive Interference Reveals Working Memory Limits in LLMs Beyond Context Length" (arXiv:2506.08184; ICML 2025 Workshop on Long-Context Foundation Models).** — [arXiv abstract](https://arxiv.org/abs/2506.08184); [arXiv HTML](https://arxiv.org/html/2506.08184)
  - Setup: 46 keys, each updated 3 to 400 times, interleaved. The model must return the last value of each key. Models range from Qwen3-0.6B to DeepSeek-V3 and include GPT, Claude, Gemini and Grok.
  - Accuracy declines log-linearly toward zero, with no plateau.
  - llama4-maverick is near 100% with 2 tracked keys and below 5% with 46 keys.
  - Most errors return an earlier, overwritten value of the same key. Under heavy interference, errors cluster at the earliest updates (primacy) or become hallucinated values.
  - A per-key "Forget all the previous updates to key" prompt gives less than 10 points of gain. Meta-prompts on forward focus and relevance do not work.
  - A "mock QA reset" (a fake question-answer pair inserted before the final query) gives a "substantial improvement".
  - Parameter count predicts resistance (t = 3.03, p = 0.005, N = 30). Context-window length does not (p = 0.886).
- **Qiao et al., "Diagnosing Retrieval Bias Under Multiple In-Context Knowledge Updates" (arXiv:2603.12271, Feb 2026, preprint).** "Earliest-state accuracy stays high while latest-state accuracy drops substantially" as updates increase. Prompt-based heuristics "yield only modest gains and do not eliminate the bias". The abstract gives no numbers. — [arXiv abstract](https://arxiv.org/abs/2603.12271)
- **Yang et al., "Large Language Models in Resolving Contextual Knowledge Conflicts" (EMNLP 2026).**
  - Dataset: ContextConflict, with 5,781 samples and 6 conflict types, including temporal conflicts. The authors test 9 LLMs.
  - They find "a consistent model bias towards earlier evidence".
  - Their training-free activation steering improves accuracy. The abstract gives no numbers.
  — [ACL Anthology](https://aclanthology.org/2026.emnlp-main.918/)
- **Kurfalı & Östling, "Conflicting Needles in a Haystack: How LLMs Behave When Faced with Contradictory Information" (EMNLP 2025).** — [EMNLP 2025 PDF](https://aclanthology.org/anthology-files/pdf/emnlp/2025.emnlp-main.1742.pdf)
  - Setup: three mutually exclusive needles in a long document.
  - The models "almost always fail to signal uncertainty" and confidently pick one value.
  - Repetition is the strongest factor. With 5 repetitions, the odds ratio is 63.05 for Llama-3.1-8B, 25.89 for Gemma-2-9b, 8.00 for Qwen2.5-32B and 2.34 for Llama-3.3-70B. For GPT-4o-mini, 2 repetitions give an odds ratio of 35.38.
  - Position matters, but the paper finds no general recency effect. Qwen2.5-32B prefers later positions. Gemma-2-9b and the Llama models penalize the last position.
  - Answer types over all models: a single answer 82.6%, mixed answers 14.2%, refusal 3.1%.
  - GPT-4o and GPT-4.1 "consistently detected" the contradiction and refused to commit (preliminary test on 50 haystacks). GPT-4o-mini and GPT-4.1-nano "rarely signaled conflict".

#### Multi-turn interference benchmarks (measured)
- **Bai et al., MT-Bench-101 (ACL 2024).**
  - Setup: 1,388 dialogues, 4,208 turns, 13 tasks, 21 LLMs.
  - Tasks include Anaphora Resolution and Content Confusion.
  - Performance "often declines with the progression of dialogue turns" on context memory, anaphora resolution and anti-interference tasks.
  - Alignment techniques and chat-specific designs gave no clear multi-turn gain.
  — [ACL Anthology](https://aclanthology.org/2024.acl-long.401)
- **Kwan et al., MT-Eval (arXiv:2401.16745, 2024).**
  - Setup: 1,170 multi-turn queries in 4 patterns (recollection, expansion, refinement, follow-up), 11 LLMs.
  - Most models show "significant" degradation against single-turn versions of the same queries.
  - Two factors drive it: the distance to the relevant content, and error propagation.
  — [arXiv abstract](https://arxiv.org/abs/2401.16745)

#### Recommendations / opinions
- Chroma's implications are that you should:
  - send only relevant context,
  - limit similar distractors,
  - test on your own haystack.
  — [Chroma report](https://www.trychroma.com/research/context-rot)
- Anthropic: "the model's ability to accurately recall information from that context decreases" as context grows. The goal is "the smallest set of high-signal tokens". — [Anthropic, Effective context engineering (29 Sep 2025)](https://www.anthropic.com/engineering/effective-context-engineering-for-ai-agents)

### Inferences
- A chat history that holds v1, v2 and v3 of the artifact (or of one parameter, such as a color) is the PI-LLM / DKI setup. Old values interfere. The model may also prefer the version that appears most often (repetition bias), and several old versions often share most of their content. One canonical current state with no superseded copies is the safest layout.
- Telling the model to "use the latest version" is a weak fix: forget prompts gave less than 10 points in PI-LLM. Removing stale versions from the context is the strong fix.
- Old artifact versions are high-similarity distractors (Chroma), and coherent near-duplicate text hurts more than unrelated text. This probably makes them worse than an equal number of unrelated tokens.
- The direction of the bias (primacy or recency) depends on the model. A design that depends on "the model will take the last one" is not safe.

### Gaps
- I found no study that measures stale artifact versions inside a multi-turn edit chat directly (for example, code or a scene graph regenerated N times). The evidence comes from key-value and QA proxies.
- PI-LLM and Qiao et al. give few exact per-model accuracies in the text I read. Yang et al. (EMNLP 2026) gives no positional-bias numbers in its abstract.
- I did not open the Chroma charts, so I have no exact distractor deltas.

## 3. Memory strategies: full history, sliding window, rolling summary, structured memory; vendor guidance

### Takeaway
Full history gives the best recall at moderate lengths. In Mem0's own benchmark, full context beats every memory system on accuracy, at a 10–15× cost in latency and tokens. Naive rolling summaries recover almost nothing of the multi-turn loss. Simple masking or clearing of old observations matches LLM summarization at half the cost. A consolidated restatement or a rewritten instruction recovers the most. Vendors converge on the same pattern: compaction that keeps decisions, open requests and the latest turns verbatim; clearing of stale tool output; structured notes or memory blocks outside the chat; and a fresh context when the task changes.

### Cited Findings

#### Measured
- **Mem0 (Chhikara et al., arXiv:2504.19413, April 2025, preprint).** Results on the LOCOMO benchmark (LLM-as-a-Judge):

  | Method | Overall J |
  |---|---|
  | Full context | 72.90% |
  | Mem0 + graph (Mem0g) | 68.44% |
  | Mem0 | 66.88% |
  | Zep | 65.99% |
  | Best RAG (k=2, 256-token chunks) | 60.97% |
  | LangMem | 58.10% |
  | OpenAI memory | 52.90% |
  | A-Mem | 48.38% |

  - p95 latency: 17.117 s for full context against 1.440 s for Mem0.
  - Tokens: 26,031 for full context against 1,764 for Mem0.
  - The memory update step lets an LLM choose ADD, UPDATE, DELETE or NOOP for each candidate fact. DELETE removes contradicted memories.
  - At answer time, the prompt says to prioritize the most recent memory when memories conflict.
  — [arXiv HTML](https://arxiv.org/html/2504.19413); [arXiv abstract](https://arxiv.org/abs/2504.19413)
- **Liu et al. (Intent Mismatch, arXiv:2602.07338, Feb 2026, preprint), Laban's sharded tasks, GPT-4o-mini average:**

  | Strategy | Score |
  |---|---|
  | SHARDED | 53.6 |
  | + naive summarization | 54.7 |
  | + Mem0 | 56.5 |
  | + Mediator rewrite | 73.9 |

  Generic summaries and fact memories almost do not help. A task-focused rewrite helps a lot. — [arXiv HTML](https://arxiv.org/html/2602.07338v1)
- **Laban et al.:** SNOWBALL (restate all previous user requirements each turn) recovers part of the loss (GPT-4o from 59.1 to 65.3). RECAP recovers more (76.6). CONCAT keeps 95.1% of FULL. — [arXiv HTML](https://arxiv.org/html/2505.06120)
- **Lindenbauer et al. (JetBrains Research), "The Complexity Trap: Simple Observation Masking Is as Efficient as LLM Summarization for Agent Context Management" (arXiv:2508.21433; DL4C workshop at NeurIPS 2025).**
  - Setup: SWE-agent on SWE-bench Verified, 5 model configurations.
  - Observation masking "halves cost relative to the raw agent".
  - Its solve rate matches, and "sometimes slightly exceeds", that of LLM summarization.
  - A hybrid cuts cost by another 7% (against masking) and 11% (against summarization).
  — [arXiv abstract](https://arxiv.org/abs/2508.21433)
- **Anthropic internal evaluation (29 Sep 2025), agentic search:**
  - Memory tool + context editing: +39% over baseline.
  - Context editing alone: +29%.
  - In a 100-turn web-search evaluation, context editing cut token use by 84% and let agents finish workflows that otherwise failed from context exhaustion.
  — [Claude blog, Managing context on the Claude Developer Platform](https://claude.com/blog/context-management)
- **Chroma:** a focused prompt of about 300 tokens beats the full prompt of about 113k tokens for all models on LongMemEval. — [Chroma report](https://www.trychroma.com/research/context-rot)
- **PI-LLM:** a "mock QA reset" before the query gives a "substantial improvement" on interference (Gemini 2.0 Flash at 150 updates matched its baseline at 30–45 updates). Forget prompts give less than 10 points. — [arXiv HTML](https://arxiv.org/html/2506.08184)

#### Recommendations / opinions (vendors and frameworks)
- **Anthropic, "Effective context engineering for AI agents" (Anthropic Engineering, 29 Sep 2025).** — [Anthropic](https://www.anthropic.com/engineering/effective-context-engineering-for-ai-agents)
  - Compaction is "the first lever" for long-term coherence.
  - Claude Code's compaction keeps architectural decisions, unresolved bugs and implementation details, and drops redundant tool outputs. It then continues with the summary plus the 5 most recently accessed files.
  - "The art of compaction lies in the selection of what to keep versus what to discard." Maximize recall first, then precision.
  - Tool-result clearing is the "lightest touch" option.
  - Structured note-taking (to-do list, NOTES.md) persists state outside the window. Claude playing Pokémon tracks goals such as "Pikachu has gained 8 levels toward the target of 10".
  - Choice by workload: compaction for long back-and-forth work, notes for iterative development with milestones, sub-agents for parallel research. Sub-agents return condensed summaries of 1,000–2,000 tokens.
  - "Do the simplest thing that works."
- **Anthropic API compaction (platform docs, consulted Dec 2026).** — [Compaction overview](https://platform.claude.com/docs/en/build-with-claude/compaction); [Compaction on demand](https://platform.claude.com/docs/en/build-with-claude/compaction-on-demand)
  - The docs give the reason as "response quality degrades as a conversation grows".
  - Two server-side modes exist:
    - On demand: beta header `compact-2026-09-04`.
    - At a token threshold: `compact_20260112` strategy in `context_management.edits`, beta header `compact-2026-01-12`.
  - Both modes can keep recent turns "word for word" while the summary covers older turns.
  - Custom `instructions` (up to 16,384 characters) replace the default summarization prompt. The docs' example: "Preserve every entity and field name agreed so far, and the user's latest open request."
  - Caveat: system messages inside the summarized range stop applying, so you must restate them.
  - Context editing clears old tool results (`clear_tool_uses_20250919`) and thinking blocks (`clear_thinking_20251015`) by rule.
  — [Context editing docs](https://platform.claude.com/docs/en/build-with-claude/context-editing)
- **Anthropic memory tool (Sep 2025).** The memory tool is a client-side, file-based memory directory that persists across conversations. — [Claude blog](https://claude.com/blog/context-management)
- **Claude Code docs.** — [Claude Code, Manage costs](https://code.claude.com/docs/en/costs)
  - Auto-compaction summarizes history near the auto-compact window.
  - "Use `/clear` to start fresh when switching to unrelated work. Stale context wastes tokens on every subsequent message."
  - `/compact Focus on …` and a "Compact instructions" section in CLAUDE.md steer what the summary keeps.
  - `/rewind` restores "conversation and code to a previous checkpoint". The tool implements undo outside the model.
- **OpenAI Responses API.** — [Conversation state guide](https://developers.openai.com/api/docs/guides/conversation-state); [Compaction guide](https://developers.openai.com/api/docs/guides/compaction)
  - There are three ways to carry state: manual history; `previous_response_id` chaining; and the Conversations API (durable, no 30-day TTL).
  - Chaining does not save cost: "All previous input tokens for responses in the chain are billed as input tokens."
  - Compaction can run on the server (`context_management` with `compact_threshold`; the examples use 200,000 tokens) or through the stateless `/responses/compact` endpoint.
  - The compaction item is encrypted and "opaque and not intended to be human-interpretable". The guide makes no quality claim.
- **LangGraph / LangChain memory docs.** — [LangGraph memory concepts](https://docs.langchain.com/oss/python/langgraph/memory)
  - "Even if your LLM supports the full context length, most LLMs still perform poorly over long contexts." Models get "'distracted' by stale or off-topic content."
  - The docs recommend techniques that "remove or forget stale information" (trim, delete, summarize).
  - For long-term memory, a "profile" (one JSON document) differs from a "collection" (many small items). A collection has higher recall but is harder to update.
  - Memories can be written "in the hot path" (immediate, adds latency) or in the background.
- **Letta / MemGPT.**
  - MemGPT (Packer et al., arXiv:2310.08560, 2023, preprint) applies OS-style "virtual context management": memory tiers inside and outside the context, plus interrupts. — [arXiv](https://arxiv.org/abs/2310.08560)
  - Letta "memory blocks" (label, description, value, character limit) stay pinned in the context window: "always visible - no retrieval needed". The agent edits them with memory tools.
  - The docs suggest a scratchpad block for working state, and mirroring external state, such as "a user's current document", into a block.
  - Warning from the docs: "the last write wins".
  — [Letta docs, memory blocks](https://docs.letta.com/guides/agents/memory-blocks)

### Inferences
- **Full history.** For the short sessions of an artifact-refinement app (a few thousand tokens), full history is not a token-budget problem. It is a quality problem, because of stale versions, answer bloat and the multi-turn loss. Mem0's full-context win on LOCOMO concerns fact recall, not iterative editing.
- **Sliding window.** A sliding window over raw turns keeps the stale-version problem inside the window. It also drops early intents, which models already under-weight (loss of middle turns).
- **Rolling generic summary.** A generic rolling summary is the weakest option in the measured data: +1.1 points in Liu et al.
- **Structured state.** The options with evidence behind them are:
  - one current artifact state, pinned and overwritten (Letta blocks, notes);
  - a short log of decisions and intents (Anthropic's compaction keeps "decisions" and the "latest open request");
  - the last 1–3 user turns verbatim (the "keep recent turns" option);
  - a rewrite of the new follow-up into a standalone instruction (Mediator, CONCAT).

  This is the "state + last N turns" pattern. It is my synthesis, and no single benchmark tested this combination for artifact editing.
- Clearing old outputs (old artifact versions) is the analogue of observation masking and tool-result clearing. That approach was as good as summarization at half the cost.

### Gaps
- I found no head-to-head benchmark of full history, sliding window, rolling summary and structured state on an iterative artifact-editing task.
- I found no published quality evaluation of OpenAI's opaque compaction or of Anthropic's default summary. The docs make no measured claims.
- I did not read LangGraph's "Add and manage memory" how-to (trim and summarize APIs) in detail. I also did not fetch the MemGPT paper's quantitative results.

## 4. Reference resolution in follow-ups ("it", "the previous one", "like before", "undo") and contextual query rewriting

### Takeaway
Direct evidence for "undo" or "like before" in generative-artifact apps is thin. The closest evidence says three things:
- Multi-turn reference and anaphora performance falls with turn count and with the distance to the referenced content.
- Rewriting the follow-up together with its context into one fully specified, standalone instruction before generation recovers 20–24 points of the multi-turn loss.
- For structured artifacts, keeping the previous output and expressing the follow-up as an edit on it works at least as well as question rewriting.

Undo is best handled as an app-level version stack, not by the model.

### Cited Findings

#### Measured
- **Liu et al. (Intent Mismatch, arXiv:2602.07338, 2026, preprint).** The Mediator reads the accumulated context C_t (plus learned guidelines) and outputs a reconstructed, fully specified instruction. The Assistant answers from that instruction alone.
  - Gains: +20.3 points (GPT-4o-mini), +24.1 (GPT-5.2), +21.1 (DeepSeek-V3.2-Thinking).
  - Feeding the raw contrastive examples in context gives "comparable accuracy" but uses 3.6× more tokens.
  - One learned guideline: "If the user has not explicitly approved the previous solution, he is not satisfied with it."
  — [arXiv HTML](https://arxiv.org/html/2602.07338v1)
- **Laban et al.:** a single consolidated restatement (CONCAT) keeps 95.1% of FULL. This is the upper bound that a perfect rewrite approaches. — [arXiv HTML](https://arxiv.org/html/2505.06120)
- **Zhang et al., CoE-SQL (NAACL 2024).** In multi-turn text-to-SQL, the method keeps the previous turn's SQL and expresses the new turn as a short "chain of editions" on it.
  - SParC dev: 63.3 question match / 41.9 interaction match, against 59.5/37.9 for the trivial baseline and 61.8/39.8 for simple CoT.
  - Natural-language edit descriptions worked best. Python-code edit descriptions scored lowest (58.6/37.9).
  - The authors say rewrite-to-single-turn (ACT-SQL) suffers from error propagation in the multi-turn setup.
  — [arXiv HTML](https://arxiv.org/html/2405.02712v1); [ACL Anthology](https://aclanthology.org/2024.naacl-long.361)
- **Conversational query rewriting for retrieval.**
  - Instructed LLMs that rewrite conversational utterances into standalone queries gain up to 25.2% MRR and 31.7% Precision@1 over earlier methods ("Rewriting Conversational Utterances with Instructed Large Language Models", arXiv:2410.07797; I did not verify the authors and venue in this session). — [arXiv PDF](https://arxiv.org/pdf/2410.07797)
  - CHIQ (arXiv:2406.05013, 2024) first clarifies the history (coreference, expansion) and then rewrites. — [arXiv HTML](https://arxiv.org/html/2406.05013v2)
  - These results come from search and retrieval tasks, not from generation.
- **MT-Bench-101 (ACL 2024).** Anaphora resolution is a separate task. Performance on anaphora, context memory and anti-interference tasks "often declines with the progression of dialogue turns". — [ACL Anthology](https://aclanthology.org/2024.acl-long.401)
- **MT-Eval (2024).** The distance to the relevant content and error propagation are the two main factors of multi-turn degradation. — [arXiv abstract](https://arxiv.org/abs/2401.16745)
- **Laban et al.:** models over-weight the first and the last turns (at turn 8, 20% of citations go to turn 8 against 8% each for turns 2 and 3). A reference to the last turn ("it") is therefore easier than a reference to a middle turn ("like the one before the red one"). — [arXiv HTML, appendix F.3](https://arxiv.org/html/2505.06120)

#### Recommendations / opinions
- Anthropic's compaction example keeps "every entity and field name agreed so far, and the user's latest open request". It also offers to keep recent turns verbatim. Probably the purpose is that later references still resolve after compaction. — [Compaction on demand](https://platform.claude.com/docs/en/build-with-claude/compaction-on-demand)
- Claude Code implements undo as `/rewind` to a checkpoint of conversation and code, not as a model instruction. — [Claude Code, Manage costs](https://code.claude.com/docs/en/costs)
- Laban et al. advise users to consolidate and restart. — [arXiv HTML](https://arxiv.org/html/2505.06120)

### Inferences
- What the model needs to resolve "it", "make it red" or "add a cube on top of it" is:
  1. the current artifact (the referent of "it" is usually the last edit or a named object in the current state);
  2. the last 1–3 user turns verbatim (most anaphora point to the last turn, and models handle the last turn best);
  3. a short list of earlier intents and decisions, for references such as "like before" or "the previous one".

  Old artifact versions are not needed, and they are harmful distractors (section 2).
- A rewrite step ("rewrite the follow-up into a standalone edit instruction against the current state") has the strongest measured support in generation tasks (Mediator +20 to +24 points). It also gives the app a loggable intent list.
- CoE-SQL suggests that the generation step should receive "current artifact + natural-language edit" rather than a full regeneration brief, when the artifact has a structured form.
- "Undo" and "revert to the version before X" are references to past states that the model cannot reproduce reliably. Proactive interference and repetition bias make old states unreliable to recall. The app should keep a version stack and resolve undo deterministically. At most, it should use the LLM to classify the follow-up as undo, redo or edit, and to identify the target version from the intent list.

### Gaps
- I found no study that measures "undo" or "revert" in LLM editing dialogues, and none that compares "current artifact only" with "last N turns" with "intent list" for reference resolution in generative UI or 3D scene editing.
- The query-rewriting gains come from conversational search and from Laban-style sharded tasks. No study measured them on short edit commands applied to a persistent artifact.
- The Mediator paper does not ablate which parts of the history the rewriter needs. Its Refiner learns guidelines from failed and successful examples, which adds a training-like step.
