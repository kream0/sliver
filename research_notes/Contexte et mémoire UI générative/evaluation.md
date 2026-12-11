# Evaluating multi-turn, iterative editing of LLM-generated artifacts

Scope: benchmarks and methods for "create, then refine with follow-up prompts" flows on code, UI, documents, charts, SVG and images. The goal is to choose methods for a small generative-UI app that renders a DSL to an image and can run headless checks.

Conventions in these notes:
- Each benchmark line gives the venue and the year. "Venue not verified" means that I found only the arXiv listing in this session.
- Items from 2023 are older than the preferred 2024-2026 range. The notes mark them "(2023, older)".
- The Inferences sections hold my own judgments: which ideas transfer to the DSL app, and the cost labels (cheap, moderate, costly). No source states them.
- Provenance: I opened and read ten pages in full or in part: Anthropic "Demystifying evals", Laban et al., Sketch2Code, ChartEditBench, EdiVal-Agent, WebDevJudge, MultiChallenge (v1 and v2), the MT-Bench-101 abstract and the MT-Bench-101 HTML. Every other figure comes from a web-search summary of the cited page, and I did not open that page myself. Lines that rely only on a search summary carry the tag "(search summary)" when the figure is a headline number.
- Terminology: "VLM judge" means any multimodal model that grades an image or a screenshot. Paper names keep their own term (for example "MLLM-as-a-Judge").

## 1. Which benchmarks evaluate multi-turn or iterative edits, what do they measure, and how do they score?

### Takeaway
The results split in two. Quality drops when the specification arrives in pieces (Laban et al., MT-Eval, MT-Sec) or when each edit builds on the model's own previous output (ChartEditBench, EdiVal, MagicBrush multi-turn). Quality rises when the turns carry corrective feedback (MINT, Sketch2Code feedback following). In the Laban experiments, the drop comes mostly from unreliability (a larger spread between runs), and less from a loss of best-case skill. The benchmarks that transfer best to a DSL-to-image app score each turn with executable checks (tests, assertions, structural metrics). Some also add a judge model for subjective quality. Chain-style edit benchmarks (ChartEditBench, EdiVal, MagicBrush multi-turn) show that errors accumulate over successive edits.

### Cited Findings

