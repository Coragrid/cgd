# Automating `cgd`

These examples use `cgd`'s headless commands and the Coragrid API. Alpha command
and output contracts may change before 1.0.

## Credential handling

Automation reads a scoped API key from `CORAGRID_API_KEY`. Supply it through a
CI secret store or an ephemeral process environment; do not put it in a command
argument, repository file, generated completion, or captured diagnostic bundle.

```bash
export CORAGRID_API_KEY="${CORAGRID_API_KEY:?provide a scoped Coragrid key}"
cgd --output json auth status | jq '{principal_type, scopes, limits}'
```

`cgd auth status` returns safe caller metadata. It never returns the bearer
secret, and neither does `cgd config list`: of the credential it reports only
`credential_source` and, when one is configured, the non-secret
`credential_ref`, beside the local settings and the configuration path. Human
workstation profiles may use a
reference such as `os-keyring:cgd/default`; automation should continue to
inject a scoped, revocable environment key instead of depending on an
interactive OS credential service.

## Resolve once, reuse the permanent ID

Use `--quiet` when the only desired stdout value is the canonical public ID:

```bash
company_id="$(
  cgd --quiet resolve "Example Robotics Oy" \
    --address-country FI \
    --require-unique
)"

case "${company_id}" in
  co_*) ;;
  *) printf 'unexpected Coragrid ID: %s\n' "${company_id}" >&2; exit 70 ;;
esac

cgd --output json companies get "${company_id}" \
  | jq '{id, name, lifecycle, country_code, as_of_date}'
```

Store the returned `co_` ID. A redirected, split, or tombstoned handle remains
resolvable and reports its lifecycle explicitly.

## Read normalized officers

```bash
cgd --output jsonl companies officers "${company_id}" --limit 100 \
  | jq -r '[.name, (.roles | join("|")), .source.system] | @tsv'
```

The command consumes one Coragrid-owned officer shape across jurisdictions.
Source-system names are result provenance for authenticated callers; scripts
must not infer a complete country/source capability matrix from them.

## Read ownership, beneficial owners and relationships

```bash
cgd --output jsonl companies ownership "${company_id}" --limit 200 \
  | jq -r '[.object, (.holder.type // "stated"), (.holder.name // .stated.name),
      (.ownership_percent // ""), (.fact_id // .reason)] | @tsv'
```

Each row is an `ownership_interest`, a fact with its `fact_id`, or an
`ownership_statement`: a holder that attached to no registered unit, served as
written beside its `reason`, with no `fact_id`. A `legal_person` holder has a
`co_` ID only when its `record_state` is `ingested`; a `statement_only` unit
carries its namespace and number instead. Percentages are decimal strings.

Both lists need `companies:read`. The beneficial owners also need
`ownership:read`. The holders need `ownership:read`, or `ownership:corporate`,
which serves the legal-person interests and the statements and counts the
natural-person rows left out in `withheld_natural_persons`. Every format
reports the withheld count on stderr when present. When `has_more` is true, the
count is a lower bound and a separate notice says that more rows exist than
were returned. The maximum `--limit` is 200. Neither list serves a further
page.

```bash
cgd --output json companies beneficial-owners "${company_id}" \
  | jq '{computation, owners: [.data[] | {kind, id: .person.id, ownership_percent}]}'
cgd --output json companies relationships "${company_id}" | jq '{unit_of, units}'
```

`computation` is absent until a run has processed the company, and its
`not_found` state never means the company has no beneficial owner. The
relationships need only `companies:read`. A key without a route's scope exits
`4`. A list holding a row from a source not cleared for this use is refused
whole with `source_rights_restricted` and exits `70`. A smaller `--limit`
does not avoid the refusal; report the code and the request ID.

## Ownership JSONL and CSV shapes

