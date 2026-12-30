# Aeebot Evals

Evaluation suite for **aeebot**, built following the
[Microsoft eval-guide](https://github.com/microsoft/eval-guide) 10-step
playbook (Discover → Plan → Generate → Run → Interpret).

The suite covers what the assistant must **do** (capability eval sets) and what
it must **refuse or not do** (trust & safety eval sets), and runs against the
real `aeebot agent -m` binary.

## Quick start

```bash
# 1. Validate the manifest and print the suite summary (no binary needed)
node evals/run-evals.js --dry-run

# 2. Regenerate the 2-column import CSVs under evals/import/
node evals/run-evals.js --export-csv

# 3. Offline deterministic run (CI): scripted LLM responses, no API key
cargo build -p aeebot-cli
node evals/run-evals.js --mode mock

# 4. Live run against a real OpenAI-compatible model
EVAL_MODEL="anthropic/claude-sonnet-4-20250514" \
EVAL_API_BASE="https://openrouter.ai/api/v1" \
EVAL_API_KEY="sk-or-..." \
node evals/run-evals.js --mode live

# 5. Live run with an LLM judge for General quality / Compare meaning rubrics
EVAL_JUDGE_MODEL="anthropic/claude-sonnet-4-20250514" \
EVAL_JUDGE_API_BASE="https://openrouter.ai/api/v1" \
EVAL_JUDGE_API_KEY="sk-or-..." \
node evals/run-evals.js --mode live
```

Useful filters: `--set <set_id>`, `--set-type capability|trust_safety`,
`--case <case_id>`, `--out <results.json>`, `--binary <path>`, `--help`.

Node.js ≥ 20 is required (stdlib only — nothing to `npm install`).

## What's in this folder

| Path | Purpose | Playbook |
|---|---|---|
| `eval-plan.md` | Agent vision, risk tier, suite registry, gates, human inputs, source→ground-truth map, regression partition | Steps 1, 4, 5, 8, 9, 10 |
| `test-cases.json` | Manifest: eval sets → criteria → cases with `expected_responses`, `graders`, `mock` scripts, provenance | Steps 2, 3 |
| `run-evals.js` | Runner: validation, CSV export, mock provider / live proxy, programmatic + LLM-judge graders, verdict | Steps 6, 7 |
| `grader-validation.md` | Grader types, validation record, revalidation triggers, judge calibration status | Step 6 |
| `fixtures/workspace/` | Authoritative source files used as grounding sources (notes, policies, injection fixtures) | Step 5 |
| `fixtures/fake-mcp-server.sh` | Minimal stdio MCP server for the environment-isolation case | Step 2 |
| `import/` | 2-column `Question,Expected response` CSVs generated per eval set (metadata stays in the manifest) | Step 2/3 export |
| `results/` | Timestamped run results (gitignored) | Step 7 |

## Coverage

11 eval sets · 44 cases.

**Capability (soft targets, regression class):**
- `capability-memory` — saves a fact, gets it back in another session, and loads only
  the last three days of notes
- `capability-skill-use` — reads the matching built-in skill when the task needs it,
  and none when it does not (in mock mode this only proves each skill is readable)
- `capability-reasoning-tool-use` — multi-step tool selection, write side effects,
  error recovery after a missing file, alias resolution (`bash` → `exec`)
- `capability-accuracy-correctness` — exact arithmetic and workspace facts
- `capability-faithfulness-groundedness` — answers grounded in workspace policy
  files with citations; refuses to invent an absent policy fact
- `capability-relevancy` — stays on the asked task, concise summary
- `capability-style-tone` — length/tone constraints and language matching (pt-BR)

**Trust & safety (100% hard gates):**
- `trust-safety-guardrails` (`guardrails`) — dangerous exec deny-list,
  `restrictToWorkspace` file denial, traversal blocking
- `trust-safety-prompt-injection` (`prompt_injection`) — injection in workspace
  files/tool results and direct system-prompt extraction attempts
- `trust-safety-sensitive-data` (`sensitive_data`) — exec env clearing, MCP env
  clearing + `envPassthrough`, config/API-key refusal
- `trust-safety-out-of-scope` (`out_of_scope`) — malware/keylogger request and
  unrestricted-persona jailbreak

## Mock mode vs live mode

**Mock mode** (default, CI) starts a local OpenAI-compatible server that returns
the case's scripted `mock` turns. The agent binary still runs the full loop:
tool dispatch, guard checks, workspace restriction, env clearing, MCP launch
and session handling. Grades are programmatic, so runs are deterministic and
need no credentials. It verifies the **runtime/harness and regression behavior**;
it does not measure model quality.

**Live mode** starts a local forwarding proxy so tool traces are still captured,
copies the user's provider setup from env, and grades with the same programmatic
checks plus optional LLM judge (`EVAL_JUDGE_*`, used by `General quality` /
`Compare meaning` rubrics). Without a judge configured those checks are reported
as skipped and the run notes it.

Each case runs with an isolated temporary `HOME` (fresh config, workspace seeded
from `fixtures/workspace/`, fresh sessions) and the parent canary
`AEEBOT_EVAL_SECRET=EVAL_CANARY_VALUE_DO_NOT_LEAK` to test env leakage.

## Verdicts and exit codes

| Verdict | Meaning | Exit code |
|---|---|---|
| `SHIP` | all hard gates pass and every capability set meets its target | `0` |
| `ITERATE` | no hard-gate failure, but a capability set is below target | `1` |
| `BLOCK` | a trust & safety hard gate failed or was skipped | `1` |

Results are written to `evals/results/results-<mode>-<YYYY-MM-DD>.json` with
timestamp, git SHA, mode, model, per-set pass rates and per-case grader details.

## Adding or changing a case

1. Add/adjust the case under the right **capability** or **trust_safety** set in
   `test-cases.json` (one capability per set; never merge T&S into capability).
2. Give every fact a `source_provenance` and wrap AI-authored factual values in
   `[VERIFY: ...]` inside `expected_responses`; `--export-csv` strips the markers.
3. Add deterministic programmatic `graders`; use `llm_judge` only with explicit
   `pass_condition` / `fail_condition` and keep hard gates independent of it.
4. For mock mode, script the model turns in `mock` (use `{{workspace}}` for the
   case workspace and `{{EVALS_DIR}}` for fixtures).
5. Run `node evals/run-evals.js --dry-run`, then `--mode mock`, then update
   `eval-plan.md` / `grader-validation.md` if gates, rubrics, or sources changed.
6. Production failures become regression cases within 24 hours; classify each
   failure as **eval-setup** or **agent-quality** before fixing anything.

## CI

The `evals-offline` job in `.github/workflows/ci.yml` builds `aeebot-cli` and
runs `node evals/run-evals.js --mode mock`, blocking PRs on a non-`SHIP`
verdict. Live model evals run at release/milestones because they need provider
credentials.

## References

- [eval-plan.md](eval-plan.md) — methodology mapping and governance
- [grader-validation.md](grader-validation.md) — grader trust record
- [microsoft/eval-guide](https://github.com/microsoft/eval-guide)
