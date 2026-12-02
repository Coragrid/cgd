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
whole with `source_rights_restricted` and also exits `4`. A smaller `--limit`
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
company_id,relation,fact_id,reason,record_state,id,name,namespace,number,stated_name,stated_country,stated_register_label,stated_number,kind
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
  - Each `unit` record fills the unit columns, and `kind` when the unit has
    a record of its own and the API states `branch`, `foreign_registration`
    or `subunit`. The cell is empty otherwise, also for a value this version
    does not know; JSON output carries what the API sent.
  - `id` is empty for a `statement_only` unit.

`company_id` is the company served. After a redirect it differs from the
requested ID, which CSV does not carry. An empty cell is a field the row does
not carry, except `kind`, which is also empty for a value this version does
not know. Nationalities are joined with `|`. `is_direct` and
`threshold_inclusive` read `true` or `false`, and percentages are decimal
strings as served.

Written to a terminal, these three CSV outputs escape terminal controls in each
cell as the table does, so an ESC reads `\u{1b}`. Redirected to a file or a
pipe, they preserve terminal control characters in the cell values. JSON keeps
the complete response.

## Read financial statements

```bash
cgd --output jsonl financials list "${company_id}" --reporting-scope company \
  | jq -r '[.financial_id, .kind, .fiscal_year, (.period_end // .as_of), .currency] | @tsv'
cgd --output json financials get "${financial_id}" \
  | jq '{id, kind, currency, lines: [.line_items[] | {key, state, value, fact_id}]}'
```

`financials list` returns a company's statements newest first: one item per
income statement or balance sheet of a reporting scope and fiscal period,
with its period, currency, comparison period and the documents it was read
from, and no line or value. `--kind`, `--reporting-scope`,
`--fiscal-year-from`, `--fiscal-year-to` and `--limit` (1 to 200, default
100) are the API's `kind`, `reporting_scope`, `fiscal_year_from`,
`fiscal_year_to` and `limit`. The list serves one page, and the filters reach
every statement. `financials get` reads one statement by its `fin_` ID: its
header and sources, its `line_items` in Coragrid's order, and
`absent_line_items`, the keys the filing provably does not state. A key in
neither list is unknown, never zero.

Amounts are exact decimal strings in units of the statement's currency, never
scaled, and every format prints them as served, never regrouped. A line's
`state` is `reported`, `conflicting` (no value, and `conflicting_fact_ids` when
the disagreeing values are facts) or `comparative_only` (the comparison
column's value alone). Each value and comparative names its `fact_id` and its
evidence entry's `id`. `kind`, `fiscal_period`, `format`, `state`,
`line_type`, `local_name_source`, an evidence `kind` and an absence `reason`
are open: a value this version does not know is printed as served and never
fails a read. A line with a wording language must name the filing as its
wording source. A conflicting line must name the key as its source.
The statement table has no state column, so it prints a line
state this version does not know after the line's value, as
`18420000 (restated)` or `n/a (restated)`.

Both commands need `companies:read` and `financials:read`. A key without them
exits `4`. An unknown company, or a statement the key may not read, exits `5`;
a visible company with no readable statement is an empty list. Malformed IDs,
invalid reporting scopes, out-of-range limits or years, and a reversed year
range exit `2` locally. An unserved statement kind exits `2` on the API's
400. A statement whose sources
are not cleared for financial values is left out of the list and counted on
stderr as `notice: matching statements withheld: N`, exact whatever `--limit`
cut. When nothing is left, or the statement asked for is withheld, the answer
names `source_rights_restricted` and exits `4`. `has_more` is a `notice:`
line as on the ownership lists. Both notices reach stderr in every format,
`--quiet` included, before anything is written to stdout. A retryable `rate_limited` response can be retried
once within the command deadline. `quota_exceeded` is never retried. A final
429 exits `7`.

For a statement with a lifecycle status other than `active`, `financials get`
writes a notice to stderr in every output mode, including `--quiet`, before
anything is written to stdout. The command still exits `0`, but the statement
content is unreliable. If a successful API response omits a required field,
has an empty required source or line array, serves a member that a known line
state or evidence kind excludes (a value on a `conflicting` or
`comparative_only` line, even as `null` or an empty list), a `json_pointer`
table location without all of `table`, `row` and `column` or together with a
`pointer`, a period other than `as_of` alone or `period_start` with
`period_end` (whatever the kind, the comparison period too), `exact` beside
`decimals`, a value outside the public schema's formats and ranges (dates of
exactly `YYYY-MM-DD`, decimal strings, currencies, keys, evidence IDs, page
fractions), an object as an array, a `null` member, a statement other than
the one asked for, or a list whose `requested_company_id` is not the company
asked for, the command writes a decode error to stderr, leaves stdout empty,
and exits `70`.