**General multi-turn conversation benchmarks**
- "LLMs Get Lost in Multi-Turn Conversation" (Laban et al., Microsoft Research and Salesforce Research; ICLR 2026, oral). The method is called "sharded simulation". The authors split 600 fully specified instructions from six tasks (90-120 per task) into shards. Shard 1 states the high-level intent, and each later shard adds one element of the original instruction — [arXiv HTML](https://arxiv.org/html/2505.06120v1); [ICLR 2026 oral](https://iclr.cc/virtual/2026/oral/10009147)
- The sharding is semi-automatic. GPT-4o proposes and verifies candidate shards, and the authors then review and edit them. Five validity properties (P1-P5) apply to the shards. One property is that the shards carry the same information as the original instruction — [arXiv HTML](https://arxiv.org/html/2505.06120v1)
- The paper uses five simulation types. FULL gives the complete instruction in one turn (the baseline). SHARDED reveals one shard per turn. CONCAT gives all shards as one bullet list in one turn, which controls for information lost in rephrasing. RECAP adds a final turn that restates all shards. SNOWBALL restates all earlier shards at each turn — [arXiv HTML](https://arxiv.org/html/2505.06120v1)
- Headline result: performance drops by 39% on average from FULL to SHARDED. Aptitude falls about 16%. Unreliability rises about 112% — [arXiv HTML](https://arxiv.org/html/2505.06120v1)
- The cause, as the authors state it: models make assumptions in early turns, attempt final solutions too early, and then rely too much on them — [search summary of the paper, arXiv PDF](https://arxiv.org/pdf/2505.06120)
- The repository contains the 600 sharded instructions (`data/sharded_instructions_600.json`) and a simulation script — [GitHub microsoft/lost_in_conversation](https://github.com/microsoft/lost_in_conversation)
- Cost: the authors estimate that the main simulation experiments cost about $5,000 — [arXiv HTML](https://arxiv.org/html/2505.06120v1)
- MT-Bench-101 (ACL 2024). It uses a three-tier ability taxonomy, with 4,208 turns across 1,388 dialogues in 13 tasks — [arXiv abs](https://arxiv.org/abs/2402.14762); [ACL Anthology](https://aclanthology.org/2024.acl-long.401)
- The MT-Bench-101 tiers are perceptivity, adaptability and interactivity. Tasks that matter for edit flows include Anaphora Resolution ("it", "these" across turns), Context Memory, Content Rephrasing, Format Rephrasing (restructure the last reply and keep the same information), Self-correction, Self-affirmation (keep a correct answer when the user wrongly challenges it) and Instruction Clarification — [arXiv HTML](https://arxiv.org/html/2402.14762)
- MT-Bench-101 scoring: GPT-4 gives each evaluated turn a 1-10 score with task-specific guidelines. The dialogue score is the lowest turn score, because one failed response can derail a connected conversation. Previous turns use a human-curated "golden" history, not the model's own earlier replies, and only the newest response is evaluated — [arXiv HTML](https://arxiv.org/html/2402.14762)
- MT-Eval (EMNLP 2024). It has four interaction types: recollection (retrieve information from earlier turns), expansion, refinement (follow progressively more complex instructions) and follow-up (answer questions about the model's own previous response). The set has 168 dialogues and 1,170 turns — [ACL Anthology](https://aclanthology.org/2024.emnlp-main.1124); [HF dataset card](https://huggingface.co/datasets/wckwan/MT-Eval/blob/main/README.md)
- MT-Eval finding: most models perform worse in multi-turn than in single-turn versions of the same queries. The authors tie the drop to the distance to the relevant content and to error propagation, not to basic capability — [arXiv abs](https://arxiv.org/abs/2401.16745)
- MultiChallenge (Scale AI; arXiv Jan 2025, v2 Mar 2025; venue not verified). It has four categories: instruction retention, inference memory, reliable versioned editing and self-coherence. The set has 273 conversations, 41 of them in versioned editing. Conversations run up to 10 turns — [arXiv HTML v2](https://arxiv.org/html/2501.17399v2)
- MultiChallenge defines reliable versioned editing as testing "whether LLMs can properly help humans revise existing materials through back-and-forth iterations with human users". One example needs the model to resolve "the plan we had before we adjusted the workshop's ending time". Another asks for an itinerary and then several changes, and the model fails if the final version omits any requested change — [arXiv HTML v1](https://arxiv.org/html/2501.17399v1)
- In the original paper, all frontier models scored below 50%. The best was Claude 3.5 Sonnet (June 2024), at 41.4% average accuracy — [arXiv PDF](https://arxiv.org/pdf/2501.17399)
- In a March 2026 update, Scale revised 54 tasks to reduce ambiguity. Reliable versioned editing was the hardest axis, with a best score of 57.50 — [Scale Labs update](https://labs.scale.com/blog/multichallenge-update); [leaderboard](https://labs.scale.com/leaderboard/multichallenge)
- MINT (ICLR 2024 per the search summary; arXiv Sep 2023). Models can run Python as a tool and receive natural-language feedback that gpt-4-0613 simulates. Feedback gives absolute gains of 2-17%. Each extra tool turn gives 1-8%. Supervised instruction fine-tuning and RLHF generally hurt multi-turn performance — [arXiv abs](https://arxiv.org/abs/2309.10691); [arXiv HTML v3](https://arxiv.org/html/2309.10691v3)

**Code editing and multi-turn code generation**
- InterCode (NeurIPS 2023 Datasets and Benchmarks; 2023, older). It frames interactive coding as an RL environment: code is the action, and execution output is the observation. It has Bash, SQL and Python environments built from NL2Bash, Spider and MBPP, plus a Capture the Flag demo — [NeurIPS proceedings](https://proceedings.neurips.cc/paper_files/paper/2023/hash/4b175d846fb008d540d233c188379ff9-Abstract.html); [GitHub](https://github.com/princeton-nlp/intercode)
- CanItEdit (Northeastern; arXiv Dec 2023, later versions; venue not verified). The later versions have 105 hand-crafted code-editing problems. Each problem has a "descriptive" and a "lazy" instruction and a hidden test suite. Scoring uses pass@k for correctness and ExcessCode for unnecessary changes — [arXiv HTML v6](https://arxiv.org/html/2312.12450v6); [arXiv HTML v3](https://arxiv.org/html/2312.12450v3)
- CodeEditorBench (arXiv Apr 2024; venue not verified). It covers four single-turn edit types: debugging, translating, polishing and requirement switching. It tests 19 LLMs. A subset, CodeEditorBench_Plus, uses timestamp filtering to reduce contamination — [arXiv HTML](https://arxiv.org/html/2404.03543v1)
- ConvCodeWorld (Snowflake AI Research and Seoul National University; arXiv Feb 2025; venue not verified). It simulates 9 interactive scenarios that combine three feedback types: compilation feedback, execution feedback with varying test coverage, and verbal feedback that GPT-4o generates at different expertise levels. ConvCodeBench is a cheaper static variant. It needs no real-time feedback generation and keeps a strong correlation with ConvCodeWorld — [arXiv HTML](https://arxiv.org/html/2502.19852v1); [arXiv PDF](https://arxiv.org/pdf/2502.19852)
- CodeFlowBench (arXiv Apr 2025; venue not verified). It tests "codeflow": implementing new functionality by reusing existing functions over multiple turns. It has 5,000+ Codeforces problems (CodeFlowBench-Comp) and a GitHub-based part (CodeFlowBench-Repo). The authors report a large performance drop in codeflow scenarios, even for reasoning models — [arXiv HTML v3](https://arxiv.org/html/2504.21751v3)
- MT-Sec (University of Maryland; NeurIPS 2025 listing; EMNLP 2026 main per the search summary, whose Anthology link had no title). It turns single-turn secure-coding tasks into 3-turn conversations of four types: expansion, editing, refactoring and debugging. "Correct & secure" outputs drop by 15-20% from single-turn to multi-turn. Agent scaffolding can improve correctness but sometimes costs security — [project page](https://mt-sec.github.io); [arXiv PDF](https://arxiv.org/pdf/2510.13859); [ACL Anthology](https://aclanthology.org/2026.emnlp-main.1988); [NeurIPS 2025](https://neurips.cc/virtual/2025/128046)
- The MT-Sec sources do not agree on the model count. The NeurIPS and EMNLP listings say 30 models. The project page says 32 models plus 3 coding agents — [project page](https://mt-sec.github.io); [ACL Anthology](https://aclanthology.org/2026.emnlp-main.1988)

**UI and web generation**
- Design2Code (Si et al.; arXiv Mar 2024; venue not verified here). It is a single-shot screenshot-to-code benchmark, not a multi-turn one. It has 484 real-world webpages from C4 and a harder subset of 80 pages (Design2Code-HARD) — [GitHub](https://github.com/NoviScl/Design2Code); [alphaXiv overview](https://www.alphaxiv.org/overview/2403.03163)
- Sketch2Code (Li et al.; NAACL 2025). It pairs 731 human-drawn sketches with 484 webpages from Design2Code. Its multi-turn part has two scenarios: "feedback following" and "question asking". Both use an LLM-simulated user for 5 rounds, on a random subset of 50 sketches — [ACL Anthology](https://aclanthology.org/2025.naacl-long.198); [arXiv HTML](https://arxiv.org/html/2410.16232v1)
- Sketch2Code metrics: visual similarity is the average of the Block-Match, Text, Position, Color and CLIP scores. Layout similarity is an IoU of the areas that each component type's bounding boxes cover, as a weighted average across types. The authors track improvement per turn (k=0 to k=5) — [arXiv HTML](https://arxiv.org/html/2410.16232v1)
- Sketch2Code results: in feedback following, all models improved. The best commercial models gained up to 7.1% in visual similarity and 2.7% in layout IoU over five rounds. In question asking, all models "struggled to pose effective questions". Model-generated questions reduced visual similarity by 1.12% per question on average. Expert questions improved it by 0.58% — [arXiv HTML](https://arxiv.org/html/2410.16232v1)
- Interaction2Code (arXiv Nov 2024; ASE 2025 per the search summary). It tests interactive webpages (state changes after clicks and similar events), not multi-turn dialogue. Version 3 has 127 webpages, 374 interactions, 15 topics and 31 interaction types — [arXiv HTML v3](https://arxiv.org/html/2411.03292v3)
- WebVIA (arXiv Nov 2025; venue not verified) proposes UIFlow2Code-Bench. It has 50 synthesized webpages, each with multi-state screenshots captured during interaction — [arXiv PDF](https://arxiv.org/pdf/2511.06251)
- WebDev Arena (LMArena) collects crowdsourced human preferences for web-development outputs. It covers only the Next.js framework. LMArena launched a successor, Code Arena, for complete applications — [InfoQ, Nov 2025](https://www.infoq.com/news/2025/11/code-arena)
- ArtifactsBench (Tencent Hunyuan; arXiv Jul 2025; venue not verified). It has 1,825 tasks. A checklist-guided VLM judge reviews screenshots and interaction traces of the generated artifacts — [arXiv HTML v2](https://arxiv.org/html/2507.04952v2)

**Chart, SVG and image editing (analogies)**
- ChartEditBench (CMU; arXiv Feb 2026; no venue named). It has 5,000 modification chains of N=5 turns (default) after the initial chart. Difficulty rises along the chain, from simple styling at turn 1 to complex transformations at turns 4-5. Each turn builds on the model's previous prediction. When code fails to render, the harness falls back to the last successful code (`using_fallback` flag) — [arXiv HTML](https://arxiv.org/html/2602.15758)
- ChartEditBench metrics: execution rate, assertion pass rates for programmatic instructions (instruction following), code-quality assertions (imports, `savefig`, `close`), and an LLM or VLM visual-similarity score against the ground-truth chart. The paper gives two different counts of edit types: 12 in the introduction, 35 in section 3.5 — [arXiv HTML](https://arxiv.org/html/2602.15758)
- ChartEditBench results: all models decline monotonically from turn 1 to turn 5. For example, Claude Haiku 4.5 goes from 2.46 to 1.97 (a 20% drop). Visual similarity has the steepest decline, about 35% on average — [arXiv HTML](https://arxiv.org/html/2602.15758)
- SVGEditBench (University of Tokyo; CVPR 2024 Workshop). It has six predefined, easy SVG-editing tasks on Twemoji images — [arXiv HTML](https://arxiv.org/html/2404.13710v1); [CVPRW supplemental](https://openaccess.thecvf.com/content/CVPR2024W/GDUG/supplemental/Nishina_SVGEditBench_A_Benchmark_CVPRW_2024_supplemental.pdf)
- SVGEditBench V2 (arXiv Feb 2025; venue not verified). It has 1,683 triplets of original SVG, ground-truth edited SVG and editing prompt. GPT-4o generated the prompts. The 15 LLMs and 7 LMMs that it tests "generally struggle to follow editing prompts" — [arXiv HTML](https://arxiv.org/html/2502.19453v1)
- MagicBrush (arXiv Jun 2023; 2023, older; venue not verified). It has over 10k manually annotated (source, instruction, target) triplets from 5,313 editing sessions, with single-turn and multi-turn settings. The multi-turn setting scores the final image of each session, which the model edits iteratively from the first source image. Mask-free methods score worse in multi-turn than in single-turn (higher L1 and L2, lower CLIP-I and DINO) — [arXiv PDF](https://arxiv.org/pdf/2306.10012)
- EdiVal-Agent (arXiv Sep 2025, v2 Oct 2025; ICLR 2026 per the alphaXiv header). It is an object-centric framework for multi-turn image editing. It scores instruction following, content consistency and visual quality at each turn — [arXiv HTML v2](https://arxiv.org/html/2509.13399v2); [alphaXiv](https://www.alphaxiv.org/abs/2509.13399.md)
- EdiVal results: models degrade from turn 1 to turn 3. Qwen-Image-Edit has an overall score (EdiVal-O) of 78.36 at turn 1, and its instruction-following score falls from 72.90 to 22.55. The authors attribute this to exposure bias. Seedream 4.0 falls from 75.93 to 41.59, and Nano Banana from 70.70 to 35.35. The fetched text did not name the metric for these two models — [arXiv HTML v2](https://arxiv.org/html/2509.13399v2)

### Inferences
- Common pattern: most benchmarks score each turn with deterministic checks (tests, assertions, structural metrics) and add a judge model only for subjective quality. This pattern fits a DSL app well, because the app can parse the DSL and render it headless.
- Benchmarks that transfer best to the DSL app (my ranking):
  1. ChartEditBench, the closest analog. It has a chain of N edits, a code-to-image render, an execution rate, per-instruction assertions, and a fallback to the last valid state. Cost: cheap to replicate with hand-written chains.
  2. The Laban sharding method. Take a full UI spec, split it into shards, and compare FULL, CONCAT and SHARDED on the same checks. The gap between CONCAT and SHARDED isolates the multi-turn effect. Cost: cheap per scenario, because sharding a few dozen specs by hand is feasible. Reproducing the paper's scale is costly (the authors estimate about $5,000).
  3. CanItEdit, for ExcessCode (see section 2). It also tests "lazy" against "descriptive" instructions, which matches real follow-up prompts.
  4. Sketch2Code, for per-turn improvement curves with layout IoU and a simulated user.
- MultiChallenge's "reliable versioned editing" category is the closest published test of "revise across rounds and keep the right version". It is text-only, but its design (instance-level binary rubric questions) transfers directly.
- Crowdsourced arenas (WebDev Arena, Code Arena) need many human votes. They are costly and out of reach for a small team, but their rankings can serve as a sanity check for a judge, as in ArtifactsBench.

### Gaps
- I did not find a published benchmark for multi-turn editing of a custom UI DSL or of diagrams (for example Mermaid or Graphviz) with follow-up prompts. ChartEditBench and SVGEditBench V2 are the closest. SVGEditBench V2 is single-turn.
- I did not verify the venue for CanItEdit, CodeEditorBench, ConvCodeWorld, CodeFlowBench, Design2Code, ArtifactsBench, MultiChallenge or MagicBrush in this session.
- I found no "iterative refinement of UI with feedback" benchmark that scores preservation of untouched UI parts. Sketch2Code measures convergence to a target, not preservation.

## 2. How do methods check that an edit kept everything else, and that the edit hit the right target (reference resolution such as "it", "the previous one", "undo")?

### Takeaway
Preservation checks exist in three forms. The first is a code-level count of unnecessary changes (CanItEdit ExcessCode). The second is a feature similarity on the regions that must stay the same (EdiVal on unchanged objects, MagicBrush against the ground truth). The third is a human check (ChartEditBench "preservation of unmodified elements"). Pixel L1 is fragile, because a small shift produces a large error. Published tests for reference resolution exist only for text conversations: MT-Bench-101 (Anaphora Resolution, Self-affirmation), MultiChallenge (versioned editing, with references such as "the plan we had before") and MT-Eval (recollection, follow-up). I found none for UI or visual-artifact edits.

### Cited Findings
- CanItEdit defines ExcessCode as the fraction of changed lines that the test suite does not cover. It measures unnecessary changes, next to pass@k for correctness. In one table (v3), GPT-4 has pass@1 63.33 with ExcessCode 0.15 on descriptive prompts. GPT-3.5-Turbo has 48.14 with ExcessCode 0.47. The figures can differ across paper versions — [arXiv HTML v3](https://arxiv.org/html/2312.12450v3); [arXiv HTML v6](https://arxiv.org/html/2312.12450v6)
- EdiVal-Agent measures content consistency as the semantic similarity of unchanged objects and of the background. It uses DINOv3 features instead of pixel L1, because "even small shifts in object location can lead to large variations in pixel-wise L1 loss" — [arXiv HTML v2](https://arxiv.org/html/2509.13399v2)
- EdiVal measures instruction following (EdiVal-IF) with an open-vocabulary object detector (Grounding-DINO) for symbolic checks, and with Qwen2.5-VL on detector crops for semantic checks. EdiVal-IF reaches 81.3% agreement with humans, against 75.2% for Qwen2.5-VL alone and 65.4% for thresholded CLIP_dir. Inter-annotator agreement is 85.5% — [arXiv HTML v2](https://arxiv.org/html/2509.13399v2)
- MagicBrush compares each edited image with a ground-truth target image, using L1, CLIP-I and DINO. For multi-turn, it compares only the final image of the session — [arXiv PDF](https://arxiv.org/pdf/2306.10012)
- ChartEditBench has no automated metric for the preservation of earlier edits. Only its human annotators assess the "preservation of unmodified elements". Two experts rated 400 sampled instances, and the paper does not report the kappa values — [arXiv HTML](https://arxiv.org/html/2602.15758)
- ChartEditBench uses per-instruction assertions for programmatic instructions (assertion pass rate) — [arXiv HTML](https://arxiv.org/html/2602.15758)
- Sketch2Code measures layout similarity per component type, as the IoU of bounding-box areas between the reference page and the generated page — [arXiv HTML](https://arxiv.org/html/2410.16232v1)
- MultiChallenge "reliable versioned editing" tests whether a model can help a user revise existing material across repeated back-and-forth rounds. One example needs the model to resolve "the plan we had before we adjusted the workshop's ending time". Another fails the model if the final itinerary omits any of several requested changes — [arXiv HTML v1](https://arxiv.org/html/2501.17399v1)
- It is the hardest axis in the March 2026 update (best score 57.50) — [Scale Labs update](https://labs.scale.com/blog/multichallenge-update)
- MT-Bench-101 has an Anaphora Resolution task: the model must work out what pronouns such as "it" or "these" refer to across turns. Its Self-affirmation task checks that the model keeps a correct answer when the user wrongly challenges it. Its Format Rephrasing task checks that the model restructures its last reply and keeps the same information — [arXiv HTML](https://arxiv.org/html/2402.14762)
- MT-Bench-101 feeds a human-curated "golden" history for previous turns and evaluates only the newest response. This isolates per-turn skill from error accumulation. It scores a dialogue with its lowest turn score — [arXiv HTML](https://arxiv.org/html/2402.14762)
- MT-Eval "recollection" tests whether a model retrieves information from earlier turns. "Follow-up" tests whether it answers questions built on its own previous response. Performance drops with the distance to the relevant content — [arXiv abs](https://arxiv.org/abs/2401.16745); [HF dataset card](https://huggingface.co/datasets/wckwan/MT-Eval/blob/main/README.md)
- The Laban paper uses CONCAT, RECAP and SNOWBALL as controls. They separate information loss (CONCAT) from the multi-turn effect (SHARDED), and test whether restating context recovers performance (RECAP, SNOWBALL) — [arXiv HTML](https://arxiv.org/html/2505.06120v1)
- MT-Sec includes "editing" and "refactoring" turns. In these turns, the model must change code while it keeps the code correct and secure — [project page](https://mt-sec.github.io)
- CodeFlowBench requires models to reuse functions from earlier turns, which tests whether earlier code survives and stays usable — [arXiv HTML v3](https://arxiv.org/html/2504.21751v3)

### Inferences
- **Structural preservation check (cheap, deterministic; the strongest fit).** Parse the DSL before and after each turn into an AST. Each scenario step declares an "allowed change set": the node paths and properties that the prompt targets. The test asserts that every node outside this set is structurally equal. An ExcessCode analog is the fraction of changed nodes outside the allowed set. It needs no model call.
- **Target check (cheap).** Assert that the diff touches the allowed set, and that the change has the expected direction (for example, the font size increases after "bigger"). This is the DSL equivalent of ChartEditBench assertions.
- **Render-level preservation check (cheap to moderate).** The headless renderer can probably emit the bounding box of each node. Compare the boxes and colors of untouched nodes between turn n-1 and turn n with a tolerance. Avoid raw pixel L1 on the full image, for the reason that EdiVal gives. If an image metric is needed, mask out the target region first.
- **Reference-resolution tests (cheap, scripted).**
  - "it" or "that one": turn k introduces or selects element X, and turn k+1 says "make it red". Assert that only X changed.
  - "the previous one": keep a version history, and assert that the resolved element or version matches the expected one.
  - "undo" or "go back to the version before": assert that the AST after the undo is exactly equal to the AST at turn n-1. This check is binary and very cheap.
  - Add distractors, as MT-Eval does with distance: insert unrelated turns between the antecedent and the reference, and measure how accuracy falls with distance.
- **Accumulation versus per-turn skill.** Run each chain twice. In "own-output" mode, each turn edits the model's previous output (as in ChartEditBench). In "golden" mode, each turn edits a reference DSL (as MT-Bench-101 does with its golden history). The gap between the two modes measures error accumulation. Combining the two modes in one suite is my idea.
- **Dialogue score.** The MT-Bench-101 rule (the dialogue score is its lowest turn score) fits edit chains: a broken turn 3 makes the whole flow fail for the user.
- **Self-affirmation test for the DSL app (cheap).** The user wrongly says "the button is still blue" after a correct edit to red. Assert that the model does not change the DSL again.
- **Laban-style control for the app.** Run the same final spec as one prompt (FULL), as a bullet list (CONCAT) and as successive follow-ups (SHARDED). Then run the same structural checks on the three results.

### Gaps
- I found no published benchmark that tests "it", "the previous one" or "undo" in UI or visual-artifact editing. MultiChallenge versioned editing and MT-Bench-101 Anaphora Resolution are text-only.
- I found no benchmark with an explicit "undo" turn whose expected result is exact equality with an earlier version.
- I found no source that validates AST-level preservation checks against human judgments. The structural method above is an inference.
- I did not find the exact per-turn formula that MagicBrush uses for multi-turn (I saw only that it scores the final image of the session).

## 3. How reliable is LLM-as-judge or VLM-as-judge on rendered screenshots for UI edits, which biases are known, and which rubrics are recommended?

### Takeaway
VLM and LLM judges agree with humans reasonably well in pairwise comparisons and with specific binary checklists. They are weaker at absolute scores, at spatial and small local changes, and at functional equivalence. The best general judge in WebDevJudge reaches 70.34% agreement, against about 84.56% for human experts. Rubric-specific judges report about 91-94% agreement on their own benchmarks: MultiChallenge (93.95%, read in the paper) and ArtifactsBench (90.95% pairwise, from a search summary). The consistent advice: one isolated judge per dimension, binary rubric items written per test case, pairwise comparison with an order swap, an "Unknown" option, and calibration against a small human-labelled set.

### Cited Findings
- WebDevJudge (ICLR 2026, oral). The best judge, GPT-4.1 in the pairwise paradigm, reaches 70.34% agreement with expert preferences. Human experts reach 84.56%, and inter-annotator agreement is 89.7%. The authors describe "a performance discrepancy of about 15%" — [arXiv HTML v2](https://arxiv.org/html/2510.18560v2); [ICLR 2026 oral](https://iclr.cc/virtual/2026/oral/10010880)
- WebDevJudge reports that pairwise comparison beats single-answer grading by over 8.0% in agreement on average. In single-answer grading, binary rubric items beat multi-point Likert scales — [arXiv HTML v2](https://arxiv.org/html/2510.18560v2)
- WebDevJudge finds code "the most critical modality" for judging web-development tasks. Code and screenshots together give the best pairwise results. An interactive agentic judge "fails to outperform the vanilla models", because errors accumulate across planning and execution — [arXiv HTML v2](https://arxiv.org/html/2510.18560v2)
- WebDevJudge failure modes — [arXiv HTML v2](https://arxiv.org/html/2510.18560v2):
  - Positional bias that persists even when the prompt says to ignore the order.
  - Failure to recognize functional equivalence ("literal interpretation rather than intent").
  - Weak feasibility verification: LLM judges have moderate recall and low precision, and agentic judges have higher precision and lower recall.
- WebDevJudge uses query-specific rubric trees with binary leaves, organized into intention, static quality and dynamic behavior. Rubric-guided annotation raised agreement. LLM-generated rubrics can be "either too specific or too broad" for vague queries, so humans must still review them — [arXiv HTML v2](https://arxiv.org/html/2510.18560v2)
- ArtifactsBench reports that its checklist-guided VLM judge (screenshots plus interaction traces) reaches 94.4% ranking consistency with WebDev Arena, and up to 90.95% pairwise agreement with human experts (search summary) — [arXiv HTML v2](https://arxiv.org/html/2507.04952v2)
- MultiChallenge: human raters write one binary yes/no rubric question per example, and an LLM judge answers it from the final response. This gives 93.95% agreement with human raters, against 37.33% for a baseline judge that receives the full conversation and a general evaluation instruction — [arXiv HTML v2](https://arxiv.org/html/2501.17399v2)
- MLLM-as-a-Judge (ICML 2024) tests VLM judges on scoring, pair comparison and batch ranking. It reports egocentric bias, position bias, length bias and hallucination. Chain-of-thought and a vision expert system mitigate some of these biases — [arXiv abs](https://arxiv.org/abs/2402.04788); [ICML 2024](https://icml.cc/virtual/2024/poster/33545)
- A third-party summary reports that GPT-4V aligns reasonably well with humans in pairwise judgments, but shows significant bias and inconsistency in absolute scoring and ranking — [search summary citing arXiv 2402.04788](https://arxiv.org/pdf/2402.04788)
- EdiVal-Agent states that VLMs "have limited sensitivity to pixel-level changes and frequently miss subtle, localized modifications" and are "notoriously poor at spatial reasoning". On position-change edits, Qwen2.5-VL has a PLCC of -0.0381, against 0.3907 for the detector-based EdiVal-IF. VLM quality scores stayed above 50 while a human-preference quality model (HPS) fell from 6.19 to 3.34 — [arXiv HTML v2](https://arxiv.org/html/2509.13399v2)
- Work on perceptual judgment bias (KAIST and KRAFTON, ICML 2026 slides) reports that multimodal judges fail to penalize visual claims that contradict the image. The authors argue that anchoring on the text matters more than misreading the image — [ICML 2026 slides](https://icml.cc/media/icml-2026/Slides/61108.pdf)
- MM-JudgeBias (ACL 2026) defines nine compositional bias types for VLM judges and tests 26 multimodal models (search summary) — [ACL Anthology PDF](https://aclanthology.org/2026.acl-long.1162.pdf)
- Anthropic, "Demystifying evals for AI agents" (Jan 9, 2026) — [Anthropic Engineering](https://www.anthropic.com/engineering/demystifying-evals-for-ai-agents):
  - Combine three grader types: code-based (fast, cheap, "brittle to valid variations"), model-based (flexible, non-deterministic, "more expensive than code") and human (gold standard, expensive, slow).
  - "Grade each dimension with an isolated LLM-as-judge."
  - Use structured rubrics, partial credit, and an "Unknown" option.
  - Calibrate model graders "closely" with human experts.
- Hamel Husain's "critique shadowing": a domain expert makes a binary pass or fail call with a written critique. These critiques then seed a few-shot LLM judge. He advises against 1-5 scales — [hamel.dev](https://hamel.dev/blog/posts/llm-judge/); [Simon Willison summary](https://simonwillison.net/2024/Oct/30/llm-as-a-judge)
- Caveat from the same line of writing: raw agreement can hide problems. A judge that always answers "Pass" scores 95% agreement when 5% of the examples fail. Teams should therefore measure whether the judge catches the failures that matter — [newsletter excerpt](https://newsletter.systemdesign.one/p/how-to-build-llm-judge?action=share)

### Inferences
- For the DSL app, a VLM judge should be the last layer, not the first. Deterministic AST and render checks cover the target, preservation and undo (section 2). They are cheaper, and they avoid the VLM weaknesses on spatial and small local changes that EdiVal reports.
- Use the VLM judge for what code cannot check: visual hierarchy, legibility, "looks like what the user asked for", and aesthetic regressions. Give it a binary question per scenario step, written by hand (MultiChallenge style). Example: "Is the header button now red, with the rest of the header unchanged? yes / no / unknown". Cost: moderate, one call per turn per run.
- For before-and-after or A/B comparisons, use pairwise prompts with both orders, and count a win only when both orders agree. WebDevJudge and MLLM-as-a-Judge both report position bias.
- Give the judge both the DSL text and the screenshot, because WebDevJudge finds code the most informative modality. The anchoring result from the ICML 2026 slides suggests a control: also ask one image-only question, so that a DSL that looks correct cannot hide a wrong render.
- Calibration plan (cheap to moderate): a person labels 50-100 (turn, screenshot) pairs as pass or fail with a critique. Measure the judge's true-positive and true-negative rates separately, not raw agreement. Re-check after any change to the judge prompt.
- Avoid an agentic judge that drives the UI. WebDevJudge found that it does not beat a plain judge, and it costs more.

### Gaps
- I found no study of VLM-judge reliability for edits to a custom DSL-rendered UI, or for "did only X change" questions on UI screenshots specifically. EdiVal (natural images) is the closest evidence.
- I could not verify a Cohen's kappa > 0.85 figure that a secondary source (ReLook, arXiv 2510.11498) attributes to VLM judges. I left it out.
- I did not read the Eugene Yan write-ups on LLM evaluators, the OpenAI evals guides or the Braintrust docs in this session.
- I did not read the full MLLM-as-a-Judge paper. Its numbers here come from the abstract and a third-party summary.

## 4. How do simulated-user methods work for multi-turn evaluation, and how many runs are needed given model nondeterminism (variance reporting, pass@k against pass^k)?

### Takeaway
LLM user simulators are the standard way to scale multi-turn evals (tau-bench, MINT, Sketch2Code, the Laban sharding work, ConvCodeWorld). They are useful but biased: agent success changed by up to 9 percentage points when the user model changed, and they miscalibrate task difficulty. Reliability needs repeated runs. Report pass^k (all k runs succeed) together with pass@k, and report a mean with its standard error. Even at temperature 0, sharded multi-turn runs stayed about 30% unreliable in the Laban experiments.

### Cited Findings
- tau-bench (Sierra; ICLR 2025). A language-model-simulated user interacts with an agent that uses domain API tools and policy guidelines. The authors introduce pass^k to measure the consistency of the agent across k i.i.d. trials — [arXiv abs](https://arxiv.org/abs/2406.12045v1); [ICLR 2025 proceedings](https://proceedings.iclr.cc/paper_files/paper/2025/hash/1b126cc38b8638e07bef37e7b2bb72bf-Abstract-Conference.html)
- tau-bench results (search summary): gpt-4o with function calling reaches about 61% pass^1 on tau-retail and about 35% on tau-airline. On tau-retail, pass^8 falls to about 25% — [arXiv abs](https://arxiv.org/abs/2406.12045v1)
- Caveat: "tau-bench" names a family of releases. Scores depend on the release, the user simulator and the metric definition, so scores across releases may not be comparable — [Arize glossary](https://arize.com/glossary/tau-bench/)
- Anthropic definitions: pass@k "measures the likelihood that an agent gets at least one correct solution in k attempts". pass^k "measures the probability that all k trials succeed". Example: a 75% per-trial success rate gives about 42% for passing three trials in a row (0.75^3) — [Anthropic Engineering](https://www.anthropic.com/engineering/demystifying-evals-for-ai-agents)
- Anthropic also notes that multi-turn agent evals "often require a second LLM to simulate the user". It advises grading the outcome (the final state of the environment) rather than the path, running multiple trials because outputs vary between runs, and starting with "20-50 simple tasks drawn from real failures" — [Anthropic Engineering](https://www.anthropic.com/engineering/demystifying-evals-for-ai-agents)
- Laban et al. user simulator: GPT-4o-mini sees the full sharded instruction and the conversation so far, picks the next shard that fits, and rephrases it without changing its content. GPT-4o-mini also extracts the answer and classifies the strategy. Manual inspection found simulation errors in under 5% of conversations, and errors against the assistant in under 2% — [arXiv HTML](https://arxiv.org/html/2505.06120v1)
- Laban et al. run N=10 simulations per model, instruction and simulation type. They report the mean performance P, the aptitude A90 (90th-percentile score) and the unreliability U90-10 (90th minus 10th percentile) — [arXiv HTML](https://arxiv.org/html/2505.06120v1)
- Laban et al. on temperature: a lower assistant temperature cut unreliability by about 50-80% in FULL and CONCAT. In SHARDED it gave little or no gain. Even with both the assistant and the user at temperature 0.0, SHARDED unreliability stayed near 30% — [arXiv HTML](https://arxiv.org/html/2505.06120v1)
- "Lost in Simulation" (ACL 2026; search summary) ran a user study on tau-bench retail tasks with participants in the US, India, Kenya and Nigeria — [arXiv abs](https://arxiv.org/abs/2601.17087); [ACL Anthology](https://aclanthology.org/2026.acl-long.2192/):
  - Agent success rates varied by up to 9 percentage points across user LLMs.
  - Simulated users underestimate success on hard tasks and overestimate it on moderate ones.
  - Simulated users ask more questions and are more polite than humans, and they show different failure patterns.
  - The authors question user simulation "as a stand-alone evaluation paradigm".
- MINT reports that feedback simulated by GPT-4 is as helpful as human-written feedback, both in a human evaluation and in task performance. It flags that simulated feedback may not cover every real user response. One evaluation costs about USD 100 in gpt-4-0613 fees, about 7% of the cost of human annotators — [arXiv HTML v3](https://arxiv.org/html/2309.10691v3); [arXiv abs](https://arxiv.org/abs/2309.10691)
- Sketch2Code validated its GPT-4o simulated user (temperature 0) against people. Its feedback was easy to follow in 86.7% of cases and accurate about differences in 83.3% of cases. Simulated feedback improved visual similarity by 1.41% per feedback, against 1.62% for UI/UX experts — [arXiv HTML](https://arxiv.org/html/2410.16232v1)
- ConvCodeWorld's static variant, ConvCodeBench, replays pre-generated feedback instead of generating it live. It keeps a strong correlation with the live version at lower cost — [arXiv HTML](https://arxiv.org/html/2502.19852v1)
- LangSmith and OpenEvals provide `run_multiturn_simulation` with `create_llm_simulated_user`. The simulated user can return fixed responses for the first turns. Trajectory evaluators, such as an LLM judge, score the whole conversation — [LangSmith docs](https://docs.langchain.com/langsmith/multi-turn-simulation); [OpenEvals README](https://raw.githubusercontent.com/langchain-ai/openevals/main/README.md)
- "Adding Error Bars to Evals" (Miller, Anthropic; arXiv Nov 2024; search summary) gives this advice — [arXiv abs](https://arxiv.org/abs/2411.00640v1); [Anthropic summary](https://www.anthropic.com/engineering/statistical-approach-to-model-evals):
  - Report the standard error of the mean and the number of questions.
  - For binary scores, use SE = sqrt(p(1-p)/n).
  - Compare models on question-level paired differences.
  - Account for clustered questions, because ignoring clustering can show a difference that does not exist.
  - Plan the sample size with a power analysis.

### Inferences
- **Scripted scenarios first (cheap, reproducible).** For a small app, most multi-turn tests can use fixed user turns ("create a login form", "make the button bigger", "undo"). A simulated user adds value mainly for open feedback ("this doesn't look like my sketch"). The ConvCodeBench idea applies: generate simulated turns once, review them, freeze them, and replay them.
- **Use an LLM simulator only where the turn depends on the output (moderate cost).** One example is a simulator that sees the target and the current render and writes the next correction (Sketch2Code style). Pin the simulator model and temperature. The "Lost in Simulation" result shows that changing the simulator model can move scores by up to 9 points.
- **Number of runs (my arithmetic, not a cited rule).**
  - k = 5 to 10 runs per scenario is a practical range. Laban uses N=10, and tau-bench reports up to k=8.
  - With 30 binary scenarios at a 70% pass rate, the standard error is about sqrt(0.7 x 0.3 / 30), which is about 0.084. The 95% interval is therefore about ±16 points. Small suites detect only large regressions unless the comparison is paired.
  - When comparing two prompt or model versions, run both on the same scenarios and test the paired per-scenario differences, as Miller recommends.
- **Metrics to report per scenario.**
  - pass^k, because an edit flow must work every time a user asks.
  - pass@k, to show the capability ceiling.
  - Mean ± SE across scenarios.
  - A per-scenario spread, such as an analog of the Laban U90-10.

  With n runs and c successes, the usual estimator is pass^k = C(c,k)/C(n,k). This is the standard combinatorial form. I did not check it against the tau-bench text in this session.
- **Do not count on temperature 0 for determinism** in multi-turn edit flows. Laban measured about 30% unreliability at temperature 0 in SHARDED.
- **Cost labels.**
  - Scripted scenarios with AST and render checks: cheap. There is one generation call per turn and no judge call.
  - A VLM judge per turn: moderate. The cost grows with turns x runs x scenarios.
  - A live LLM user simulator: moderate.
  - Human calibration labels: a one-off moderate cost.
  - Human studies or arena-style preference collection: costly.
  - Paper-scale simulation (Laban): costly, about $5,000.

### Gaps
- I found no source that states a recommended minimum k for pass^k on small suites. The k values above come from what the papers used.
- I did not read the tau-bench paper's exact pass^k estimator formula.
- I did not read the Braintrust multi-turn docs, the OpenAI evals guide or the Eugene Yan articles in this session.
- A 2025 position paper argues that CLT-based error bars fail on small, specialized benchmarks. I saw only a truncated arXiv ID (2503.1747…) in search results, so I did not cite it as a finding.
