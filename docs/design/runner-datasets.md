# Bounded run-local datasets

Datasets extend the existing runtime-input boundary, not saved requests or a
second executor. JSON input optionally contains `dataset`, an array of rows,
each containing `variables: [{ name, value }]`. Row identity is its one-based
index; reports never copy row values. No dataset can cause implicit file reads.

Each row executes the existing ordered requests and iteration count. At most
100 rows and 1000 total request steps are admitted, under existing 256 KiB input
and 64 KiB value budgets. Every row must pass preflight before any fixture or
request starts. Unknown/duplicate/missing bindings and collisions with static
runtime values, saved environment/request values, fixtures or extractors fail
closed rather than defining surprising shadowing rules.

Rows start from the captured baseline environment plus their explicit values.
Scripts/extractors may change that row's run-local environment but cannot mutate
the next row or saved data. Existing cancellation, delay, stop-on-failure, timeout
and owned-service cleanup remain authoritative. API keys remain static, explicit
run-local credentials; dataset rows do not contain credential objects.

The native runtime-input dialog accepts JSON or CSV using Kit controls and a
bounded table preview. CSV supports explicit header-to-variable mapping, up to
256 KiB, 100 rows and 128 columns. Ignored columns are explicit; duplicate names,
ragged records, invalid mappings and empty mapped values fail validation. Strings,
leading zeros and large integers retain their exact text; no type inference occurs.
CLI uses normalized JSON through the existing `--inputs-stdin` contract.
Canonical reports add numeric dataset row identity; GUI and CLI use the same
executor and normalized results. The native dialog releases values on Run/cancel.

Verify multiple rows, isolation, missing/unknown/duplicate bindings, collisions,
byte/row/step boundaries, stop-on-failure, cancellation between rows, report
privacy/validation and real configured-fixture GUI/CLI parity. Saved environments,
profiles and portable bundles must remain byte-for-byte unchanged.

## Input and report contract

```json
{
  "dataset": [
    {"variables": [{"name": "RUN_LABEL", "value": "first"}]},
    {"variables": [{"name": "RUN_LABEL", "value": "second"}]}
  ],
  "api_keys": [{"name": "step_1_api_key", "value": "run-local-key"}]
}
```

The desktop Inputs action opens the preview without sending requests. The dataset
editor accepts the array only; static variables and API keys use the individual
fields. Run still prompts automatically for missing bindings. A row cannot be
empty and values keep the existing nonempty-value contract. CSV and JSON share
the same bounded runtime-input model; CSV data is not saved in a profile.
Each row starts a new environment snapshot, not new fixtures or HTTP cookie jars;
fixtures and the execution session are owned by the whole run. No cross-row
environment or extractor mutation is retained. This is not full transport-session
isolation between dataset rows.

Dataset runs emit report version 2, `dataset_rows`, and each step's one-based
`dataset_row`. Ordinary runs retain version 1 and no row identity. Both versions
are strictly validated within the existing JSON export envelope/archive. No
dataset values or binding names enter report rows.