JSON is the list page, or the statement's `data`, as served. JSONL is one list
item per line, or the statement on one line, and `--quiet` prints the `fin_`
IDs. The CSV headers are:

```text
# financials list
financial_id,kind,reporting_scope,fiscal_year,fiscal_period,period_start,period_end,as_of,currency,accounting_standard,comparative_period_start,comparative_period_end,comparative_as_of,source_systems,document_ids,formats,filed_on
# financials get
financial_id,kind,reporting_scope,fiscal_year,fiscal_period,period_start,period_end,as_of,currency,record,key,name,line_type,state,local_name,local_name_language,local_name_source,value,accuracy_basis,decimals,fact_id,evidence_id,evidence_kind,document_id,page,x,y,w,h,element_id,xpath,pointer,table,row,column,image_status,comparative_value,comparative_fact_id,comparative_evidence_id,conflicting_fact_ids,absent_reason
```

- List: one record per statement. `source_systems`, `document_ids`, `formats`
  and `filed_on` hold one entry per source, in the API's order, joined with
  `|`; an undated source's `filed_on` entry is empty.
- Statement: one `line` record per line item, then one `absent` record per
  absent key, each repeating `financial_id` through `currency`.
  - The columns `value` through `image_status` are the own-period value's, so
    a `comparative_only` or `conflicting` line leaves them empty. `decimals`
    reads `exact` for an exact value.
  - `page`, `x`, `y`, `w` and `h` are the value's region on a PDF page, in
    fractions of the displayed page; `element_id`, `xpath`, `pointer` and
    `table`, `row`, `column` are the other locators, each filled when served.
  - `conflicting_fact_ids` is joined with `|`.
  - An `absent` record fills `key`, `name` and `absent_reason` alone.

The list table prints `FINANCIAL ID`, `KIND`, `SCOPE`, `PERIOD` (`start..end`
or `at <date>`), `CURRENCY`, `COMPARATIVE` and `SOURCE` (each source's system
and filing date). The statement table prints the header and each source with
its licence and attribution, then `KEY`, `NAME`, `LOCAL NAME`, `VALUE`,
`COMPARATIVE`, `FACT ID` and `EVIDENCE` (`p.4` for a PDF page, `#ix.1.40` for
an element ID), then the absent keys with their reason. `n/a` marks an absent
value. Written to a terminal, the tables and CSV escape terminal controls in
filed wording as in names; redirected CSV and JSON keep them.

`f` on a company in `cgd tui` opens these statements, their lines and facts;
the commands above remain the contract, and the view has one stated limit,
named below. When a financial read ends in a refusal, a statement withheld with
451 drops the list, and a fact withheld with 451, or refused with 403 or 404
when opened from a line, drops its statement; Esc reads the dropped parent
again before any of it is shown. A 401, 403 or 404 on a statement read, on a
list or fact refresh, or a 401 on a fact open, closes the financial screens on
the company; a list open refused with 401, 403 or 404 stays on the company. A
451 on the list, a statement or a fact shows that resource's withheld screen.

A 401, 403, 404 or 451 on the company's own read, opened from the search or
read again with `r`, removes it from the search results. If the company was
open, the view drops its fields and its officers, ownership and financial
screens and returns to the search with the refusal on the status line, and
only a fresh read shows them again. Another failed company read keeps the
company on screen with the error on the status line.

