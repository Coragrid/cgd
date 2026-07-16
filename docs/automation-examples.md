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
secret. `cgd config list` likewise reports only `credential_source` and an
optional non-secret `credential_ref`. Human workstation profiles may use a
reference such as `os-keyring:cgd/default`; automation should continue to
inject a scoped, revocable environment key instead of depending on an
interactive OS credential service.

## Resolve once, reuse the permanent ID

Use `--quiet` when the only desired stdout value is the canonical public ID:

```bash
company_id="$(
  cgd --quiet resolve "Example Robotics Oy" \
    --country FI \
    --require-unique
)"

case "${company_id}" in
  co_*) ;;
  *) printf 'unexpected Coragrid ID: %s\n' "${company_id}" >&2; exit 70 ;;
esac

cgd --output json companies get "${company_id}" \
  | jq '{id, name, lifecycle, country_code, as_of_date}'
```

Store the returned `co_` ID, not a company name, domain, registry number,
private UUID, or database key. A redirected, split, or tombstoned handle remains
resolvable and reports its lifecycle explicitly.

## Read normalized officers without connector coupling

```bash
cgd --output jsonl companies officers "${company_id}" --limit 100 \
  | jq -r '[.name, (.roles | join("|")), .source.system] | @tsv'
```

The command consumes one Coragrid-owned officer shape across jurisdictions.
Source-system names are result provenance for authenticated callers; scripts
must not infer a complete country/source capability matrix from them.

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
  --country FI \
  --country SE \
  --all \
  --max-results 500 \
  | jq -r 'select(.lifecycle.status == "active") | [.id, .name] | @tsv'
```

`--all` always requires `--max-results`; this keeps an accidental broad query
bounded. Without `--all`, preserve and pass the opaque `next_cursor` from JSON
output. Do not inspect, edit, cache beyond its lifetime, or synthesize cursors.

## Apply exact structured filters

Financial predicates are exact structured filters, not prose embedded in the
semantic query. The current company-alpha shape requires a complete comparable
period/currency/scope tuple:

```bash
cgd --output json companies search \
  --country FI \
  --financial-field revenue \
  --financial-period FY2025 \
  --financial-currency EUR \
  --financial-gte 10000000 \
  --financial-lte 50000000 \
  --financial-scope company \
  --limit 100 \
  | jq -r '.data[].id'
```

The returned values are canonically hydrated by the service. Relevance scores
describe query matching; they are not factual confidence scores.

## CSV for a flat company projection

CSV is available only where the public projection is unambiguously tabular:

```bash
cgd --output csv companies search \
  --query "industrial software" \
  --country FI \
  --limit 100 \
  > companies.csv
```

Use JSON or JSONL when lifecycle, identifiers, or future nested fields matter.
Machine consumers must not parse the human table format.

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
| `10` | explicit partial result | Inspect the returned operation contract before continuing. |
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

Until signed public artifacts are released, provision the reviewed private
alpha binary through the team's controlled artifact channel. Keep the API key
in the repository or organization secret store:

```yaml
jobs:
  enrich:
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/checkout@v7.0.0
      - name: Provision reviewed cgd binary
        run: ./ci/install-reviewed-cgd
      - name: Resolve a company
        env:
          CORAGRID_API_KEY: ${{ secrets.CORAGRID_API_KEY }}
        run: |
          set -euo pipefail
          cgd --output json resolve "Example Robotics Oy" \
            --country FI \
            --require-unique \
            > resolution.json
          jq -e '.result.id | startswith("co_")' resolution.json
```

Do not disable TLS verification, redirect the production credential to a
plaintext remote endpoint, or enable the TUI in CI. A pipe or redirected stream
never launches Ratatui; bare `cgd` prints help in a non-interactive environment.
