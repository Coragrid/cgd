# Changelog

## 0.4.0 — 2026-12-02

At release, no customer key has `financials:read`, the scope required to read
statements, financial facts and their evidence images.

- **Breaking:** Headless reads now exit `4` for a source rights problem (HTTP 451).
  - When the API returns a `source_rights_restricted` problem, the exit code
    changes from `70` to `4` in every output mode. The message on stderr and
    the request ID are unchanged. A complete 451 response with an empty or
    non-problem body still exits `70`. A request deadline still exits `9`.
  - Exit `4` now means a missing scope or entitlement, or a source that is not
    cleared for the data. Scripts that read `70` as a source rights refusal
    need to read `4`; stderr names `source_rights_restricted` for this refusal.
- New `financials list` and `financials get` read a company's financial statements.
  - `financials list` returns statement summaries newest first, without line
    values. The table shows period, currency, comparison period when present,
    source systems and filing dates. JSON, JSONL and CSV include document IDs.
    `--kind`, `--reporting-scope`, `--fiscal-year-from`, `--fiscal-year-to` and
    `--limit` narrow the list.
  - `financials get` reads one statement by its `fin_` ID. The table shows its
    sources, lines and known absent keys. Amounts retain their decimal strings.
    Each reported value names its fact and gives the available filing location.
    A comparative-only line has only a comparison value. A conflicting line
    has no single value. JSON and JSONL include the full statement. CSV has
    one row per line or absent key. Both commands print IDs alone with `--quiet`.
  - Both need the `companies:read` and `financials:read` scopes; a key without
    them exits `4`. A statement whose sources are not cleared for financial
    values is left out of the list and counted on stderr. A read that finds
    only such statements names `source_rights_restricted` and exits `4`.
- `facts get` traces a visible financial fact to its amount, statements and evidence.
  - The trace includes the filed text and location when supplied. A hidden
    Inline XBRL entry can lack printed text. Locations can identify PDF page
    regions, an XBRL element, a JSON pointer or a table cell. The table and
    JSON formats show PDF regions. CSV gives the value's page. `--quiet` prints
    the fact ID.
  - A financial fact also needs the `financials:read` scope.
  - The CSV header gains 25 columns at its end; the first 53 keep their order
    and meaning.
- New `facts evidence-image` saves the image of a financial fact's PDF evidence entry.
  - The PNG shows about one page of the filed document around the value, the
    value outlined unless `--highlight none` is given, with an attribution
    footer. `--dpr` asks for a pixel ratio of 1, 2 or 3.
  - `--out <PATH>` saves a file, published only when its SHA-256 matches the
    server's. It prints the saved-file record, or just the path with `--quiet`.
    Replacing an existing file requires `--force`. `--out -` writes the PNG to
    stdout when stdout is not a terminal.
  - It needs the `facts:read`, `companies:read`, `financials:read` and
    `evidence:images` scopes.
- The terminal UI opens a company's financial statements with `f`.
  - Enter opens a statement, then a line with its fields, then the fact behind
    its value with each evidence entry. `F1` lists the view's keys.
  - A list, statement or fact withheld for source rights shows a screen that
    says so.
- `facts get` reads a fact of a family this version does not know instead of failing.
  - JSON and JSONL print the fact as served. The table and CSV print its
    identity and family, and a `notice:` line on stderr names the family. The
    command exits `0`.
- `companies relationships` shows each unit's kind in a last `KIND` column, `kind` in CSV.
  - The cell reads `branch`, `foreign_registration` or `subunit` when the API
    states it, and is empty otherwise.
- The terminal UI removes what a read had shown when that read is refused.
  - A 401, 403, 404 or 451 on a search, resolve, company, officers, document,
    ownership or financial read removes what that read had shown as soon as the
    response headers arrive, also when the read is then cancelled. A caller check (`a`)
    refused with 401 also clears the previous caller's results.
  - Only a fresh read shows the content again. A failure that is not a
    refusal, such as a rate limit or a 5xx, keeps the previous content.
- `cargo binstall cgd` can install prebuilt archives from GitHub Releases.
  - Published archives for Linux, macOS and Windows have checksums, CycloneDX
    SBOMs and build provenance. The Intel macOS archive is best effort.
    The README explains how to verify an archive.
    The macOS and Windows executables carry no publisher signature yet.
  - If the Release has no archive for the target, `cargo binstall cgd` falls
    back to building from source.
- The security policy supports the latest published 0.4.x release; upgrade from 0.3.x.

Released with public API contract `0.6.0`.

## 0.3.1 — 2026-11-25

This is the first release published since 0.1.0-alpha.2. The changes below are those since 0.3.0. Upgrading from 0.1.0-alpha.2 also brings every change listed under 0.3.0 and 0.2.1 in `CHANGELOG.md`. Six of those are marked breaking, among them resolve and search over HTTP `QUERY`, bare `cgd` printing help, `--address-country` in place of `--country`, and `company_status` as an object.