On the view's other screens a refusal also withdraws what its read had served.
A search or resolve refused with 401, 403, 404 or 451 drops the previous
candidates and their preview and returns to the query; an officers refresh
refused so drops the officer rows and returns to the company; a document
refresh refused so drops the document's metadata and returns to the query. An
ownership refresh drops the previously served pair and returns to the company
when either list is refused and the pair cannot be shown; a 403 beside a list
that is served or locked still locks its own list. A caller check (`a`) refused
with 401 clears the previous caller's search results and the company and
screens read for it. A caller check refused with 403, 404 or 451 keeps them when no attempt returned 401:
only a 401 refuses the credential itself, and another refusal of the identity
check (`GET /v1/me`) says nothing about the reads the results came from. Esc returns from authentication to the search. A renderable ownership pair
shows its served counts and locks. When a pair cannot be shown, the status
line reports the other failure beside a refusal, or the beneficial-owner
failure when both lists fail alike. Only a fresh read restores withdrawn
content. A read that encounters no refusal (for example a timeout, rate limit
or 5xx) keeps the previous content and reports the failure.

A refusal counts by its HTTP status even when its body cannot say so: a 401,
403, 404 or 451 whose problem is cut off, empty, not a problem object or lost
in transit, or names another status or request ID than the response, does what
a readable one does. A refusal counts when the HTTP client receives the complete
response headers, before it reads the body: what it can have withdrawn goes while the read is
still pending (the status line reads `refused with HTTP <status>;` and what is
loading, with no request ID until the read's own result arrives). The header
still shows the spinner. A refusal the read has reported is applied before the
view acts on the next key, so a key never brings back what it withdrew. Esc closes
an open help or details panel first. On the underlying screen, Esc cancels
the pending read and shows `request cancelled`. The next Esc follows the new
screen's Back action. The withdrawn content stays gone when
the read is cancelled, replaced, ends in a failure (its deadline, another
failed attempt, a served financial answer that the view refuses) or is
answered by a served retry. A served retry shows only the resource it reads;
what the refusal withdrew above it (the list above a statement, the statement
and the list above a fact) is read again on Back, each when the view returns
to it, before any of it is shown; a caller check served after a 401 shows the
verified caller on the authentication screen. A refused list leaves the
company available. An ownership refusal drops both old lists while the pair is
being read. A completed pair can show a fresh sibling beside a 403 lock. A
financial 451 awaiting its body shows `Coragrid API answered HTTP 451` until
the final diagnostic arrives; cancelling leaves that message on the withheld
screen. The last refusal status the read received decides which screen closes
or is withheld; the status line, or a financial 451's withheld screen, shows
the read's final error: the status's own error, the disagreement, the failure
to read the body, the deadline, the later failed answer or the refused answer.
A problem that disagrees with its response has no request ID to show, and `F2`
shows the whole message on the financial screens that offer error details. A
refresh of served financial content that meets no refusal status (a transport
failure, a timeout, a rate limit or a 5xx) keeps the previous content, labelled
`previous response; refresh failed`.

The limit: an amount longer than a stacked row's width at the smallest terminal
size (about 45 characters at 60 columns) can appear cut in a statement row, and
a selected row too tall for the screen ends in `… N more lines`; Enter on the
line and PgUp/PgDn through its fields show the amount in full, as the JSON,
JSONL, CSV and table outputs do.

## Trace a fact

```bash
cgd --output json facts get "${fact_id}" \
  | jq '{id, lifecycle, successor_ids, status: .assertion.status,
      evidence: [.assertion.evidence[]? | {role, system: .source.system}]}'
```

The `fact_id` of an ownership interest or a unit edge reads its trace. For
these two families, a visible fact carries an `assertion` tagged
`relationship` or `ownership`. It holds the `status`, the `value`, the
`binding` when available, the `statement` as a register wrote it when there is
one, and the `events` and the `evidence`. A superseded fact is served as itself, and a
`superseded` event names the fact that superseded it when it carries a
`related_fact_id`; it is never replaced by a successor.
A `restricted`, `split` or `tombstoned` fact has no `assertion`. It is its
`id` and `lifecycle`, and for a split its `successor_ids`, each read as its
own fact.
The `fact_id` of a statement line or comparative reads a financial fact, whose
`assertion` is tagged `financial`. It holds the `status` (`current`,
`conflicting` or `superseded`, derived from the statements the key can read),
the `value` (the `amount` as an exact decimal string in units of the
`currency`, its `accuracy` and its `reporting_scope`), the `statements` that
show it (each `financial_id` and its `column`) and each readable `evidence`
entry in full: its document, the value as printed (`display_value`) with its
`scale` and `negated`, the entry's own `amount`, its `local_name`, and the
locator of its `kind` (`regions`, `pages` and the `image` status for
`pdf_page_region`; `element_id` and `xpath` for the two element kinds;
`pointer` or else `table`, `row` and `column` for `json_pointer`). It has no
`events`. It prints unfamiliar kinds, region roles, statuses and columns as served.
The first evidence entry must be primary and subsequent entries corroborating.
A PDF entry takes its wording from the filing, as does any entry with a wording
language. Every supplied financial period date must be a full date, and a
financial value cannot be timeless. A response that lacks a member a
known evidence kind, an `available` image, an `interval` or `instant` valid
time or a `current` status requires, or an entry without its `amount`,
`scale` or `negated`, exits `70` before anything is printed. So does a
`pdf_page_region` entry without a `value`, `row_label` or `period_heading`
region, a `unit_header` region at a non-zero `scale`, a `section_heading`
region when a section heading is printed, the `unit_text` of a `unit_header`
region or the `section_heading` of a `section_heading` region, or the
`pages` geometry of a page its regions name; a `json_pointer` entry with both a `pointer` and a table
location; and an entry `id` that is not 16 lowercase Crockford Base32
characters. A member that a known status or lifecycle excludes exits `70` as
well: `statements` on a `conflicting` or `superseded` fact, a financial
`assertion` on a `restricted`, `split` or `tombstoned` fact, and anything but
the `status` on a `pending`, `unavailable` or `not_permitted` image, each
when sent at all (an empty list or `null` included). So do a member another
known evidence kind excludes, a display value missing on any kind but a
hidden Inline XBRL fact, `events`, `binding` or `statement` on a financial
fact, a value outside the public schema's formats and ranges (the field,
dates and timestamps, decimal strings, currency, hash, page fractions and
rotations, an available image's PNG type and density), an object as an
array, a `null` member, and a fact of any family whose `id` is not the one
asked for, or whose envelope or fact is not an object.
A visible fact of a `family` this `cgd` version does not read is its
identity and its `assertion` as served. JSON and JSONL print it in full. The
table and CSV print the identity and the `family`, and a `notice:` line on
stderr, written before anything on stdout, names the family. Such a fact
exits `0`. It is read only from an object envelope, an object fact and an
object assertion with a string `family`; any other shape exits `70` with
nothing on stdout.

The trace needs `facts:read` and `companies:read`, with `ownership:read` for
an ownership fact and `financials:read` for a financial fact. A key without
`facts:read` exits `4`. A fact the key may not read answers as an unknown ID
and exits `5`, as a beneficial-owner fact does in v1. A malformed ID exits `2`
before any request. An ownership fact with evidence from a source not cleared
for this use names `source_rights_restricted` and exits `4`, as does a
financial fact whose readable support comes only from sources not cleared for
financial values.

JSON is the fact resource as served, and JSONL is that resource on one line.
CSV prints its header and one `fact` record. For a visible relationship or
ownership fact, it then prints one `event` record per event and one `evidence`
record per evidence entry, in the API's order. A financial fact prints one
`evidence` record per entry and no `event` record. For an unknown family, the
`fact` record is the only data row.
The header is:

```text
fact_id,record,lifecycle,successor_ids,family,field,field_version,subject_id,assertion_kind,valid_time_kind,valid_from,valid_to,asserted_at,status,unit_record_state,unit_id,unit_name,unit_namespace,unit_number,interest_type,holder_type,holder_record_state,holder_id,holder_name,holder_namespace,holder_number,holder_date_of_birth,holder_nationalities,holder_residence_country,ownership_percent,ownership_percent_min,ownership_percent_max,voting_percent,voting_percent_min,voting_percent_max,is_direct,control_basis,binding_rule,binding_rule_version,binding_namespace,binding_number,stated_name,stated_country,stated_register_label,stated_number,event_type,event_effective_at,event_related_fact_id,event_reason,evidence_role,evidence_source_system,evidence_observed_at,evidence_linked_at,amount,currency,accuracy_basis,decimals,reporting_scope,statement_ids,evidence_id,evidence_kind,evidence_document_id,evidence_display_value,evidence_scale,evidence_negated,evidence_amount,evidence_decimals,evidence_local_name,evidence_local_name_source,evidence_section_heading,evidence_element_id,evidence_xpath,evidence_pointer,evidence_table,evidence_row,evidence_column,evidence_page,evidence_image_status
```

Every successful `facts get --output csv` invocation emits this same header.
The first 53 columns retain their order and meaning. The 25 appended columns
are populated only on the applicable financial fact or evidence record and
are empty on all other records, including identity-only, unknown-family and
event records.

- Every record fills `fact_id`, the requested ID, and `record`.
- The `fact` record fills `lifecycle` and `successor_ids`, joined with `|`.
  A visible relationship or ownership fact's record also fills the assertion
  columns `family` through `status`, its value, and the `binding_*` and
  `stated_*` columns when it has them. A restricted, split or tombstoned fact fills nothing after
  `successor_ids`. A fact of a family this version does not read fills
  `family` and nothing after it.
- A `relationship` fact's value fills the `unit_*` columns, which stay empty
  while the unit's identity is split or tombstoned.
- An `ownership` fact's value fills `interest_type`, the `holder_*` columns
  as `companies ownership` fills them, and `ownership_percent` through
  `control_basis`. Its dates are `valid_from` and `valid_to`.
- An `event` record fills the `event_*` columns, and an `evidence` record
  of a relationship or ownership fact fills `evidence_role` through
  `evidence_linked_at`.
- A financial fact's `fact` record fills `family` through `status` and
  `amount` through `statement_ids`. `decimals` is `exact` for an exact value, and
  `statement_ids` joins each statement's `financial_id` with `|`; the column
  each one stands in is in JSON.
- Each `evidence` record of a financial fact fills `evidence_role` through
  `evidence_linked_at` and `evidence_id` through `evidence_image_status`.
  `evidence_negated` is `true` or `false`, `evidence_page` is the page of
  the `value` region, and the locator columns its kind does not carry stay
  empty.

The table prints the identity and the assertion as key and value lines. A
financial fact then prints one block of key and value lines per evidence
entry: the members every entry has, `n/a` where absent, then those its kind
carries, such as each region (`value p.4 x … y … w … h …`), each page size
and the image status with, while it is `available`, the image's planned size,
window and highlights.

Written to a terminal, this CSV escapes terminal controls in each cell as the
ownership CSV does; redirected, it preserves them in the cell values.

## Save an evidence image

```bash
cgd --output json facts evidence-image "${fact_id}" "${evidence_id}" \
  --out ./operating-profit.png | jq '{path, byte_size, sha256}'
cgd facts evidence-image "${fact_id}" "${evidence_id}" --out - | sha256sum
```

In a script, run the pipe under `set -o pipefail` so that a failed save is
not hidden by `sha256sum`.

`facts evidence-image` saves the image of one `pdf_page_region` entry of a
financial fact, named by the fact's ID and the entry's `id`, which is also a
statement line's `evidence.id`. The image is a PNG of about one page of the
filed document around the value, never the document. The value is outlined
unless `--highlight none` is given, and an attribution footer names the
source. `--dpr` (1, 2 or 3) is the pixel ratio asked for. Without either
flag, the API's defaults apply.

Both IDs and the destination are checked before any request. These exit `2`:
a malformed ID, an `--out` path that is not valid UTF-8 (the record names
the path as text), an existing `--out` without `--force`, a directory or a
missing directory, and `--out -` when stdout is a terminal. With `--force`,
the destination check accepts an existing regular file or symbolic link.
Replacement acts on the link itself. If either check finds a named pipe,
socket or device at `--out`, the command exits `2`. To feed a stream, pass
`--out -` and redirect stdout to its consumer. `cgd` protects a named
destination only when the path is passed to `--out`; a shell redirection
such as `>operating-profit.png` empties that file before `cgd` starts.

Before the request, `<PATH>.partial` is created for this invocation alone.
When it already exists, the command exits `2` and leaves it alone, also with
`--force`: another `cgd` may be saving to the same path, and its transfer is
not disturbed. A partial file left by an interrupted run is removed by hand,
once no transfer to that path is running, before trying again. A directory
where the partial file cannot be created also exits `2`. `cgd` coordinates
with other `cgd` saves to the same destination through `<path>.partial`.
Keep the output directory in place while a save runs, and let nothing else
create, rename or remove that partial file.

The bytes stream to `<PATH>.partial`, which on Unix is private to the user
(mode `0600`, further narrowed by the umask) before the first byte arrives.
On Windows the saved file takes the permissions its directory gives new
files. Only a `200` of `image/png` with a strong SHA-256 `ETag`, no
`Content-Encoding`, at most 16 MiB and a `Content-Disposition` of
`inline; filename="<fact_id>-<evidence_id>.png"` naming the image asked for
is read. The SHA-256 of the bytes must
equal the `ETag`. Otherwise the partial file is removed and the command
exits `70`. The verified file is then published at `<PATH>` in one step.
Without `--force` it is linked there in a way that fails when `<PATH>`
exists, so a file created there meanwhile is kept and the command exits `2`
with no record; a filesystem that cannot create the link exits `70` and
names `--force` and `--out -`. With `--force` it is renamed over the
existing entry. On Unix, when replacing a regular file, its mode is further
restricted to the owner read and write bits the replaced file had. With
`--force`, cgd checks the destination before the request and again
immediately before rename. Coordinate other writers that can change that
entry or its permissions during replacement. No file name comes from the
server. A failed, timed-out or interrupted transfer leaves no partial file.

With a file, stdout is the record of the saved file: `path`, `byte_size`,
`sha256`, `media_type`, `fact_id` and `evidence_id`, with `path` exactly as
given. It prints as key and value lines, one JSON object, one JSONL line, or
CSV with that header; `--quiet` prints the path as given, escaped only on a
terminal. The file is in place before its record is written, so a consumer
that closes stdout early gets exit `0` in every mode. With `--out -`, stdout
is the verified PNG alone, whatever the
output mode; a Ctrl-C still exits `130` while a consumer keeps the pipe open
without reading. Diagnostics, and request IDs with `--verbose`, go to stderr.

The image needs `facts:read`, `companies:read`, `financials:read` and
`evidence:images`. A missing scope exits `4`. These exit `5`: an unknown or
unreadable fact or entry, an entry of another kind, and a `pending` or
`unavailable` image. A source not cleared for images names
`source_rights_restricted` and exits `4`. A retryable `rate_limited`
response can be retried once within the command deadline. `quota_exceeded`
is never retried. A final 429 exits `7`. The quota is the organization's
budget of distinct documents in a rolling 24 hours. A `200` whose body is
cut off is retried once within the deadline, then exits `8`. Each attempt is
an audited request, so a retried transfer can leave two audit rows; it is
charged once, because the budget counts a distinct document once. The
command sends no conditional request, so each run reads the image afresh.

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
| `4` | permission or source rights | Request the required scope or entitlement. A `source_rights_restricted` refusal (HTTP 451) has nothing to request: the source is not cleared for this data. |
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