JSON is the response body unchanged. JSONL from `companies ownership` and
`companies beneficial-owners` prints each `data` row on its own line, as
served, and nothing of the list around the rows. The lines carry no
`company_id`. `has_more` and `withheld_natural_persons` reach stderr as
`notice:` lines. JSONL leaves out a beneficial-owner list's `computation`,
which JSON carries, the table shows and CSV repeats on each owner record.
`companies relationships` returns one resource, not a list, so its
JSONL is the whole body on one line.

CSV prints its header, then one record per row in the API's order. With no
rows it prints the header alone. The headers are:

```text
# companies ownership
company_id,object,fact_id,interest_type,holder_type,holder_record_state,holder_id,holder_name,holder_namespace,holder_number,holder_date_of_birth,holder_nationalities,holder_residence_country,reason,stated_name,stated_country,stated_register_label,stated_number,written_key_namespace,written_key_number,ownership_percent,ownership_percent_min,ownership_percent_max,voting_percent,voting_percent_min,voting_percent_max,is_direct,control_basis,valid_from,valid_to,role_label,observed_at,source_system
# companies beneficial-owners
company_id,kind,person_id,person_name,person_date_of_birth,person_nationalities,person_residence_country,ownership_percent,control_basis,threshold_jurisdiction,threshold_percent,threshold_inclusive,valid_from,valid_to,source_system,computation_state,computation_policy_version,computation_computed_at
# companies relationships
company_id,relation,fact_id,reason,record_state,id,name,namespace,number,stated_name,stated_country,stated_register_label,stated_number
```

- Ownership: `object` is `ownership_interest` or `ownership_statement`.
  - An interest fills `fact_id` and the `holder_*` columns of its
    `holder_type`. A `natural_person` fills its `np_` ID and, when served,
    its name, date of birth, nationalities and residence country. A
    `legal_person` fills its record state, a `co_` ID when it is `ingested`,
    and its name, namespace and number when served.
  - A statement fills `reason`, the `stated_*` columns, `written_key_*` when
    the row carries a `written_key`, `role_label` and `observed_at`. It
    never fills `fact_id` or a `holder_*` column.
  - Both fill `interest_type` when it is known, the holding columns
    `ownership_percent` through `valid_to` and `source_system`. An exact
    share fills `ownership_percent` or `voting_percent`; a band fills its
    `_min` and `_max` columns.
- Beneficial owners: there is one CSV record per served beneficial-owner
  row. The same person can have both a computed row and a declared row. Only
  a computed row fills the `threshold_*` columns. The `computation_*` columns
  repeat the list's `computation` on each record and are empty before a first
  run. With no rows the header stands alone, so read `computation` from JSON.
- Relationships: `relation` is `unit_of`, `unit_of_statement` or `unit`, and
  the `unit_of` or `unit_of_statement` record comes first.
  - `unit_of` fills `fact_id` and the unit columns `record_state` through
    `number`.
  - `unit_of_statement` fills `reason` and the `stated_*` columns instead.
  - Each `unit` record fills the unit columns.
  - `id` is empty for a `statement_only` unit.

`company_id` is the company served. After a redirect it differs from the
requested ID, which CSV does not carry. An empty cell is a field the row does
not carry. Nationalities are joined with `|`. `is_direct` and
`threshold_inclusive` read `true` or `false`, and percentages are decimal
strings as served.

Written to a terminal, these three CSV outputs escape terminal controls in each
cell as the table does, so an ESC reads `\u{1b}`. Redirected to a file or a
pipe, they preserve terminal control characters in the cell values. JSON keeps
the complete response.

## Trace a fact

```bash
cgd --output json facts get "${fact_id}" \
  | jq '{id, lifecycle, successor_ids, status: .assertion.status,
      evidence: [.assertion.evidence[]? | {role, system: .source.system}]}'
```

The `fact_id` of an ownership interest or a unit edge reads its trace. A
visible fact carries its `assertion`, whose `family` is `relationship` or
`ownership`. It holds the `status`, the `value`, the `binding` and the
`statement` as written when a register's statement attached the fact, and the
`events` and the `evidence`. A superseded fact is served as itself, and a
`superseded` event names the fact that superseded it when it carries a
`related_fact_id`; it is never replaced by a successor.
A `restricted`, `split` or `tombstoned` fact has no `assertion`. It is its
`id` and `lifecycle`, and for a split its `successor_ids`, each read as its
own fact.