- The stderr notice for more rows than were returned is reworded. It begins `notice: more holder rows exist than were returned` for `companies ownership`, with `beneficial-owner rows` for `companies beneficial-owners` and `units` for `companies relationships`, and no longer implies that the page held `--limit` rows. Scripts that match the earlier notice need the new text.
- Ownership counts are counts of rows, and the output now says so: one person can have both a computed and a declared beneficial-owner row. In the `companies ownership` table, `withheld persons` is now `withheld person rows` and reads `at least N` while more rows exist. Scripts that match that line need the new text; JSON, JSONL and CSV output is unchanged. The terminal UI counts `beneficial-owner rows` and `holder rows`.
- The workspace warning now reads `workspace selection applies only to local configuration and is not sent with API requests`, and two `resolve` usage errors are reworded.
- The help for `companies ownership` and `companies beneficial-owners` now says that both also need the `companies:read` scope, and that `--limit` of `companies beneficial-owners` counts rows. The `companies search` help says that an explicit `--mode` requires `--query`, and that `--jurisdiction` requires `--mode structured` and `--query`.
- When one ownership request returns 403 and the other succeeds, the terminal UI reports `locked: the request returned 403` unless the holder response shows that the key lacks `ownership:read`. In that case, the beneficial-owner list reads `locked: the key lacks ownership:read`. A locked holder list also names its required scopes where there is room. The `not_found` computation state now reads `not_found (no computed owner is served; not a finding of no owner)` and gives no cause.
- If both ownership requests return 403, the terminal UI reports them together. On the list screen, a single refusal, each note that more rows exist (`more than N holder rows`) and the withheld count have separate lines that stay visible down to the smallest supported terminal, 60 × 12. The detail pane now needs 20 to 22 terminal rows instead of 18, depending on how many lines stand above the table. Below that, Enter still shows the selected row's fields.
- `cgd` reads and prints timeout values itself and no longer depends on the unmaintained `humantime` crate (RUSTSEC-2026-0542). Every value accepted before keeps its meaning and its stored and printed form, such as `1m 30s`. Some values that were refused are now read: exact fractions that `humantime` could not represent, such as `0.001h`, and a number that ends in a point, such as `1.s`. The reason given for a malformed value is reworded.
- The automation guide corrects its statements about `config list`, exit code `10`, the scopes of the ownership lists, where each output format carries `computation`, the holder and beneficial-owner CSV fields, redirected CSV, superseded facts, `source_rights_restricted` and `company_status.local_name`.
- The README and the automation examples install a release from crates.io with `cargo install cgd --locked`, and the security policy covers the latest published 0.3.x release.
- Updated url to 2.5.9 and rustix to 1.1.6, which fix published advisories (RUSTSEC-2026-0592 and RUSTSEC-2026-0486).
- Updated rand to 0.10, and replaced async-executor 1.14.0, which was withdrawn from crates.io, with 1.14.1.
- The repository's new `Release` workflow builds and verifies the package of a version tag before it is uploaded to crates.io.

Released with public API contract `0.4.0`.

## 0.3.0 — 2026-11-10

This version was not published; its changes are first available in 0.3.1.

- **Breaking:** `company_status` is an object with Coragrid's status category
  and, when served, `local_name`: the register's status wording, or a short
  English word where it publishes only a code, a flag or a date. Tables and CSV
  show the category in `company_status`; JSON and JSONL carry the object.
  `companies get` and the terminal UI also show `local_name`.
- **Breaking:** `companies search --status` takes `active`, `inactive` or
  `unknown` and matches Coragrid's category; other values are a usage error.
- New `companies ownership`, `companies beneficial-owners` and
  `companies relationships` list a company's direct holders, its beneficial
  owners, and the unit it belongs to and its own units. A notice on stderr
  reports when more rows exist than were returned.
- New `facts get` traces one relationship or ownership fact to its evidence.
- `companies get` lists the company's identifiers with their role, status,
  validity dates and source, and shows `branch: yes` for a company the register
  classifies as a branch.
- The terminal UI's company view opens the identifiers with `i` and the
  holders and beneficial owners with `h`.
- `resolve` can answer `statement_only` for a company known only from another
  register's statement: it shows the namespace, the number as the namespace
  normalizes it and the name as written when served, with no ID. CSV adds
  `namespace` and `number` columns at the end.
- A request refused for source rights (HTTP 451) reports its code,
  `source_rights_restricted`.
- Updated rustls, rustls-webpki, webpki-roots and tokio to clear published
  security advisories.

Released with public API contract `0.4.0`.

## 0.2.1 — 2026-10-11

This version was not published; its changes are first available in 0.3.1.

- **Breaking:** Resolve and search use HTTP `QUERY` for Coragrid's OpenAPI 3.2
  contract, with no POST fallback.
- **Breaking:** Bare `cgd` prints help in every environment, like `cgd help`,
  `cgd --help` and `cgd -h`. Open the TUI with `cgd tui`.
- **Breaking:** `--country` was removed. Replace it with `--address-country`
  to preserve results in `resolve` and `companies search`. Use `--jurisdiction`
  to filter by registration instead; structured search also accepts it. A
  jurisdiction is an ISO 3166-1 alpha-2 or ISO 3166-2 code, such as `FI` or
  `CA-QC`.
- **Breaking:** Resolve candidates carry their address country. The table's
  country column shows it, and CSV adds an `address_country` column before
  `jurisdiction`.
- New `companies search --mode` chooses `hybrid` (the default), `semantic` or
  `structured` search.
- `companies search --limit` defaults to 50 instead of 25, matching the
  terminal UI.
- The terminal UI searches only after it has verified the API key, and asks
  for no more results per page than the key allows.
- Headless table output and diagnostics escape terminal control characters
  received from the API.
- `companies search --all` keeps the first request's page size on later pages,
  returns no cursor when `--max-results` cuts a page short, and stops with an
  error if the API keeps returning pages.
- An API answer of HTTP 503 `deadline_exceeded` exits with the timeout code `9`.
- `auth logout` exits with a conflict and leaves credentials unchanged when the
  selected profile inherits its credential reference from the global
  configuration.
- Updated rustls, rustls-webpki, anyhow, lru and event-listener to releases
  with security fixes.
- Building from source requires Rust 1.89 or newer.

Released with public API contract `0.2.0`.

## 0.1.0-alpha.2 — 2026-08-07

Published source alpha using the OpenAPI 3.1/POST contract.
