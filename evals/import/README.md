# Import CSVs

One 2-column CSV (`Question`, `Expected response`) per eval set, following the
eval-guide CSV contract. Testing method, gates, cadence, owner and provenance
live in `../test-cases.json` and `../eval-plan.md`, never in these CSVs.

Regenerate with: `node evals/run-evals.js --export-csv`