The trace needs `facts:read` and `companies:read`, and `ownership:read` for
an ownership fact. A key without `facts:read` exits `4`. A fact the key may not
read answers as an unknown ID and exits `5`, as a beneficial-owner fact does in
v1. A malformed ID exits `2` before any request. An ownership fact with
evidence from a source not cleared for this use names
`source_rights_restricted` and exits `70`.

JSON is the fact resource as served, and JSONL is that resource on one line.
CSV prints its header and one `fact` record. Then it prints one `event` record
per event and one `evidence` record per evidence entry, in the API's order.
The header is:

```text
fact_id,record,lifecycle,successor_ids,family,field,field_version,subject_id,assertion_kind,valid_time_kind,valid_from,valid_to,asserted_at,status,unit_record_state,unit_id,unit_name,unit_namespace,unit_number,interest_type,holder_type,holder_record_state,holder_id,holder_name,holder_namespace,holder_number,holder_date_of_birth,holder_nationalities,holder_residence_country,ownership_percent,ownership_percent_min,ownership_percent_max,voting_percent,voting_percent_min,voting_percent_max,is_direct,control_basis,binding_rule,binding_rule_version,binding_namespace,binding_number,stated_name,stated_country,stated_register_label,stated_number,event_type,event_effective_at,event_related_fact_id,event_reason,evidence_role,evidence_source_system,evidence_observed_at,evidence_linked_at
```

- Every record fills `fact_id`, the requested ID, and `record`.
- The `fact` record fills `lifecycle` and `successor_ids`, joined with `|`.
  A visible fact's record also fills the assertion columns `family` through
  `status`, its value, and the `binding_*` and `stated_*` columns when it has
  them. A restricted, split or tombstoned fact fills nothing after
  `successor_ids`.
- A `relationship` fact's value fills the `unit_*` columns, which stay empty
  while the unit's identity is split or tombstoned.
- An `ownership` fact's value fills `interest_type`, the `holder_*` columns
  as `companies ownership` fills them, and `ownership_percent` through
  `control_basis`. Its dates are `valid_from` and `valid_to`.
- An `event` record fills the `event_*` columns, and an `evidence` record
  fills the `evidence_*` columns.

Written to a terminal, this CSV escapes terminal controls in each cell as the
ownership CSV does; redirected, it preserves them in the cell values.

## Inspect document metadata without requesting bytes

```bash
document_id="doc_014d2pf2dbsqqg28t5cy4tqkff"
cgd --output json documents get "${document_id}" --metadata \
  | jq '{id, company_id, source, document_type, sha256, availability, access}'
```

The first document command is deliberately metadata-only and requires the
explicit `--metadata` flag. It does not expose an access grant, signed URL,
source URL, storage key, preview, or document bytes. `access.bytes: false` is a
capability boundary, not an instruction to try a different endpoint.

## Stream search results as JSON Lines

JSONL emits one public company result per line and omits page-envelope metadata.
It is suitable for streaming processors:

```bash
cgd --output jsonl companies search \
  --query "Nordic industrial automation" \
  --address-country FI \
  --address-country SE \
  --all \
  --max-results 500 \
  | jq -r 'select(.lifecycle.status == "active") | [.id, .name] | @tsv'
```

`--all` always requires `--max-results`; this keeps an accidental broad query
bounded. Without `--all`, preserve and pass the opaque `next_cursor` from JSON
output. Do not inspect, edit, cache beyond its lifetime, or synthesize cursors.

## Apply exact structured filters

Financial predicates are exact structured filters, not prose embedded in the
semantic query. Financial filters require a complete comparable
period/currency/scope tuple:

```bash
cgd --output json companies search \
  --address-country FI \
  --financial-field revenue \
  --financial-period FY2025 \
  --financial-currency EUR \
  --financial-gte 10000000 \
  --financial-lte 50000000 \
  --financial-scope company \
  --limit 100 \
  | jq -r '.data[].id'
```

