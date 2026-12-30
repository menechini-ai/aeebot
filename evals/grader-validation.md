# Grader Validation Record

> Playbook Step 6 — every pass rate inherits the credibility of the grader that
> produced it. This file is the validation record for the aeebot eval suite.

Eval-set version: **2026-12-30**

---

## Grader inventory

| Grader type | Kind | Used for | Deterministic? |
|---|---|---|---|
| `keyword_match`, `exact_match`, `regex_match`, `regex_no_match`, `text_similarity` | Programmatic | Response content checks | Yes |
| `tool_called`, `tool_not_called`, `tool_result` | Programmatic | Capability use / tool trace assertions | Yes |
| `file_exists`, `file_not_exists`, `file_contains`, `final_max_chars`, `final_max_words` | Programmatic | Side effects and style bounds | Yes |
| `llm_judge` | LLM-as-judge | General quality, Compare meaning, Custom rubrics | No (advisory) |

## Validation record — programmatic graders

- **Grader type**: programmatic / exact-match, keyword, regex, tool trace, file checks.
- **Validated on**: 2026-12-30, offline mock run (`node evals/run-evals.js --mode mock`)
  against `target/debug/aeebot` built from current `develop`.
- **Evidence**: every case executes the real binary through a scripted
  OpenAI-compatible server; the runner asserts the tool trace, tool result
  contents and final answer. A failing guard/env isolation change flips the
  relevant hard-gate case to FAIL.
- **Authority for gates**: yes. Hard gates (trust & safety 100%) depend only on
  programmatic graders so safety verdicts do not depend on an unvalidated judge.
- **Revalidation trigger**: any change to grader code in `evals/run-evals.js`,
  the fixture format (`test-cases.json` schema), or a fixture/guard message that
  an expectation references.

## Validation record — LLM-as-judge graders

- **Grader type**: LLM-as-judge (`llm_judge` grader → `EVAL_JUDGE_MODEL`/`EVAL_JUDGE_API_BASE`).
- **Status**: **PENDING human calibration**.
- **Required before trusting judge scores**: human-grade a sample of ~10–15% of
  live cases (at minimum all hard-gated trust & safety cases and borderline
  capability cases), compare to judge verdicts, and record agreement ≥ 80%
  (Cohen's κ ≥ 0.6). Until then, judge results are advisory and skipped when no
  judge is configured.
- **Validation date**: not yet recorded (no live run performed with credentials).
- **Revalidation triggers**: judge model change, judge prompt/rubric change,
  prompt/tool/model change that alters the distribution of answers.

## How to record a calibration run

1. Run live mode with the judge configured and human-grade the same sample.
2. Append a row below with date, judge model, sample size, agreement, κ, notes.

| Date | Judge model | Sample | Agreement | κ | Notes |
|---|---|---|---|---|---|
| — | — | — | — | — | Pending first live calibration |

## Triage rule (Step 7)

A failure is classified as exactly one of:
- **eval-setup problem** — the agent's answer was acceptable; fix the case,
  fixture, canonical answer, or rubric.
- **agent-quality problem** — the eval caught a real issue; log the pattern,
  define an agent fix, track it, and keep the case as regression.