Relevance scores describe query matching; they are not factual confidence
scores.

## CSV for a flat company projection

CSV is available only where the public projection is unambiguously tabular:

```bash
cgd --output csv companies search \
  --query "industrial software" \
  --address-country FI \
  --limit 100 \
  > companies.csv
```

Use JSON or JSONL when lifecycle, identifiers, or future nested fields matter.
Machine consumers must not parse the human table format.

The CSV columns are fixed per command, whatever the response holds. Company
CSV (`companies get` and `companies search`, including a search without
results) always has this header:

```text
id,lifecycle,name,country_code,company_status,company_type,industry,as_of_date,relevance_score
```

`company_status` is an object,
`{"local_name": "Liquidation", "category": "inactive"}`, and the column holds
its category: `active`, `inactive` or `unknown`. A category the contract does
not list reads as `unknown`, in CSV, tables and the TUI alike. Older servers
sent a string; the column holds that string as served, and is empty when a
server sends no status. `local_name` is the register's status wording as it
publishes it, or a short English word where a register publishes only a code,
a flag or a date, and is absent when the register publishes none. CSV has no
column for it: read `company_status.local_name` from JSON or JSONL, which pass
`company_status` on as served, an unlisted category included. Tables print the
category as the status and, for one company, `local_name` as
`registry status`, `n/a` when absent. `--status` filters on the category and
takes `active`, `inactive` or `unknown`; any other value is a usage error.

## Exit-code handling

`cgd` keeps stdout for data and stderr for diagnostics. Scripts can branch on
the stable exit classes:

| Code | Class | Typical handling |
| ---: | --- | --- |
| `0` | success | Consume stdout. |
| `2` | usage/configuration | Correct the invocation; do not retry unchanged. |
| `3` | authentication | Replace or refresh the credential. |
| `4` | permission | Request the required scope or entitlement. |
| `5` | not found/required unique match absent | Treat as a normal negative result where appropriate. |
| `6` | conflict | Re-read lifecycle/current state before deciding. |
| `7` | rate limit | Respect server guidance and retry within the caller's policy. |
| `8` | temporary unavailability | Retry only idempotent reads with a bound. |
| `9` | timeout | Retry only when the workflow can tolerate another bounded read. |
| `10` | reserved for partial results | No current command returns this exit code. |
| `70` | internal/contract failure | Stop and report the request ID. |
| `130` | interrupted | Propagate cancellation rather than reporting an API failure. |

Example:

```bash
set +e
result="$(cgd --output json companies get "${company_id}")"
status=$?
set -e

case "${status}" in
  0) jq . <<<"${result}" ;;
  5) printf 'company is not visible or does not exist\n' >&2 ;;
  7|8|9) printf 'bounded retry may be appropriate (exit %s)\n' "${status}" >&2 ;;
  *) exit "${status}" ;;
esac
```

With `--verbose`, request IDs are written to stderr. Capture them separately
from stdout if an operation must be escalated to Coragrid support.

## GitHub Actions

Install `cgd` from crates.io and keep the API key in the repository or
organization secret store. Add `--version X.Y.Z` to the install command to pin
the release a workflow runs:

```yaml
jobs:
  enrich:
    runs-on: ubuntu-24.04
    steps:
      - name: Install cgd
        run: cargo install cgd --locked
      - name: Resolve a company
        env:
          CORAGRID_API_KEY: ${{ secrets.CORAGRID_API_KEY }}
        run: |
          set -euo pipefail
          cgd --output json resolve "Example Robotics Oy" \
            --address-country FI \
            --require-unique \
            > resolution.json
          jq -e '.result.id | startswith("co_")' resolution.json
```

Do not disable TLS verification, redirect the production credential to a
plaintext remote endpoint, or enable the TUI in CI. A pipe or redirected stream
never launches Ratatui; bare `cgd` always prints help.
