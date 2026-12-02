use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::IntoResponse;
use axum::routing::{any, get};
use axum::{Json, Router};
use serde_json::{json, Value};
use tower_http::compression::CompressionLayer;

const COMPANY_ID: &str = "co_014d2pf2dbsqqg28t5cy4tqkff";
const SECOND_COMPANY_ID: &str = "co_00041061050r3gg28a1c60t3gf";
const REDIRECT_COMPANY_ID: &str = "co_40000000000000000000000000";
const PERSON_ID: &str = "np_014d2pf2dbsqqg28t5cy4tqkff";
const REQUEST_ID: &str = "req_014d2pf2dbsqqg28t5cy4tqkff";
const DOCUMENT_ID: &str = "doc_014d2pf2dbsqqg28t5cy4tqkff";
const API_KEY: &str = "key_014d2pf2dbsqqg28t5cy4tqkff.private-secret";
static TEST_DIRECTORY_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone)]
struct CapturedRequest {
    method: String,
    path: String,
    authorization: Option<String>,
    accept: Option<String>,
    content_type: Option<String>,
    content_encoding: Option<String>,
    user_agent: Option<String>,
    accept_encoding: Option<String>,
    body: Vec<u8>,
}

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<CapturedRequest>>>);

impl Capture {
    fn record(&self, method: &str, path: String, headers: &HeaderMap, body: Vec<u8>) {
        self.0.lock().unwrap().push(CapturedRequest {
            method: method.to_owned(),
            path,
            authorization: header(headers, "authorization"),
            accept: header(headers, "accept"),
            content_type: header(headers, "content-type"),
            content_encoding: header(headers, "content-encoding"),
            user_agent: header(headers, "user-agent"),
            accept_encoding: header(headers, "accept-encoding"),
            body,
        });
    }

    fn one(&self) -> CapturedRequest {
        let requests = self.0.lock().unwrap();
        assert_eq!(requests.len(), 1);
        requests[0].clone()
    }

    fn first(&self) -> CapturedRequest {
        self.0.lock().unwrap()[0].clone()
    }

    fn len(&self) -> usize {
        self.0.lock().unwrap().len()
    }
}

fn assert_uncoded_query(request: &CapturedRequest) {
    assert_eq!(request.method, "QUERY");
    assert!(
        request.content_encoding.is_none(),
        "QUERY request unexpectedly used Content-Encoding: {:?}",
        request.content_encoding
    );
}

#[derive(Clone, Default)]
struct RetryState {
    capture: Capture,
    attempts: Arc<AtomicU64>,
}

#[cfg(unix)]
#[derive(Clone, Default)]
struct SlowState {
    entered: Arc<tokio::sync::Notify>,
    method: Arc<Mutex<Option<String>>>,
    content_encoding: Arc<Mutex<Option<String>>>,
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn company_get_preserves_additive_json_and_sends_only_public_identity() {
    async fn handler(
        State(capture): State<Capture>,
        Path(company_id): Path<String>,
        headers: HeaderMap,
    ) -> (HeaderMap, Json<Value>) {
        capture.record(
            "GET",
            format!("/v1/companies/{company_id}"),
            &headers,
            Vec::new(),
        );
        let mut response_headers = HeaderMap::new();
        response_headers.insert(
            "x-request-id",
            "req_014d2pf2dbsqqg28t5cy4tqkff".parse().unwrap(),
        );
        (
            response_headers,
            Json(json!({
                "data": {
                    "id": COMPANY_ID,
                    "object": "company",
                    "lifecycle": {"status": "active"},
                    "name": "Example Robotics Oy",
                    "future_public_field": {"preserved": true}
                }
            })),
        )
    }

    let capture = Capture::default();
    let (base_url, server) = spawn(
        Router::new()
            .route("/v1/companies/{company_id}", get(handler))
            .with_state(capture.clone())
            .layer(CompressionLayer::new().gzip(true)),
    )
    .await;
    let output = run_cgd(
        &base_url,
        ["--output", "json", "companies", "get", COMPANY_ID],
    );
    server.abort();

    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["id"], COMPANY_ID);
    assert_eq!(value["future_public_field"]["preserved"], true);
    let request = capture.one();
    assert_eq!(request.method, "GET");
    assert_eq!(request.path, format!("/v1/companies/{COMPANY_ID}"));
    let expected_authorization = format!("Bearer {API_KEY}");
    assert_eq!(
        request.authorization.as_deref(),
        Some(expected_authorization.as_str())
    );
    assert!(request.user_agent.as_deref().unwrap().starts_with("cgd/"));
    assert!(
        matches!(request.accept_encoding.as_deref(), Some("gzip" | "gzip,br")),
        "unexpected Accept-Encoding: {:?}",
        request.accept_encoding
    );
    assert!(request.body.is_empty());
    assert!(!stderr(&output).contains("private-secret"));
    assert!(!String::from_utf8_lossy(&output.stdout).contains("private_uuid"));
}

/// Today's company CSV header, which no `company_status` shape changes.
const COMPANY_CSV_HEADER: &str =
    "id,lifecycle,name,country_code,company_status,company_type,industry,as_of_date,relevance_score\n";
const NULL_STATUS_COMPANY_ID: &str = "co_50000000000000000000000000";
const MISSING_STATUS_COMPANY_ID: &str = "co_60000000000000000000000000";
/// Serves a category the contract does not list yet.
const FUTURE_STATUS_COMPANY_ID: &str = "co_70000000000000000000000000";

/// One company with `company_status` as served: `None` omits the key.
fn status_company(id: &str, status: Option<Value>) -> Value {
    let mut company = json!({
        "id": id,
        "object": "company",
        "lifecycle": {"status": "active"},
        "name": "Example Robotics Oy",
        "country_code": "FI",
        "company_type": "Oy"
    });
    if let Some(status) = status {
        company["company_status"] = status;
    }
    company
}

/// The status each company ID serves in the `company_status` fixtures.
fn served_status(id: &str) -> Option<Value> {
    match id {
        COMPANY_ID => Some(json!({"local_name": "Liquidation", "category": "inactive"})),
        SECOND_COMPANY_ID => Some(json!({"category": "active"})),
        REDIRECT_COMPANY_ID => Some(json!("Liquidation")),
        NULL_STATUS_COMPANY_ID => Some(Value::Null),
        FUTURE_STATUS_COMPANY_ID => {
            Some(json!({"local_name": "As Written", "category": "dormant"}))
        }
        _ => None,
    }
}

/// A local API serving the `company_status` fixtures: `companies get` by ID,
/// and `companies search` whose query names the companies to return, by
/// ID and space-separated (`empty` for none).
async fn spawn_status_fixtures() -> (String, tokio::task::JoinHandle<()>) {
    spawn(
        Router::new()
            .route(
                "/v1/companies/{company_id}",
                get(|Path(id): Path<String>| async move {
                    Json(json!({"data": status_company(&id, served_status(&id))}))
                }),
            )
            .route(
                "/v1/companies/search",
                any(|body: Bytes| async move {
                    let request: Value = serde_json::from_slice(&body).unwrap();
                    let data = request["query"]
                        .as_str()
                        .unwrap()
                        .split(' ')
                        .filter(|id| *id != "empty")
                        .map(|id| status_company(id, served_status(id)))
                        .collect::<Vec<_>>();
                    Json(json!({"data": data, "next_cursor": null}))
                }),
            ),
    )
    .await
}

fn successful_stdout(output: Output) -> String {
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    String::from_utf8(output.stdout).unwrap()
}

/// `company_status` as the object and as the string, through the compiled
/// binary: the object's category is the status, a category the contract
/// does not list reads as `unknown`, and its wording is a row of its own in
/// tables; JSON and JSONL stay as served.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn company_status_object_and_string_render_in_every_format() {
    let (base_url, server) = spawn_status_fixtures().await;

    let table = successful_stdout(run_cgd(
        &base_url,
        ["--output", "table", "companies", "get", COMPANY_ID],
    ));
    assert!(
        table.contains(
            "company status       inactive\nregistry status      Liquidation\ncompany type"
        ),
        "{table}"
    );
    let table = successful_stdout(run_cgd(
        &base_url,
        ["--output", "table", "companies", "get", SECOND_COMPANY_ID],
    ));
    assert!(
        table.contains("company status       active\nregistry status      n/a\n"),
        "{table}"
    );
    let table = successful_stdout(run_cgd(
        &base_url,
        [
            "--output",
            "table",
            "companies",
            "get",
            FUTURE_STATUS_COMPANY_ID,
        ],
    ));
    assert!(
        table.contains("company status       unknown\nregistry status      As Written\n"),
        "{table}"
    );
    assert!(!table.contains("dormant"), "{table}");
    for id in [COMPANY_ID, FUTURE_STATUS_COMPANY_ID] {
        let json = successful_stdout(run_cgd(
            &base_url,
            ["--output", "json", "companies", "get", id],
        ));
        let value: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(Some(value["company_status"].clone()), served_status(id));
    }

    let query = format!("{COMPANY_ID} {SECOND_COMPANY_ID} {FUTURE_STATUS_COMPANY_ID}");
    let table = successful_stdout(run_cgd(
        &base_url,
        [
            "--output",
            "table",
            "companies",
            "search",
            "--query",
            &query,
        ],
    ));
    assert!(
        table.contains(&format!(
            "{COMPANY_ID} FI       inactive     n/a        Example Robotics Oy\n"
        )),
        "{table}"
    );
    assert!(
        table.contains(&format!(
            "{SECOND_COMPANY_ID} FI       active       n/a        Example Robotics Oy\n"
        )),
        "{table}"
    );
    assert!(
        table.contains(&format!(
            "{FUTURE_STATUS_COMPANY_ID} FI       unknown      n/a        Example Robotics Oy\n"
        )),
        "{table}"
    );
    assert!(
        !table.contains("Liquidation") && !table.contains("dormant"),
        "the wording and an unlisted category are not a status: {table}"
    );

    // JSONL keeps the wording losslessly, item by item, in every shape.
    let query = format!(
        "{COMPANY_ID} {SECOND_COMPANY_ID} {REDIRECT_COMPANY_ID} {NULL_STATUS_COMPANY_ID} {MISSING_STATUS_COMPANY_ID} {FUTURE_STATUS_COMPANY_ID}"
    );
    let jsonl = successful_stdout(run_cgd(
        &base_url,
        [
            "--output",
            "jsonl",
            "companies",
            "search",
            "--query",
            &query,
        ],
    ));
    let served = jsonl
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .map(|item| {
            (
                item["id"].as_str().unwrap().to_owned(),
                item.get("company_status").cloned(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        served,
        query
            .split(' ')
            .map(|id| (id.to_owned(), served_status(id)))
            .collect::<Vec<_>>()
    );

    // The string renders exactly as before the object existed.
    let table = successful_stdout(run_cgd(
        &base_url,
        ["--output", "table", "companies", "get", REDIRECT_COMPANY_ID],
    ));
    assert!(
        table.contains("company status       Liquidation\ncompany type"),
        "{table}"
    );
    assert!(!table.contains("registry status"), "{table}");
    server.abort();
}

/// The company CSV keeps today's header, in today's order, whatever shape
/// `company_status` is served in: the string, the object with and without
/// `local_name`, null, missing, every shape in one response, and no
/// companies at all. `company_status` holds the string or the object's
/// category, `unknown` for a category the contract does not list, so
/// `company_type` and every later column keep their positions.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn company_csv_columns_are_the_same_for_every_status_shape() {
    let (base_url, server) = spawn_status_fixtures().await;
    let row =
        |id: &str, status: &str| format!("{id},active,Example Robotics Oy,FI,{status},Oy,,,\n");

    for (id, status) in [
        (REDIRECT_COMPANY_ID, "Liquidation"),
        (COMPANY_ID, "inactive"),
        (SECOND_COMPANY_ID, "active"),
        (NULL_STATUS_COMPANY_ID, ""),
        (MISSING_STATUS_COMPANY_ID, ""),
        (FUTURE_STATUS_COMPANY_ID, "unknown"),
    ] {
        let csv = successful_stdout(run_cgd(
            &base_url,
            ["--output", "csv", "companies", "get", id],
        ));
        assert_eq!(
            csv,
            format!("{COMPANY_CSV_HEADER}{}", row(id, status)),
            "{id}"
        );
    }

    for (query, rows) in [
        (
            REDIRECT_COMPANY_ID.to_owned(),
            row(REDIRECT_COMPANY_ID, "Liquidation"),
        ),
        (
            format!("{COMPANY_ID} {SECOND_COMPANY_ID}"),
            row(COMPANY_ID, "inactive") + &row(SECOND_COMPANY_ID, "active"),
        ),
        (
            format!("{NULL_STATUS_COMPANY_ID} {MISSING_STATUS_COMPANY_ID}"),
            row(NULL_STATUS_COMPANY_ID, "") + &row(MISSING_STATUS_COMPANY_ID, ""),
        ),
        (
            format!(
                "{REDIRECT_COMPANY_ID} {COMPANY_ID} {NULL_STATUS_COMPANY_ID} {SECOND_COMPANY_ID} {MISSING_STATUS_COMPANY_ID} {FUTURE_STATUS_COMPANY_ID}"
            ),
            row(REDIRECT_COMPANY_ID, "Liquidation")
                + &row(COMPANY_ID, "inactive")
                + &row(NULL_STATUS_COMPANY_ID, "")
                + &row(SECOND_COMPANY_ID, "active")
                + &row(MISSING_STATUS_COMPANY_ID, "")
                + &row(FUTURE_STATUS_COMPANY_ID, "unknown"),
        ),
        ("empty".to_owned(), String::new()),
    ] {
        let csv = successful_stdout(run_cgd(
            &base_url,
            ["--output", "csv", "companies", "search", "--query", &query],
        ));
        assert_eq!(csv, format!("{COMPANY_CSV_HEADER}{rows}"), "{query}");
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn human_output_escapes_terminal_controls_and_machine_formats_preserve_values() {
    const NAME: &str = "Example \x1b]52;c;YXVkaXQ=\x07 Oy";
    const SUMMARY: &str = "First\rrewritten\nforged\tcolumn\u{009b}2J\u{007f}";
    let (base_url, server) = spawn(Router::new().route(
        "/v1/companies/{company_id}",
        get(|| async {
            Json(json!({"data": {
                "id": COMPANY_ID,
                "object": "company",
                "lifecycle": {"status": "active"},
                "name": NAME,
                "summary": SUMMARY
            }}))
        }),
    ))
    .await;

    let output = run_cgd(
        &base_url,
        ["--output", "table", "companies", "get", COMPANY_ID],
    );
    assert_eq!(output.status.code(), Some(0));
    let table = String::from_utf8(output.stdout).unwrap();
    assert!(
        table.chars().all(|c| !c.is_control() || c == '\n'),
        "human table contains terminal controls"
    );
    assert!(table.contains("Example \\u{1b}]52;c;YXVkaXQ=\\u{7} Oy"));
    assert!(table.contains("First\\rrewritten\\nforged\\tcolumn\\u{9b}2J\\u{7f}"));

    for format in ["json", "jsonl"] {
        let output = run_cgd(
            &base_url,
            ["--output", format, "companies", "get", COMPANY_ID],
        );
        assert_eq!(output.status.code(), Some(0));
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(value["name"], NAME);
        assert_eq!(value["summary"], SUMMARY);
    }
    let output = run_cgd(
        &base_url,
        ["--output", "csv", "companies", "get", COMPANY_ID],
    );
    assert_eq!(output.status.code(), Some(0));
    let mut csv = csv::Reader::from_reader(output.stdout.as_slice());
    assert_eq!(csv.records().next().unwrap().unwrap().get(2), Some(NAME));
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn human_diagnostics_escape_problem_and_request_id_terminal_controls() {
    let (base_url, server) = spawn(Router::new().route(
        "/v1/companies/{company_id}",
        get(|| async {
            (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "type": "https://coragrid.com/problems/fixture",
                    "title": "Invalid\x1b[2Jrequest",
                    "status": 400,
                    "detail": "Failure\rforged\nline\x07",
                    "instance": "/fixture",
                    "request_id": "req_fixture\x1b]0;forged\x07",
                    "code": "fixture",
                    "retryable": false
                })),
            )
        }),
    ))
    .await;
    let output = run_cgd(
        &base_url,
        ["--output", "json", "companies", "get", COMPANY_ID],
    );
    server.abort();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    let diagnostic = stderr(&output);
    assert!(
        diagnostic.chars().all(|c| !c.is_control() || c == '\n'),
        "human diagnostics contain terminal controls"
    );
    assert!(diagnostic.contains("Invalid\\u{1b}[2Jrequest: Failure\\rforged\\nline\\u{7}"));
    assert!(diagnostic.contains("request: req_fixture\\u{1b}]0;forged\\u{7}"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn removed_country_flag_names_its_replacement_before_any_request() {
    let requests = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&requests);
    let (base_url, server) = spawn(Router::new().fallback(any(move || {
        counter.fetch_add(1, Ordering::SeqCst);
        async { StatusCode::INTERNAL_SERVER_ERROR }
    })))
    .await;
    let search = run_cgd(
        &base_url,
        ["--output", "json", "companies", "search", "--country", "FI"],
    );
    let resolve = run_cgd(
        &base_url,
        [
            "--output",
            "json",
            "resolve",
            "Example Oy",
            "--country",
            "FI",
        ],
    );
    server.abort();
    for output in [&search, &resolve] {
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert!(
            stderr(output).contains("--country was replaced by --address-country"),
            "{}",
            stderr(output)
        );
    }
    assert_eq!(requests.load(Ordering::SeqCst), 0, "no request was sent");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn malformed_jurisdiction_is_refused_before_any_request() {
    let requests = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&requests);
    let (base_url, server) = spawn(Router::new().fallback(any(move || {
        counter.fetch_add(1, Ordering::SeqCst);
        async { StatusCode::INTERNAL_SERVER_ERROR }
    })))
    .await;
    let output = run_cgd(
        &base_url,
        [
            "--output",
            "json",
            "resolve",
            "Example Oy",
            "--jurisdiction",
            "CAN",
        ],
    );
    server.abort();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(
        stderr(&output).contains(
            "jurisdiction must be an ISO 3166-1 alpha-2 code with an optional ISO 3166-2 subdivision, such as FI or CA-QC"
        ),
        "{}",
        stderr(&output)
    );
    assert_eq!(requests.load(Ordering::SeqCst), 0, "no request was sent");
}

/// `--status` takes Coragrid's three categories; a register wording such as
/// `liquidation` is a usage error, refused before any request.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn status_wording_is_refused_before_any_request() {
    let requests = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&requests);
    let (base_url, server) = spawn(Router::new().fallback(any(move || {
        counter.fetch_add(1, Ordering::SeqCst);
        async { StatusCode::INTERNAL_SERVER_ERROR }
    })))
    .await;
    let output = run_cgd(
        &base_url,
        [
            "--output",
            "json",
            "companies",
            "search",
            "--query",
            "example",
            "--status",
            "liquidation",
        ],
    );
    server.abort();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(
        stderr(&output).contains("--status must be active, inactive or unknown"),
        "{}",
        stderr(&output)
    );
    assert_eq!(requests.load(Ordering::SeqCst), 0, "no request was sent");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn jurisdiction_without_structured_mode_is_refused_before_any_request() {
    let requests = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&requests);
    let (base_url, server) = spawn(Router::new().fallback(any(move || {
        counter.fetch_add(1, Ordering::SeqCst);
        async { StatusCode::INTERNAL_SERVER_ERROR }
    })))
    .await;
    let output = run_cgd(
        &base_url,
        [
            "--output",
            "json",
            "companies",
            "search",
            "--query",
            "example",
            "--jurisdiction",
            "fi",
        ],
    );
    server.abort();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(
        stderr(&output).contains("jurisdiction requires --mode structured"),
        "{}",
        stderr(&output)
    );
    assert_eq!(requests.load(Ordering::SeqCst), 0, "no request was sent");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn company_officers_use_the_source_neutral_authenticated_contract() {
    async fn handler(
        State(capture): State<Capture>,
        Path(company_id): Path<String>,
        Query(query): Query<HashMap<String, String>>,
        headers: HeaderMap,
    ) -> Json<Value> {
        capture.record(
            "GET",
            format!(
                "/v1/companies/{company_id}/officers?limit={}",
                query["limit"]
            ),
            &headers,
            Vec::new(),
        );
        Json(json!({
            "object": "company_officer_list",
            "requested_company_id": company_id,
            "company_id": company_id,
            "data": [{
                "object": "company_officer",
                "name": "Example Owner",
                "roles": ["Chief executive officer"],
                "appointed_on": "2024-01-15",
                "source": {
                    "system": "official_company_register",
                    "observed_at": "2026-07-15T07:00:00Z"
                },
                "future_public_field": true
            }],
            "has_more": false
        }))
    }

    let capture = Capture::default();
    let (base_url, server) = spawn(
        Router::new()
            .route("/v1/companies/{company_id}/officers", get(handler))
            .with_state(capture.clone()),
    )
    .await;
    let output = run_cgd(
        &base_url,
        [
            "--output",
            "json",
            "companies",
            "officers",
            COMPANY_ID,
            "--limit",
            "25",
        ],
    );
    server.abort();

    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["company_id"], COMPANY_ID);
    assert_eq!(value["data"][0]["name"], "Example Owner");
    assert_eq!(value["data"][0]["future_public_field"], true);
    let request = capture.one();
    assert_eq!(
        request.path,
        format!("/v1/companies/{COMPANY_ID}/officers?limit=25")
    );
}

/// A person, an ingested company and a unit known only from statements hold
/// the company; a fourth holder attached to no unit and is served as written.
/// A local synthetic Finnish company: the source is
/// `synthetic_trade_register`, the first row carries a field `cgd` does not
/// know, percentages are decimal strings with trailing zeros, and bands run
/// open at either end.
fn ownership_page() -> Value {
    json!({
        "object": "ownership_interest_list",
        "requested_company_id": COMPANY_ID,
        "company_id": COMPANY_ID,
        "data": [
            {
                "object": "ownership_interest",
                "fact_id": "fact_024d2pf2dbsqqg28t5cy4tqkff",
                "interest_type": "shareholding",
                "holder": {
                    "type": "natural_person",
                    "id": PERSON_ID,
                    "name": "Example Owner",
                    "date_of_birth": "1980-05",
                    "nationalities": ["FI"],
                    "residence_country": "FI"
                },
                "source": {"system": "synthetic_trade_register"},
                "ownership_percent": "30.000000",
                "is_direct": true,
                "future_public_field": true
            },
            {
                "object": "ownership_interest",
                "fact_id": "fact_034d2pf2dbsqqg28t5cy4tqkff",
                "interest_type": "shareholding",
                "holder": {
                    "type": "legal_person",
                    "record_state": "ingested",
                    "id": SECOND_COMPANY_ID,
                    "name": "Example Robotics AB",
                    "namespace": "SE",
                    "number": "556000-0000"
                },
                "source": {"system": "synthetic_trade_register"},
                "ownership_percent": "55",
                "voting_percent": "55",
                "is_direct": true,
                "valid_from": "2019-06"
            },
            {
                "object": "ownership_interest",
                "fact_id": "fact_044d2pf2dbsqqg28t5cy4tqkff",
                "interest_type": "shareholding",
                "holder": {
                    "type": "legal_person",
                    "record_state": "statement_only",
                    "name": "Example Parent Oy",
                    "namespace": "FI",
                    "number": "7654321-2"
                },
                "source": {"system": "synthetic_trade_register"},
                "ownership_percent_min": "10.000000",
                "ownership_percent_max": "25.000000",
                "voting_percent_min": "25.000000",
                "is_direct": true
            },
            {
                "object": "ownership_statement",
                "reason": "not_found",
                "stated": {
                    "name": "Example Nordic Holding AS",
                    "country": "NO",
                    "register_label": "Foretaksregisteret",
                    "number": "999 999 999"
                },
                "written_key": {"namespace": "NO", "number": "999999999"},
                "interest_type": "shareholding",
                "ownership_percent": "0.500000",
                "voting_percent_max": "50.000000",
                "is_direct": true,
                "role_label": "Osakas",
                "observed_at": "2026-07-15T07:00:00.000000Z",
                "source": {"system": "synthetic_trade_register"}
            }
        ],
        "has_more": false
    })
}

/// The same company under `ownership:corporate`: the fixture counts the
/// withheld person row and sets `has_more` on the returned page.
fn corporate_ownership_page() -> Value {
    let mut page = ownership_page();
    page["data"].as_array_mut().unwrap().remove(0);
    page["withheld_natural_persons"] = json!(1);
    page["has_more"] = json!(true);
    page
}

fn beneficial_owner_page() -> Value {
    let person = json!({
        "id": PERSON_ID,
        "name": "Example Owner",
        "date_of_birth": "1980-05",
        "nationalities": ["FI"],
        "residence_country": "FI"
    });
    json!({
        "object": "beneficial_owner_list",
        "requested_company_id": COMPANY_ID,
        "company_id": COMPANY_ID,
        "data": [
            {
                "object": "beneficial_owner",
                "kind": "computed",
                "person": person,
                "source": {"system": "synthetic_trade_register"},
                "ownership_percent": "30.000000",
                "control_basis": "ownership",
                "threshold": {"jurisdiction": "FI", "percent": "25.000000", "inclusive": false}
            },
            {
                "object": "beneficial_owner",
                "kind": "declared",
                "person": person,
                "source": {"system": "synthetic_trade_register"},
                "ownership_percent": "30",
                "control_basis": "ownership",
                "valid_from": "2024-01"
            }
        ],
        "has_more": false,
        "computation": {
            "state": "verified",
            "policy_version": "ownership-compute/v1",
            "computed_at": "2026-07-15T08:00:00.000000Z"
        }
    })
}

/// The company belongs to an ingested unit and has one unit known only from
/// its own statement.
fn relationships_resource() -> Value {
    json!({
        "object": "company_relationships",
        "requested_company_id": REDIRECT_COMPANY_ID,
        "company_id": COMPANY_ID,
        "unit_of": {
            "object": "unit_of",
            "fact_id": "fact_054d2pf2dbsqqg28t5cy4tqkff",
            "entity": {
                "record_state": "ingested",
                "id": SECOND_COMPANY_ID,
                "name": "Example Robotics AB",
                "namespace": "SE",
                "number": "556000-0000"
            }
        },
        "units": [{
            "record_state": "statement_only",
            "name": "Example Robotics Oy, filial i Sverige",
            "namespace": "SE",
            "number": "516400-0000"
        }],
        "has_more": false,
        "future_public_field": true
    })
}

/// Serves `body` with `status` on `route` and records each request's path and
/// query.
async fn spawn_fixture(
    route: &str,
    status: StatusCode,
    body: Value,
) -> (String, Capture, tokio::task::JoinHandle<()>) {
    let capture = Capture::default();
    let recorder = capture.clone();
    let handler = move |uri: Uri, headers: HeaderMap| {
        let body = body.clone();
        let recorder = recorder.clone();
        async move {
            recorder.record("GET", uri.to_string(), &headers, Vec::new());
            let mut response_headers = HeaderMap::new();
            response_headers.insert("x-request-id", REQUEST_ID.parse().unwrap());
            (status, response_headers, Json(body))
        }
    };
    let (base_url, server) = spawn(Router::new().route(route, get(handler))).await;
    (base_url, capture, server)
}

fn problem(status: StatusCode, code: &str, title: &str, detail: &str) -> Value {
    json!({
        "type": format!("https://coragrid.com/problems/{}", code.replace('_', "-")),
        "title": title,
        "status": status.as_u16(),
        "detail": detail,
        "instance": format!("/v1/companies/{COMPANY_ID}"),
        "request_id": REQUEST_ID,
        "code": code,
        "retryable": false
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn company_ownership_marks_statements_and_statement_only_holders_in_every_format() {
    let (base_url, capture, server) = spawn_fixture(
        "/v1/companies/{company_id}/ownership",
        StatusCode::OK,
        ownership_page(),
    )
    .await;
    let run = |format: &'static str| {
        run_cgd(
            &base_url,
            [
                "--output",
                format,
                "companies",
                "ownership",
                COMPANY_ID,
                "--limit",
                "25",
            ],
        )
    };
    let json_output = run("json");
    let jsonl_output = run("jsonl");
    let csv_output = run("csv");
    let table_output = run("table");
    server.abort();

    for output in [&json_output, &jsonl_output, &csv_output, &table_output] {
        assert_eq!(output.status.code(), Some(0), "{}", stderr(output));
        assert!(!stderr(output).contains("notice:"), "{}", stderr(output));
    }
    assert_eq!(
        capture.first().path,
        format!("/v1/companies/{COMPANY_ID}/ownership?limit=25")
    );
    assert_eq!(
        capture.first().authorization.as_deref(),
        Some(format!("Bearer {API_KEY}").as_str())
    );

    let value: Value = serde_json::from_slice(&json_output.stdout).unwrap();
    assert_eq!(value, ownership_page());

    let lines = String::from_utf8(jsonl_output.stdout).unwrap();
    let rows = lines
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(rows, ownership_page()["data"].as_array().unwrap().clone());

    let mut csv = csv::Reader::from_reader(csv_output.stdout.as_slice());
    let headers = csv.headers().unwrap().clone();
    let records = csv
        .records()
        .map(|record| {
            let record = record.unwrap();
            headers
                .iter()
                .zip(record.iter())
                .map(|(header, value)| (header.to_owned(), value.to_owned()))
                .collect::<HashMap<_, _>>()
        })
        .collect::<Vec<_>>();
    assert_eq!(headers.len(), 33);
    assert_eq!(records.len(), 4);
    assert_eq!(records[0]["object"], "ownership_interest");
    assert_eq!(records[0]["holder_type"], "natural_person");
    assert_eq!(records[0]["holder_id"], PERSON_ID);
    assert_eq!(records[0]["holder_date_of_birth"], "1980-05");
    assert_eq!(records[0]["is_direct"], "true");
    assert_eq!(records[1]["holder_record_state"], "ingested");
    assert_eq!(records[1]["holder_id"], SECOND_COMPANY_ID);
    assert_eq!(records[1]["valid_from"], "2019-06");
    assert_eq!(records[2]["holder_record_state"], "statement_only");
    assert_eq!(records[2]["holder_id"], "");
    assert_eq!(records[2]["ownership_percent_min"], "10.000000");
    assert_eq!(records[2]["ownership_percent_max"], "25.000000");
    assert_eq!(records[2]["voting_percent_min"], "25.000000");
    assert_eq!(records[2]["voting_percent_max"], "");
    assert_eq!(records[3]["ownership_percent"], "0.500000");
    assert_eq!(records[3]["voting_percent_max"], "50.000000");
    assert_eq!(records[3]["object"], "ownership_statement");
    assert_eq!(records[3]["fact_id"], "");
    assert_eq!(records[3]["holder_type"], "");
    assert_eq!(records[3]["reason"], "not_found");
    assert_eq!(records[3]["stated_number"], "999 999 999");
    assert_eq!(records[3]["written_key_number"], "999999999");
    assert_eq!(records[3]["role_label"], "Osakas");
    assert!(records
        .iter()
        .all(|record| record["company_id"] == COMPANY_ID
            && record["source_system"] == "synthetic_trade_register"));

    assert_eq!(
        String::from_utf8(table_output.stdout).unwrap(),
        OWNERSHIP_TABLE
    );
}

const OWNERSHIP_TABLE: &str = "company              co_014d2pf2dbsqqg28t5cy4tqkff\n\
\n\
ROW       HOLDER         NAME                         ID OR KEY                     SHARE      VOTES      FACT OR REASON                  SOURCE\n\
interest  person         Example Owner                np_014d2pf2dbsqqg28t5cy4tqkff 30         n/a        fact_024d2pf2dbsqqg28t5cy4tqkff synthetic_trade_register\n\
interest  company        Example Robotics AB          co_00041061050r3gg28a1c60t3gf 55         55         fact_034d2pf2dbsqqg28t5cy4tqkff synthetic_trade_register\n\
interest  statement_only Example Parent Oy            FI 7654321-2                  10..25     25..       fact_044d2pf2dbsqqg28t5cy4tqkff synthetic_trade_register\n\
statement stated         Example Nordic Holding AS    NO 999999999                  0.5        ..50       not_found                       synthetic_trade_register\n";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn company_ownership_corporate_view_counts_the_withheld_person_rows() {
    let (base_url, _capture, server) = spawn_fixture(
        "/v1/companies/{company_id}/ownership",
        StatusCode::OK,
        corporate_ownership_page(),
    )
    .await;
    let table = run_cgd(
        &base_url,
        ["--output", "table", "companies", "ownership", COMPANY_ID],
    );
    let jsonl = run_cgd(
        &base_url,
        [
            "--output",
            "jsonl",
            "companies",
            "ownership",
            COMPANY_ID,
            "--limit",
            "200",
        ],
    );
    server.abort();

    assert_eq!(table.status.code(), Some(0), "{}", stderr(&table));
    let stdout = String::from_utf8(table.stdout.clone()).unwrap();
    assert!(stdout.starts_with(&format!(
        "company              {COMPANY_ID}\nwithheld person rows at least 1\n\n"
    )));
    assert!(!stdout.contains("np_") && !stdout.contains("Example Owner"));
    assert_eq!(
        notices(&table),
        [
            "notice: more holder rows exist than were returned with --limit 100; a higher --limit (at most 200) may return more",
            "notice: natural-person holder rows withheld: at least 1 (the credential holds ownership:corporate, not ownership:read)",
        ]
    );

    assert_eq!(jsonl.status.code(), Some(0), "{}", stderr(&jsonl));
    assert_eq!(String::from_utf8_lossy(&jsonl.stdout).lines().count(), 3);
    assert!(stderr(&jsonl).contains(
        "notice: more holder rows exist than were returned; --limit 200 is the maximum and no further page is served\n"
    ));
    assert!(stderr(&jsonl).contains("withheld: at least 1"));
}

/// `has_more` says only that more rows exist than were returned: a page of two
/// rows with `has_more` claims no count of 100 or 200, below the maximum or at
/// it, in any format.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_short_capped_page_claims_no_row_count() {
    let mut page = beneficial_owner_page();
    page["has_more"] = json!(true);
    let (base_url, _capture, server) = spawn_fixture(
        "/v1/companies/{company_id}/beneficial-owners",
        StatusCode::OK,
        page,
    )
    .await;
    let run = |format: &'static str, limit: &'static str| {
        run_cgd(
            &base_url,
            [
                "--output",
                format,
                "companies",
                "beneficial-owners",
                COMPANY_ID,
                "--limit",
                limit,
            ],
        )
    };
    for format in ["json", "jsonl", "csv", "table"] {
        let below = run(format, "100");
        let at_maximum = run(format, "200");
        assert_eq!(below.status.code(), Some(0), "{}", stderr(&below));
        assert_eq!(
            notices(&below),
            ["notice: more beneficial-owner rows exist than were returned with --limit 100; a higher --limit (at most 200) may return more"]
        );
        assert_eq!(at_maximum.status.code(), Some(0), "{}", stderr(&at_maximum));
        assert_eq!(
            notices(&at_maximum),
            ["notice: more beneficial-owner rows exist than were returned; --limit 200 is the maximum and no further page is served"]
        );
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn company_beneficial_owners_follow_the_public_contract() {
    let (base_url, capture, server) = spawn_fixture(
        "/v1/companies/{company_id}/beneficial-owners",
        StatusCode::OK,
        beneficial_owner_page(),
    )
    .await;
    let run = |format: &'static str| {
        run_cgd(
            &base_url,
            [
                "--output",
                format,
                "companies",
                "beneficial-owners",
                COMPANY_ID,
            ],
        )
    };
    let json_output = run("json");
    let jsonl_output = run("jsonl");
    let csv_output = run("csv");
    let table_output = run("table");
    server.abort();

    for output in [&json_output, &jsonl_output, &csv_output, &table_output] {
        assert_eq!(output.status.code(), Some(0), "{}", stderr(output));
        assert!(!stderr(output).contains("notice:"), "{}", stderr(output));
    }
    assert_eq!(
        capture.first().path,
        format!("/v1/companies/{COMPANY_ID}/beneficial-owners?limit=100")
    );
    let value: Value = serde_json::from_slice(&json_output.stdout).unwrap();
    assert_eq!(value, beneficial_owner_page());
    let rows = String::from_utf8(jsonl_output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        rows,
        beneficial_owner_page()["data"].as_array().unwrap().clone()
    );
    assert_eq!(
        String::from_utf8(csv_output.stdout).unwrap(),
        BENEFICIAL_OWNERS_CSV
    );
    assert_eq!(
        String::from_utf8(table_output.stdout).unwrap(),
        BENEFICIAL_OWNERS_TABLE
    );
}

const BENEFICIAL_OWNERS_CSV: &str = "company_id,kind,person_id,person_name,person_date_of_birth,person_nationalities,person_residence_country,ownership_percent,control_basis,threshold_jurisdiction,threshold_percent,threshold_inclusive,valid_from,valid_to,source_system,computation_state,computation_policy_version,computation_computed_at\n\
co_014d2pf2dbsqqg28t5cy4tqkff,computed,np_014d2pf2dbsqqg28t5cy4tqkff,Example Owner,1980-05,FI,FI,30.000000,ownership,FI,25.000000,false,,,synthetic_trade_register,verified,ownership-compute/v1,2026-07-15T08:00:00.000000Z\n\
co_014d2pf2dbsqqg28t5cy4tqkff,declared,np_014d2pf2dbsqqg28t5cy4tqkff,Example Owner,1980-05,FI,FI,30,ownership,,,,2024-01,,synthetic_trade_register,verified,ownership-compute/v1,2026-07-15T08:00:00.000000Z\n";
const BENEFICIAL_OWNERS_TABLE: &str = "company              co_014d2pf2dbsqqg28t5cy4tqkff\n\
computation          verified\n\
policy version       ownership-compute/v1\n\
computed at          2026-07-15T08:00:00.000000Z\n\
\n\
KIND     NAME                         PERSON ID                     SHARE      BASIS                      THRESHOLD    FROM       SOURCE\n\
computed Example Owner                np_014d2pf2dbsqqg28t5cy4tqkff 30         ownership                  FI >25       n/a        synthetic_trade_register\n\
declared Example Owner                np_014d2pf2dbsqqg28t5cy4tqkff 30         ownership                  n/a          2024-01    synthetic_trade_register\n";

/// Before the first computation run there is no `computation`; the table says
/// so rather than reading the empty list as "no beneficial owner".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn company_beneficial_owners_without_a_run_show_no_computation() {
    let (base_url, _capture, server) = spawn_fixture(
        "/v1/companies/{company_id}/beneficial-owners",
        StatusCode::OK,
        json!({
            "object": "beneficial_owner_list",
            "requested_company_id": COMPANY_ID,
            "company_id": COMPANY_ID,
            "data": [],
            "has_more": false
        }),
    )
    .await;
    let output = run_cgd(
        &base_url,
        [
            "--output",
            "table",
            "companies",
            "beneficial-owners",
            COMPANY_ID,
        ],
    );
    server.abort();
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let table = String::from_utf8(output.stdout).unwrap();
    assert!(table.starts_with(&format!(
        "company              {COMPANY_ID}\ncomputation          n/a\n\nKIND"
    )));
    assert_eq!(table.lines().count(), 4);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn company_relationships_follow_the_public_contract() {
    let (base_url, capture, server) = spawn_fixture(
        "/v1/companies/{company_id}/relationships",
        StatusCode::OK,
        relationships_resource(),
    )
    .await;
    let run = |format: &'static str| {
        run_cgd(
            &base_url,
            [
                "--output",
                format,
                "companies",
                "relationships",
                REDIRECT_COMPANY_ID,
                "--limit",
                "1",
            ],
        )
    };
    let json_output = run("json");
    let jsonl_output = run("jsonl");
    let csv_output = run("csv");
    let table_output = run("table");
    server.abort();

    for output in [&json_output, &jsonl_output, &csv_output, &table_output] {
        assert_eq!(output.status.code(), Some(0), "{}", stderr(output));
    }
    assert_eq!(
        capture.first().path,
        format!("/v1/companies/{REDIRECT_COMPANY_ID}/relationships?limit=1")
    );
    let value: Value = serde_json::from_slice(&json_output.stdout).unwrap();
    assert_eq!(value, relationships_resource());
    let jsonl = String::from_utf8(jsonl_output.stdout).unwrap();
    assert_eq!(jsonl.lines().count(), 1);
    assert_eq!(
        serde_json::from_str::<Value>(&jsonl).unwrap(),
        relationships_resource()
    );
    assert_eq!(
        String::from_utf8(csv_output.stdout).unwrap(),
        RELATIONSHIPS_CSV
    );
    assert_eq!(
        String::from_utf8(table_output.stdout).unwrap(),
        RELATIONSHIPS_TABLE
    );
}

const RELATIONSHIPS_CSV: &str = "company_id,relation,fact_id,reason,record_state,id,name,namespace,number,stated_name,stated_country,stated_register_label,stated_number,kind\n\
co_014d2pf2dbsqqg28t5cy4tqkff,unit_of,fact_054d2pf2dbsqqg28t5cy4tqkff,,ingested,co_00041061050r3gg28a1c60t3gf,Example Robotics AB,SE,556000-0000,,,,,\n\
co_014d2pf2dbsqqg28t5cy4tqkff,unit,,,statement_only,,\"Example Robotics Oy, filial i Sverige\",SE,516400-0000,,,,,\n";
const RELATIONSHIPS_TABLE: &str = "company              co_014d2pf2dbsqqg28t5cy4tqkff\n\
requested ID         co_40000000000000000000000000\n\
\n\
ROW     ENTITY         NAME                                     ID OR KEY                     FACT OR REASON                  KIND\n\
unit of company        Example Robotics AB                      co_00041061050r3gg28a1c60t3gf fact_054d2pf2dbsqqg28t5cy4tqkff\n\
unit    statement_only Example Robotics Oy, filial i Sverige    SE 516400-0000                n/a\n";

/// Table and CSV print a unit's kind only when it is a documented value;
/// JSON keeps the kind as served, also one this version does not know.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn company_relationships_print_the_documented_kinds() {
    let mut resource = relationships_resource();
    let statement_only = resource["units"][0].clone();
    resource["units"] = json!([
        {"record_state": "ingested", "id": "co_10000000000000000000000000",
         "name": "EXAMPLE ROBOTICS OY", "namespace": "FR", "number": "900000000",
         "kind": "foreign_registration"},
        {"record_state": "ingested", "id": "co_20000000000000000000000000",
         "name": "Example Robotics Oy, avdeling Oslo", "namespace": "NO", "number": "900000001",
         "kind": "subunit"},
        {"record_state": "ingested", "id": "co_40000000000000000000000000",
         "name": "Example Robotics Oy, filial", "namespace": "SE", "number": "900000002",
         "kind": "branch"},
        {"record_state": "ingested", "id": "co_30000000000000000000000000",
         "name": "Example Robotics Oy, other unit", "namespace": "DE", "number": "HRB 1",
         "kind": "future_kind"},
        statement_only
    ]);
    let (base_url, _capture, server) = spawn_fixture(
        "/v1/companies/{company_id}/relationships",
        StatusCode::OK,
        resource.clone(),
    )
    .await;
    let run = |format: &'static str| {
        run_cgd(
            &base_url,
            ["--output", format, "companies", "relationships", COMPANY_ID],
        )
    };
    let json_output = run("json");
    let csv_output = run("csv");
    let table_output = run("table");
    server.abort();

    for output in [&json_output, &csv_output, &table_output] {
        assert_eq!(output.status.code(), Some(0), "{}", stderr(output));
    }
    let value: Value = serde_json::from_slice(&json_output.stdout).unwrap();
    assert_eq!(value, resource);
    let mut reader = csv::Reader::from_reader(csv_output.stdout.as_slice());
    assert_eq!(reader.headers().unwrap().iter().next_back(), Some("kind"));
    let kinds = reader
        .records()
        .map(|record| record.unwrap().iter().next_back().unwrap().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        kinds,
        ["", "foreign_registration", "subunit", "branch", "", ""]
    );
    let table = String::from_utf8(table_output.stdout).unwrap();
    let lines = table.lines().collect::<Vec<_>>();
    let kind_column = lines[3].find("KIND");
    assert!(kind_column.is_some(), "{table}");
    for (line, kind) in [
        (lines[5], "foreign_registration"),
        (lines[6], "subunit"),
        (lines[7], "branch"),
    ] {
        assert_eq!(
            line.strip_suffix(kind).map(str::len),
            kind_column,
            "{table}"
        );
    }
    assert!(lines[8].ends_with(" n/a"), "{table}");
    assert!(lines[9].ends_with(" n/a"), "{table}");
    assert_eq!(lines.len(), 10, "{table}");
}

/// A unit stated by the register that attached to no registered unit is
/// served as written beside its reason, with no fact; more units remain.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn company_relationships_mark_an_unresolved_unit_of_statement() {
    let mut resource = relationships_resource();
    resource["unit_of"] = json!({
        "object": "unit_of_statement",
        "reason": "namespace_ambiguous",
        "stated": {"name": "Example Parent GmbH", "country": "DE", "number": "HRB 12345"}
    });
    resource["has_more"] = json!(true);
    let (base_url, _capture, server) = spawn_fixture(
        "/v1/companies/{company_id}/relationships",
        StatusCode::OK,
        resource,
    )
    .await;
    let table = run_cgd(
        &base_url,
        [
            "--output",
            "table",
            "companies",
            "relationships",
            COMPANY_ID,
        ],
    );
    let csv = run_cgd(
        &base_url,
        ["--output", "csv", "companies", "relationships", COMPANY_ID],
    );
    server.abort();

    assert_eq!(table.status.code(), Some(0), "{}", stderr(&table));
    let stdout = String::from_utf8(table.stdout.clone()).unwrap();
    let unit_of = stdout.lines().nth(4).unwrap();
    assert_eq!(
        unit_of.split_whitespace().collect::<Vec<_>>(),
        [
            "unit",
            "of",
            "stated",
            "Example",
            "Parent",
            "GmbH",
            "DE",
            "HRB",
            "12345",
            "namespace_ambiguous"
        ]
    );
    assert!(stderr(&table).contains(
        "notice: more units exist than were returned with --limit 100; a higher --limit (at most 200) may return more"
    ));
    let mut reader = csv::Reader::from_reader(csv.stdout.as_slice());
    let record = reader.records().next().unwrap().unwrap();
    assert_eq!(
        record.iter().collect::<Vec<_>>(),
        [
            COMPANY_ID,
            "unit_of_statement",
            "",
            "namespace_ambiguous",
            "",
            "",
            "",
            "",
            "",
            "Example Parent GmbH",
            "DE",
            "",
            "HRB 12345",
            ""
        ]
    );
}

/// A credential without the route's scope is denied: the documented
/// permission exit, nothing on stdout.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ownership_commands_exit_with_the_permission_code_when_denied() {
    for (route, command) in [
        ("/v1/companies/{company_id}/ownership", "ownership"),
        (
            "/v1/companies/{company_id}/beneficial-owners",
            "beneficial-owners",
        ),
        ("/v1/companies/{company_id}/relationships", "relationships"),
    ] {
        let (base_url, _capture, server) = spawn_fixture(
            route,
            StatusCode::FORBIDDEN,
            problem(
                StatusCode::FORBIDDEN,
                "permission_denied",
                "Permission denied",
                "This credential lacks the scope the request needs.",
            ),
        )
        .await;
        let output = run_cgd(
            &base_url,
            ["--output", "json", "companies", command, COMPANY_ID],
        );
        server.abort();
        assert_eq!(
            output.status.code(),
            Some(4),
            "{command}: {}",
            stderr(&output)
        );
        assert!(output.stdout.is_empty());
        let diagnostics = stderr(&output);
        assert!(diagnostics.contains(
            "error: Permission denied: This credential lacks the scope the request needs.\n"
        ));
        assert!(diagnostics.contains(&format!("request: {REQUEST_ID}")));
        assert!(!diagnostics.contains("private-secret"));
    }
}

/// A list holding a row from a source not cleared for this use is refused
/// whole and exits 4, as a 403 does; the message names
/// `source_rights_restricted`, which a caller reports with the request ID.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ownership_source_refusal_names_source_rights_restricted() {
    for (route, command) in [
        ("/v1/companies/{company_id}/ownership", "ownership"),
        (
            "/v1/companies/{company_id}/beneficial-owners",
            "beneficial-owners",
        ),
    ] {
        let status = StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS;
        let (base_url, _capture, server) = spawn_fixture(
            route,
            status,
            problem(
                status,
                "source_rights_restricted",
                "Source rights restricted",
                "A source of this list is not cleared for this use, so none of the list is served.",
            ),
        )
        .await;
        let output = run_cgd(
            &base_url,
            ["--output", "table", "companies", command, COMPANY_ID],
        );
        server.abort();
        assert_eq!(
            output.status.code(),
            Some(4),
            "{command}: {}",
            stderr(&output)
        );
        assert!(output.stdout.is_empty());
        let diagnostics = stderr(&output);
        assert!(
            diagnostics.contains(
                "error: source_rights_restricted: A source of this list is not cleared for this use, so none of the list is served.\n"
            ),
            "{diagnostics}"
        );
        assert!(diagnostics.contains(&format!("request: {REQUEST_ID}")));
    }
}

const CONTROL_NAME: &str = "Example \x1b]52;c;YXVkaXQ=\x07 Oy";
const ESCAPED_CONTROL_NAME: &str = "Example \\u{1b}]52;c;YXVkaXQ=\\u{7} Oy";

/// Each ownership route with `CONTROL_NAME` as a holder, owner or unit name,
/// and the JSON pointer to that name.
fn control_name_routes() -> [(&'static str, &'static str, Value, &'static str); 3] {
    let mut ownership = ownership_page();
    ownership["data"][0]["holder"]["name"] = json!(CONTROL_NAME);
    ownership["data"][3]["stated"]["name"] = json!(CONTROL_NAME);
    let mut owners = beneficial_owner_page();
    owners["data"][0]["person"]["name"] = json!(CONTROL_NAME);
    let mut relationships = relationships_resource();
    relationships["units"][0]["name"] = json!(CONTROL_NAME);
    [
        (
            "/v1/companies/{company_id}/ownership",
            "ownership",
            ownership,
            "/data/0/holder/name",
        ),
        (
            "/v1/companies/{company_id}/beneficial-owners",
            "beneficial-owners",
            owners,
            "/data/0/person/name",
        ),
        (
            "/v1/companies/{company_id}/relationships",
            "relationships",
            relationships,
            "/units/0/name",
        ),
    ]
}

/// Holder, owner and unit names reach the tables inert; JSON, and CSV through
/// a pipe, keep them as served.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ownership_tables_escape_terminal_controls_in_names() {
    for (route, command, body, pointer) in control_name_routes() {
        let (base_url, _capture, server) = spawn_fixture(route, StatusCode::OK, body).await;
        let table = run_cgd(
            &base_url,
            ["--output", "table", "companies", command, COMPANY_ID],
        );
        let json_output = run_cgd(
            &base_url,
            ["--output", "json", "companies", command, COMPANY_ID],
        );
        let csv_output = run_cgd(
            &base_url,
            ["--output", "csv", "companies", command, COMPANY_ID],
        );
        server.abort();

        let table = String::from_utf8(table.stdout).unwrap();
        assert!(
            table.chars().all(|c| !c.is_control() || c == '\n'),
            "{command}: human table contains terminal controls"
        );
        assert!(table.contains(ESCAPED_CONTROL_NAME), "{command}: {table}");
        let value: Value = serde_json::from_slice(&json_output.stdout).unwrap();
        assert_eq!(value.pointer(pointer).unwrap(), CONTROL_NAME);
        let mut csv = csv::Reader::from_reader(csv_output.stdout.as_slice());
        assert!(
            csv.records()
                .any(|record| record.unwrap().iter().any(|value| value == CONTROL_NAME)),
            "{command}: CSV lost the name as served"
        );
    }
}

/// CSV written to a terminal is escaped of terminal controls as the table is,
/// so a name cannot drive the terminal, such as setting its clipboard.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn csv_escapes_terminal_controls_on_a_tty() {
    if Command::new("script").arg("--version").output().is_err() {
        return;
    }
    for (route, command, body, _) in control_name_routes() {
        let (base_url, _capture, server) = spawn_fixture(route, StatusCode::OK, body).await;
        let output = run_cgd_in_pty(
            &base_url,
            ["--output", "csv", "companies", command, COMPANY_ID],
        );
        server.abort();

        assert_eq!(
            output.status.code(),
            Some(0),
            "{command}: {}",
            stderr(&output)
        );
        // The terminal turns each line feed into a carriage return and a line feed.
        let terminal = String::from_utf8(output.stdout).unwrap();
        let controls = terminal
            .chars()
            .filter(|c| c.is_control() && !matches!(c, '\r' | '\n'))
            .count();
        assert_eq!(
            controls, 0,
            "{command}: control characters reached the terminal: {terminal:?}"
        );
        assert!(
            terminal.contains(ESCAPED_CONTROL_NAME),
            "{command}: {terminal:?}"
        );
    }
}

/// Redirected to a file or a pipe, CSV preserves terminal control characters
/// in exported names.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn csv_keeps_terminal_controls_when_redirected() {
    for (route, command, body, _) in control_name_routes() {
        let (base_url, _capture, server) = spawn_fixture(route, StatusCode::OK, body).await;
        let arguments = ["--output", "csv", "companies", command, COMPANY_ID];
        let export = isolated_config_root();
        std::fs::create_dir_all(&export).unwrap();
        let path = export.join("export.csv");
        let (mut to_file, config_root) = configured_cgd_command(&base_url, arguments, &[]);
        let file_output = to_file
            .stdout(std::fs::File::create(&path).unwrap())
            .output()
            .unwrap();
        let piped = run_cgd(&base_url, arguments);
        server.abort();
        let written = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_dir_all(config_root);
        let _ = std::fs::remove_dir_all(export);

        for output in [&file_output, &piped] {
            assert_eq!(
                output.status.code(),
                Some(0),
                "{command}: {}",
                stderr(output)
            );
        }
        assert_eq!(
            written, piped.stdout,
            "{command}: the file and the pipe differ"
        );
        assert!(
            written
                .windows(CONTROL_NAME.len())
                .any(|window| window == CONTROL_NAME.as_bytes()),
            "{command}: CSV lost the name's bytes as served"
        );
    }
}

const FACT_ROUTE: &str = "/v1/facts/{fact_id}";
const COMPANY_INTEREST_FACT_ID: &str = "fact_034d2pf2dbsqqg28t5cy4tqkff";
const UNIT_OF_FACT_ID: &str = "fact_014d2pf2dbsqqg28t5cy4tqkff";
const RESTRICTED_FACT_ID: &str = "fact_00041061050r3gg28a1c60t3gf";
const SUCCESSOR_FACT_ID: &str = "fact_064d2pf2dbsqqg28t5cy4tqkff";

/// A local synthetic fact, `fact_034…`: the Swedish company's interest in the
/// Finnish company, attached by its organisation number, with the statement as
/// the register wrote it.
fn company_interest_fact() -> Value {
    json!({"data": {
        "id": COMPANY_INTEREST_FACT_ID,
        "object": "fact",
        "lifecycle": "active",
        "assertion": {
            "family": "ownership",
            "field": "ownership.interest",
            "field_version": "v1",
            "subject_id": COMPANY_ID,
            "assertion_kind": "observed",
            "valid_time": {"kind": "interval", "from": "2019-06"},
            "asserted_at": "2026-07-15T07:00:01.000000Z",
            "status": "current",
            "events": [{
                "type": "accepted",
                "effective_at": "2026-07-15T07:00:01.000000Z",
                "reason": "The register states the holding."
            }],
            "evidence": [{
                "role": "primary",
                "source": {"system": "official_company_register"},
                "observed_at": "2026-07-15T07:00:00.000000Z",
                "linked_at": "2026-07-15T07:00:01.000000Z"
            }],
            "binding": {
                "rule": "se_org_number",
                "rule_version": "1",
                "namespace": "SE",
                "number": "556000-0000"
            },
            "statement": {
                "name": "Example Robotics AB",
                "country": "SE",
                "register_label": "Bolagsverket",
                "number": "556000-0000"
            },
            "value": {
                "interest_type": "shareholding",
                "holder": {
                    "type": "legal_person",
                    "record_state": "ingested",
                    "id": SECOND_COMPANY_ID,
                    "name": "Example Robotics AB",
                    "namespace": "SE",
                    "number": "556000-0000"
                },
                "ownership_percent": "55",
                "voting_percent": "55",
                "is_direct": true
            },
            "future_public_field": true
        }
    }})
}

/// Two more local synthetic interests: `fact_024…`, the person's, with no
/// binding or statement, and `fact_044…`, the parent's known only from
/// statements, with no `co_` ID.
fn other_interest_facts() -> [Value; 2] {
    let mut person = company_interest_fact();
    person["data"]["id"] = json!("fact_024d2pf2dbsqqg28t5cy4tqkff");
    let assertion = person["data"]["assertion"].as_object_mut().unwrap();
    assertion.remove("binding");
    assertion.remove("statement");
    assertion.insert("valid_time".to_owned(), json!({"kind": "interval"}));
    assertion.insert(
        "value".to_owned(),
        json!({
            "interest_type": "shareholding",
            "holder": {
                "type": "natural_person",
                "id": PERSON_ID,
                "name": "Example Owner",
                "date_of_birth": "1980-05",
                "nationalities": ["FI"],
                "residence_country": "FI"
            },
            "ownership_percent": "30",
            "is_direct": true
        }),
    );
    let mut parent = company_interest_fact();
    parent["data"]["id"] = json!("fact_044d2pf2dbsqqg28t5cy4tqkff");
    let assertion = &mut parent["data"]["assertion"];
    assertion["valid_time"] = json!({"kind": "interval"});
    assertion["binding"] = json!({
        "rule": "fi_business_id",
        "rule_version": "1",
        "namespace": "FI",
        "number": "7654321-2"
    });
    assertion["statement"] = json!({
        "name": "Example Parent Oy",
        "country": "FI",
        "register_label": "Kaupparekisteri",
        "number": "7654321-2"
    });
    assertion["value"] = json!({
        "interest_type": "shareholding",
        "holder": {
            "type": "legal_person",
            "record_state": "statement_only",
            "name": "Example Parent Oy",
            "namespace": "FI",
            "number": "7654321-2"
        },
        "ownership_percent": "10",
        "is_direct": true
    });
    [person, parent]
}

/// A local synthetic fact, `fact_014…`: the Finnish company's former unit edge
/// toward its statement-only parent, superseded and still addressable.
fn superseded_unit_of_fact() -> Value {
    json!({"data": {
        "id": UNIT_OF_FACT_ID,
        "object": "fact",
        "lifecycle": "active",
        "assertion": {
            "family": "relationship",
            "field": "relationship.unit_of",
            "field_version": "v1",
            "subject_id": COMPANY_ID,
            "assertion_kind": "observed",
            "valid_time": {"kind": "timeless"},
            "asserted_at": "2024-03-01T09:00:00.000000Z",
            "status": "superseded",
            "events": [
                {
                    "type": "accepted",
                    "effective_at": "2024-03-01T09:00:00.000000Z",
                    "reason": "The register states the unit."
                },
                {
                    "type": "superseded",
                    "effective_at": "2025-11-30T09:00:00.000000Z",
                    "reason": "The register no longer states a unit."
                }
            ],
            "evidence": [{
                "role": "primary",
                "source": {"system": "official_company_register"},
                "observed_at": "2024-03-01T08:59:00.000000Z",
                "linked_at": "2024-03-01T09:00:00.000000Z"
            }],
            "binding": {
                "rule": "fi_business_id",
                "rule_version": "1",
                "namespace": "FI",
                "number": "7654321-2"
            },
            "statement": {
                "name": "Example Parent Oy",
                "country": "FI",
                "register_label": "Kaupparekisteri",
                "number": "7654321-2"
            },
            "value": {
                "record_state": "statement_only",
                "name": "Example Parent Oy",
                "namespace": "FI",
                "number": "7654321-2"
            }
        }
    }})
}

fn run_fact(base_url: &str, format: &str, fact_id: &str) -> Output {
    run_cgd(base_url, ["--output", format, "facts", "get", fact_id])
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_follows_the_public_contract_in_every_format() {
    let (base_url, capture, server) =
        spawn_fixture(FACT_ROUTE, StatusCode::OK, company_interest_fact()).await;
    let json_output = run_fact(&base_url, "json", COMPANY_INTEREST_FACT_ID);
    let jsonl_output = run_fact(&base_url, "jsonl", COMPANY_INTEREST_FACT_ID);
    let csv_output = run_fact(&base_url, "csv", COMPANY_INTEREST_FACT_ID);
    let table_output = run_fact(&base_url, "table", COMPANY_INTEREST_FACT_ID);
    let quiet_output = run_cgd(
        &base_url,
        ["--quiet", "facts", "get", COMPANY_INTEREST_FACT_ID],
    );
    server.abort();

    for output in [
        &json_output,
        &jsonl_output,
        &csv_output,
        &table_output,
        &quiet_output,
    ] {
        assert_eq!(output.status.code(), Some(0), "{}", stderr(output));
        assert!(!stderr(output).contains("notice:"), "{}", stderr(output));
    }
    assert_eq!(
        capture.first().path,
        format!("/v1/facts/{COMPANY_INTEREST_FACT_ID}")
    );
    assert_eq!(
        capture.first().authorization.as_deref(),
        Some(format!("Bearer {API_KEY}").as_str())
    );

    let value: Value = serde_json::from_slice(&json_output.stdout).unwrap();
    assert_eq!(value, company_interest_fact()["data"]);
    let jsonl = String::from_utf8(jsonl_output.stdout).unwrap();
    assert_eq!(jsonl.lines().count(), 1);
    assert_eq!(
        serde_json::from_str::<Value>(&jsonl).unwrap(),
        company_interest_fact()["data"]
    );
    assert_eq!(String::from_utf8(csv_output.stdout).unwrap(), FACT_CSV);
    assert_eq!(String::from_utf8(table_output.stdout).unwrap(), FACT_TABLE);
    assert_eq!(
        String::from_utf8(quiet_output.stdout).unwrap(),
        format!("{COMPANY_INTEREST_FACT_ID}\n")
    );
}

/// The header of every `facts get --output csv` answer, whatever the
/// family: the 53 columns of the relationship and ownership families,
/// then the 25 financial ones.
const FACT_CSV_HEADER: &str = "fact_id,record,lifecycle,successor_ids,family,field,field_version,subject_id,assertion_kind,valid_time_kind,valid_from,valid_to,asserted_at,status,unit_record_state,unit_id,unit_name,unit_namespace,unit_number,interest_type,holder_type,holder_record_state,holder_id,holder_name,holder_namespace,holder_number,holder_date_of_birth,holder_nationalities,holder_residence_country,ownership_percent,ownership_percent_min,ownership_percent_max,voting_percent,voting_percent_min,voting_percent_max,is_direct,control_basis,binding_rule,binding_rule_version,binding_namespace,binding_number,stated_name,stated_country,stated_register_label,stated_number,event_type,event_effective_at,event_related_fact_id,event_reason,evidence_role,evidence_source_system,evidence_observed_at,evidence_linked_at,amount,currency,accuracy_basis,decimals,reporting_scope,statement_ids,evidence_id,evidence_kind,evidence_document_id,evidence_display_value,evidence_scale,evidence_negated,evidence_amount,evidence_decimals,evidence_local_name,evidence_local_name_source,evidence_section_heading,evidence_element_id,evidence_xpath,evidence_pointer,evidence_table,evidence_row,evidence_column,evidence_page,evidence_image_status\n";
/// The 53 columns a `facts get` CSV had before the financial family.
const FIRST_53_FACT_CSV_COLUMNS: &str = "fact_id,record,lifecycle,successor_ids,family,field,field_version,subject_id,assertion_kind,valid_time_kind,valid_from,valid_to,asserted_at,status,unit_record_state,unit_id,unit_name,unit_namespace,unit_number,interest_type,holder_type,holder_record_state,holder_id,holder_name,holder_namespace,holder_number,holder_date_of_birth,holder_nationalities,holder_residence_country,ownership_percent,ownership_percent_min,ownership_percent_max,voting_percent,voting_percent_min,voting_percent_max,is_direct,control_basis,binding_rule,binding_rule_version,binding_namespace,binding_number,stated_name,stated_country,stated_register_label,stated_number,event_type,event_effective_at,event_related_fact_id,event_reason,evidence_role,evidence_source_system,evidence_observed_at,evidence_linked_at";
const FACT_CSV: &str = concat!(
    "fact_id,record,lifecycle,successor_ids,family,field,field_version,subject_id,assertion_kind,valid_time_kind,valid_from,valid_to,asserted_at,status,unit_record_state,unit_id,unit_name,unit_namespace,unit_number,interest_type,holder_type,holder_record_state,holder_id,holder_name,holder_namespace,holder_number,holder_date_of_birth,holder_nationalities,holder_residence_country,ownership_percent,ownership_percent_min,ownership_percent_max,voting_percent,voting_percent_min,voting_percent_max,is_direct,control_basis,binding_rule,binding_rule_version,binding_namespace,binding_number,stated_name,stated_country,stated_register_label,stated_number,event_type,event_effective_at,event_related_fact_id,event_reason,evidence_role,evidence_source_system,evidence_observed_at,evidence_linked_at,amount,currency,accuracy_basis,decimals,reporting_scope,statement_ids,evidence_id,evidence_kind,evidence_document_id,evidence_display_value,evidence_scale,evidence_negated,evidence_amount,evidence_decimals,evidence_local_name,evidence_local_name_source,evidence_section_heading,evidence_element_id,evidence_xpath,evidence_pointer,evidence_table,evidence_row,evidence_column,evidence_page,evidence_image_status\n",
    "fact_034d2pf2dbsqqg28t5cy4tqkff,fact,active,,ownership,ownership.interest,v1,co_014d2pf2dbsqqg28t5cy4tqkff,observed,interval,2019-06,,2026-07-15T07:00:01.000000Z,current,,,,,,shareholding,legal_person,ingested,co_00041061050r3gg28a1c60t3gf,Example Robotics AB,SE,556000-0000,,,,55,,,55,,,true,,se_org_number,1,SE,556000-0000,Example Robotics AB,SE,Bolagsverket,556000-0000,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,\n",
    "fact_034d2pf2dbsqqg28t5cy4tqkff,event,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,accepted,2026-07-15T07:00:01.000000Z,,The register states the holding.,,,,,,,,,,,,,,,,,,,,,,,,,,,,,\n",
    "fact_034d2pf2dbsqqg28t5cy4tqkff,evidence,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,primary,official_company_register,2026-07-15T07:00:00.000000Z,2026-07-15T07:00:01.000000Z,,,,,,,,,,,,,,,,,,,,,,,,,\n",
);
const FACT_TABLE: &str = "ID                   fact_034d2pf2dbsqqg28t5cy4tqkff\n\
lifecycle            active\n\
family               ownership\n\
field                ownership.interest v1\n\
subject              co_014d2pf2dbsqqg28t5cy4tqkff\n\
assertion kind       observed\n\
valid time           interval 2019-06..\n\
asserted at          2026-07-15T07:00:01.000000Z\n\
status               current\n\
interest type        shareholding\n\
holder               company\n\
holder name          Example Robotics AB\n\
holder ID or key     co_00041061050r3gg28a1c60t3gf\n\
share                55\n\
votes                55\n\
direct               yes\n\
control basis        n/a\n\
binding rule         se_org_number (version 1)\n\
binding key          SE 556000-0000\n\
stated name          Example Robotics AB\n\
stated country       SE\n\
stated register      Bolagsverket\n\
stated number        556000-0000\n\
\n\
EVENT                    EFFECTIVE AT                RELATED FACT                    REASON\n\
accepted                 2026-07-15T07:00:01.000000Z n/a                             The register states the holding.\n\
\n\
EVIDENCE      SOURCE                           OBSERVED AT                 LINKED AT\n\
primary       official_company_register        2026-07-15T07:00:00.000000Z 2026-07-15T07:00:01.000000Z\n";

/// The person's interest prints the person's fields and no binding; the
/// parent known only from statements prints its key where an ID would be.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_prints_each_holder_of_the_mock_interests() {
    let [person, parent] = other_interest_facts();
    let mut tables = Vec::new();
    let mut csvs = Vec::new();
    for fact in [person, parent] {
        let fact_id = fact["data"]["id"].as_str().unwrap().to_owned();
        let (base_url, _capture, server) = spawn_fixture(FACT_ROUTE, StatusCode::OK, fact).await;
        let table = run_fact(&base_url, "table", &fact_id);
        let csv = run_fact(&base_url, "csv", &fact_id);
        server.abort();
        assert_eq!(table.status.code(), Some(0), "{}", stderr(&table));
        assert_eq!(csv.status.code(), Some(0), "{}", stderr(&csv));
        tables.push(String::from_utf8(table.stdout).unwrap());
        csvs.push(csv.stdout);
    }

    assert!(tables[0].contains(
        "valid time           interval, dates unstated\n\
         asserted at          2026-07-15T07:00:01.000000Z\n\
         status               current\n\
         interest type        shareholding\n\
         holder               person\n\
         holder name          Example Owner\n\
         holder ID or key     np_014d2pf2dbsqqg28t5cy4tqkff\n\
         date of birth        1980-05\n\
         nationalities        FI\n\
         residence            FI\n\
         share                30\n\
         votes                n/a\n\
         direct               yes\n\
         control basis        n/a\n\
         \n\
         EVENT"
    ));
    assert!(tables[1].contains(
        "holder               statement_only\n\
         holder name          Example Parent Oy\n\
         holder ID or key     FI 7654321-2\n\
         share                10\n"
    ));
    assert!(tables[1].contains(
        "binding rule         fi_business_id (version 1)\n\
         binding key          FI 7654321-2\n\
         stated name          Example Parent Oy\n"
    ));

    let records = |bytes: &[u8]| {
        let mut reader = csv::Reader::from_reader(bytes);
        let headers = reader.headers().unwrap().clone();
        reader
            .records()
            .map(|record| {
                headers
                    .iter()
                    .zip(record.unwrap().iter())
                    .map(|(header, value)| (header.to_owned(), value.to_owned()))
                    .collect::<HashMap<_, _>>()
            })
            .collect::<Vec<_>>()
    };
    let person = records(&csvs[0]);
    assert_eq!(
        person
            .iter()
            .map(|record| &record["record"])
            .collect::<Vec<_>>(),
        ["fact", "event", "evidence"]
    );
    assert_eq!(person[0]["holder_type"], "natural_person");
    assert_eq!(person[0]["holder_id"], PERSON_ID);
    assert_eq!(person[0]["holder_date_of_birth"], "1980-05");
    assert_eq!(person[0]["holder_nationalities"], "FI");
    assert_eq!(person[0]["binding_rule"], "");
    assert_eq!(person[0]["stated_name"], "");
    let parent = records(&csvs[1]);
    assert_eq!(parent[0]["holder_record_state"], "statement_only");
    assert_eq!(parent[0]["holder_id"], "");
    assert_eq!(parent[0]["holder_number"], "7654321-2");
    assert_eq!(parent[0]["binding_number"], "7654321-2");
    assert_eq!(parent[0]["stated_register_label"], "Kaupparekisteri");
}

/// A superseded fact is served as itself, never as the fact that replaced
/// it: its status and its events and, when a `superseded` event names it,
/// the fact that superseded it, beside the status and in the events.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_superseded_fact_prints_successors() {
    let (base_url, capture, server) =
        spawn_fixture(FACT_ROUTE, StatusCode::OK, superseded_unit_of_fact()).await;
    let table = run_fact(&base_url, "table", UNIT_OF_FACT_ID);
    let json_output = run_fact(&base_url, "json", UNIT_OF_FACT_ID);
    server.abort();
    assert_eq!(table.status.code(), Some(0), "{}", stderr(&table));
    assert_eq!(capture.first().path, format!("/v1/facts/{UNIT_OF_FACT_ID}"));
    assert_eq!(
        serde_json::from_slice::<Value>(&json_output.stdout).unwrap(),
        superseded_unit_of_fact()["data"]
    );
    assert_eq!(String::from_utf8(table.stdout).unwrap(), UNIT_OF_FACT_TABLE);

    // A later fact that superseded this one is named beside the status and
    // in its event, and the requested fact is still the one printed.
    let mut replaced = superseded_unit_of_fact();
    replaced["data"]["assertion"]["events"][1]["related_fact_id"] = json!(SUCCESSOR_FACT_ID);
    let (base_url, _capture, server) = spawn_fixture(FACT_ROUTE, StatusCode::OK, replaced).await;
    let table = run_fact(&base_url, "table", UNIT_OF_FACT_ID);
    let csv_output = run_fact(&base_url, "csv", UNIT_OF_FACT_ID);
    server.abort();
    let table = String::from_utf8(table.stdout).unwrap();
    assert!(table.starts_with(&format!("ID                   {UNIT_OF_FACT_ID}\n")));
    assert!(table.contains(&format!(
        "status               superseded\nsuperseded by        {SUCCESSOR_FACT_ID}\nunit                 statement_only\n"
    )));
    assert!(table.contains(&format!(
        "superseded               2025-11-30T09:00:00.000000Z {SUCCESSOR_FACT_ID} The register no longer states a unit.\n"
    )));
    let mut reader = csv::Reader::from_reader(csv_output.stdout.as_slice());
    let related = reader
        .records()
        .map(|record| record.unwrap().get(47).unwrap().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(related, ["", "", SUCCESSOR_FACT_ID, ""]);
}

const UNIT_OF_FACT_TABLE: &str = "ID                   fact_014d2pf2dbsqqg28t5cy4tqkff\n\
lifecycle            active\n\
family               relationship\n\
field                relationship.unit_of v1\n\
subject              co_014d2pf2dbsqqg28t5cy4tqkff\n\
assertion kind       observed\n\
valid time           timeless\n\
asserted at          2024-03-01T09:00:00.000000Z\n\
status               superseded\n\
unit                 statement_only\n\
unit name            Example Parent Oy\n\
unit ID or key       FI 7654321-2\n\
binding rule         fi_business_id (version 1)\n\
binding key          FI 7654321-2\n\
stated name          Example Parent Oy\n\
stated country       FI\n\
stated register      Kaupparekisteri\n\
stated number        7654321-2\n\
\n\
EVENT                    EFFECTIVE AT                RELATED FACT                    REASON\n\
accepted                 2024-03-01T09:00:00.000000Z n/a                             The register states the unit.\n\
superseded               2025-11-30T09:00:00.000000Z n/a                             The register no longer states a unit.\n\
\n\
EVIDENCE      SOURCE                           OBSERVED AT                 LINKED AT\n\
primary       official_company_register        2024-03-01T08:59:00.000000Z 2024-03-01T09:00:00.000000Z\n";

/// A restricted, split or tombstoned fact is its identity alone: the table
/// prints the identity and says the assertion is not served, CSV prints one
/// `fact` record, and JSON is the body as served. A redirected fact names the
/// identity it merged into and keeps its assertion.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_prints_the_identity_alone_without_an_assertion() {
    let restricted = json!({"data": {
        "id": RESTRICTED_FACT_ID,
        "object": "fact",
        "lifecycle": "restricted"
    }});
    let split = json!({"data": {
        "id": UNIT_OF_FACT_ID,
        "object": "fact",
        "lifecycle": "split",
        "successor_ids": [SUCCESSOR_FACT_ID, "fact_074d2pf2dbsqqg28t5cy4tqkff"]
    }});
    let tombstoned = json!({"data": {
        "id": UNIT_OF_FACT_ID,
        "object": "fact",
        "lifecycle": "tombstoned"
    }});
    let cases = [
        (
            restricted,
            RESTRICTED_FACT_ID,
            "ID                   fact_00041061050r3gg28a1c60t3gf\n\
             lifecycle            restricted\n\
             assertion            not served: the fact is restricted\n",
            "fact_00041061050r3gg28a1c60t3gf,fact,restricted,",
        ),
        (
            split,
            UNIT_OF_FACT_ID,
            "ID                   fact_014d2pf2dbsqqg28t5cy4tqkff\n\
             lifecycle            split\n\
             successors           fact_064d2pf2dbsqqg28t5cy4tqkff, fact_074d2pf2dbsqqg28t5cy4tqkff\n\
             assertion            not served: the fact was split; read each successor\n",
            "fact_014d2pf2dbsqqg28t5cy4tqkff,fact,split,fact_064d2pf2dbsqqg28t5cy4tqkff|fact_074d2pf2dbsqqg28t5cy4tqkff",
        ),
        (
            tombstoned,
            UNIT_OF_FACT_ID,
            "ID                   fact_014d2pf2dbsqqg28t5cy4tqkff\n\
             lifecycle            tombstoned\n\
             assertion            not served: the fact was tombstoned\n",
            "fact_014d2pf2dbsqqg28t5cy4tqkff,fact,tombstoned,",
        ),
    ];
    for (body, fact_id, expected_table, expected_record) in cases {
        let (base_url, _capture, server) =
            spawn_fixture(FACT_ROUTE, StatusCode::OK, body.clone()).await;
        let table = run_fact(&base_url, "table", fact_id);
        let csv_output = run_fact(&base_url, "csv", fact_id);
        let json_output = run_fact(&base_url, "json", fact_id);
        server.abort();
        for output in [&table, &csv_output, &json_output] {
            assert_eq!(output.status.code(), Some(0), "{}", stderr(output));
        }
        assert_eq!(String::from_utf8(table.stdout).unwrap(), expected_table);
        let csv = String::from_utf8(csv_output.stdout).unwrap();
        assert_eq!(
            csv,
            format!("{FACT_CSV_HEADER}{expected_record}{}\n", ",".repeat(74))
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&json_output.stdout).unwrap(),
            body["data"]
        );
    }

    let mut redirected = superseded_unit_of_fact();
    redirected["data"]["lifecycle"] = json!("redirected");
    redirected["data"]["successor_ids"] = json!([SUCCESSOR_FACT_ID]);
    let (base_url, _capture, server) = spawn_fixture(FACT_ROUTE, StatusCode::OK, redirected).await;
    let table = run_fact(&base_url, "table", UNIT_OF_FACT_ID);
    server.abort();
    assert!(String::from_utf8(table.stdout)
        .unwrap()
        .starts_with(&format!(
            "ID                   {UNIT_OF_FACT_ID}\n\
         lifecycle            redirected\n\
         successors           {SUCCESSOR_FACT_ID}\n\
         family               relationship\n"
        )));
}

/// A local synthetic fact of a family this version does not read: the
/// financial fact of Example E under a family name no version reads, with
/// members no other family has.
fn unknown_family_fact() -> Value {
    serde_json::from_str(
        r#"{ "data": {
  "id": "fact_03f6j9n2r5v8y1b4e7h0m3q6t9", "object": "fact", "lifecycle": "active",
  "assertion": {
    "family": "segment_report",
    "field": "financials.operating_profit", "field_version": "v1",
    "subject_id": "co_014d2pf2dbsqqg28t5cy4tqkff", "assertion_kind": "normalized",
    "valid_time": { "kind": "interval", "from": "2025-01-01", "to": "2025-12-31" },
    "asserted_at": "2026-04-18T06:02:41Z", "status": "current",
    "statements": [
      { "financial_id": "fin_1c4f7j0n3r6v9z2b5e8h1m4q7t", "column": "own_period" } ],
    "evidence": [
      { "id": "q89sbh5mbvv1c0dy", "role": "primary", "kind": "pdf_page_region",
        "source": { "system": "prh" },
        "observed_at": "2026-04-18T06:01:12Z", "linked_at": "2026-04-18T06:02:41Z",
        "document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff",
        "content_sha256": "7d860e0693ddd6ba617a8ddee809bd80804097fcf797ff3856f3a9ced23caace",
        "licence": "CC-BY-4.0", "attribution": "Lähde: Patentti- ja rekisterihallitus",
        "display_value": "(346)", "scale": 3, "negated": false,
        "amount": "-346000", "decimals": -3, "unit_text": "1 000 EUR",
        "local_name": "Liikevoitto (-tappio)", "local_name_language": "fi", "local_name_source": "filing",
        "section_heading": "Tuloslaskelma", "period_heading": "1.1.–31.12.2025",
        "text_source": "text_layer", "page_count": 12,
        "regions": [
          { "role": "value",           "page": 4, "x": 0.6182, "y": 0.4127, "w": 0.0831, "h": 0.0119 },
          { "role": "row_label",       "page": 4, "x": 0.121,  "y": 0.4127, "w": 0.235,  "h": 0.0119 },
          { "role": "period_heading",  "page": 4, "x": 0.605,  "y": 0.148,  "w": 0.0963, "h": 0.0125 },
          { "role": "unit_header",     "page": 4, "x": 0.74,   "y": 0.115,  "w": 0.139,  "h": 0.011 },
          { "role": "section_heading", "page": 4, "x": 0.121,  "y": 0.089,  "w": 0.22,   "h": 0.019 } ],
        "pages": [
          { "page": 4, "width": 595.276, "height": 841.89, "unit": "pt", "rotation": 0, "reading_rotation": 0 } ],
        "image": {
          "status": "available", "media_type": "image/png",
          "width": 1588, "height": 1580, "footer_height": 32, "dpr": 2, "max_dpr": 3,
          "window": { "page": 4, "x": 0, "y": 0.073909, "w": 1, "h": 0.689225 },
          "highlights": [
            { "role": "value",           "x": 0.6182, "y": 0.4816, "w": 0.0831, "h": 0.0169 },
            { "role": "row_label",       "x": 0.121,  "y": 0.4816, "w": 0.235,  "h": 0.0169 },
            { "role": "period_heading",  "x": 0.605,  "y": 0.1053, "w": 0.0963, "h": 0.0178 },
            { "role": "unit_header",     "x": 0.74,   "y": 0.0584, "w": 0.139,  "h": 0.0156 },
            { "role": "section_heading", "x": 0.121,  "y": 0.0215, "w": 0.22,   "h": 0.027 } ] } } ],
    "value": { "amount": "-346000", "currency": "EUR",
      "accuracy": { "basis": "inferred", "decimals": -3 }, "reporting_scope": "company" } } } }"#,
    )
    .expect("valid synthetic PDF financial fact")
}

const UNKNOWN_FAMILY_FACT_ID: &str = "fact_03f6j9n2r5v8y1b4e7h0m3q6t9";
const UNKNOWN_FAMILY_NOTICE: &str = "notice: this cgd version does not read the segment_report fact family; --output json prints its assertion as served";

/// A fact of a family this version does not read is its identity and the
/// assertion as served: JSON and JSONL print the resource, the table and CSV
/// print the identity and the family with a notice, and `--quiet` the ID.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_unknown_family_prints_identity() {
    let (base_url, _capture, server) =
        spawn_fixture(FACT_ROUTE, StatusCode::OK, unknown_family_fact()).await;
    let json_output = run_fact(&base_url, "json", UNKNOWN_FAMILY_FACT_ID);
    let jsonl_output = run_fact(&base_url, "jsonl", UNKNOWN_FAMILY_FACT_ID);
    let csv_output = run_fact(&base_url, "csv", UNKNOWN_FAMILY_FACT_ID);
    let table_output = run_fact(&base_url, "table", UNKNOWN_FAMILY_FACT_ID);
    let quiet_output = run_cgd(
        &base_url,
        ["--quiet", "facts", "get", UNKNOWN_FAMILY_FACT_ID],
    );
    server.abort();

    for output in [
        &json_output,
        &jsonl_output,
        &csv_output,
        &table_output,
        &quiet_output,
    ] {
        assert_eq!(output.status.code(), Some(0), "{}", stderr(output));
    }
    for output in [&csv_output, &table_output] {
        assert_eq!(notices(output), [UNKNOWN_FAMILY_NOTICE]);
    }
    for output in [&json_output, &jsonl_output, &quiet_output] {
        assert!(notices(output).is_empty(), "{}", stderr(output));
    }
    let served = unknown_family_fact()["data"].clone();
    assert_eq!(
        serde_json::from_slice::<Value>(&json_output.stdout).unwrap(),
        served
    );
    let jsonl = String::from_utf8(jsonl_output.stdout).unwrap();
    assert_eq!(jsonl.lines().count(), 1);
    assert_eq!(serde_json::from_str::<Value>(&jsonl).unwrap(), served);
    assert_eq!(
        String::from_utf8(csv_output.stdout).unwrap(),
        format!(
            "{FACT_CSV_HEADER}{UNKNOWN_FAMILY_FACT_ID},fact,active,,segment_report{}\n",
            ",".repeat(73)
        )
    );
    assert_eq!(
        String::from_utf8(table_output.stdout).unwrap(),
        format!(
            "ID                   {UNKNOWN_FAMILY_FACT_ID}\n\
             lifecycle            active\n\
             family               segment_report\n"
        )
    );
    assert_eq!(
        String::from_utf8(quiet_output.stdout).unwrap(),
        format!("{UNKNOWN_FAMILY_FACT_ID}\n")
    );
}

/// `run_cgd` with stdout a pipe whose reader is closed before `cgd` starts,
/// as for a consumer that stops reading at once: every write to stdout
/// fails with EPIPE.
#[cfg(unix)]
fn run_cgd_into_a_closed_pipe(base_url: &str, arguments: &[&str]) -> Output {
    let (mut command, config_root) = configured_cgd_command(base_url, [], &[]);
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let output = command.args(arguments).stdout(writer).output().unwrap();
    let _ = std::fs::remove_dir_all(config_root);
    output
}

/// The unknown-family notice is written once the fact is decoded and before
/// stdout, so a consumer that closes its pipe before reading still gets it
/// in the table and CSV; JSON, JSONL and `--quiet` still have none.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_unknown_family_notice_reaches_stderr_when_stdout_is_closed() {
    let (base_url, _capture, server) =
        spawn_fixture(FACT_ROUTE, StatusCode::OK, unknown_family_fact()).await;
    let modes: [(&[&str], bool); 5] = [
        (&["--output", "json"], false),
        (&["--output", "jsonl"], false),
        (&["--output", "csv"], true),
        (&["--output", "table"], true),
        (&["--quiet"], false),
    ];
    let mut outputs = Vec::new();
    for (mode, noticed) in modes {
        let arguments = [mode, &["facts", "get", UNKNOWN_FAMILY_FACT_ID]].concat();
        outputs.push((
            mode,
            noticed,
            run_cgd_into_a_closed_pipe(&base_url, &arguments),
        ));
    }
    server.abort();

    for (mode, noticed, output) in outputs {
        let expected: &[&str] = if noticed {
            &[UNKNOWN_FAMILY_NOTICE]
        } else {
            &[]
        };
        assert_eq!(notices(&output), expected, "{mode:?}: {}", stderr(&output));
    }
}

/// Only an object with a string `family` is an assertion. serde's internally
/// tagged decoder also reads a sequence, its first element as the tag and
/// the rest as the members by position, so `["segment_report"]` would print
/// as an unknown family and a financial fact could be served as a sequence;
/// these and every other malformed shape exit 70 with nothing on stdout in
/// each output mode. The derived decoders read a sequence by position too,
/// so the fact or the envelope as a sequence around an unknown or a
/// financial assertion is refused the same way, before the notice and the
/// quiet ID. A `null` assertion is still the identity alone, and an object
/// of an unknown string family or of the financial family still prints.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_decodes_only_an_object_with_a_string_family() {
    let mut members = unknown_family_fact()["data"]["assertion"].clone();
    members.as_object_mut().unwrap().remove("family");
    let with_family = |family: Value| {
        let mut assertion = members.clone();
        assertion["family"] = family;
        assertion
    };
    let financial_by_position = std::iter::once(json!("financial"))
        .chain(
            [
                "field",
                "field_version",
                "subject_id",
                "assertion_kind",
                "valid_time",
                "asserted_at",
                "status",
                "statements",
                "evidence",
                "value",
            ]
            .map(|member| members[member].clone()),
        )
        .collect::<Value>();
    let mut financial_without_value = with_family(json!("financial"));
    financial_without_value
        .as_object_mut()
        .unwrap()
        .remove("value");
    let cases = [
        ("the tag in a sequence", json!(["segment_report"]), 70),
        (
            "the tag and the members in a sequence",
            json!(["segment_report", members.clone()]),
            70,
        ),
        ("the financial tag in a sequence", json!(["financial"]), 70),
        (
            "the financial tag and the members by position in a sequence",
            financial_by_position,
            70,
        ),
        ("a string", json!("segment_report"), 70),
        ("a number", json!(5), 70),
        ("an object without a family", members.clone(), 70),
        ("an object with a number family", with_family(json!(5)), 70),
        ("an object with a null family", with_family(Value::Null), 70),
        (
            "a known family with another family's members",
            with_family(json!("ownership")),
            70,
        ),
        (
            "a financial object without its value",
            financial_without_value,
            70,
        ),
        ("null", Value::Null, 0),
        (
            "an object of an unknown string family",
            with_family(json!("segment_report")),
            0,
        ),
        (
            "an object of the financial family",
            with_family(json!("financial")),
            0,
        ),
    ];
    let mut bodies: Vec<(&str, Value, i32)> = cases
        .into_iter()
        .map(|(shape, assertion, exit)| {
            let mut body = unknown_family_fact();
            body["data"]["assertion"] = assertion;
            (shape, body, exit)
        })
        .collect();
    // The fact's five members by position, as the derived decoder reads a
    // sequence: the unknown-family fixture above, then the whole assertion of
    // an unknown and of the financial family.
    let fact = unknown_family_fact()["data"].clone();
    let mut financial = fact.clone();
    financial["assertion"] = with_family(json!("financial"));
    bodies.push((
        "the fact in a sequence",
        json!({"data": [UNKNOWN_FAMILY_FACT_ID, "fact", "active", [], {"family": "segment_report"}]}),
        70,
    ));
    for (shape, fact) in [
        ("the fact in a sequence with the whole assertion", &fact),
        ("a financial fact in a sequence", &financial),
    ] {
        bodies.push((
            shape,
            json!({"data": [fact["id"], fact["object"], fact["lifecycle"], [], fact["assertion"]]}),
            70,
        ));
    }
    bodies.push(("the envelope in a sequence", json!([fact]), 70));
    bodies.push((
        "a financial fact's envelope in a sequence",
        json!([financial]),
        70,
    ));
    for (shape, body, exit) in bodies {
        let (base_url, _capture, server) =
            spawn_fixture(FACT_ROUTE, StatusCode::OK, body.clone()).await;
        let outputs = [
            ("json", run_fact(&base_url, "json", UNKNOWN_FAMILY_FACT_ID)),
            (
                "jsonl",
                run_fact(&base_url, "jsonl", UNKNOWN_FAMILY_FACT_ID),
            ),
            ("csv", run_fact(&base_url, "csv", UNKNOWN_FAMILY_FACT_ID)),
            (
                "table",
                run_fact(&base_url, "table", UNKNOWN_FAMILY_FACT_ID),
            ),
            (
                "quiet",
                run_cgd(
                    &base_url,
                    ["--quiet", "facts", "get", UNKNOWN_FAMILY_FACT_ID],
                ),
            ),
        ];
        server.abort();
        for (mode, output) in &outputs {
            let diagnostics = stderr(output);
            assert_eq!(
                output.status.code(),
                Some(exit),
                "{shape}, {mode}: {diagnostics}"
            );
            if exit == 70 {
                assert!(output.stdout.is_empty(), "{shape}, {mode}");
                assert!(
                    diagnostics.lines().any(|line| line.starts_with(
                        "error: API response does not match the supported public contract: "
                    )),
                    "{shape}, {mode}: {diagnostics}"
                );
                assert!(notices(output).is_empty(), "{shape}, {mode}");
            }
        }
        if exit == 0 {
            assert_eq!(
                serde_json::from_slice::<Value>(&outputs[0].1.stdout).unwrap(),
                body["data"],
                "{shape}"
            );
        }
    }
}

/// No `facts:read` is 403 and exits with the permission code; an unknown or
/// hidden fact is 404 and exits with the not-found code; a source refusal
/// names `source_rights_restricted` and exits with the permission code too.
/// Nothing reaches stdout in any mode.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_denials_and_refusals_map_to_the_documented_exits() {
    let unavailable = StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS;
    let cases = [
        (
            problem(
                StatusCode::FORBIDDEN,
                "permission_denied",
                "Permission denied",
                "This credential lacks the scope the request needs.",
            ),
            4,
            "error: Permission denied: This credential lacks the scope the request needs.\n",
        ),
        (
            problem(
                StatusCode::NOT_FOUND,
                "not_found",
                "Resource not found",
                "The requested resource was not found or is not visible.",
            ),
            5,
            "error: Resource not found: The requested resource was not found or is not visible.\n",
        ),
        (
            problem(
                unavailable,
                "source_rights_restricted",
                "Source rights restricted",
                "A source of this fact is not cleared for this use.",
            ),
            4,
            "error: source_rights_restricted: A source of this fact is not cleared for this use.\n",
        ),
    ];
    for (body, exit, message) in cases {
        let status = StatusCode::from_u16(body["status"].as_u64().unwrap() as u16).unwrap();
        let (base_url, _capture, server) = spawn_fixture(FACT_ROUTE, status, body).await;
        let origin = base_url.trim_end_matches('/');
        let expected = format!(
            "warning: using explicitly configured API endpoint {origin}\n{message}request: {REQUEST_ID}\n"
        );
        for format in ["table", "json", "jsonl", "csv"] {
            let output = run_fact(&base_url, format, COMPANY_INTEREST_FACT_ID);
            assert_eq!(
                output.status.code(),
                Some(exit),
                "{status} {format}: {}",
                stderr(&output)
            );
            assert!(output.stdout.is_empty(), "{status} {format}");
            assert_eq!(stderr(&output), expected, "{status} {format}");
        }
        server.abort();
    }
}

/// A malformed or wrong-kind ID is a usage error, refused before any request.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_refuses_a_malformed_id_before_any_request() {
    let (base_url, capture, server) =
        spawn_fixture(FACT_ROUTE, StatusCode::OK, company_interest_fact()).await;
    for fact_id in [
        "fact_not-a-fact",
        COMPANY_ID,
        "fact_814d2pf2dbsqqg28t5cy4tqkff",
    ] {
        let output = run_fact(&base_url, "json", fact_id);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{fact_id}: {}",
            stderr(&output)
        );
        assert!(output.stdout.is_empty());
        assert!(
            stderr(&output).contains("error: fact ID"),
            "{}",
            stderr(&output)
        );
    }
    server.abort();
    assert_eq!(capture.len(), 0);
}

/// A holder name and an event reason with terminal controls: the table and
/// CSV on a terminal escape them, JSON and CSV through a pipe keep them.
fn control_name_fact() -> Value {
    let mut fact = company_interest_fact();
    fact["data"]["assertion"]["value"]["holder"]["name"] = json!(CONTROL_NAME);
    fact["data"]["assertion"]["events"][0]["reason"] = json!(CONTROL_NAME);
    fact
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_escapes_terminal_controls_in_the_table() {
    let (base_url, _capture, server) =
        spawn_fixture(FACT_ROUTE, StatusCode::OK, control_name_fact()).await;
    let table = run_fact(&base_url, "table", COMPANY_INTEREST_FACT_ID);
    let json_output = run_fact(&base_url, "json", COMPANY_INTEREST_FACT_ID);
    let csv_output = run_fact(&base_url, "csv", COMPANY_INTEREST_FACT_ID);
    server.abort();

    let table = String::from_utf8(table.stdout).unwrap();
    assert!(
        table.chars().all(|c| !c.is_control() || c == '\n'),
        "human table contains terminal controls"
    );
    assert_eq!(table.matches(ESCAPED_CONTROL_NAME).count(), 2, "{table}");
    let value: Value = serde_json::from_slice(&json_output.stdout).unwrap();
    assert_eq!(value["assertion"]["value"]["holder"]["name"], CONTROL_NAME);
    assert_eq!(value["assertion"]["events"][0]["reason"], CONTROL_NAME);
    assert_eq!(
        csv_output
            .stdout
            .windows(CONTROL_NAME.len())
            .filter(|window| *window == CONTROL_NAME.as_bytes())
            .count(),
        2,
        "CSV through a pipe lost the bytes as served"
    );
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_csv_escapes_terminal_controls_on_a_tty() {
    if Command::new("script").arg("--version").output().is_err() {
        return;
    }
    let (base_url, _capture, server) =
        spawn_fixture(FACT_ROUTE, StatusCode::OK, control_name_fact()).await;
    let output = run_cgd_in_pty(
        &base_url,
        ["--output", "csv", "facts", "get", COMPANY_INTEREST_FACT_ID],
    );
    server.abort();

    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    // The terminal turns each line feed into a carriage return and a line feed.
    let terminal = String::from_utf8(output.stdout).unwrap();
    assert!(
        terminal
            .chars()
            .all(|c| !c.is_control() || matches!(c, '\r' | '\n')),
        "control characters reached the terminal: {terminal:?}"
    );
    assert_eq!(
        terminal.matches(ESCAPED_CONTROL_NAME).count(),
        2,
        "{terminal:?}"
    );
}

const FINANCIALS_ROUTE: &str = "/v1/companies/{company_id}/financials";
const STATEMENT_ROUTE: &str = "/v1/financials/{financial_id}";
const DEMO_COMPANY_ID: &str = "co_10pechkha89wtnxz363ay7qft3";
const INCOME_STATEMENT_ID: &str = "fin_1c4f7j0n3r6v9z2b5e8h1m4q7t";
const BALANCE_SHEET_ID: &str = "fin_1wyzs612stap7h8rxj62kdtn2v";
const INLINE_STATEMENT_ID: &str = "fin_3k8m2q7x4t9w1z6c5v0b8n3d7h";
const WITHHELD_NOTICE: &str = "notice: matching statements withheld: 2 (none of their sources is cleared for financial values)";

// Synthetic statement list, income statements and balance sheet (Examples A to D).

/// Example A, the synthetic company: two years, the consolidated statements withheld.
const FINANCIAL_STATEMENT_LIST: &str = r#"{
  "object": "financial_statement_list",
  "requested_company_id": "co_014d2pf2dbsqqg28t5cy4tqkff",
  "company_id": "co_014d2pf2dbsqqg28t5cy4tqkff",
  "data": [
    { "object": "financial_statement_summary",
      "financial_id": "fin_1c4f7j0n3r6v9z2b5e8h1m4q7t",
      "kind": "income_statement", "reporting_scope": "company",
      "fiscal_year": 2025, "fiscal_period": "FY",
      "period_start": "2025-01-01", "period_end": "2025-12-31", "currency": "EUR",
      "comparative_period": { "period_start": "2024-01-01", "period_end": "2024-12-31" },
      "sources": [
        { "document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff", "source": { "system": "prh" },
          "format": "pdf", "filed_on": "2026-04-17", "language": "fi",
          "licence": "CC-BY-4.0", "attribution": "Lähde: Patentti- ja rekisterihallitus" } ] },
    { "object": "financial_statement_summary",
      "financial_id": "fin_1wyzs612stap7h8rxj62kdtn2v",
      "kind": "balance_sheet", "reporting_scope": "company",
      "fiscal_year": 2025, "fiscal_period": "FY",
      "as_of": "2025-12-31", "currency": "EUR",
      "comparative_period": { "as_of": "2024-12-31" },
      "sources": [
        { "document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff", "source": { "system": "prh" },
          "format": "pdf", "filed_on": "2026-04-17", "language": "fi",
          "licence": "CC-BY-4.0", "attribution": "Lähde: Patentti- ja rekisterihallitus" } ] },
    { "object": "financial_statement_summary",
      "financial_id": "fin_2d5g8k1p4s7w0a3c6f9j2n5r8v",
      "kind": "income_statement", "reporting_scope": "company",
      "fiscal_year": 2024, "fiscal_period": "FY",
      "period_start": "2024-01-01", "period_end": "2024-12-31", "currency": "EUR",
      "comparative_period": { "period_start": "2023-01-01", "period_end": "2023-12-31" },
      "sources": [
        { "document_id": "doc_5rrjy3m28gkfha1m83s529kq4g", "source": { "system": "prh" },
          "format": "pdf", "filed_on": "2025-04-22", "language": "fi",
          "licence": "CC-BY-4.0", "attribution": "Lähde: Patentti- ja rekisterihallitus" } ] },
    { "object": "financial_statement_summary",
      "financial_id": "fin_5tt6vyzbyd0x8wwagjq7q3pcz0",
      "kind": "balance_sheet", "reporting_scope": "company",
      "fiscal_year": 2024, "fiscal_period": "FY",
      "as_of": "2024-12-31", "currency": "EUR",
      "comparative_period": { "as_of": "2023-12-31" },
      "sources": [
        { "document_id": "doc_5rrjy3m28gkfha1m83s529kq4g", "source": { "system": "prh" },
          "format": "pdf", "filed_on": "2025-04-22", "language": "fi",
          "licence": "CC-BY-4.0", "attribution": "Lähde: Patentti- ja rekisterihallitus" } ] }
  ],
  "has_more": false,
  "withheld_statements": 2
}"#;

/// Example A, the demo filing: a first year with no comparison column.
const FINANCIAL_STATEMENT_LIST_FIRST_YEAR: &str = r#"{
  "object": "financial_statement_list",
  "requested_company_id": "co_10pechkha89wtnxz363ay7qft3",
  "company_id": "co_10pechkha89wtnxz363ay7qft3",
  "data": [
    { "object": "financial_statement_summary",
      "financial_id": "fin_3k8m2q7x4t9w1z6c5v0b8n3d7h",
      "kind": "income_statement", "reporting_scope": "company",
      "fiscal_year": 2026, "fiscal_period": "FY",
      "period_start": "2025-02-14", "period_end": "2026-04-30",
      "currency": "SEK", "accounting_standard": "se_k2",
      "sources": [
        { "document_id": "doc_0pv66wkz3r8tq1n5d7c2y4hx6m",
          "source": { "system": "bolagsverket_arsredovisningar" },
          "format": "inline_xbrl", "filed_on": "2026-10-28", "language": "sv",
          "attribution": "Källa: Bolagsverket" } ] },
    { "object": "financial_statement_summary",
      "financial_id": "fin_3k8m2q7x4t9w1z6c5v0b8n3d7j",
      "kind": "balance_sheet", "reporting_scope": "company",
      "fiscal_year": 2026, "fiscal_period": "FY",
      "as_of": "2026-04-30",
      "currency": "SEK", "accounting_standard": "se_k2",
      "sources": [
        { "document_id": "doc_0pv66wkz3r8tq1n5d7c2y4hx6m",
          "source": { "system": "bolagsverket_arsredovisningar" },
          "format": "inline_xbrl", "filed_on": "2026-10-28", "language": "sv",
          "attribution": "Källa: Bolagsverket" } ] }
  ],
  "has_more": false
}"#;

/// Example C: a PDF income statement with a comparison column, a `comparative_only` and a `conflicting` line.
const FINANCIAL_STATEMENT: &str = r#"{ "data": {
  "id": "fin_1c4f7j0n3r6v9z2b5e8h1m4q7t", "object": "financial_statement",
  "lifecycle": { "status": "active" },
  "company_id": "co_014d2pf2dbsqqg28t5cy4tqkff",
  "kind": "income_statement", "reporting_scope": "company",
  "fiscal_year": 2025, "fiscal_period": "FY",
  "period_start": "2025-01-01", "period_end": "2025-12-31", "currency": "EUR",
  "comparative_period": { "period_start": "2024-01-01", "period_end": "2024-12-31" },
  "sources": [
    { "document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff", "source": { "system": "prh" },
      "format": "pdf", "filed_on": "2026-04-17", "language": "fi",
      "licence": "CC-BY-4.0", "attribution": "Lähde: Patentti- ja rekisterihallitus" } ],
  "line_items": [
    { "key": "revenue", "name": "Revenue", "line_type": "item", "state": "reported",
      "local_name": "Liikevaihto", "local_name_language": "fi", "local_name_source": "filing",
      "value": "42100000", "accuracy": { "basis": "inferred", "decimals": -3 },
      "fact_id": "fact_01d4g7k0p3s6w9z2c5f8j1n4r7",
      "evidence": { "id": "h3yqt28atbpw02rw", "kind": "pdf_page_region",
        "document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff",
        "region": { "page": 4, "x": 0.6182, "y": 0.3612, "w": 0.0831, "h": 0.0119 },
        "image": { "status": "available" } },
      "comparative": { "value": "39870000", "accuracy": { "basis": "inferred", "decimals": -3 },
        "fact_id": "fact_02e5h8m1q4t7x0a3d6g9k2n5r8",
        "evidence": { "id": "0f4aayehzzt72r5s", "kind": "pdf_page_region",
          "document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff",
          "region": { "page": 4, "x": 0.763, "y": 0.3612, "w": 0.0831, "h": 0.0119 },
          "image": { "status": "available" } } } },
    { "key": "operating_profit", "name": "Operating profit", "line_type": "subtotal", "state": "reported",
      "local_name": "Liikevoitto (-tappio)", "local_name_language": "fi", "local_name_source": "filing",
      "value": "-346000", "accuracy": { "basis": "inferred", "decimals": -3 },
      "fact_id": "fact_03f6j9n2r5v8y1b4e7h0m3q6t9",
      "evidence": { "id": "q89sbh5mbvv1c0dy", "kind": "pdf_page_region",
        "document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff",
        "region": { "page": 4, "x": 0.6182, "y": 0.4127, "w": 0.0831, "h": 0.0119 },
        "image": { "status": "available" } },
      "comparative": { "value": "1205000", "accuracy": { "basis": "inferred", "decimals": -3 },
        "fact_id": "fact_04g7k0p3s6w9z2c5f8j1n4r7v0",
        "evidence": { "id": "x8a7b58dkcv4ad9e", "kind": "pdf_page_region",
          "document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff",
          "region": { "page": 4, "x": 0.763, "y": 0.4127, "w": 0.0831, "h": 0.0119 },
          "image": { "status": "available" } } } },
    { "key": "profit_before_tax", "name": "Profit before tax", "line_type": "subtotal",
      "state": "comparative_only",
      "local_name": "Voitto ennen veroja", "local_name_language": "fi", "local_name_source": "filing",
      "comparative": { "value": "1100000", "accuracy": { "basis": "inferred", "decimals": -3 },
        "fact_id": "fact_05h8m1q4t7x0a3d6g9k2n5r8w1",
        "evidence": { "id": "w9frc4920qg4s289", "kind": "pdf_page_region",
          "document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff",
          "region": { "page": 4, "x": 0.763, "y": 0.4489, "w": 0.0831, "h": 0.0119 },
          "image": { "status": "available" } } } },
    { "key": "profit_after_tax", "name": "Profit for the period", "line_type": "total",
      "state": "conflicting",
      "local_name": "profit_after_tax", "local_name_source": "key" }
  ] } }"#;

/// Example B: an Inline XBRL income statement, the key as the wording.
const FINANCIAL_STATEMENT_INLINE_XBRL: &str = r#"{ "data": {
  "id": "fin_3k8m2q7x4t9w1z6c5v0b8n3d7h", "object": "financial_statement",
  "lifecycle": { "status": "active" },
  "company_id": "co_10pechkha89wtnxz363ay7qft3",
  "kind": "income_statement", "reporting_scope": "company",
  "fiscal_year": 2026, "fiscal_period": "FY",
  "period_start": "2025-02-14", "period_end": "2026-04-30",
  "currency": "SEK", "accounting_standard": "se_k2",
  "sources": [
    { "document_id": "doc_0pv66wkz3r8tq1n5d7c2y4hx6m",
      "source": { "system": "bolagsverket_arsredovisningar" },
      "format": "inline_xbrl", "filed_on": "2026-10-28", "language": "sv",
      "attribution": "Källa: Bolagsverket" } ],
  "line_items": [
    { "key": "revenue", "name": "Revenue", "line_type": "item", "state": "reported",
      "local_name": "revenue", "local_name_source": "key",
      "value": "305295", "accuracy": { "basis": "stated", "decimals": 0 },
      "fact_id": "fact_6wx6s1b6fmmvccfrjjswsqmrje",
      "evidence": { "id": "6r09kx2b9995fmdq", "kind": "inline_xbrl_element",
        "document_id": "doc_0pv66wkz3r8tq1n5d7c2y4hx6m", "element_id": "ix.1.40" } },
    { "key": "operating_profit", "name": "Operating profit", "line_type": "subtotal", "state": "reported",
      "local_name": "operating_profit", "local_name_source": "key",
      "value": "172206", "accuracy": { "basis": "stated", "decimals": 0 },
      "fact_id": "fact_5ka2755znd0fs9tz0thn87wpmn",
      "evidence": { "id": "pwt55az5gacan8qt", "kind": "inline_xbrl_element",
        "document_id": "doc_0pv66wkz3r8tq1n5d7c2y4hx6m", "element_id": "ix.1.45" } },
    { "key": "profit_before_tax", "name": "Profit before tax", "line_type": "subtotal", "state": "reported",
      "local_name": "profit_before_tax", "local_name_source": "key",
      "value": "48327", "accuracy": { "basis": "stated", "decimals": 0 },
      "fact_id": "fact_495dexdcb9r192nfr76pcn0epq",
      "evidence": { "id": "xg2ss9qty2kamsc1", "kind": "inline_xbrl_element",
        "document_id": "doc_0pv66wkz3r8tq1n5d7c2y4hx6m", "element_id": "ix.1.49" } },
    { "key": "profit_after_tax", "name": "Profit for the period", "line_type": "total", "state": "reported",
      "local_name": "profit_after_tax", "local_name_source": "key",
      "value": "38372", "accuracy": { "basis": "stated", "decimals": 0 },
      "fact_id": "fact_7qdd75j6a1pnm6bdz7cz9bbqs2",
      "evidence": { "id": "kk5f8mer9s6expvs", "kind": "inline_xbrl_element",
        "document_id": "doc_0pv66wkz3r8tq1n5d7c2y4hx6m", "element_id": "ix.1.51" } }
  ] } }"#;

/// Example D: a PDF balance sheet with an absent key.
const FINANCIAL_STATEMENT_ABSENT_LINE: &str = r#"{ "data": {
  "id": "fin_1wyzs612stap7h8rxj62kdtn2v", "object": "financial_statement",
  "lifecycle": { "status": "active" },
  "company_id": "co_014d2pf2dbsqqg28t5cy4tqkff",
  "kind": "balance_sheet", "reporting_scope": "company",
  "fiscal_year": 2025, "fiscal_period": "FY",
  "as_of": "2025-12-31", "currency": "EUR",
  "comparative_period": { "as_of": "2024-12-31" },
  "sources": [
    { "document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff", "source": { "system": "prh" },
      "format": "pdf", "filed_on": "2026-04-17", "language": "fi",
      "licence": "CC-BY-4.0", "attribution": "Lähde: Patentti- ja rekisterihallitus" } ],
  "line_items": [
    { "key": "total_assets", "name": "Total assets", "line_type": "total", "state": "reported",
      "local_name": "Vastaavaa yhteensä", "local_name_language": "fi", "local_name_source": "filing",
      "value": "18420000", "accuracy": { "basis": "inferred", "decimals": -3 },
      "fact_id": "fact_7zy1s5y3m1pkh3pf455cwnerfb",
      "evidence": { "id": "cgbpwr8qtn70y9ht", "kind": "pdf_page_region",
        "document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff",
        "region": { "page": 5, "x": 0.6182, "y": 0.7421, "w": 0.0831, "h": 0.0119 },
        "image": { "status": "available" } },
      "comparative": { "value": "17902000", "accuracy": { "basis": "inferred", "decimals": -3 },
        "fact_id": "fact_6x99jbjryc2sx14e81b9fq17s4",
        "evidence": { "id": "bkkwpx6rahcfzx6v", "kind": "pdf_page_region",
          "document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff",
          "region": { "page": 5, "x": 0.763, "y": 0.7421, "w": 0.0831, "h": 0.0119 },
          "image": { "status": "available" } } } },
    { "key": "total_liabilities", "name": "Total liabilities", "line_type": "total", "state": "reported",
      "local_name": "Vieras pääoma yhteensä", "local_name_language": "fi", "local_name_source": "filing",
      "value": "11935000", "accuracy": { "basis": "inferred", "decimals": -3 },
      "fact_id": "fact_6b8jdkpr2qe4d10686dhsw2396",
      "evidence": { "id": "n8cw3aq54hdmjamt", "kind": "pdf_page_region",
        "document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff",
        "region": { "page": 6, "x": 0.6182, "y": 0.6034, "w": 0.0831, "h": 0.0119 },
        "image": { "status": "available" } },
      "comparative": { "value": "11071000", "accuracy": { "basis": "inferred", "decimals": -3 },
        "fact_id": "fact_7bd5tfyy3vghn67wn68s9mfbfx",
        "evidence": { "id": "cypyw6pc5m2d0jfb", "kind": "pdf_page_region",
          "document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff",
          "region": { "page": 6, "x": 0.763, "y": 0.6034, "w": 0.0831, "h": 0.0119 },
          "image": { "status": "available" } } } },
    { "key": "total_equity", "name": "Total equity", "line_type": "total", "state": "reported",
      "local_name": "Oma pääoma yhteensä", "local_name_language": "fi", "local_name_source": "filing",
      "value": "6485000", "accuracy": { "basis": "inferred", "decimals": -3 },
      "fact_id": "fact_1dcjpkchrcb8js187tmdvbdgkr",
      "evidence": { "id": "6gz7jxcdzfe5qgsh", "kind": "pdf_page_region",
        "document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff",
        "region": { "page": 6, "x": 0.6182, "y": 0.2215, "w": 0.0831, "h": 0.0119 },
        "image": { "status": "available" } },
      "comparative": { "value": "6831000", "accuracy": { "basis": "inferred", "decimals": -3 },
        "fact_id": "fact_3m28ex9q265kdksgnbyrew31t6",
        "evidence": { "id": "zjt4xmwftbxe618h", "kind": "pdf_page_region",
          "document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff",
          "region": { "page": 6, "x": 0.763, "y": 0.2215, "w": 0.0831, "h": 0.0119 },
          "image": { "status": "available" } } } }
  ],
  "absent_line_items": [
    { "key": "cash_and_cash_equivalents", "name": "Cash and cash equivalents", "reason": "not_found" }
  ] } }"#;

const PDF_FACT_ID: &str = "fact_03f6j9n2r5v8y1b4e7h0m3q6t9";
const INLINE_FACT_ID: &str = "fact_6wx6s1b6fmmvccfrjjswsqmrje";
const XBRL_FACT_ID: &str = "fact_2at7868f3dqdg09x96pt91a22h";
const REGISTER_FACT_ID: &str = "fact_299cfwhxq4yma384b8spdnb293";

// Synthetic financial facts, Examples E to H: a PDF entry (E), two Inline XBRL entries
// of one value (F), an XBRL-XML entry (G) and a register JSON entry (H).
const FINANCIAL_FACT: &str = r#"{ "data": {
  "id": "fact_03f6j9n2r5v8y1b4e7h0m3q6t9", "object": "fact", "lifecycle": "active",
  "assertion": {
    "family": "financial",
    "field": "financials.operating_profit", "field_version": "v1",
    "subject_id": "co_014d2pf2dbsqqg28t5cy4tqkff", "assertion_kind": "normalized",
    "valid_time": { "kind": "interval", "from": "2025-01-01", "to": "2025-12-31" },
    "asserted_at": "2026-04-18T06:02:41Z", "status": "current",
    "statements": [
      { "financial_id": "fin_1c4f7j0n3r6v9z2b5e8h1m4q7t", "column": "own_period" } ],
    "evidence": [
      { "id": "q89sbh5mbvv1c0dy", "role": "primary", "kind": "pdf_page_region",
        "source": { "system": "prh" },
        "observed_at": "2026-04-18T06:01:12Z", "linked_at": "2026-04-18T06:02:41Z",
        "document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff",
        "content_sha256": "7d860e0693ddd6ba617a8ddee809bd80804097fcf797ff3856f3a9ced23caace",
        "licence": "CC-BY-4.0", "attribution": "Lähde: Patentti- ja rekisterihallitus",
        "display_value": "(346)", "scale": 3, "negated": false,
        "amount": "-346000", "decimals": -3, "unit_text": "1 000 EUR",
        "local_name": "Liikevoitto (-tappio)", "local_name_language": "fi", "local_name_source": "filing",
        "section_heading": "Tuloslaskelma", "period_heading": "1.1.–31.12.2025",
        "text_source": "text_layer", "page_count": 12,
        "regions": [
          { "role": "value",           "page": 4, "x": 0.6182, "y": 0.4127, "w": 0.0831, "h": 0.0119 },
          { "role": "row_label",       "page": 4, "x": 0.121,  "y": 0.4127, "w": 0.235,  "h": 0.0119 },
          { "role": "period_heading",  "page": 4, "x": 0.605,  "y": 0.148,  "w": 0.0963, "h": 0.0125 },
          { "role": "unit_header",     "page": 4, "x": 0.74,   "y": 0.115,  "w": 0.139,  "h": 0.011 },
          { "role": "section_heading", "page": 4, "x": 0.121,  "y": 0.089,  "w": 0.22,   "h": 0.019 } ],
        "pages": [
          { "page": 4, "width": 595.276, "height": 841.89, "unit": "pt", "rotation": 0, "reading_rotation": 0 } ],
        "image": {
          "status": "available", "media_type": "image/png",
          "width": 1588, "height": 1580, "footer_height": 32, "dpr": 2, "max_dpr": 3,
          "window": { "page": 4, "x": 0, "y": 0.073909, "w": 1, "h": 0.689225 },
          "highlights": [
            { "role": "value",           "x": 0.6182, "y": 0.4816, "w": 0.0831, "h": 0.0169 },
            { "role": "row_label",       "x": 0.121,  "y": 0.4816, "w": 0.235,  "h": 0.0169 },
            { "role": "period_heading",  "x": 0.605,  "y": 0.1053, "w": 0.0963, "h": 0.0178 },
            { "role": "unit_header",     "x": 0.74,   "y": 0.0584, "w": 0.139,  "h": 0.0156 },
            { "role": "section_heading", "x": 0.121,  "y": 0.0215, "w": 0.22,   "h": 0.027 } ] } } ],
    "value": { "amount": "-346000", "currency": "EUR",
      "accuracy": { "basis": "inferred", "decimals": -3 }, "reporting_scope": "company" } } } }"#;

const FINANCIAL_FACT_INLINE_XBRL: &str = r#"{ "data": {
  "id": "fact_6wx6s1b6fmmvccfrjjswsqmrje", "object": "fact", "lifecycle": "active",
  "assertion": {
    "family": "financial",
    "field": "financials.revenue", "field_version": "v1",
    "subject_id": "co_10pechkha89wtnxz363ay7qft3", "assertion_kind": "normalized",
    "valid_time": { "kind": "interval", "from": "2025-02-14", "to": "2026-04-30" },
    "asserted_at": "2026-11-02T09:14:07Z", "status": "current",
    "statements": [
      { "financial_id": "fin_3k8m2q7x4t9w1z6c5v0b8n3d7h", "column": "own_period" } ],
    "evidence": [
      { "id": "6r09kx2b9995fmdq", "role": "primary", "kind": "inline_xbrl_element",
        "source": { "system": "bolagsverket_arsredovisningar" },
        "observed_at": "2026-11-02T09:13:55Z", "linked_at": "2026-11-02T09:14:07Z",
        "document_id": "doc_0pv66wkz3r8tq1n5d7c2y4hx6m",
        "content_sha256": "d15b97b10e14b8861eaef70a7eb0c7741daef8e83bd8f7e9b117a8a34b6cc1bb",
        "attribution": "Källa: Bolagsverket",
        "display_value": "305 295", "scale": 0, "negated": false,
        "amount": "305295", "decimals": 0,
        "local_name": "revenue", "local_name_source": "key",
        "element_id": "ix.1.40",
        "xpath": "/html/body/div[2]/table[1]/tr[3]/td[2]/ix:nonFraction[1]",
        "hidden": false },
      { "id": "gc85g35cemmqqj0a", "role": "corroborating", "kind": "inline_xbrl_element",
        "source": { "system": "bolagsverket_arsredovisningar" },
        "observed_at": "2026-11-02T09:13:55Z", "linked_at": "2026-11-02T09:14:07Z",
        "document_id": "doc_0pv66wkz3r8tq1n5d7c2y4hx6m",
        "content_sha256": "d15b97b10e14b8861eaef70a7eb0c7741daef8e83bd8f7e9b117a8a34b6cc1bb",
        "attribution": "Källa: Bolagsverket",
        "display_value": "305", "scale": 3, "negated": false,
        "amount": "305000", "decimals": -3,
        "local_name": "revenue", "local_name_source": "key",
        "element_id": "ix.1.22",
        "xpath": "/html/body/div[1]/table[2]/tr[2]/td[2]/ix:nonFraction[1]",
        "hidden": false } ],
    "value": { "amount": "305295", "currency": "SEK",
      "accuracy": { "basis": "stated", "decimals": 0 }, "reporting_scope": "company" } } } }"#;

const FINANCIAL_FACT_XBRL: &str = r#"{ "data": {
  "id": "fact_2at7868f3dqdg09x96pt91a22h", "object": "fact", "lifecycle": "active",
  "assertion": {
    "family": "financial",
    "field": "financials.revenue", "field_version": "v1",
    "subject_id": "co_6jtjqqd7rt3ztv91eq3wv8hn78", "assertion_kind": "normalized",
    "valid_time": { "kind": "interval", "from": "2025-01-01", "to": "2025-12-31" },
    "asserted_at": "2026-07-03T11:20:09Z", "status": "current",
    "statements": [
      { "financial_id": "fin_0gsx1z1c2xnxn64210dea51s8e", "column": "own_period" } ],
    "evidence": [
      { "id": "4ak87br7aphyg0m8", "role": "primary", "kind": "xbrl_xml_element",
        "source": { "system": "infocamere" },
        "observed_at": "2026-07-03T11:19:58Z", "linked_at": "2026-07-03T11:20:09Z",
        "document_id": "doc_41q6xy9phvhv5gk50v8pyxbpqv",
        "content_sha256": "aed708245c635ac7e488f9fcd30b97e06c9ffba300a2f5ab769495b12fd9dd31",
        "display_value": "1250000", "scale": 0, "negated": false,
        "amount": "1250000", "decimals": 0,
        "local_name": "revenue", "local_name_source": "key",
        "xpath": "/xbrli:xbrl/itcc-ci:ValoreProduzioneRicaviVenditePrestazioni[1]",
        "source_line": 212 } ],
    "value": { "amount": "1250000", "currency": "EUR",
      "accuracy": { "basis": "stated", "decimals": 0 }, "reporting_scope": "company" } } } }"#;

const FINANCIAL_FACT_REGISTER_DATA: &str = r#"{ "data": {
  "id": "fact_299cfwhxq4yma384b8spdnb293", "object": "fact", "lifecycle": "active",
  "assertion": {
    "family": "financial",
    "field": "financials.revenue", "field_version": "v1",
    "subject_id": "co_7x09z3s78q4wf20gatpqtda93q", "assertion_kind": "normalized",
    "valid_time": { "kind": "interval", "from": "2025-01-01", "to": "2025-12-31" },
    "asserted_at": "2026-05-12T08:41:30Z", "status": "current",
    "statements": [
      { "financial_id": "fin_00xdv43amynzw5j4d4dexhyte2", "column": "own_period" } ],
    "evidence": [
      { "id": "ypq84rn8g19b75xs", "role": "primary", "kind": "json_pointer",
        "source": { "system": "ajpes" },
        "observed_at": "2026-05-12T08:41:22Z", "linked_at": "2026-05-12T08:41:30Z",
        "document_id": "doc_41meaeegkvzhx5xtjxj6esz72a",
        "content_sha256": "4eb09f3f56be830ecd6b5c4abe944fa3c91b6b1c9d75a2b88a4027f685242dfe",
        "licence": "CC-BY-4.0", "attribution": "Vir: AJPES",
        "display_value": "845210.37", "scale": 0, "negated": false,
        "amount": "845210.37", "decimals": 2,
        "local_name": "revenue", "local_name_source": "key",
        "pointer": "/podatki/porocilo/postavke/T047" } ],
    "value": { "amount": "845210.37", "currency": "EUR",
      "accuracy": { "basis": "stated", "decimals": 2 }, "reporting_scope": "company" } } } }"#;

const FINANCIAL_FACT_CSV_RECORDS: &str = concat!(
    "fact_03f6j9n2r5v8y1b4e7h0m3q6t9,fact,active,,financial,financials.operating_profit,v1,co_014d2pf2dbsqqg28t5cy4tqkff,normalized,interval,2025-01-01,2025-12-31,2026-04-18T06:02:41Z,current,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,-346000,EUR,inferred,-3,company,fin_1c4f7j0n3r6v9z2b5e8h1m4q7t,,,,,,,,,,,,,,,,,,,\n",
    "fact_03f6j9n2r5v8y1b4e7h0m3q6t9,evidence,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,primary,prh,2026-04-18T06:01:12Z,2026-04-18T06:02:41Z,,,,,,,q89sbh5mbvv1c0dy,pdf_page_region,doc_014d2pf2dbsqqg28t5cy4tqkff,(346),3,false,-346000,-3,Liikevoitto (-tappio),filing,Tuloslaskelma,,,,,,,4,available\n",
);

const FINANCIAL_FACT_INLINE_XBRL_CSV_RECORDS: &str = concat!(
    "fact_6wx6s1b6fmmvccfrjjswsqmrje,fact,active,,financial,financials.revenue,v1,co_10pechkha89wtnxz363ay7qft3,normalized,interval,2025-02-14,2026-04-30,2026-11-02T09:14:07Z,current,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,305295,SEK,stated,0,company,fin_3k8m2q7x4t9w1z6c5v0b8n3d7h,,,,,,,,,,,,,,,,,,,\n",
    "fact_6wx6s1b6fmmvccfrjjswsqmrje,evidence,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,primary,bolagsverket_arsredovisningar,2026-11-02T09:13:55Z,2026-11-02T09:14:07Z,,,,,,,6r09kx2b9995fmdq,inline_xbrl_element,doc_0pv66wkz3r8tq1n5d7c2y4hx6m,305 295,0,false,305295,0,revenue,key,,ix.1.40,/html/body/div[2]/table[1]/tr[3]/td[2]/ix:nonFraction[1],,,,,,\n",
    "fact_6wx6s1b6fmmvccfrjjswsqmrje,evidence,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,corroborating,bolagsverket_arsredovisningar,2026-11-02T09:13:55Z,2026-11-02T09:14:07Z,,,,,,,gc85g35cemmqqj0a,inline_xbrl_element,doc_0pv66wkz3r8tq1n5d7c2y4hx6m,305,3,false,305000,-3,revenue,key,,ix.1.22,/html/body/div[1]/table[2]/tr[2]/td[2]/ix:nonFraction[1],,,,,,\n",
);

const FINANCIAL_FACT_XBRL_CSV_RECORDS: &str = concat!(
    "fact_2at7868f3dqdg09x96pt91a22h,fact,active,,financial,financials.revenue,v1,co_6jtjqqd7rt3ztv91eq3wv8hn78,normalized,interval,2025-01-01,2025-12-31,2026-07-03T11:20:09Z,current,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,1250000,EUR,stated,0,company,fin_0gsx1z1c2xnxn64210dea51s8e,,,,,,,,,,,,,,,,,,,\n",
    "fact_2at7868f3dqdg09x96pt91a22h,evidence,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,primary,infocamere,2026-07-03T11:19:58Z,2026-07-03T11:20:09Z,,,,,,,4ak87br7aphyg0m8,xbrl_xml_element,doc_41q6xy9phvhv5gk50v8pyxbpqv,1250000,0,false,1250000,0,revenue,key,,,/xbrli:xbrl/itcc-ci:ValoreProduzioneRicaviVenditePrestazioni[1],,,,,,\n",
);

const FINANCIAL_FACT_REGISTER_DATA_CSV_RECORDS: &str = concat!(
    "fact_299cfwhxq4yma384b8spdnb293,fact,active,,financial,financials.revenue,v1,co_7x09z3s78q4wf20gatpqtda93q,normalized,interval,2025-01-01,2025-12-31,2026-05-12T08:41:30Z,current,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,845210.37,EUR,stated,2,company,fin_00xdv43amynzw5j4d4dexhyte2,,,,,,,,,,,,,,,,,,,\n",
    "fact_299cfwhxq4yma384b8spdnb293,evidence,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,primary,ajpes,2026-05-12T08:41:22Z,2026-05-12T08:41:30Z,,,,,,,ypq84rn8g19b75xs,json_pointer,doc_41meaeegkvzhx5xtjxj6esz72a,845210.37,0,false,845210.37,2,revenue,key,,,,/podatki/porocilo/postavke/T047,,,,,\n",
);

const FINANCIAL_FACT_TABLE: &str = "ID                   fact_03f6j9n2r5v8y1b4e7h0m3q6t9\n\
lifecycle            active\n\
family               financial\n\
field                financials.operating_profit v1\n\
subject              co_014d2pf2dbsqqg28t5cy4tqkff\n\
assertion kind       normalized\n\
valid time           interval 2025-01-01..2025-12-31\n\
asserted at          2026-04-18T06:02:41Z\n\
status               current\n\
amount               -346000\n\
currency             EUR\n\
accuracy basis       inferred\n\
decimals             -3\n\
reporting scope      company\n\
statement            fin_1c4f7j0n3r6v9z2b5e8h1m4q7t own_period\n\
\n\
evidence             q89sbh5mbvv1c0dy\n\
role                 primary\n\
kind                 pdf_page_region\n\
source               prh\n\
observed at          2026-04-18T06:01:12Z\n\
linked at            2026-04-18T06:02:41Z\n\
document             doc_014d2pf2dbsqqg28t5cy4tqkff\n\
content SHA-256      7d860e0693ddd6ba617a8ddee809bd80804097fcf797ff3856f3a9ced23caace\n\
licence              CC-BY-4.0\n\
attribution          Lähde: Patentti- ja rekisterihallitus\n\
display value        (346)\n\
scale                3\n\
negated              no\n\
amount               -346000\n\
decimals             -3\n\
local name           Liikevoitto (-tappio)\n\
local name language  fi\n\
local name source    filing\n\
section heading      Tuloslaskelma\n\
period heading       1.1.–31.12.2025\n\
unit text            1 000 EUR\n\
text source          text_layer\n\
page count           12\n\
region               value p.4 x 0.6182 y 0.4127 w 0.0831 h 0.0119\n\
region               row_label p.4 x 0.121 y 0.4127 w 0.235 h 0.0119\n\
region               period_heading p.4 x 0.605 y 0.148 w 0.0963 h 0.0125\n\
region               unit_header p.4 x 0.74 y 0.115 w 0.139 h 0.011\n\
region               section_heading p.4 x 0.121 y 0.089 w 0.22 h 0.019\n\
page size            p.4 595.276 x 841.89 pt, rotation 0, reading rotation 0\n\
image                available\n\
image media type     image/png\n\
image size           1588 x 1580 px at dpr 2, footer 32 px\n\
image max dpr        3\n\
image window         p.4 x 0 y 0.073909 w 1 h 0.689225\n\
image highlight      value x 0.6182 y 0.4816 w 0.0831 h 0.0169\n\
image highlight      row_label x 0.121 y 0.4816 w 0.235 h 0.0169\n\
image highlight      period_heading x 0.605 y 0.1053 w 0.0963 h 0.0178\n\
image highlight      unit_header x 0.74 y 0.0584 w 0.139 h 0.0156\n\
image highlight      section_heading x 0.121 y 0.0215 w 0.22 h 0.027\n";

const FINANCIAL_FACT_INLINE_XBRL_TABLE: &str =
    "ID                   fact_6wx6s1b6fmmvccfrjjswsqmrje\n\
lifecycle            active\n\
family               financial\n\
field                financials.revenue v1\n\
subject              co_10pechkha89wtnxz363ay7qft3\n\
assertion kind       normalized\n\
valid time           interval 2025-02-14..2026-04-30\n\
asserted at          2026-11-02T09:14:07Z\n\
status               current\n\
amount               305295\n\
currency             SEK\n\
accuracy basis       stated\n\
decimals             0\n\
reporting scope      company\n\
statement            fin_3k8m2q7x4t9w1z6c5v0b8n3d7h own_period\n\
\n\
evidence             6r09kx2b9995fmdq\n\
role                 primary\n\
kind                 inline_xbrl_element\n\
source               bolagsverket_arsredovisningar\n\
observed at          2026-11-02T09:13:55Z\n\
linked at            2026-11-02T09:14:07Z\n\
document             doc_0pv66wkz3r8tq1n5d7c2y4hx6m\n\
content SHA-256      d15b97b10e14b8861eaef70a7eb0c7741daef8e83bd8f7e9b117a8a34b6cc1bb\n\
licence              n/a\n\
attribution          Källa: Bolagsverket\n\
display value        305 295\n\
scale                0\n\
negated              no\n\
amount               305295\n\
decimals             0\n\
local name           revenue\n\
local name language  n/a\n\
local name source    key\n\
element ID           ix.1.40\n\
XPath                /html/body/div[2]/table[1]/tr[3]/td[2]/ix:nonFraction[1]\n\
hidden               no\n\
\n\
evidence             gc85g35cemmqqj0a\n\
role                 corroborating\n\
kind                 inline_xbrl_element\n\
source               bolagsverket_arsredovisningar\n\
observed at          2026-11-02T09:13:55Z\n\
linked at            2026-11-02T09:14:07Z\n\
document             doc_0pv66wkz3r8tq1n5d7c2y4hx6m\n\
content SHA-256      d15b97b10e14b8861eaef70a7eb0c7741daef8e83bd8f7e9b117a8a34b6cc1bb\n\
licence              n/a\n\
attribution          Källa: Bolagsverket\n\
display value        305\n\
scale                3\n\
negated              no\n\
amount               305000\n\
decimals             -3\n\
local name           revenue\n\
local name language  n/a\n\
local name source    key\n\
element ID           ix.1.22\n\
XPath                /html/body/div[1]/table[2]/tr[2]/td[2]/ix:nonFraction[1]\n\
hidden               no\n";

fn financial_fixture(json: &str) -> Value {
    serde_json::from_str(json).expect("a valid financial contract fixture")
}

/// Check the embedded examples against the reference fixtures when provided.
#[test]
fn financial_fixtures_are_the_shared_contract_fixtures() {
    let Some(directory) = std::env::var_os("CGD_REFERENCE_FIXTURES") else {
        return;
    };
    let directory = PathBuf::from(directory);
    for (name, copy) in [
        ("financial-statement-list", FINANCIAL_STATEMENT_LIST),
        (
            "financial-statement-list-first-year",
            FINANCIAL_STATEMENT_LIST_FIRST_YEAR,
        ),
        ("financial-statement", FINANCIAL_STATEMENT),
        (
            "financial-statement-inline-xbrl",
            FINANCIAL_STATEMENT_INLINE_XBRL,
        ),
        (
            "financial-statement-absent-line",
            FINANCIAL_STATEMENT_ABSENT_LINE,
        ),
        ("financial-fact", FINANCIAL_FACT),
        ("financial-fact-inline-xbrl", FINANCIAL_FACT_INLINE_XBRL),
        ("financial-fact-xbrl", FINANCIAL_FACT_XBRL),
        ("financial-fact-register-data", FINANCIAL_FACT_REGISTER_DATA),
    ] {
        let shared = std::fs::read_to_string(directory.join(format!("{name}.json"))).unwrap();
        assert_eq!(
            financial_fixture(copy),
            serde_json::from_str::<Value>(&shared).unwrap(),
            "{name}"
        );
    }
}

/// `run_cgd` with a run-time argument list.
fn run_cgd_arguments(base_url: &str, arguments: &[&str]) -> Output {
    let (mut command, config_root) = configured_cgd_command(base_url, [], &[]);
    let output = command.args(arguments).output().unwrap();
    let _ = std::fs::remove_dir_all(config_root);
    output
}

fn csv_rows(output: &Output) -> Vec<HashMap<String, String>> {
    let mut csv = csv::Reader::from_reader(output.stdout.as_slice());
    let headers = csv.headers().unwrap().clone();
    csv.records()
        .map(|record| {
            headers
                .iter()
                .zip(record.unwrap().iter())
                .map(|(header, value)| (header.to_owned(), value.to_owned()))
                .collect()
        })
        .collect()
}

/// The statement list of Example A in every format: JSON is the page as
/// served, JSONL one item per line, CSV one row per statement with one entry
/// per source in each multi-value cell, the table one row per statement, and
/// `--quiet` the IDs; the withheld count is one stderr notice in every mode.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_list_follows_the_public_contract_in_every_format() {
    let (base_url, capture, server) = spawn_fixture(
        FINANCIALS_ROUTE,
        StatusCode::OK,
        financial_fixture(FINANCIAL_STATEMENT_LIST),
    )
    .await;
    let run = |format: &'static str| {
        run_cgd(
            &base_url,
            ["--output", format, "financials", "list", COMPANY_ID],
        )
    };
    let json_output = run("json");
    let jsonl_output = run("jsonl");
    let csv_output = run("csv");
    let table_output = run("table");
    let quiet_output = run_cgd(&base_url, ["--quiet", "financials", "list", COMPANY_ID]);
    server.abort();

    for output in [
        &json_output,
        &jsonl_output,
        &csv_output,
        &table_output,
        &quiet_output,
    ] {
        assert_eq!(output.status.code(), Some(0), "{}", stderr(output));
        assert_eq!(notices(output), [WITHHELD_NOTICE]);
    }
    assert_eq!(capture.len(), 5);
    let request = capture.first();
    assert_eq!(
        request.path,
        format!("/v1/companies/{COMPANY_ID}/financials?limit=100")
    );
    assert_eq!(
        request.authorization.as_deref(),
        Some(format!("Bearer {API_KEY}").as_str())
    );

    let served = financial_fixture(FINANCIAL_STATEMENT_LIST);
    assert_eq!(
        serde_json::from_slice::<Value>(&json_output.stdout).unwrap(),
        served
    );
    let lines = String::from_utf8(jsonl_output.stdout).unwrap();
    let rows = lines
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(rows, served["data"].as_array().unwrap().clone());
    assert_eq!(
        String::from_utf8(csv_output.stdout).unwrap(),
        FINANCIAL_LIST_CSV
    );
    assert_eq!(
        String::from_utf8(table_output.stdout).unwrap(),
        FINANCIAL_LIST_TABLE
    );
    assert_eq!(
        String::from_utf8(quiet_output.stdout).unwrap(),
        format!(
            "{INCOME_STATEMENT_ID}\n{BALANCE_SHEET_ID}\n\
             fin_2d5g8k1p4s7w0a3c6f9j2n5r8v\nfin_5tt6vyzbyd0x8wwagjq7q3pcz0\n"
        )
    );
}

const FINANCIAL_LIST_CSV: &str = "financial_id,kind,reporting_scope,fiscal_year,fiscal_period,period_start,period_end,as_of,currency,accounting_standard,comparative_period_start,comparative_period_end,comparative_as_of,source_systems,document_ids,formats,filed_on\n\
fin_1c4f7j0n3r6v9z2b5e8h1m4q7t,income_statement,company,2025,FY,2025-01-01,2025-12-31,,EUR,,2024-01-01,2024-12-31,,prh,doc_014d2pf2dbsqqg28t5cy4tqkff,pdf,2026-04-17\n\
fin_1wyzs612stap7h8rxj62kdtn2v,balance_sheet,company,2025,FY,,,2025-12-31,EUR,,,,2024-12-31,prh,doc_014d2pf2dbsqqg28t5cy4tqkff,pdf,2026-04-17\n\
fin_2d5g8k1p4s7w0a3c6f9j2n5r8v,income_statement,company,2024,FY,2024-01-01,2024-12-31,,EUR,,2023-01-01,2023-12-31,,prh,doc_5rrjy3m28gkfha1m83s529kq4g,pdf,2025-04-22\n\
fin_5tt6vyzbyd0x8wwagjq7q3pcz0,balance_sheet,company,2024,FY,,,2024-12-31,EUR,,,,2023-12-31,prh,doc_5rrjy3m28gkfha1m83s529kq4g,pdf,2025-04-22\n";

const FINANCIAL_LIST_TABLE: &str = "company              co_014d2pf2dbsqqg28t5cy4tqkff\n\
\n\
FINANCIAL ID                   KIND             SCOPE   PERIOD                 CURRENCY COMPARATIVE            SOURCE\n\
fin_1c4f7j0n3r6v9z2b5e8h1m4q7t income_statement company 2025-01-01..2025-12-31 EUR      2024-01-01..2024-12-31 prh 2026-04-17\n\
fin_1wyzs612stap7h8rxj62kdtn2v balance_sheet    company at 2025-12-31          EUR      at 2024-12-31          prh 2026-04-17\n\
fin_2d5g8k1p4s7w0a3c6f9j2n5r8v income_statement company 2024-01-01..2024-12-31 EUR      2023-01-01..2023-12-31 prh 2025-04-22\n\
fin_5tt6vyzbyd0x8wwagjq7q3pcz0 balance_sheet    company at 2024-12-31          EUR      at 2023-12-31          prh 2025-04-22\n";

/// A first year has no comparison column and no withheld statement: no
/// notice, `n/a` in the table, empty comparative cells in CSV. A redirected
/// company prints the ID asked for beside the canonical one, and every
/// source of a statement stands in each multi-value CSV cell and in the
/// table's SOURCE, an undated one with an empty `filed_on` entry.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_list_of_a_first_year_prints_no_comparative_and_no_notice() {
    let mut page = financial_fixture(FINANCIAL_STATEMENT_LIST_FIRST_YEAR);
    page["requested_company_id"] = json!(REDIRECT_COMPANY_ID);
    page["data"][1]["sources"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "document_id": DOCUMENT_ID,
            "source": {"system": "bolagsverket_arsredovisningar"},
            "format": "pdf"
        }));
    let (base_url, capture, server) =
        spawn_fixture(FINANCIALS_ROUTE, StatusCode::OK, page.clone()).await;
    let run = |format: &'static str| {
        run_cgd(
            &base_url,
            [
                "--output",
                format,
                "financials",
                "list",
                REDIRECT_COMPANY_ID,
            ],
        )
    };
    let json_output = run("json");
    let csv_output = run("csv");
    let table_output = run("table");
    server.abort();

    for output in [&json_output, &csv_output, &table_output] {
        assert_eq!(output.status.code(), Some(0), "{}", stderr(output));
        assert!(notices(output).is_empty(), "{}", stderr(output));
    }
    assert_eq!(
        capture.first().path,
        format!("/v1/companies/{REDIRECT_COMPANY_ID}/financials?limit=100")
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&json_output.stdout).unwrap(),
        page
    );
    let rows = csv_rows(&csv_output);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["accounting_standard"], "se_k2");
    assert_eq!(rows[0]["period_start"], "2025-02-14");
    assert_eq!(rows[0]["comparative_period_start"], "");
    assert_eq!(rows[0]["comparative_as_of"], "");
    assert_eq!(rows[0]["formats"], "inline_xbrl");
    assert_eq!(rows[1]["as_of"], "2026-04-30");
    assert_eq!(
        rows[1]["source_systems"],
        "bolagsverket_arsredovisningar|bolagsverket_arsredovisningar"
    );
    assert_eq!(
        rows[1]["document_ids"],
        format!("doc_0pv66wkz3r8tq1n5d7c2y4hx6m|{DOCUMENT_ID}")
    );
    assert_eq!(rows[1]["formats"], "inline_xbrl|pdf");
    assert_eq!(rows[1]["filed_on"], "2026-10-28|");
    assert_eq!(
        String::from_utf8(table_output.stdout).unwrap(),
        format!(
            "company              {DEMO_COMPANY_ID}\n\
             requested ID         {REDIRECT_COMPANY_ID}\n\
             \n\
             FINANCIAL ID                   KIND             SCOPE   PERIOD                 CURRENCY COMPARATIVE            SOURCE\n\
             fin_3k8m2q7x4t9w1z6c5v0b8n3d7h income_statement company 2025-02-14..2026-04-30 SEK      n/a                    bolagsverket_arsredovisningar 2026-10-28\n\
             fin_3k8m2q7x4t9w1z6c5v0b8n3d7j balance_sheet    company at 2026-04-30          SEK      n/a                    bolagsverket_arsredovisningar 2026-10-28, bolagsverket_arsredovisningar n/a\n"
        )
    );
}

/// Each filter goes out under the API's parameter name, after `limit`; a cut
/// page is a stderr notice in every format, naming the maximum at 200; the
/// withheld count stays exact whatever `--limit` cut.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_list_sends_each_filter_under_its_api_name() {
    let mut page = financial_fixture(FINANCIAL_STATEMENT_LIST);
    page["data"] = json!([page["data"][1].clone()]);
    page["has_more"] = json!(true);
    let (base_url, capture, server) = spawn_fixture(FINANCIALS_ROUTE, StatusCode::OK, page).await;
    let filtered = run_cgd(
        &base_url,
        [
            "--output",
            "jsonl",
            "financials",
            "list",
            COMPANY_ID,
            "--kind",
            "balance_sheet",
            "--reporting-scope",
            "company",
            "--fiscal-year-from",
            "2024",
            "--fiscal-year-to",
            "2025",
            "--limit",
            "1",
        ],
    );
    let at_maximum = run_cgd(
        &base_url,
        [
            "--output",
            "table",
            "financials",
            "list",
            COMPANY_ID,
            "--reporting-scope",
            "group",
            "--limit",
            "200",
        ],
    );
    server.abort();

    assert_eq!(filtered.status.code(), Some(0), "{}", stderr(&filtered));
    assert_eq!(
        capture.first().path,
        format!(
            "/v1/companies/{COMPANY_ID}/financials?limit=1&kind=balance_sheet&reporting_scope=company&fiscal_year_from=2024&fiscal_year_to=2025"
        )
    );
    assert_eq!(String::from_utf8_lossy(&filtered.stdout).lines().count(), 1);
    assert_eq!(
        notices(&filtered),
        [
            "notice: more statements exist than were returned with --limit 1; a higher --limit (at most 200) may return more",
            WITHHELD_NOTICE,
        ]
    );
    assert_eq!(at_maximum.status.code(), Some(0), "{}", stderr(&at_maximum));
    assert_eq!(
        capture.0.lock().unwrap()[1].path,
        format!("/v1/companies/{COMPANY_ID}/financials?limit=200&reporting_scope=group")
    );
    assert_eq!(
        notices(&at_maximum),
        [
            "notice: more statements exist than were returned; --limit 200 is the maximum and no further page is served",
            WITHHELD_NOTICE,
        ]
    );
}

/// A malformed ID, scope, limit or year, or a reversed year range, is a
/// usage error, refused before any request; the kind is the API's to refuse.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_list_refuses_malformed_input_before_any_request() {
    let (base_url, capture, server) = spawn_fixture(
        FINANCIALS_ROUTE,
        StatusCode::OK,
        financial_fixture(FINANCIAL_STATEMENT_LIST),
    )
    .await;
    let cases: [(&[&str], &str); 8] = [
        (
            &[INCOME_STATEMENT_ID],
            "error: company IDs must begin with co_",
        ),
        (
            &["co_814d2pf2dbsqqg28t5cy4tqkff"],
            "error: company ID token must encode exactly 128 bits",
        ),
        (
            &[
                COMPANY_ID,
                "--fiscal-year-from",
                "2025",
                "--fiscal-year-to",
                "2024",
            ],
            "error: --fiscal-year-from cannot exceed --fiscal-year-to",
        ),
        (
            &[COMPANY_ID, "--fiscal-year-from", "1799"],
            "--fiscal-year-from",
        ),
        (
            &[COMPANY_ID, "--fiscal-year-to", "3001"],
            "--fiscal-year-to",
        ),
        (&[COMPANY_ID, "--limit", "0"], "--limit"),
        (&[COMPANY_ID, "--limit", "201"], "--limit"),
        (
            &[COMPANY_ID, "--reporting-scope", "consolidated"],
            "--reporting-scope",
        ),
    ];
    for (arguments, message) in cases {
        let mut command = vec!["--output", "json", "financials", "list"];
        command.extend_from_slice(arguments);
        let output = run_cgd_arguments(&base_url, &command);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{arguments:?}: {}",
            stderr(&output)
        );
        assert!(output.stdout.is_empty(), "{arguments:?}");
        assert!(
            stderr(&output).contains(message),
            "{arguments:?}: {}",
            stderr(&output)
        );
    }
    server.abort();
    assert_eq!(capture.len(), 0);
}

/// Example C in every format: JSON and JSONL are the statement as served;
/// CSV is one `line` record per line item with the header repeated; the
/// table is the header, its source with the terms, then one row per line,
/// amounts exactly as served, `n/a` where a line has none and `conflicting`
/// for the conflicting line; `--quiet` is the ID.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_get_follows_the_public_contract_in_every_format() {
    let (base_url, capture, server) = spawn_fixture(
        STATEMENT_ROUTE,
        StatusCode::OK,
        financial_fixture(FINANCIAL_STATEMENT),
    )
    .await;
    let run = |format: &'static str| {
        run_cgd(
            &base_url,
            ["--output", format, "financials", "get", INCOME_STATEMENT_ID],
        )
    };
    let json_output = run("json");
    let jsonl_output = run("jsonl");
    let csv_output = run("csv");
    let table_output = run("table");
    let quiet_output = run_cgd(
        &base_url,
        ["--quiet", "financials", "get", INCOME_STATEMENT_ID],
    );
    server.abort();

    for output in [
        &json_output,
        &jsonl_output,
        &csv_output,
        &table_output,
        &quiet_output,
    ] {
        assert_eq!(output.status.code(), Some(0), "{}", stderr(output));
        assert!(notices(output).is_empty(), "{}", stderr(output));
    }
    assert_eq!(capture.len(), 5);
    assert_eq!(
        capture.first().path,
        format!("/v1/financials/{INCOME_STATEMENT_ID}")
    );
    let served = financial_fixture(FINANCIAL_STATEMENT)["data"].clone();
    assert_eq!(
        serde_json::from_slice::<Value>(&json_output.stdout).unwrap(),
        served
    );
    let jsonl = String::from_utf8(jsonl_output.stdout).unwrap();
    assert_eq!(jsonl.lines().count(), 1);
    assert_eq!(serde_json::from_str::<Value>(&jsonl).unwrap(), served);
    assert_eq!(
        String::from_utf8(csv_output.stdout).unwrap(),
        FINANCIAL_STATEMENT_CSV
    );
    assert_eq!(
        String::from_utf8(table_output.stdout).unwrap(),
        FINANCIAL_STATEMENT_TABLE
    );
    assert_eq!(
        String::from_utf8(quiet_output.stdout).unwrap(),
        format!("{INCOME_STATEMENT_ID}\n")
    );
}

const FINANCIAL_STATEMENT_CSV_HEADER: &str = "financial_id,kind,reporting_scope,fiscal_year,fiscal_period,period_start,period_end,as_of,currency,record,key,name,line_type,state,local_name,local_name_language,local_name_source,value,accuracy_basis,decimals,fact_id,evidence_id,evidence_kind,document_id,page,x,y,w,h,element_id,xpath,pointer,table,row,column,image_status,comparative_value,comparative_fact_id,comparative_evidence_id,conflicting_fact_ids,absent_reason\n";

const FINANCIAL_STATEMENT_CSV: &str = concat!(
    "financial_id,kind,reporting_scope,fiscal_year,fiscal_period,period_start,period_end,as_of,currency,record,key,name,line_type,state,local_name,local_name_language,local_name_source,value,accuracy_basis,decimals,fact_id,evidence_id,evidence_kind,document_id,page,x,y,w,h,element_id,xpath,pointer,table,row,column,image_status,comparative_value,comparative_fact_id,comparative_evidence_id,conflicting_fact_ids,absent_reason\n",
    "fin_1c4f7j0n3r6v9z2b5e8h1m4q7t,income_statement,company,2025,FY,2025-01-01,2025-12-31,,EUR,line,revenue,Revenue,item,reported,Liikevaihto,fi,filing,42100000,inferred,-3,fact_01d4g7k0p3s6w9z2c5f8j1n4r7,h3yqt28atbpw02rw,pdf_page_region,doc_014d2pf2dbsqqg28t5cy4tqkff,4,0.6182,0.3612,0.0831,0.0119,,,,,,,available,39870000,fact_02e5h8m1q4t7x0a3d6g9k2n5r8,0f4aayehzzt72r5s,,\n",
    "fin_1c4f7j0n3r6v9z2b5e8h1m4q7t,income_statement,company,2025,FY,2025-01-01,2025-12-31,,EUR,line,operating_profit,Operating profit,subtotal,reported,Liikevoitto (-tappio),fi,filing,-346000,inferred,-3,fact_03f6j9n2r5v8y1b4e7h0m3q6t9,q89sbh5mbvv1c0dy,pdf_page_region,doc_014d2pf2dbsqqg28t5cy4tqkff,4,0.6182,0.4127,0.0831,0.0119,,,,,,,available,1205000,fact_04g7k0p3s6w9z2c5f8j1n4r7v0,x8a7b58dkcv4ad9e,,\n",
    "fin_1c4f7j0n3r6v9z2b5e8h1m4q7t,income_statement,company,2025,FY,2025-01-01,2025-12-31,,EUR,line,profit_before_tax,Profit before tax,subtotal,comparative_only,Voitto ennen veroja,fi,filing,,,,,,,,,,,,,,,,,,,,1100000,fact_05h8m1q4t7x0a3d6g9k2n5r8w1,w9frc4920qg4s289,,\n",
    "fin_1c4f7j0n3r6v9z2b5e8h1m4q7t,income_statement,company,2025,FY,2025-01-01,2025-12-31,,EUR,line,profit_after_tax,Profit for the period,total,conflicting,profit_after_tax,,key,,,,,,,,,,,,,,,,,,,,,,,,\n",
);

const FINANCIAL_STATEMENT_TABLE: &str = "ID                   fin_1c4f7j0n3r6v9z2b5e8h1m4q7t\n\
lifecycle            active\n\
company              co_014d2pf2dbsqqg28t5cy4tqkff\n\
kind                 income_statement\n\
reporting scope      company\n\
fiscal year          2025\n\
fiscal period        FY\n\
period               2025-01-01..2025-12-31\n\
currency             EUR\n\
accounting standard  n/a\n\
comparative period   2024-01-01..2024-12-31\n\
source               doc_014d2pf2dbsqqg28t5cy4tqkff\n\
source system        prh\n\
format               pdf\n\
filed on             2026-04-17\n\
language             fi\n\
licence              CC-BY-4.0\n\
attribution          Lähde: Patentti- ja rekisterihallitus\n\
\n\
KEY                       NAME                      LOCAL NAME                   VALUE          COMPARATIVE    FACT ID                         EVIDENCE\n\
revenue                   Revenue                   Liikevaihto                  42100000       39870000       fact_01d4g7k0p3s6w9z2c5f8j1n4r7 p.4\n\
operating_profit          Operating profit          Liikevoitto (-tappio)        -346000        1205000        fact_03f6j9n2r5v8y1b4e7h0m3q6t9 p.4\n\
profit_before_tax         Profit before tax         Voitto ennen veroja          n/a            1100000        n/a                             n/a\n\
profit_after_tax          Profit for the period     profit_after_tax             conflicting    n/a            n/a                             n/a\n";

/// Example D: the absent key is an `absent` record that fills `key`, `name`
/// and `absent_reason` alone, and a table section of its own after the
/// lines; an instant statement's period reads `at <date>`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_get_prints_the_absent_keys_after_the_lines() {
    let (base_url, _capture, server) = spawn_fixture(
        STATEMENT_ROUTE,
        StatusCode::OK,
        financial_fixture(FINANCIAL_STATEMENT_ABSENT_LINE),
    )
    .await;
    let csv_output = run_cgd(
        &base_url,
        ["--output", "csv", "financials", "get", BALANCE_SHEET_ID],
    );
    let table_output = run_cgd(
        &base_url,
        ["--output", "table", "financials", "get", BALANCE_SHEET_ID],
    );
    server.abort();

    for output in [&csv_output, &table_output] {
        assert_eq!(output.status.code(), Some(0), "{}", stderr(output));
    }
    let csv = String::from_utf8(csv_output.stdout.clone()).unwrap();
    assert!(csv.starts_with(FINANCIAL_STATEMENT_CSV_HEADER));
    assert!(csv.ends_with(&format!(
        "{BALANCE_SHEET_ID},balance_sheet,company,2025,FY,,,2025-12-31,EUR,absent,cash_and_cash_equivalents,Cash and cash equivalents{}not_found\n",
        ",".repeat(29)
    )));
    // `absent_reason` has a fixed index, whatever column is appended.
    let mut reader = csv::Reader::from_reader(csv_output.stdout.as_slice());
    assert_eq!(&reader.headers().unwrap()[40], "absent_reason");
    let records = reader.records().map(Result::unwrap).collect::<Vec<_>>();
    assert_eq!(&records[3][40], "not_found");
    let rows = csv_rows(&csv_output);
    assert_eq!(
        rows.iter()
            .map(|row| [row["record"].as_str(), row["key"].as_str()])
            .collect::<Vec<_>>(),
        [
            ["line", "total_assets"],
            ["line", "total_liabilities"],
            ["line", "total_equity"],
            ["absent", "cash_and_cash_equivalents"],
        ]
    );
    assert_eq!(rows[1]["page"], "6");
    assert_eq!(rows[1]["y"], "0.6034");
    assert_eq!(rows[1]["comparative_evidence_id"], "cypyw6pc5m2d0jfb");

    let table = String::from_utf8(table_output.stdout).unwrap();
    assert!(
        table.contains("period               at 2025-12-31\n"),
        "{table}"
    );
    assert!(
        table.contains("comparative period   at 2024-12-31\n"),
        "{table}"
    );
    assert!(table.ends_with(
        "total_liabilities         Total liabilities         Vieras pääoma yhteensä       11935000       11071000       fact_6b8jdkpr2qe4d10686dhsw2396 p.6\n\
         total_equity              Total equity              Oma pääoma yhteensä          6485000        6831000        fact_1dcjpkchrcb8js187tmdvbdgkr p.6\n\
         \n\
         ABSENT KEY                NAME                      REASON\n\
         cash_and_cash_equivalents Cash and cash equivalents not_found\n"
    ), "{table}");
}

/// Example B, then the same lines with other locators: an element ID reads
/// `#ix.1.40`, an XPath, a JSON pointer and a table location read as
/// recorded; an exact value prints `exact` in `decimals`; a conflicting line
/// between two documents prints `conflicting` and its fact IDs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_get_prints_each_locator_and_the_conflicting_fact_ids() {
    let mut variant = financial_fixture(FINANCIAL_STATEMENT_INLINE_XBRL);
    variant["data"]["id"] = json!(INCOME_STATEMENT_ID);
    let lines = &mut variant["data"]["line_items"];
    lines[0]["accuracy"] = json!({"basis": "stated", "exact": true});
    lines[1]["evidence"] = json!({
        "id": "pwt55az5gacan8qt", "kind": "xbrl_xml_element",
        "document_id": "doc_0pv66wkz3r8tq1n5d7c2y4hx6m",
        "xpath": "/xbrli:xbrl/se-gen-base:Rorelseresultat[1]"
    });
    lines[2]["evidence"] = json!({
        "id": "xg2ss9qty2kamsc1", "kind": "json_pointer",
        "document_id": "doc_0pv66wkz3r8tq1n5d7c2y4hx6m",
        "table": "income_statement", "row": "12", "column": "2026"
    });
    lines[3] = json!({
        "key": "profit_after_tax", "name": "Profit for the period", "line_type": "total",
        "state": "conflicting",
        "local_name": "profit_after_tax", "local_name_source": "key",
        "conflicting_fact_ids": [
            "fact_50xgvg7x8f51qpjyvfkp7zp3wg", "fact_10zrp03205cpxgn282wgkmvkz1"
        ]
    });
    lines.as_array_mut().unwrap().push(json!({
        "key": "total_assets", "name": "Total assets", "line_type": "total",
        "state": "reported",
        "local_name": "total_assets", "local_name_source": "key",
        "value": "1250000.50", "accuracy": {"basis": "unknown"},
        "fact_id": "fact_01d4g7k0p3s6w9z2c5f8j1n4r7",
        "evidence": {"id": "h3yqt28atbpw02rw", "kind": "json_pointer",
          "document_id": "doc_0pv66wkz3r8tq1n5d7c2y4hx6m",
          "pointer": "/financials/0/total_assets"}
    }));
    let original = financial_fixture(FINANCIAL_STATEMENT_INLINE_XBRL);
    let routes = Router::new().route(
        STATEMENT_ROUTE,
        get(move |Path(financial_id): Path<String>| {
            let body = if financial_id == INLINE_STATEMENT_ID {
                original.clone()
            } else {
                variant.clone()
            };
            async move { Json(body) }
        }),
    );
    let (base_url, server) = spawn(routes).await;
    let example = run_cgd(
        &base_url,
        [
            "--output",
            "table",
            "financials",
            "get",
            INLINE_STATEMENT_ID,
        ],
    );
    let table_output = run_cgd(
        &base_url,
        [
            "--output",
            "table",
            "financials",
            "get",
            INCOME_STATEMENT_ID,
        ],
    );
    let csv_output = run_cgd(
        &base_url,
        ["--output", "csv", "financials", "get", INCOME_STATEMENT_ID],
    );
    server.abort();

    for output in [&example, &table_output, &csv_output] {
        assert_eq!(output.status.code(), Some(0), "{}", stderr(output));
    }
    let example = String::from_utf8(example.stdout).unwrap();
    assert!(
        example.contains("licence              n/a\nattribution          Källa: Bolagsverket\n"),
        "{example}"
    );
    assert!(example.ends_with(
        "revenue                   Revenue                   revenue                      305295         n/a            fact_6wx6s1b6fmmvccfrjjswsqmrje #ix.1.40\n\
         operating_profit          Operating profit          operating_profit             172206         n/a            fact_5ka2755znd0fs9tz0thn87wpmn #ix.1.45\n\
         profit_before_tax         Profit before tax         profit_before_tax            48327          n/a            fact_495dexdcb9r192nfr76pcn0epq #ix.1.49\n\
         profit_after_tax          Profit for the period     profit_after_tax             38372          n/a            fact_7qdd75j6a1pnm6bdz7cz9bbqs2 #ix.1.51\n"
    ), "{example}");
    let table = String::from_utf8(table_output.stdout).unwrap();
    assert!(table.ends_with(
        "KEY                       NAME                      LOCAL NAME                   VALUE          COMPARATIVE    FACT ID                                                          EVIDENCE\n\
         revenue                   Revenue                   revenue                      305295         n/a            fact_6wx6s1b6fmmvccfrjjswsqmrje                                  #ix.1.40\n\
         operating_profit          Operating profit          operating_profit             172206         n/a            fact_5ka2755znd0fs9tz0thn87wpmn                                  /xbrli:xbrl/se-gen-base:Rorelseresultat[1]\n\
         profit_before_tax         Profit before tax         profit_before_tax            48327          n/a            fact_495dexdcb9r192nfr76pcn0epq                                  table income_statement row 12 column 2026\n\
         profit_after_tax          Profit for the period     profit_after_tax             conflicting    n/a            fact_50xgvg7x8f51qpjyvfkp7zp3wg, fact_10zrp03205cpxgn282wgkmvkz1 n/a\n\
         total_assets              Total assets              total_assets                 1250000.50     n/a            fact_01d4g7k0p3s6w9z2c5f8j1n4r7                                  /financials/0/total_assets\n"
    ), "{table}");
    let rows = csv_rows(&csv_output);
    assert_eq!(rows[0]["decimals"], "exact");
    assert_eq!(rows[0]["element_id"], "ix.1.40");
    assert_eq!(rows[0]["image_status"], "");
    assert_eq!(rows[1]["decimals"], "0");
    assert_eq!(rows[1]["evidence_kind"], "xbrl_xml_element");
    assert_eq!(
        rows[1]["xpath"],
        "/xbrli:xbrl/se-gen-base:Rorelseresultat[1]"
    );
    assert_eq!(
        [&rows[2]["table"], &rows[2]["row"], &rows[2]["column"]],
        ["income_statement", "12", "2026"]
    );
    assert_eq!(rows[3]["state"], "conflicting");
    assert_eq!(rows[3]["value"], "");
    assert_eq!(rows[3]["fact_id"], "");
    assert_eq!(
        rows[3]["conflicting_fact_ids"],
        "fact_50xgvg7x8f51qpjyvfkp7zp3wg|fact_10zrp03205cpxgn282wgkmvkz1"
    );
    assert_eq!(rows[4]["value"], "1250000.50");
    assert_eq!(rows[4]["accuracy_basis"], "unknown");
    assert_eq!(rows[4]["decimals"], "");
    assert_eq!(rows[4]["pointer"], "/financials/0/total_assets");
}

/// `data.id` is the ID asked for, and no statement redirects: another
/// statement, here Example B served for Example C's ID, exits 70 with
/// nothing on stdout in every mode, `--quiet` included.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_get_refuses_a_statement_other_than_the_one_asked_for() {
    let (base_url, capture, server) = spawn_fixture(
        STATEMENT_ROUTE,
        StatusCode::OK,
        financial_fixture(FINANCIAL_STATEMENT_INLINE_XBRL),
    )
    .await;
    let outputs = financials_in_every_mode(&base_url, "get", INCOME_STATEMENT_ID);
    server.abort();

    assert_eq!(capture.len(), 5);
    for (mode, output) in outputs {
        let what = format!("{mode}: {}", stderr(&output));
        assert_eq!(output.status.code(), Some(70), "{what}");
        assert!(output.stdout.is_empty(), "{what}");
        assert!(
            stderr(&output).contains(&format!(
                "error: API response does not match the supported public contract: field `data.id` is {INLINE_STATEMENT_ID}, not the requested {INCOME_STATEMENT_ID}"
            )),
            "{what}"
        );
    }
}

/// `requested_company_id` is the company asked for, kept when it redirects:
/// a list for another company, here the synthetic company's list served for
/// the demo company, exits 70 with nothing on stdout and no notice in every
/// mode, `--quiet` included. A redirected company, whose canonical
/// `company_id` differs from the ID asked for, stays readable.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_list_refuses_a_list_for_another_company() {
    let (base_url, capture, server) = spawn_fixture(
        FINANCIALS_ROUTE,
        StatusCode::OK,
        financial_fixture(FINANCIAL_STATEMENT_LIST),
    )
    .await;
    let outputs = financials_in_every_mode(&base_url, "list", DEMO_COMPANY_ID);
    server.abort();

    assert_eq!(capture.len(), 5);
    for (mode, output) in outputs {
        let what = format!("{mode}: {}", stderr(&output));
        assert_eq!(output.status.code(), Some(70), "{what}");
        assert!(output.stdout.is_empty(), "{what}");
        assert!(notices(&output).is_empty(), "{what}");
        assert!(
            stderr(&output).contains(&format!(
                "error: API response does not match the supported public contract: field `requested_company_id` is {COMPANY_ID}, not the requested {DEMO_COMPANY_ID}"
            )),
            "{what}"
        );
    }

    let mut redirected = financial_fixture(FINANCIAL_STATEMENT_LIST);
    redirected["requested_company_id"] = json!(REDIRECT_COMPANY_ID);
    let (base_url, _capture, server) =
        spawn_fixture(FINANCIALS_ROUTE, StatusCode::OK, redirected).await;
    let outputs = financials_in_every_mode(&base_url, "list", REDIRECT_COMPANY_ID);
    server.abort();
    for (mode, output) in outputs {
        assert_eq!(output.status.code(), Some(0), "{mode}: {}", stderr(&output));
        assert!(!output.stdout.is_empty(), "{mode}");
    }
}

/// Values this version does not know are read as served, never refused: a
/// new statement kind, period label, format, line state, line type, wording
/// source, evidence kind, image status, accuracy basis and absence reason,
/// and new members anywhere. JSON keeps them all; the table and CSV print
/// the values, and an evidence kind without a locator this version reads
/// prints the kind. The table has no state column, so it prints a line
/// state it does not know after the exact amount, or after `n/a` for a
/// line without one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_read_open_values_this_version_does_not_know() {
    let mut page = financial_fixture(FINANCIAL_STATEMENT_LIST);
    page["future_page_member"] = json!({"nested": true});
    page["data"][0]["kind"] = json!("cash_flow_statement");
    page["data"][0]["fiscal_period"] = json!("H1");
    page["data"][0]["future_item_member"] = json!(1);
    page["data"][0]["sources"][0]["format"] = json!("xbrl_csv");
    page["data"][0]["sources"][0]["future_source_member"] = json!("kept");
    let mut statement = financial_fixture(FINANCIAL_STATEMENT_ABSENT_LINE);
    statement["data"]["future_statement_member"] = json!([1, 2]);
    statement["data"]["kind"] = json!("statement_of_changes_in_equity");
    let line = &mut statement["data"]["line_items"][0];
    line["state"] = json!("restated");
    line["line_type"] = json!("memo");
    line.as_object_mut().unwrap().remove("local_name_language");
    line["local_name_source"] = json!("taxonomy");
    line["accuracy"]["basis"] = json!("modelled");
    line["future_line_member"] = json!("kept");
    line["evidence"] = json!({
        "id": "cgbpwr8qtn70y9ht", "kind": "xbrl_json_fact",
        "document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff",
        "fact_ref": "f-42", "image": {"status": "expired"}
    });
    let line = &mut statement["data"]["line_items"][2];
    line["state"] = json!("provisional");
    for member in ["value", "accuracy", "fact_id", "evidence"] {
        line.as_object_mut().unwrap().remove(member);
    }
    statement["data"]["absent_line_items"][0]["reason"] = json!("not_applicable");
    let list_body = page.clone();
    let statement_body = statement.clone();
    let routes = Router::new()
        .route(
            FINANCIALS_ROUTE,
            get(move || {
                let body = list_body.clone();
                async move { Json(body) }
            }),
        )
        .route(
            STATEMENT_ROUTE,
            get(move || {
                let body = statement_body.clone();
                async move { Json(body) }
            }),
        );
    let (base_url, server) = spawn(routes).await;
    let mut outputs = Vec::new();
    for format in ["json", "jsonl", "csv", "table"] {
        outputs.push(run_cgd(
            &base_url,
            ["--output", format, "financials", "list", COMPANY_ID],
        ));
        outputs.push(run_cgd(
            &base_url,
            ["--output", format, "financials", "get", BALANCE_SHEET_ID],
        ));
    }
    server.abort();

    for output in &outputs {
        assert_eq!(output.status.code(), Some(0), "{}", stderr(output));
    }
    assert_eq!(
        serde_json::from_slice::<Value>(&outputs[0].stdout).unwrap(),
        page
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&outputs[1].stdout).unwrap(),
        statement["data"]
    );
    let list_csv = csv_rows(&outputs[4]);
    assert_eq!(list_csv[0]["kind"], "cash_flow_statement");
    assert_eq!(list_csv[0]["fiscal_period"], "H1");
    assert_eq!(list_csv[0]["formats"], "xbrl_csv");
    let statement_csv = csv_rows(&outputs[5]);
    assert_eq!(statement_csv[0]["kind"], "statement_of_changes_in_equity");
    assert_eq!(statement_csv[0]["state"], "restated");
    assert_eq!(statement_csv[0]["line_type"], "memo");
    assert_eq!(statement_csv[0]["local_name_source"], "taxonomy");
    assert_eq!(statement_csv[0]["accuracy_basis"], "modelled");
    assert_eq!(statement_csv[0]["evidence_kind"], "xbrl_json_fact");
    assert_eq!(statement_csv[0]["image_status"], "expired");
    assert_eq!(statement_csv[0]["page"], "");
    assert_eq!(statement_csv[2]["state"], "provisional");
    assert_eq!(statement_csv[2]["value"], "");
    assert_eq!(statement_csv[3]["absent_reason"], "not_applicable");
    let list_table = String::from_utf8(outputs[6].stdout.clone()).unwrap();
    assert!(
        list_table.contains(&format!(
            "{INCOME_STATEMENT_ID} cash_flow_statement company 2025-01-01..2025-12-31"
        )),
        "{list_table}"
    );
    let statement_table = String::from_utf8(outputs[7].stdout.clone()).unwrap();
    assert!(statement_table.contains("kind                 statement_of_changes_in_equity\n"));
    assert!(statement_table.contains(
        "total_assets              Total assets              Vastaavaa yhteensä           18420000 (restated) 17902000       fact_7zy1s5y3m1pkh3pf455cwnerfb xbrl_json_fact\n"
    ), "{statement_table}");
    assert!(statement_table.contains(
        "total_equity              Total equity              Oma pääoma yhteensä          n/a (provisional)   6831000        n/a                             n/a\n"
    ), "{statement_table}");
    assert!(
        statement_table
            .ends_with("cash_and_cash_equivalents Cash and cash equivalents not_applicable\n"),
        "{statement_table}"
    );
}

/// Both commands answer each problem with the documented exit and nothing on
/// stdout: 400 exits 2, 403 exits 4, 404 exits 5, 451 names
/// `source_rights_restricted` and exits 4, and both 429 codes
/// exit 7: `rate_limited` is retried once, `quota_exceeded`, which is not
/// retryable, never is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_problems_map_to_the_documented_exits() {
    struct Case {
        status: StatusCode,
        code: &'static str,
        title: &'static str,
        detail: &'static str,
        retryable: bool,
        retry_after: &'static str,
        exit: i32,
        requests: usize,
        message: &'static str,
    }
    let cases = [
        Case {
            status: StatusCode::BAD_REQUEST,
            code: "invalid_request",
            title: "Invalid request",
            detail: "query parameters are not valid for this operation: kind",
            retryable: false,
            retry_after: "0",
            exit: 2,
            requests: 1,
            message: "error: Invalid request: query parameters are not valid for this operation: kind\n",
        },
        Case {
            status: StatusCode::FORBIDDEN,
            code: "permission_denied",
            title: "Permission denied",
            detail: "This credential lacks the scope the request needs.",
            retryable: false,
            retry_after: "0",
            exit: 4,
            requests: 1,
            message: "error: Permission denied: This credential lacks the scope the request needs.\n",
        },
        Case {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            title: "Resource not found",
            detail: "The requested resource was not found or is not visible.",
            retryable: false,
            retry_after: "0",
            exit: 5,
            requests: 1,
            message: "error: Resource not found: The requested resource was not found or is not visible.\n",
        },
        Case {
            status: StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS,
            code: "source_rights_restricted",
            title: "Source rights restricted",
            detail: "No source of the matching statements is cleared for financial values.",
            retryable: false,
            retry_after: "0",
            exit: 4,
            requests: 1,
            message: "error: source_rights_restricted: No source of the matching statements is cleared for financial values.\n",
        },
        Case {
            status: StatusCode::TOO_MANY_REQUESTS,
            code: "rate_limited",
            title: "Request rate limited",
            detail: "The request cannot be admitted right now.",
            retryable: true,
            retry_after: "0",
            exit: 7,
            requests: 2,
            message: "error: Request rate limited: The request cannot be admitted right now.\n",
        },
        Case {
            status: StatusCode::TOO_MANY_REQUESTS,
            code: "quota_exceeded",
            title: "Quota exceeded",
            detail: "The organization's budget for the rolling 24 hours is used up.",
            retryable: false,
            retry_after: "1",
            exit: 7,
            requests: 1,
            message: "error: Quota exceeded: The organization's budget for the rolling 24 hours is used up.\n",
        },
    ];
    for case in cases {
        let mut body = problem(case.status, case.code, case.title, case.detail);
        body["retryable"] = json!(case.retryable);
        for (route, arguments) in [
            (
                FINANCIALS_ROUTE,
                ["--output", "table", "financials", "list", COMPANY_ID],
            ),
            (
                STATEMENT_ROUTE,
                ["--output", "json", "financials", "get", INCOME_STATEMENT_ID],
            ),
        ] {
            let capture = Capture::default();
            let recorder = capture.clone();
            let (status, response_body, retry_after) =
                (case.status, body.clone(), case.retry_after);
            let handler = move |uri: Uri, headers: HeaderMap| {
                recorder.record("GET", uri.to_string(), &headers, Vec::new());
                let mut response_headers = HeaderMap::new();
                response_headers.insert("x-request-id", REQUEST_ID.parse().unwrap());
                response_headers.insert("retry-after", retry_after.parse().unwrap());
                let body = response_body.clone();
                async move { (status, response_headers, Json(body)) }
            };
            let (base_url, server) = spawn(Router::new().route(route, get(handler))).await;
            let output = run_cgd(&base_url, arguments);
            server.abort();

            let what = format!("{} {}: {}", case.code, arguments[3], stderr(&output));
            assert_eq!(output.status.code(), Some(case.exit), "{what}");
            assert!(output.stdout.is_empty(), "{what}");
            assert!(stderr(&output).contains(case.message), "{what}");
            assert!(
                stderr(&output).contains(&format!("request: {REQUEST_ID}")),
                "{what}"
            );
            assert!(!stderr(&output).contains("private-secret"), "{what}");
            assert_eq!(capture.len(), case.requests, "{what}");
        }
    }
}

/// A malformed or wrong-kind ID is a usage error, refused before any request.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_get_refuses_a_malformed_id_before_any_request() {
    let (base_url, capture, server) = spawn_fixture(
        STATEMENT_ROUTE,
        StatusCode::OK,
        financial_fixture(FINANCIAL_STATEMENT),
    )
    .await;
    for financial_id in [
        "fin_not-a-statement",
        COMPANY_ID,
        "fin_814d2pf2dbsqqg28t5cy4tqkff",
        "fin_1C4F7J0N3R6V9Z2B5E8H1M4Q7T",
    ] {
        let output = run_cgd(
            &base_url,
            ["--output", "json", "financials", "get", financial_id],
        );
        assert_eq!(
            output.status.code(),
            Some(2),
            "{financial_id}: {}",
            stderr(&output)
        );
        assert!(output.stdout.is_empty());
        assert!(
            stderr(&output).contains("error: financial statement ID"),
            "{}",
            stderr(&output)
        );
    }
    server.abort();
    assert_eq!(capture.len(), 0);
}

/// Filed wording and a source's terms with terminal controls: the tables
/// escape them as names are escaped; JSON, and CSV through a pipe, keep them
/// as served.
fn control_wording_statement() -> Value {
    let mut statement = financial_fixture(FINANCIAL_STATEMENT);
    statement["data"]["line_items"][0]["local_name"] = json!(CONTROL_NAME);
    statement["data"]["sources"][0]["attribution"] = json!(CONTROL_NAME);
    statement
}

fn control_source_list() -> Value {
    let mut page = financial_fixture(FINANCIAL_STATEMENT_LIST);
    page["data"][0]["sources"][0]["source"]["system"] = json!(CONTROL_NAME);
    page
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_escape_terminal_controls_in_filed_wording() {
    let (statement_url, _capture, statement_server) =
        spawn_fixture(STATEMENT_ROUTE, StatusCode::OK, control_wording_statement()).await;
    let (list_url, _list_capture, list_server) =
        spawn_fixture(FINANCIALS_ROUTE, StatusCode::OK, control_source_list()).await;
    let statement = |format: &'static str| {
        run_cgd(
            &statement_url,
            ["--output", format, "financials", "get", INCOME_STATEMENT_ID],
        )
    };
    let list = |format: &'static str| {
        run_cgd(
            &list_url,
            ["--output", format, "financials", "list", COMPANY_ID],
        )
    };
    let outputs = [
        (
            statement("table"),
            statement("json"),
            statement("csv"),
            2,
            &["/line_items/0/local_name", "/sources/0/attribution"][..],
        ),
        (
            list("table"),
            list("json"),
            list("csv"),
            1,
            &["/data/0/sources/0/source/system"][..],
        ),
    ];
    statement_server.abort();
    list_server.abort();

    for (table, json_output, csv_output, in_table, pointers) in outputs {
        let table = String::from_utf8(table.stdout).unwrap();
        assert!(
            table.chars().all(|c| !c.is_control() || c == '\n'),
            "human table contains terminal controls: {table:?}"
        );
        assert_eq!(
            table.matches(ESCAPED_CONTROL_NAME).count(),
            in_table,
            "{table}"
        );
        let value: Value = serde_json::from_slice(&json_output.stdout).unwrap();
        for pointer in pointers {
            assert_eq!(value.pointer(pointer).unwrap(), CONTROL_NAME, "{pointer}");
        }
        assert_eq!(
            csv_output
                .stdout
                .windows(CONTROL_NAME.len())
                .filter(|window| *window == CONTROL_NAME.as_bytes())
                .count(),
            1,
            "CSV through a pipe lost the bytes as served"
        );
    }
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_csv_escapes_terminal_controls_on_a_tty() {
    if Command::new("script").arg("--version").output().is_err() {
        return;
    }
    let (statement_url, _capture, statement_server) =
        spawn_fixture(STATEMENT_ROUTE, StatusCode::OK, control_wording_statement()).await;
    let (list_url, _list_capture, list_server) =
        spawn_fixture(FINANCIALS_ROUTE, StatusCode::OK, control_source_list()).await;
    let outputs = [
        run_cgd_in_pty(
            &statement_url,
            ["--output", "csv", "financials", "get", INCOME_STATEMENT_ID],
        ),
        run_cgd_in_pty(
            &list_url,
            ["--output", "csv", "financials", "list", COMPANY_ID],
        ),
    ];
    statement_server.abort();
    list_server.abort();

    for output in outputs {
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        // The terminal turns each line feed into a carriage return and a line feed.
        let terminal = String::from_utf8(output.stdout).unwrap();
        assert!(
            terminal
                .chars()
                .all(|c| !c.is_control() || matches!(c, '\r' | '\n')),
            "control characters reached the terminal: {terminal:?}"
        );
        assert_eq!(
            terminal.matches(ESCAPED_CONTROL_NAME).count(),
            1,
            "{terminal:?}"
        );
    }
}

/// Both financial commands in each of the five modes, labelled.
fn financials_in_every_mode(
    base_url: &str,
    command: &'static str,
    id: &str,
) -> Vec<(&'static str, Output)> {
    let mut outputs = ["json", "jsonl", "csv", "table"]
        .map(|format| {
            (
                format,
                run_cgd(base_url, ["--output", format, "financials", command, id]),
            )
        })
        .to_vec();
    outputs.push((
        "quiet",
        run_cgd(base_url, ["--quiet", "financials", command, id]),
    ));
    outputs
}

/// Removes the member a JSON pointer names from its object.
fn remove_member(value: &mut Value, pointer: &str) {
    let (parent, member) = pointer.rsplit_once('/').unwrap();
    let removed = value
        .pointer_mut(parent)
        .and_then(Value::as_object_mut)
        .and_then(|object| object.remove(member));
    assert!(removed.is_some(), "{pointer} is not in the fixture");
}

/// The list item's and the statement's `sources` and the statement's
/// `line_items` are required and hold at least one item: a response that
/// omits or empties one exits 70 and names the field, with nothing on
/// stdout, in every mode. An empty `data` page and an omitted
/// `absent_line_items` stay valid.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_refuse_a_missing_or_empty_required_array() {
    let cases = [
        (
            FINANCIALS_ROUTE,
            "list",
            COMPANY_ID,
            FINANCIAL_STATEMENT_LIST,
            "/data/0",
            "sources",
        ),
        (
            STATEMENT_ROUTE,
            "get",
            INCOME_STATEMENT_ID,
            FINANCIAL_STATEMENT,
            "/data",
            "sources",
        ),
        (
            STATEMENT_ROUTE,
            "get",
            INCOME_STATEMENT_ID,
            FINANCIAL_STATEMENT,
            "/data",
            "line_items",
        ),
    ];
    for (route, command, id, fixture, parent, field) in cases {
        for (shape, message) in [
            ("missing", format!("missing field `{field}`")),
            ("empty", format!("empty field `{field}`")),
        ] {
            let mut body = financial_fixture(fixture);
            if shape == "missing" {
                remove_member(&mut body, &format!("{parent}/{field}"));
            } else {
                body.pointer_mut(parent).unwrap()[field] = json!([]);
            }
            let (base_url, capture, server) = spawn_fixture(route, StatusCode::OK, body).await;
            let outputs = financials_in_every_mode(&base_url, command, id);
            server.abort();

            assert_eq!(capture.len(), 5);
            for (mode, output) in outputs {
                let what = format!("{shape} {field}, {command} {mode}: {}", stderr(&output));
                assert_eq!(output.status.code(), Some(70), "{what}");
                assert!(output.stdout.is_empty(), "{what}");
                assert!(stderr(&output).contains(&message), "{what}");
            }
        }
    }

    let mut empty_page = financial_fixture(FINANCIAL_STATEMENT_LIST);
    empty_page["data"] = json!([]);
    let (list_url, _list_capture, list_server) =
        spawn_fixture(FINANCIALS_ROUTE, StatusCode::OK, empty_page.clone()).await;
    let (statement_url, _capture, statement_server) = spawn_fixture(
        STATEMENT_ROUTE,
        StatusCode::OK,
        financial_fixture(FINANCIAL_STATEMENT),
    )
    .await;
    let mut outputs = financials_in_every_mode(&list_url, "list", COMPANY_ID);
    outputs.extend(financials_in_every_mode(
        &statement_url,
        "get",
        INCOME_STATEMENT_ID,
    ));
    list_server.abort();
    statement_server.abort();
    for (mode, output) in &outputs {
        assert_eq!(output.status.code(), Some(0), "{mode}: {}", stderr(output));
    }
    assert_eq!(
        serde_json::from_slice::<Value>(&outputs[0].1.stdout).unwrap(),
        empty_page
    );
}

/// A known kind, period label, line state or evidence kind requires its
/// members: without one, a response exits 70 naming the member's path, with
/// nothing on stdout, in every mode. Each control makes the same deletion
/// under a kind, label, state or evidence kind this version does not know,
/// and reads as served. A period member has no such control: its shape is
/// the same for every kind
/// (`financials_refuse_a_partial_or_mixed_period_whatever_the_kind`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_refuse_a_known_kind_or_state_without_its_members() {
    let statement = (
        STATEMENT_ROUTE,
        "get",
        INCOME_STATEMENT_ID,
        FINANCIAL_STATEMENT,
    );
    let balance_sheet = (
        STATEMENT_ROUTE,
        "get",
        BALANCE_SHEET_ID,
        FINANCIAL_STATEMENT_ABSENT_LINE,
    );
    let list = (
        FINANCIALS_ROUTE,
        "list",
        COMPANY_ID,
        FINANCIAL_STATEMENT_LIST,
    );
    let reported = Some(("/data/line_items/0/state", "restated"));
    let cases = [
        (statement, "/data/line_items/0/value", reported),
        (statement, "/data/line_items/0/accuracy", reported),
        (statement, "/data/line_items/0/fact_id", reported),
        (statement, "/data/line_items/0/evidence", reported),
        (
            statement,
            "/data/line_items/2/comparative",
            Some(("/data/line_items/2/state", "restated")),
        ),
        (
            statement,
            "/data/line_items/0/evidence/region",
            Some(("/data/line_items/0/evidence/kind", "pdf_page_box")),
        ),
        (
            statement,
            "/data/line_items/0/evidence/image",
            Some(("/data/line_items/0/evidence/kind", "pdf_page_box")),
        ),
        (
            statement,
            "/data/line_items/1/comparative/evidence/region",
            Some((
                "/data/line_items/1/comparative/evidence/kind",
                "pdf_page_box",
            )),
        ),
        (
            statement,
            "/data/fiscal_year",
            Some(("/data/fiscal_period", "H1")),
        ),
        (statement, "/data/period_start", None),
        (statement, "/data/period_end", None),
        (statement, "/data/comparative_period/period_end", None),
        (statement, "/data/comparative_period", None),
        (balance_sheet, "/data/as_of", None),
        (balance_sheet, "/data/comparative_period/as_of", None),
        (
            list,
            "/data/0/fiscal_year",
            Some(("/data/0/fiscal_period", "H1")),
        ),
        (list, "/data/0/period_end", None),
        (list, "/data/1/as_of", None),
        (list, "/data/2/comparative_period/period_start", None),
    ];
    for ((route, command, id, fixture), pointer, control) in cases {
        // `/data/line_items/0/fact_id` is named `data.line_items[0].fact_id`.
        let path =
            pointer
                .trim_start_matches('/')
                .split('/')
                .fold(String::new(), |path, segment| {
                    if segment.parse::<usize>().is_ok() {
                        format!("{path}[{segment}]")
                    } else if path.is_empty() {
                        segment.to_owned()
                    } else {
                        format!("{path}.{segment}")
                    }
                });
        let mut body = financial_fixture(fixture);
        remove_member(&mut body, pointer);
        let (base_url, capture, server) = spawn_fixture(route, StatusCode::OK, body.clone()).await;
        let outputs = financials_in_every_mode(&base_url, command, id);
        server.abort();
        assert_eq!(capture.len(), 5, "{pointer}");
        for (mode, output) in outputs {
            let what = format!("{pointer}, {command} {mode}: {}", stderr(&output));
            assert_eq!(output.status.code(), Some(70), "{what}");
            assert!(output.stdout.is_empty(), "{what}");
            assert!(
                stderr(&output).contains(&format!(
                    "error: API response does not match the supported public contract: missing field `{path}`"
                )),
                "{what}"
            );
        }

        let Some((discriminator, unknown)) = control else {
            continue;
        };
        *body.pointer_mut(discriminator).unwrap() = json!(unknown);
        let (base_url, _capture, server) = spawn_fixture(route, StatusCode::OK, body).await;
        let outputs = financials_in_every_mode(&base_url, command, id);
        server.abort();
        for (mode, output) in outputs {
            let what = format!(
                "{pointer} with {discriminator} {unknown}, {command} {mode}: {}",
                stderr(&output)
            );
            assert_eq!(output.status.code(), Some(0), "{what}");
            assert!(!output.stdout.is_empty(), "{what}");
        }
    }
}

/// A known line state excludes the members its state table marks "no": a
/// `conflicting` line serves no own-period value and no comparative, a
/// `comparative_only` line no own-period value and no conflicting facts, a
/// `reported` line no conflicting facts. A response that serves one exits
/// 70 naming its path, with nothing on stdout, in every mode; the first case
/// is a reported line relabelled `conflicting` with its value kept. Each
/// control serves the same line under a state this version does not know,
/// which reads as served.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_refuse_a_member_its_known_line_state_excludes() {
    let reported = financial_fixture(FINANCIAL_STATEMENT)["data"]["line_items"][0].clone();
    let conflicting_fact_ids = json!([
        "fact_50xgvg7x8f51qpjyvfkp7zp3wg",
        "fact_10zrp03205cpxgn282wgkmvkz1"
    ]);
    let cases = [
        (0, "conflicting", "value"),
        (3, "conflicting", "value"),
        (3, "conflicting", "accuracy"),
        (3, "conflicting", "fact_id"),
        (3, "conflicting", "evidence"),
        (3, "conflicting", "comparative"),
        (2, "comparative_only", "value"),
        (2, "comparative_only", "accuracy"),
        (2, "comparative_only", "fact_id"),
        (2, "comparative_only", "evidence"),
        (2, "comparative_only", "conflicting_fact_ids"),
        (0, "reported", "conflicting_fact_ids"),
    ];
    for (index, state, member) in cases {
        let mut body = financial_fixture(FINANCIAL_STATEMENT);
        let line = &mut body["data"]["line_items"][index];
        line["state"] = json!(state);
        if line.get(member).is_none() {
            line[member] = if member == "conflicting_fact_ids" {
                conflicting_fact_ids.clone()
            } else {
                reported[member].clone()
            };
        }
        let (base_url, capture, server) =
            spawn_fixture(STATEMENT_ROUTE, StatusCode::OK, body.clone()).await;
        let outputs = financials_in_every_mode(&base_url, "get", INCOME_STATEMENT_ID);
        server.abort();
        assert_eq!(capture.len(), 5, "{state} {member}");
        for (mode, output) in outputs {
            let what = format!("{member} on a {state} line, {mode}: {}", stderr(&output));
            assert_eq!(output.status.code(), Some(70), "{what}");
            assert!(output.stdout.is_empty(), "{what}");
            assert!(
                stderr(&output).contains(&format!(
                    "error: API response does not match the supported public contract: unexpected field `data.line_items[{index}].{member}`"
                )),
                "{what}"
            );
        }

        body["data"]["line_items"][index]["state"] = json!("restated");
        let (base_url, _capture, server) =
            spawn_fixture(STATEMENT_ROUTE, StatusCode::OK, body).await;
        let outputs = financials_in_every_mode(&base_url, "get", INCOME_STATEMENT_ID);
        server.abort();
        for (mode, output) in outputs {
            let what = format!("{member} on a restated line, {mode}: {}", stderr(&output));
            assert_eq!(output.status.code(), Some(0), "{what}");
            assert!(!output.stdout.is_empty(), "{what}");
        }
    }
}

/// A `json_pointer` reference carries no locator, its `pointer`, or the
/// complete `table`, `row` and `column`: a table location without one of
/// them, on the own-period value's evidence or on the comparative's, exits
/// 70 naming the missing part, with nothing on stdout, in every mode. Each
/// control serves the same location under an evidence kind this version
/// does not know, and a reference without a locator stays valid.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_refuse_a_partial_table_location() {
    let table_location = json!({
        "id": "xg2ss9qty2kamsc1", "kind": "json_pointer",
        "document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff",
        "table": "income_statement", "row": "12", "column": "2025"
    });
    let cases = [
        (
            "/data/line_items/0/evidence",
            "column",
            "data.line_items[0].evidence.column",
        ),
        (
            "/data/line_items/0/evidence",
            "row",
            "data.line_items[0].evidence.row",
        ),
        (
            "/data/line_items/0/evidence",
            "table",
            "data.line_items[0].evidence.table",
        ),
        (
            "/data/line_items/1/comparative/evidence",
            "column",
            "data.line_items[1].comparative.evidence.column",
        ),
    ];
    for (evidence, part, path) in cases {
        let mut body = financial_fixture(FINANCIAL_STATEMENT);
        *body.pointer_mut(evidence).unwrap() = table_location.clone();
        remove_member(&mut body, &format!("{evidence}/{part}"));
        let (base_url, capture, server) =
            spawn_fixture(STATEMENT_ROUTE, StatusCode::OK, body.clone()).await;
        let outputs = financials_in_every_mode(&base_url, "get", INCOME_STATEMENT_ID);
        server.abort();
        assert_eq!(capture.len(), 5, "{path}");
        for (mode, output) in outputs {
            let what = format!("{path}, {mode}: {}", stderr(&output));
            assert_eq!(output.status.code(), Some(70), "{what}");
            assert!(output.stdout.is_empty(), "{what}");
            assert!(
                stderr(&output).contains(&format!(
                    "error: API response does not match the supported public contract: missing field `{path}`"
                )),
                "{what}"
            );
        }

        *body.pointer_mut(&format!("{evidence}/kind")).unwrap() = json!("json_table_cell");
        let (base_url, _capture, server) =
            spawn_fixture(STATEMENT_ROUTE, StatusCode::OK, body).await;
        let outputs = financials_in_every_mode(&base_url, "get", INCOME_STATEMENT_ID);
        server.abort();
        for (mode, output) in outputs {
            let what = format!("{path} of json_table_cell, {mode}: {}", stderr(&output));
            assert_eq!(output.status.code(), Some(0), "{what}");
            assert!(!output.stdout.is_empty(), "{what}");
        }
    }

    let mut unlocated = financial_fixture(FINANCIAL_STATEMENT);
    unlocated["data"]["line_items"][0]["evidence"] = json!({
        "id": "xg2ss9qty2kamsc1", "kind": "json_pointer",
        "document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff"
    });
    unlocated["data"]["line_items"][1]["comparative"]["evidence"] =
        unlocated["data"]["line_items"][0]["evidence"].clone();
    let (base_url, _capture, server) =
        spawn_fixture(STATEMENT_ROUTE, StatusCode::OK, unlocated).await;
    let outputs = financials_in_every_mode(&base_url, "get", INCOME_STATEMENT_ID);
    server.abort();
    for (mode, output) in outputs {
        assert_eq!(output.status.code(), Some(0), "{mode}: {}", stderr(&output));
        assert!(!output.stdout.is_empty(), "{mode}");
    }
}

/// A `json_pointer` reference's two locators are alternatives: a `pointer`
/// served together with a complete `table`, `row` and `column`, on the
/// own-period value's evidence or on the comparative's, exits 70 naming
/// both, with nothing on stdout, in every mode. Each locator alone stays
/// valid, and so do both under an evidence kind this version does not know.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_refuse_a_pointer_with_a_table_location() {
    let both_locators = json!({
        "id": "xg2ss9qty2kamsc1", "kind": "json_pointer",
        "document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff",
        "pointer": "/financials/0/revenue",
        "table": "income_statement", "row": "12", "column": "2025"
    });
    let cases = [
        ("/data/line_items/0/evidence", "data.line_items[0].evidence"),
        (
            "/data/line_items/1/comparative/evidence",
            "data.line_items[1].comparative.evidence",
        ),
    ];
    for (evidence, path) in cases {
        let mut body = financial_fixture(FINANCIAL_STATEMENT);
        *body.pointer_mut(evidence).unwrap() = both_locators.clone();
        let (base_url, capture, server) =
            spawn_fixture(STATEMENT_ROUTE, StatusCode::OK, body.clone()).await;
        let outputs = financials_in_every_mode(&base_url, "get", INCOME_STATEMENT_ID);
        server.abort();
        assert_eq!(capture.len(), 5, "{path}");
        for (mode, output) in outputs {
            let what = format!("{path}, {mode}: {}", stderr(&output));
            assert_eq!(output.status.code(), Some(70), "{what}");
            assert!(output.stdout.is_empty(), "{what}");
            assert!(
                stderr(&output).contains(&format!(
                    "error: API response does not match the supported public contract: fields `{path}.pointer` and `{path}.table`, `row`, `column` are mutually exclusive locators of json_pointer"
                )),
                "{what}"
            );
        }

        let mut controls = Vec::new();
        for member in ["pointer", "table"] {
            let mut alone = body.clone();
            if member == "pointer" {
                for part in ["table", "row", "column"] {
                    remove_member(&mut alone, &format!("{evidence}/{part}"));
                }
            } else {
                remove_member(&mut alone, &format!("{evidence}/pointer"));
            }
            controls.push((format!("{member} alone"), alone));
        }
        let mut unknown_kind = body.clone();
        *unknown_kind
            .pointer_mut(&format!("{evidence}/kind"))
            .unwrap() = json!("json_table_cell");
        controls.push(("both of json_table_cell".to_owned(), unknown_kind));
        for (control, body) in controls {
            let (base_url, _capture, server) =
                spawn_fixture(STATEMENT_ROUTE, StatusCode::OK, body).await;
            let outputs = financials_in_every_mode(&base_url, "get", INCOME_STATEMENT_ID);
            server.abort();
            for (mode, output) in outputs {
                let what = format!("{path}, {control}, {mode}: {}", stderr(&output));
                assert_eq!(output.status.code(), Some(0), "{what}");
                assert!(!output.stdout.is_empty(), "{what}");
            }
        }
    }
}

/// One response of the validation sweeps, run in every mode:
/// what it is, its route, command and ID, the body, and either the text its
/// refusal names (exit 70, nothing on stdout) or `None` for a response that
/// reads as served (exit 0).
struct SweepCase {
    what: String,
    route: &'static str,
    command: &'static str,
    id: &'static str,
    body: Value,
    refusal: Option<String>,
}

impl SweepCase {
    fn refused(
        what: impl Into<String>,
        (route, command, id): (&'static str, &'static str, &'static str),
        body: Value,
        refusal: impl Into<String>,
    ) -> Self {
        Self {
            what: what.into(),
            route,
            command,
            id,
            body,
            refusal: Some(refusal.into()),
        }
    }

    fn readable(
        what: impl Into<String>,
        (route, command, id): (&'static str, &'static str, &'static str),
        body: Value,
    ) -> Self {
        Self {
            what: what.into(),
            route,
            command,
            id,
            body,
            refusal: None,
        }
    }
}

const LIST_READ: (&str, &str, &str) = (FINANCIALS_ROUTE, "list", COMPANY_ID);
const STATEMENT_READ: (&str, &str, &str) = (STATEMENT_ROUTE, "get", INCOME_STATEMENT_ID);
const BALANCE_SHEET_READ: (&str, &str, &str) = (STATEMENT_ROUTE, "get", BALANCE_SHEET_ID);
const INLINE_STATEMENT_READ: (&str, &str, &str) = (STATEMENT_ROUTE, "get", INLINE_STATEMENT_ID);

/// Runs every case in every mode and returns one line per mode that does
/// not answer as the case expects, so that a red run names every case.
async fn sweep_failures(cases: Vec<SweepCase>, command_group: &'static str) -> Vec<String> {
    let mut failures = Vec::new();
    for case in cases {
        let (base_url, _capture, server) =
            spawn_fixture(case.route, StatusCode::OK, case.body.clone()).await;
        let mut outputs: Vec<(&str, Output)> = ["json", "jsonl", "csv", "table"]
            .into_iter()
            .map(|format| {
                (
                    format,
                    run_cgd_arguments(
                        &base_url,
                        &["--output", format, command_group, case.command, case.id],
                    ),
                )
            })
            .collect();
        outputs.push((
            "quiet",
            run_cgd_arguments(
                &base_url,
                &["--quiet", command_group, case.command, case.id],
            ),
        ));
        server.abort();
        for (mode, output) in outputs {
            let diagnostics = stderr(&output);
            let code = output.status.code();
            let failed =
                match &case.refusal {
                    Some(text) => code != Some(70)
                        || !output.stdout.is_empty()
                        || !diagnostics.contains(
                            "error: API response does not match the supported public contract: ",
                        )
                        || !diagnostics.contains(text.as_str()),
                    None => code != Some(0) || output.stdout.is_empty(),
                };
            if failed {
                failures.push(format!(
                    "{}, {mode}: exit {code:?}, {} stdout bytes, expected {}; stderr: {}",
                    case.what,
                    output.stdout.len(),
                    case.refusal
                        .as_ref()
                        .map_or("exit 0".to_owned(), |text| format!("exit 70 naming {text}")),
                    diagnostics.replace('\n', " | ")
                ));
            }
        }
    }
    failures
}

/// The body with the member at `pointer` set to `member`, added if absent.
fn with_member(mut body: Value, pointer: &str, member: Value) -> Value {
    set_member(&mut body, pointer, member);
    body
}

/// The body without the member at `pointer`.
fn without_member(mut body: Value, pointer: &str) -> Value {
    remove_member(&mut body, pointer);
    body
}

/// The body with the object at `pointer` (the root for "") replaced by its
/// members in `order`, as a derived decoder reads a sequence by position:
/// every member up to the last one served, an absent one before it as `[]`
/// for a list and `null` otherwise.
fn positional(mut body: Value, pointer: &str, order: &[&str]) -> Value {
    let target = body.pointer_mut(pointer).unwrap();
    let object = target
        .as_object()
        .unwrap_or_else(|| panic!("{pointer} is not an object"))
        .clone();
    let served = order
        .iter()
        .rposition(|member| object.contains_key(*member))
        .map_or(0, |last| last + 1);
    let lists = [
        "conflicting_fact_ids",
        "successor_ids",
        "statements",
        "regions",
        "pages",
        "rects",
        "quads",
        "highlights",
        "absent_line_items",
    ];
    *target = Value::Array(
        order[..served]
            .iter()
            .map(|member| {
                object.get(*member).cloned().unwrap_or_else(|| {
                    if lists.contains(member) {
                        json!([])
                    } else {
                        Value::Null
                    }
                })
            })
            .collect(),
    );
    body
}

const PERIOD_ORDER: &[&str] = &["period_start", "period_end", "as_of"];
const SOURCE_ORDER: &[&str] = &[
    "document_id",
    "source",
    "format",
    "filed_on",
    "language",
    "licence",
    "attribution",
];
const ACCURACY_ORDER: &[&str] = &["basis", "decimals", "exact"];
const REGION_ORDER: &[&str] = &["page", "x", "y", "w", "h"];
const REFERENCE_ORDER: &[&str] = &[
    "id",
    "kind",
    "document_id",
    "region",
    "image",
    "element_id",
    "xpath",
    "pointer",
    "table",
    "row",
    "column",
];
const COMPARATIVE_ORDER: &[&str] = &["value", "accuracy", "fact_id", "evidence"];
const LINE_ORDER: &[&str] = &[
    "key",
    "name",
    "line_type",
    "state",
    "local_name",
    "local_name_language",
    "local_name_source",
    "value",
    "accuracy",
    "fact_id",
    "evidence",
    "conflicting_fact_ids",
    "comparative",
];

/// Every object of the two financial responses decodes from a JSON object
/// only. The derived decoders also read a sequence by position, so each
/// level below is served as its members in declaration order: each exits 70
/// with nothing on stdout in every mode. The list item and the statement
/// itself flatten their header, which serde already reads only from a map.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_decode_every_object_only_from_an_object() {
    let list = || financial_fixture(FINANCIAL_STATEMENT_LIST);
    let statement = || financial_fixture(FINANCIAL_STATEMENT);
    let refused = "invalid type: sequence";
    let mut cases = vec![
        SweepCase::refused(
            "the list page",
            LIST_READ,
            positional(
                list(),
                "",
                &[
                    "object",
                    "requested_company_id",
                    "company_id",
                    "data",
                    "has_more",
                    "withheld_statements",
                ],
            ),
            refused,
        ),
        SweepCase::refused(
            "a list item",
            LIST_READ,
            positional(
                list(),
                "/data/0",
                &["object", "financial_id", "kind", "reporting_scope"],
            ),
            refused,
        ),
        SweepCase::refused(
            "a list item's comparative period",
            LIST_READ,
            positional(list(), "/data/0/comparative_period", PERIOD_ORDER),
            refused,
        ),
        SweepCase::refused(
            "a list item's source",
            LIST_READ,
            positional(list(), "/data/0/sources/0", SOURCE_ORDER),
            refused,
        ),
        SweepCase::refused(
            "a list item's source system",
            LIST_READ,
            positional(list(), "/data/0/sources/0/source", &["system"]),
            refused,
        ),
        SweepCase::refused(
            "the statement envelope",
            STATEMENT_READ,
            positional(statement(), "", &["data"]),
            refused,
        ),
        SweepCase::refused(
            "the statement",
            STATEMENT_READ,
            positional(statement(), "/data", &["id", "object", "lifecycle"]),
            refused,
        ),
        SweepCase::refused(
            "the statement's lifecycle",
            STATEMENT_READ,
            positional(statement(), "/data/lifecycle", &["status"]),
            refused,
        ),
        SweepCase::refused(
            "the statement's comparative period",
            STATEMENT_READ,
            positional(statement(), "/data/comparative_period", PERIOD_ORDER),
            refused,
        ),
        SweepCase::refused(
            "the statement's source",
            STATEMENT_READ,
            positional(statement(), "/data/sources/0", SOURCE_ORDER),
            refused,
        ),
        SweepCase::refused(
            "the statement's source system",
            STATEMENT_READ,
            positional(statement(), "/data/sources/0/source", &["system"]),
            refused,
        ),
        SweepCase::refused(
            "a line",
            STATEMENT_READ,
            positional(statement(), "/data/line_items/0", LINE_ORDER),
            refused,
        ),
        SweepCase::refused(
            "the absent line",
            BALANCE_SHEET_READ,
            positional(
                financial_fixture(FINANCIAL_STATEMENT_ABSENT_LINE),
                "/data/absent_line_items/0",
                &["key", "name", "reason"],
            ),
            refused,
        ),
    ];
    for (column, prefix) in [
        ("own", "/data/line_items/0"),
        ("comparative", "/data/line_items/0/comparative"),
    ] {
        if column == "comparative" {
            cases.push(SweepCase::refused(
                "a line's comparative",
                STATEMENT_READ,
                positional(statement(), prefix, COMPARATIVE_ORDER),
                refused,
            ));
        }
        for (level, suffix, order) in [
            ("accuracy", "/accuracy", ACCURACY_ORDER),
            ("evidence reference", "/evidence", REFERENCE_ORDER),
            ("evidence region", "/evidence/region", REGION_ORDER),
            ("evidence image", "/evidence/image", &["status"]),
        ] {
            cases.push(SweepCase::refused(
                format!("the {column} {level}"),
                STATEMENT_READ,
                positional(statement(), &format!("{prefix}{suffix}"), order),
                refused,
            ));
        }
    }
    let failures = sweep_failures(cases, "financials").await;
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A period is `as_of` alone or `period_start` with `period_end`, the
/// comparison period likewise, whatever the statement's kind: a partial or
/// mixed period exits 70 with nothing on stdout on `list` and `get` in
/// every mode, before the kind's own rules. A complete period under a kind
/// this version does not know, a duration or an instant, reads as served.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_refuse_a_partial_or_mixed_period_whatever_the_kind() {
    let unknown = |mut body: Value, kind: &str| {
        set_member(&mut body, kind, json!("cash_flow_statement"));
        body
    };
    let statement = || unknown(financial_fixture(FINANCIAL_STATEMENT), "/data/kind");
    let balance_sheet = || {
        unknown(
            financial_fixture(FINANCIAL_STATEMENT_ABSENT_LINE),
            "/data/kind",
        )
    };
    let list = || {
        let mut body = financial_fixture(FINANCIAL_STATEMENT_LIST);
        for index in 0..4 {
            set_member(
                &mut body,
                &format!("/data/{index}/kind"),
                json!("cash_flow_statement"),
            );
        }
        body
    };
    let mut cases = Vec::new();
    for (prefix, statement_case) in [("/data", true), ("/data/comparative_period", false)] {
        let path = prefix.trim_start_matches('/').replace('/', ".");
        cases.extend([
            SweepCase::refused(
                format!("{prefix} without period_end"),
                STATEMENT_READ,
                without_member(statement(), &format!("{prefix}/period_end")),
                format!("missing field `{path}.period_end`"),
            ),
            SweepCase::refused(
                format!("{prefix} without period_start"),
                STATEMENT_READ,
                without_member(statement(), &format!("{prefix}/period_start")),
                format!("missing field `{path}.period_start`"),
            ),
            SweepCase::refused(
                format!("{prefix} with as_of beside the duration"),
                STATEMENT_READ,
                with_member(statement(), &format!("{prefix}/as_of"), json!("2025-12-31")),
                format!("unexpected field `{path}.as_of`"),
            ),
            SweepCase::refused(
                format!("{prefix} with period_start beside as_of"),
                BALANCE_SHEET_READ,
                with_member(
                    balance_sheet(),
                    &format!("{prefix}/period_start"),
                    json!("2025-01-01"),
                ),
                format!("unexpected field `{path}.period_start`"),
            ),
            SweepCase::refused(
                format!("{prefix} with period_end beside as_of"),
                BALANCE_SHEET_READ,
                with_member(
                    balance_sheet(),
                    &format!("{prefix}/period_end"),
                    json!("2025-12-31"),
                ),
                format!("unexpected field `{path}.period_end`"),
            ),
        ]);
        if statement_case {
            cases.push(SweepCase::refused(
                "no period at all",
                BALANCE_SHEET_READ,
                without_member(balance_sheet(), "/data/as_of"),
                "missing field `data.as_of`",
            ));
        } else {
            cases.push(SweepCase::refused(
                "an empty comparative period",
                BALANCE_SHEET_READ,
                with_member(balance_sheet(), "/data/comparative_period", json!({})),
                "missing field `data.comparative_period.as_of`",
            ));
        }
    }
    cases.extend([
        SweepCase::refused(
            "a list item without period_end",
            LIST_READ,
            without_member(list(), "/data/0/period_end"),
            "missing field `data[0].period_end`",
        ),
        SweepCase::refused(
            "a list item with period_start beside as_of",
            LIST_READ,
            with_member(list(), "/data/1/period_start", json!("2025-01-01")),
            "unexpected field `data[1].period_start`",
        ),
        SweepCase::refused(
            "a list item's comparative period without period_start",
            LIST_READ,
            without_member(list(), "/data/2/comparative_period/period_start"),
            "missing field `data[2].comparative_period.period_start`",
        ),
        SweepCase::refused(
            "a list item's comparative period with both shapes",
            LIST_READ,
            with_member(
                list(),
                "/data/3/comparative_period/period_end",
                json!("2023-12-31"),
            ),
            "unexpected field `data[3].comparative_period.period_end`",
        ),
        SweepCase::readable(
            "a complete duration of an unknown kind",
            STATEMENT_READ,
            statement(),
        ),
        SweepCase::readable(
            "a complete instant of an unknown kind",
            BALANCE_SHEET_READ,
            balance_sheet(),
        ),
        SweepCase::readable(
            "an unknown kind's duration beside an instant comparison",
            STATEMENT_READ,
            with_member(
                statement(),
                "/data/comparative_period",
                json!({"as_of": "2024-12-31"}),
            ),
        ),
        SweepCase::readable("complete periods of unknown kinds", LIST_READ, list()),
    ]);
    let failures = sweep_failures(cases, "financials").await;
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// `lifecycle` is an object: served as a sequence, it exits 70 with nothing
/// on stdout in every mode, its status unread. An object with a status this
/// version does not know still reads, with the lifecycle notice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_get_reads_the_lifecycle_only_from_an_object() {
    let statement = || financial_fixture(FINANCIAL_STATEMENT);
    let cases = vec![
        SweepCase::refused(
            "an active lifecycle as a sequence",
            STATEMENT_READ,
            with_member(statement(), "/data/lifecycle", json!(["active"])),
            "invalid type: sequence",
        ),
        SweepCase::refused(
            "an unknown lifecycle as a sequence",
            STATEMENT_READ,
            with_member(statement(), "/data/lifecycle", json!(["withdrawn"])),
            "invalid type: sequence",
        ),
        SweepCase::readable(
            "an unknown status in an object",
            STATEMENT_READ,
            with_member(
                statement(),
                "/data/lifecycle",
                json!({"status": "withdrawn"}),
            ),
        ),
    ];
    let failures = sweep_failures(cases, "financials").await;
    assert!(failures.is_empty(), "{}", failures.join("\n"));

    let body = with_member(
        statement(),
        "/data/lifecycle",
        json!({"status": "withdrawn"}),
    );
    let (base_url, _capture, server) = spawn_fixture(STATEMENT_ROUTE, StatusCode::OK, body).await;
    let output = run_cgd(
        &base_url,
        ["--output", "csv", "financials", "get", INCOME_STATEMENT_ID],
    );
    server.abort();
    assert_eq!(
        notices(&output),
        ["notice: statement lifecycle withdrawn is unrecognized; do not rely on this statement's content"],
        "{}",
        stderr(&output)
    );
}

/// `exact` and `decimals` are mutually exclusive: an accuracy that serves
/// both, on the own-period value or the comparative, exits 70 with nothing
/// on stdout in every mode. `exact: true` alone and `decimals` alone read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_refuse_exact_beside_decimals() {
    let statement = || financial_fixture(FINANCIAL_STATEMENT);
    let mut cases = Vec::new();
    for (column, pointer) in [
        ("own-period", "/data/line_items/0/accuracy"),
        ("comparative", "/data/line_items/0/comparative/accuracy"),
    ] {
        let path = pointer
            .trim_start_matches('/')
            .replace("/line_items/0/", ".line_items[0].")
            .replace('/', ".");
        cases.extend([
            SweepCase::refused(
                format!("{column} exact beside decimals"),
                STATEMENT_READ,
                with_member(statement(), &format!("{pointer}/exact"), json!(true)),
                format!("unexpected field `{path}.decimals`"),
            ),
            SweepCase::readable(
                format!("{column} exact alone"),
                STATEMENT_READ,
                with_member(
                    without_member(statement(), &format!("{pointer}/decimals")),
                    &format!("{pointer}/exact"),
                    json!(true),
                ),
            ),
            SweepCase::readable(
                format!("{column} decimals alone"),
                STATEMENT_READ,
                statement(),
            ),
        ]);
    }
    let failures = sweep_failures(cases, "financials").await;
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Every other constraint the public schema states for the two financial
/// responses: discriminators, formats (dates of exactly ten bytes and a
/// calendar day, decimal strings, currency, standard and key patterns,
/// evidence IDs), ranges, list sizes, a known state's or evidence kind's
/// excluded members by key presence (an empty list or `null` included) and
/// its fixed wording source, the accuracy's exclusions, and no `null` for a
/// member the schema types. Each exits 70 with nothing on stdout in every
/// mode.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_enforce_the_public_schema() {
    let statement = || financial_fixture(FINANCIAL_STATEMENT);
    let inline = || financial_fixture(FINANCIAL_STATEMENT_INLINE_XBRL);
    let balance_sheet = || financial_fixture(FINANCIAL_STATEMENT_ABSENT_LINE);
    let list = || financial_fixture(FINANCIAL_STATEMENT_LIST);
    let json_pointer = || {
        let body = with_member(
            inline(),
            "/data/line_items/0/evidence/kind",
            json!("json_pointer"),
        );
        let body = without_member(body, "/data/line_items/0/evidence/element_id");
        with_member(
            body,
            "/data/line_items/0/evidence/pointer",
            json!("/financials/0/revenue"),
        )
    };
    let line = "/data/line_items/0";
    let evidence = "/data/line_items/0/evidence";
    let region = "/data/line_items/0/evidence/region";
    let conflicting = "/data/line_items/3";
    let comparative_only = "/data/line_items/2";
    let cases = vec![
        SweepCase::refused(
            "another statement object",
            STATEMENT_READ,
            with_member(statement(), "/data/object", json!("financial_statement_summary")),
            "field `data.object`",
        ),
        SweepCase::refused(
            "a lower-case currency",
            STATEMENT_READ,
            with_member(statement(), "/data/currency", json!("eur")),
            "field `data.currency`",
        ),
        SweepCase::refused(
            "a four-letter currency",
            STATEMENT_READ,
            with_member(statement(), "/data/currency", json!("EURO")),
            "field `data.currency`",
        ),
        SweepCase::refused(
            "an accounting standard outside its pattern",
            STATEMENT_READ,
            with_member(statement(), "/data/accounting_standard", json!("SE-K2")),
            "field `data.accounting_standard`",
        ),
        SweepCase::refused(
            "a period start of nine bytes",
            STATEMENT_READ,
            with_member(statement(), "/data/period_start", json!("2025-1-01")),
            "field `data.period_start`",
        ),
        SweepCase::refused(
            "a period end on no calendar day",
            STATEMENT_READ,
            with_member(statement(), "/data/period_end", json!("2025-02-29")),
            "field `data.period_end`",
        ),
        SweepCase::refused(
            "a period end with an extended year",
            STATEMENT_READ,
            with_member(statement(), "/data/period_end", json!("+2025-12-31")),
            "field `data.period_end`",
        ),
        SweepCase::refused(
            "a comparative start in month 13",
            STATEMENT_READ,
            with_member(
                statement(),
                "/data/comparative_period/period_start",
                json!("2024-13-01"),
            ),
            "field `data.comparative_period.period_start`",
        ),
        SweepCase::refused(
            "a filing date with a time",
            STATEMENT_READ,
            with_member(
                statement(),
                "/data/sources/0/filed_on",
                json!("2026-04-17T00:00:00Z"),
            ),
            "field `data.sources[0].filed_on`",
        ),
        SweepCase::refused(
            "a null fiscal year",
            STATEMENT_READ,
            with_member(statement(), "/data/fiscal_year", Value::Null),
            "invalid type: null",
        ),
        SweepCase::refused(
            "a null accounting standard",
            STATEMENT_READ,
            with_member(statement(), "/data/accounting_standard", Value::Null),
            "invalid type: null",
        ),
        SweepCase::refused(
            "a null source language",
            STATEMENT_READ,
            with_member(statement(), "/data/sources/0/language", Value::Null),
            "invalid type: null",
        ),
        SweepCase::refused(
            "a line key outside its pattern",
            STATEMENT_READ,
            with_member(statement(), &format!("{line}/key"), json!("Revenue")),
            "field `data.line_items[0].key`",
        ),
        SweepCase::refused(
            "a value in exponent notation",
            STATEMENT_READ,
            with_member(statement(), &format!("{line}/value"), json!("4.21e7")),
            "field `data.line_items[0].value`",
        ),
        SweepCase::refused(
            "a comparative value with two points",
            STATEMENT_READ,
            with_member(
                statement(),
                &format!("{line}/comparative/value"),
                json!("39870000.0.0"),
            ),
            "field `data.line_items[0].comparative.value`",
        ),
        SweepCase::refused(
            "exact served as false",
            STATEMENT_READ,
            with_member(
                without_member(statement(), &format!("{line}/accuracy/decimals")),
                &format!("{line}/accuracy/exact"),
                json!(false),
            ),
            "exact",
        ),
        SweepCase::refused(
            "an unknown basis with decimals",
            STATEMENT_READ,
            with_member(statement(), &format!("{line}/accuracy/basis"), json!("unknown")),
            "unexpected field `data.line_items[0].accuracy.decimals`",
        ),
        SweepCase::refused(
            "an unknown basis that is exact",
            STATEMENT_READ,
            with_member(
                without_member(
                    with_member(statement(), &format!("{line}/accuracy/basis"), json!("unknown")),
                    &format!("{line}/accuracy/decimals"),
                ),
                &format!("{line}/accuracy/exact"),
                json!(true),
            ),
            "unexpected field `data.line_items[0].accuracy.exact`",
        ),
        SweepCase::refused(
            "a filing language with the key as the wording",
            STATEMENT_READ,
            with_member(statement(), &format!("{line}/local_name_source"), json!("key")),
            "field `data.line_items[0].local_name_source`",
        ),
        SweepCase::refused(
            "a conflicting line with a wording language",
            STATEMENT_READ,
            with_member(
                statement(),
                &format!("{conflicting}/local_name_language"),
                json!("fi"),
            ),
            "unexpected field `data.line_items[3].local_name_language`",
        ),
        SweepCase::refused(
            "a conflicting line with the filing's wording",
            STATEMENT_READ,
            with_member(
                statement(),
                &format!("{conflicting}/local_name_source"),
                json!("filing"),
            ),
            "field `data.line_items[3].local_name_source`",
        ),
        SweepCase::refused(
            "one conflicting fact",
            STATEMENT_READ,
            with_member(
                statement(),
                &format!("{conflicting}/conflicting_fact_ids"),
                json!(["fact_50xgvg7x8f51qpjyvfkp7zp3wg"]),
            ),
            "conflicting_fact_ids",
        ),
        SweepCase::refused(
            "the same conflicting fact twice",
            STATEMENT_READ,
            with_member(
                statement(),
                &format!("{conflicting}/conflicting_fact_ids"),
                json!([
                    "fact_50xgvg7x8f51qpjyvfkp7zp3wg",
                    "fact_50xgvg7x8f51qpjyvfkp7zp3wg"
                ]),
            ),
            "field `data.line_items[3].conflicting_fact_ids`",
        ),
        SweepCase::refused(
            "an empty conflicting_fact_ids on a conflicting line",
            STATEMENT_READ,
            with_member(
                statement(),
                &format!("{conflicting}/conflicting_fact_ids"),
                json!([]),
            ),
            "conflicting_fact_ids",
        ),
        SweepCase::refused(
            "an empty conflicting_fact_ids on a reported line",
            STATEMENT_READ,
            with_member(statement(), &format!("{line}/conflicting_fact_ids"), json!([])),
            "conflicting_fact_ids",
        ),
        SweepCase::refused(
            "a null value on a conflicting line",
            STATEMENT_READ,
            with_member(statement(), &format!("{conflicting}/value"), Value::Null),
            "invalid type: null",
        ),
        SweepCase::refused(
            "a null evidence on a comparative_only line",
            STATEMENT_READ,
            with_member(
                statement(),
                &format!("{comparative_only}/evidence"),
                Value::Null,
            ),
            "invalid type: null",
        ),
        SweepCase::refused(
            "an upper-case evidence ID",
            STATEMENT_READ,
            with_member(statement(), &format!("{evidence}/id"), json!("H3YQT28ATBPW02RW")),
            "field `data.line_items[0].evidence.id`",
        ),
        SweepCase::refused(
            "a comparative evidence ID of fifteen characters",
            STATEMENT_READ,
            with_member(
                statement(),
                &format!("{line}/comparative/evidence/id"),
                json!("0f4aayehzzt72r5"),
            ),
            "field `data.line_items[0].comparative.evidence.id`",
        ),
        SweepCase::refused(
            "a PDF reference with an element ID",
            STATEMENT_READ,
            with_member(statement(), &format!("{evidence}/element_id"), json!("ix.1.40")),
            "unexpected field `data.line_items[0].evidence.element_id`",
        ),
        SweepCase::refused(
            "a PDF reference with a pointer",
            STATEMENT_READ,
            with_member(statement(), &format!("{evidence}/pointer"), json!("/a")),
            "unexpected field `data.line_items[0].evidence.pointer`",
        ),
        SweepCase::refused(
            "a null image on a PDF reference",
            STATEMENT_READ,
            with_member(statement(), &format!("{evidence}/image"), Value::Null),
            "invalid type: null",
        ),
        SweepCase::refused(
            "page 0",
            STATEMENT_READ,
            with_member(statement(), &format!("{region}/page"), json!(0)),
            "field `data.line_items[0].evidence.region.page`",
        ),
        SweepCase::refused(
            "a page beyond int32",
            STATEMENT_READ,
            with_member(statement(), &format!("{region}/page"), json!(2_147_483_648_u64)),
            "field `data.line_items[0].evidence.region.page`",
        ),
        SweepCase::refused(
            "x beyond the page",
            STATEMENT_READ,
            with_member(statement(), &format!("{region}/x"), json!(1.5)),
            "field `data.line_items[0].evidence.region.x`",
        ),
        SweepCase::refused(
            "a negative y",
            STATEMENT_READ,
            with_member(statement(), &format!("{region}/y"), json!(-0.01)),
            "field `data.line_items[0].evidence.region.y`",
        ),
        SweepCase::refused(
            "a zero width",
            STATEMENT_READ,
            with_member(statement(), &format!("{region}/w"), json!(0)),
            "field `data.line_items[0].evidence.region.w`",
        ),
        SweepCase::refused(
            "a height beyond the page",
            STATEMENT_READ,
            with_member(statement(), &format!("{region}/h"), json!(1.01)),
            "field `data.line_items[0].evidence.region.h`",
        ),
        SweepCase::refused(
            "an element reference with both locators",
            INLINE_STATEMENT_READ,
            with_member(
                inline(),
                &format!("{evidence}/xpath"),
                json!("/xbrli:xbrl/se-gen-base:Nettoomsattning[1]"),
            ),
            "fields `data.line_items[0].evidence.element_id` and `data.line_items[0].evidence.xpath`",
        ),
        SweepCase::refused(
            "an element reference with a region",
            INLINE_STATEMENT_READ,
            with_member(
                inline(),
                &format!("{evidence}/region"),
                json!({"page": 1, "x": 0.1, "y": 0.1, "w": 0.1, "h": 0.1}),
            ),
            "unexpected field `data.line_items[0].evidence.region`",
        ),
        SweepCase::refused(
            "an element reference with an image",
            INLINE_STATEMENT_READ,
            with_member(inline(), &format!("{evidence}/image"), json!({"status": "pending"})),
            "unexpected field `data.line_items[0].evidence.image`",
        ),
        SweepCase::refused(
            "an element reference with a table",
            INLINE_STATEMENT_READ,
            with_member(inline(), &format!("{evidence}/table"), json!("income_statement")),
            "unexpected field `data.line_items[0].evidence.table`",
        ),
        SweepCase::refused(
            "an XBRL-XML reference with a pointer",
            INLINE_STATEMENT_READ,
            with_member(
                with_member(inline(), &format!("{evidence}/kind"), json!("xbrl_xml_element")),
                &format!("{evidence}/pointer"),
                json!("/a"),
            ),
            "unexpected field `data.line_items[0].evidence.pointer`",
        ),
        SweepCase::refused(
            "a JSON pointer reference with an element ID",
            INLINE_STATEMENT_READ,
            with_member(json_pointer(), &format!("{evidence}/element_id"), json!("ix.1.40")),
            "unexpected field `data.line_items[0].evidence.element_id`",
        ),
        SweepCase::refused(
            "a JSON pointer reference with an image",
            INLINE_STATEMENT_READ,
            with_member(
                json_pointer(),
                &format!("{evidence}/image"),
                json!({"status": "available"}),
            ),
            "unexpected field `data.line_items[0].evidence.image`",
        ),
        SweepCase::refused(
            "a null pointer beside a table location",
            INLINE_STATEMENT_READ,
            with_member(
                with_member(
                    with_member(
                        with_member(json_pointer(), &format!("{evidence}/pointer"), Value::Null),
                        &format!("{evidence}/table"),
                        json!("income_statement"),
                    ),
                    &format!("{evidence}/row"),
                    json!("12"),
                ),
                &format!("{evidence}/column"),
                json!("2026"),
            ),
            "invalid type: null",
        ),
        SweepCase::refused(
            "an empty absent_line_items",
            BALANCE_SHEET_READ,
            with_member(balance_sheet(), "/data/absent_line_items", json!([])),
            "absent_line_items",
        ),
        SweepCase::refused(
            "an absent key outside its pattern",
            BALANCE_SHEET_READ,
            with_member(
                balance_sheet(),
                "/data/absent_line_items/0/key",
                json!("Cash"),
            ),
            "field `data.absent_line_items[0].key`",
        ),
        SweepCase::refused(
            "an instant with an offset",
            BALANCE_SHEET_READ,
            with_member(balance_sheet(), "/data/as_of", json!("2025-12-31Z")),
            "field `data.as_of`",
        ),
        SweepCase::refused(
            "a comparative instant without dashes",
            BALANCE_SHEET_READ,
            with_member(
                balance_sheet(),
                "/data/comparative_period/as_of",
                json!("20241231"),
            ),
            "field `data.comparative_period.as_of`",
        ),
        SweepCase::refused(
            "another list object",
            LIST_READ,
            with_member(list(), "/object", json!("financial_statements")),
            "field `object`",
        ),
        SweepCase::refused(
            "a list item of another object",
            LIST_READ,
            with_member(list(), "/data/0/object", json!("financial_statement")),
            "field `data[0].object`",
        ),
        SweepCase::refused(
            "no statement withheld, counted",
            LIST_READ,
            with_member(list(), "/withheld_statements", json!(0)),
            "field `withheld_statements`",
        ),
        SweepCase::refused(
            "a withheld count beyond int32",
            LIST_READ,
            with_member(list(), "/withheld_statements", json!(2_147_483_648_u64)),
            "field `withheld_statements`",
        ),
        SweepCase::refused(
            "a null withheld count",
            LIST_READ,
            with_member(list(), "/withheld_statements", Value::Null),
            "invalid type: null",
        ),
        SweepCase::refused(
            "a list item's mixed-case currency",
            LIST_READ,
            with_member(list(), "/data/0/currency", json!("Eur")),
            "field `data[0].currency`",
        ),
        SweepCase::refused(
            "a list item's instant on day 32",
            LIST_READ,
            with_member(list(), "/data/1/as_of", json!("2025-12-32")),
            "field `data[1].as_of`",
        ),
        SweepCase::refused(
            "a list item's filing date of nine bytes",
            LIST_READ,
            with_member(list(), "/data/0/sources/0/filed_on", json!("2026-4-17")),
            "field `data[0].sources[0].filed_on`",
        ),
        SweepCase::refused(
            "a list item's null licence",
            LIST_READ,
            with_member(list(), "/data/0/sources/0/licence", Value::Null),
            "invalid type: null",
        ),
        SweepCase::readable("a leap day", BALANCE_SHEET_READ, {
            let body = with_member(balance_sheet(), "/data/as_of", json!("2024-02-29"));
            with_member(body, "/data/comparative_period/as_of", json!("2023-02-28"))
        }),
        SweepCase::readable(
            "a JSON pointer reference",
            INLINE_STATEMENT_READ,
            json_pointer(),
        ),
    ];
    let failures = sweep_failures(cases, "financials").await;
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

const FACT_READ: (&str, &str, &str) = (FACT_ROUTE, "get", PDF_FACT_ID);
const INLINE_FACT_READ: (&str, &str, &str) = (FACT_ROUTE, "get", INLINE_FACT_ID);
const XBRL_FACT_READ: (&str, &str, &str) = (FACT_ROUTE, "get", XBRL_FACT_ID);
const REGISTER_FACT_READ: (&str, &str, &str) = (FACT_ROUTE, "get", REGISTER_FACT_ID);

const ENTRY_ORDER: &[&str] = &[
    "id",
    "role",
    "kind",
    "source",
    "observed_at",
    "linked_at",
    "document_id",
    "content_sha256",
    "licence",
    "attribution",
    "display_value",
    "scale",
    "negated",
    "amount",
    "decimals",
    "unit_text",
    "local_name",
    "local_name_language",
    "local_name_source",
    "section_heading",
    "period_heading",
    "text_source",
    "page_count",
    "regions",
    "pages",
    "image",
    "element_id",
    "xpath",
    "hidden",
    "source_line",
    "pointer",
    "table",
    "row",
    "column",
];
const RECT_ORDER: &[&str] = &["x", "y", "w", "h"];

/// The financial fact's PDF entry with two rectangles on its value region
/// and on its value highlight, so that each level can be served by position.
fn financial_fact_with_rectangles() -> Value {
    let mut body = financial_fixture(FINANCIAL_FACT);
    let entry = &mut body["data"]["assertion"]["evidence"][0];
    entry["regions"][0]["rects"] = json!([
        {"x": 0.6182, "y": 0.4127, "w": 0.04, "h": 0.0119},
        {"x": 0.6582, "y": 0.4127, "w": 0.0431, "h": 0.0119}
    ]);
    entry["image"]["highlights"][0]["rects"] = json!([
        {"x": 0.6182, "y": 0.4816, "w": 0.04, "h": 0.0169},
        {"x": 0.6582, "y": 0.4816, "w": 0.0431, "h": 0.0169}
    ]);
    body
}

/// Every object of a financial fact decodes from a JSON object only: the
/// fact and its envelope (see
/// `facts_get_decodes_only_an_object_with_a_string_family`), the assertion,
/// and below it each level served as its members in declaration order,
/// which the derived decoders would read by position. Each exits 70 with
/// nothing on stdout in every mode.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_decodes_every_financial_object_only_from_an_object() {
    let fact = financial_fact_with_rectangles;
    let entry = "/data/assertion/evidence/0";
    let refused = "invalid type: sequence";
    let levels: Vec<(&str, String, &[&str])> = vec![
        (
            "a statement",
            "/data/assertion/statements/0".to_owned(),
            &["financial_id", "column"],
        ),
        (
            "the valid time",
            "/data/assertion/valid_time".to_owned(),
            &["kind", "from", "to"],
        ),
        (
            "the value",
            "/data/assertion/value".to_owned(),
            &["amount", "currency", "accuracy", "reporting_scope"],
        ),
        (
            "the value's accuracy",
            "/data/assertion/value/accuracy".to_owned(),
            ACCURACY_ORDER,
        ),
        ("an evidence entry", entry.to_owned(), ENTRY_ORDER),
        ("its source", format!("{entry}/source"), &["system"]),
        (
            "a region",
            format!("{entry}/regions/0"),
            &["role", "page", "x", "y", "w", "h", "rects", "quads"],
        ),
        (
            "a region's rectangle",
            format!("{entry}/regions/0/rects/0"),
            RECT_ORDER,
        ),
        (
            "a page",
            format!("{entry}/pages/0"),
            &[
                "page",
                "width",
                "height",
                "unit",
                "rotation",
                "reading_rotation",
            ],
        ),
        (
            "the image",
            format!("{entry}/image"),
            &[
                "status",
                "media_type",
                "width",
                "height",
                "footer_height",
                "dpr",
                "max_dpr",
                "window",
                "highlights",
            ],
        ),
        (
            "the image's window",
            format!("{entry}/image/window"),
            REGION_ORDER,
        ),
        (
            "a highlight",
            format!("{entry}/image/highlights/0"),
            &["role", "x", "y", "w", "h", "rects"],
        ),
        (
            "a highlight's rectangle",
            format!("{entry}/image/highlights/0/rects/0"),
            RECT_ORDER,
        ),
    ];
    let mut cases = vec![SweepCase::readable(
        "the fixture with rectangles",
        FACT_READ,
        fact(),
    )];
    for (level, pointer, order) in levels {
        cases.push(SweepCase::refused(
            level,
            FACT_READ,
            positional(fact(), &pointer, order),
            refused,
        ));
    }
    let failures = sweep_failures(cases, "facts").await;
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A known status excludes members by the keys sent, not by the values
/// decoded: an empty `highlights` or a `null` `width` on a `not_permitted`
/// image, a `null` window on a pending one, and an empty `statements` on a
/// superseded or conflicting fact exit 70 with nothing on stdout in every
/// mode. An image of a status this version does not know still carries what
/// it serves.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_refuses_an_excluded_member_sent_empty_or_null() {
    let image = "/data/assertion/evidence/0/image";
    let fact = || financial_fixture(FINANCIAL_FACT);
    let with_status = |status: &str, member: &str, value: Value| {
        let mut body = fact();
        let mut image_member = json!({ "status": status });
        image_member[member] = value;
        set_member(&mut body, image, image_member);
        body
    };
    let with_trace_status = |status: &str| {
        let body = with_member(fact(), "/data/assertion/status", json!(status));
        with_member(body, "/data/assertion/statements", json!([]))
    };
    let cases = vec![
        SweepCase::refused(
            "an empty highlights on a not_permitted image",
            FACT_READ,
            with_status("not_permitted", "highlights", json!([])),
            "highlights",
        ),
        SweepCase::refused(
            "a null width on a not_permitted image",
            FACT_READ,
            with_status("not_permitted", "width", Value::Null),
            "invalid type: null",
        ),
        SweepCase::refused(
            "a null window on a pending image",
            FACT_READ,
            with_status("pending", "window", Value::Null),
            "invalid type: null",
        ),
        SweepCase::refused(
            "an empty statements on a superseded fact",
            FACT_READ,
            with_trace_status("superseded"),
            "statements",
        ),
        SweepCase::refused(
            "an empty statements on a conflicting fact",
            FACT_READ,
            with_trace_status("conflicting"),
            "statements",
        ),
        SweepCase::readable(
            "a width on an image of an unknown status",
            FACT_READ,
            with_status("queued_for_review", "width", json!(1588)),
        ),
    ];
    let failures = sweep_failures(cases, "facts").await;
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Every other constraint the public schema states for a financial fact:
/// the field's pattern and version, timestamps and dates, the valid time's
/// shape, the members a trace never serves, list sizes, decimal strings,
/// currency, hash and ID formats, ranges and the rotation's values, the
/// first region's role, the image representation's fixed values, each
/// known evidence kind's excluded members by key presence and fixed scale
/// or wording source, the accuracy's exclusions, a display value on every
/// kind but a hidden Inline XBRL fact, and no `null` for a member the
/// schema types. Each exits 70 with nothing on stdout in every mode.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_enforces_the_public_schema() {
    let fact = || financial_fixture(FINANCIAL_FACT);
    let inline = || financial_fixture(FINANCIAL_FACT_INLINE_XBRL);
    let xbrl = || financial_fixture(FINANCIAL_FACT_XBRL);
    let register = || financial_fixture(FINANCIAL_FACT_REGISTER_DATA);
    let trace = "/data/assertion";
    let entry = "/data/assertion/evidence/0";
    let image = "/data/assertion/evidence/0/image";
    let region = "/data/assertion/evidence/0/regions/0";
    let page = "/data/assertion/evidence/0/pages/0";
    let pdf = |pointer: &str, value: Value| with_member(fact(), pointer, value);
    let refused =
        |what: &str, body: Value, text: &str| SweepCase::refused(what, FACT_READ, body, text);
    let rect = json!({"x": 0.6182, "y": 0.4127, "w": 0.04, "h": 0.0119});
    let mut cases = vec![
        refused(
            "a field without its prefix",
            pdf(&format!("{trace}/field"), json!("operating_profit")),
            "field `data.assertion.field`",
        ),
        refused(
            "a field with a capital",
            pdf(
                &format!("{trace}/field"),
                json!("financials.Operating_profit"),
            ),
            "field `data.assertion.field`",
        ),
        refused(
            "another field version",
            pdf(&format!("{trace}/field_version"), json!("v2")),
            "field `data.assertion.field_version`",
        ),
        refused(
            "an assertion time without its time",
            pdf(&format!("{trace}/asserted_at"), json!("2026-04-18")),
            "field `data.assertion.asserted_at`",
        ),
        refused(
            "an assertion time at hour 25",
            pdf(
                &format!("{trace}/asserted_at"),
                json!("2026-04-18T25:02:41Z"),
            ),
            "field `data.assertion.asserted_at`",
        ),
        refused(
            "a valid time from nine bytes",
            pdf(&format!("{trace}/valid_time/from"), json!("2025-1-01")),
            "field `data.assertion.valid_time.from`",
        ),
        refused(
            "a valid time to a timestamp",
            pdf(
                &format!("{trace}/valid_time/to"),
                json!("2025-12-31T00:00:00Z"),
            ),
            "field `data.assertion.valid_time.to`",
        ),
        refused(
            "an instant with an end",
            pdf(
                &format!("{trace}/valid_time"),
                json!({"kind": "instant", "from": "2025-12-31", "to": "2025-12-31"}),
            ),
            "unexpected field `data.assertion.valid_time.to`",
        ),
        refused(
            "an instant with a null end",
            pdf(
                &format!("{trace}/valid_time"),
                json!({"kind": "instant", "from": "2025-12-31", "to": null}),
            ),
            "invalid type: null",
        ),
        refused(
            "an empty statements on a current fact",
            pdf(&format!("{trace}/statements"), json!([])),
            "statements",
        ),
        refused(
            "events on a financial fact",
            pdf(&format!("{trace}/events"), json!([])),
            "unexpected field `data.assertion.events`",
        ),
        refused(
            "a binding on a financial fact",
            pdf(&format!("{trace}/binding"), Value::Null),
            "unexpected field `data.assertion.binding`",
        ),
        refused(
            "a statement as written on a financial fact",
            pdf(&format!("{trace}/statement"), json!({})),
            "unexpected field `data.assertion.statement`",
        ),
        refused(
            "an amount in exponent notation",
            pdf(&format!("{trace}/value/amount"), json!("-3.46e5")),
            "field `data.assertion.value.amount`",
        ),
        refused(
            "a lower-case currency",
            pdf(&format!("{trace}/value/currency"), json!("eur")),
            "field `data.assertion.value.currency`",
        ),
        refused(
            "exact beside decimals",
            pdf(&format!("{trace}/value/accuracy/exact"), json!(true)),
            "unexpected field `data.assertion.value.accuracy.decimals`",
        ),
        refused(
            "an observation time with a space",
            pdf(
                &format!("{entry}/observed_at"),
                json!("2026-04-18 06:01:12Z"),
            ),
            "field `data.assertion.evidence[0].observed_at`",
        ),
        refused(
            "a link time without an offset",
            pdf(&format!("{entry}/linked_at"), json!("2026-04-18T06:02:41")),
            "field `data.assertion.evidence[0].linked_at`",
        ),
        refused(
            "an upper-case content hash",
            pdf(
                &format!("{entry}/content_sha256"),
                json!("7D860E0693DDD6BA617A8DDEE809BD80804097FCF797FF3856F3A9CED23CAACE"),
            ),
            "field `data.assertion.evidence[0].content_sha256`",
        ),
        refused(
            "an occurrence amount with a minus sign character",
            pdf(&format!("{entry}/amount"), json!("\u{2212}346000")),
            "field `data.assertion.evidence[0].amount`",
        ),
        refused(
            "no page in the document",
            pdf(&format!("{entry}/page_count"), json!(0)),
            "field `data.assertion.evidence[0].page_count`",
        ),
        refused(
            "a null unit text",
            pdf(&format!("{entry}/unit_text"), Value::Null),
            "invalid type: null",
        ),
        refused(
            "a first region that is not the value's",
            {
                let mut body = fact();
                body["data"]["assertion"]["evidence"][0]["regions"]
                    .as_array_mut()
                    .unwrap()
                    .swap(0, 1);
                body
            },
            "field `data.assertion.evidence[0].regions[0].role`",
        ),
        refused(
            "a region on page 0",
            pdf(&format!("{region}/page"), json!(0)),
            "field `data.assertion.evidence[0].regions[0].page`",
        ),
        refused(
            "a region beyond the page",
            pdf(&format!("{region}/x"), json!(1.2)),
            "field `data.assertion.evidence[0].regions[0].x`",
        ),
        refused(
            "a region of no width",
            pdf(&format!("{region}/w"), json!(0)),
            "field `data.assertion.evidence[0].regions[0].w`",
        ),
        refused(
            "one rectangle",
            pdf(&format!("{region}/rects"), json!([rect])),
            "rects",
        ),
        refused(
            "a rectangle of no height",
            pdf(
                &format!("{region}/rects"),
                json!([rect, {"x": 0.65, "y": 0.4127, "w": 0.04, "h": 0}]),
            ),
            "field `data.assertion.evidence[0].regions[0].rects[1].h`",
        ),
        refused(
            "a rectangle beyond the page",
            pdf(
                &format!("{region}/rects"),
                json!([rect, {"x": 1.65, "y": 0.4127, "w": 0.04, "h": 0.0119}]),
            ),
            "field `data.assertion.evidence[0].regions[0].rects[1].x`",
        ),
        refused(
            "no quadrilateral",
            pdf(&format!("{region}/quads"), json!([])),
            "quads",
        ),
        refused(
            "a quadrilateral of seven numbers",
            pdf(
                &format!("{region}/quads"),
                json!([[0.1, 0.1, 0.2, 0.1, 0.2, 0.2, 0.1]]),
            ),
            "field `data.assertion.evidence[0].regions[0].quads[0]`",
        ),
        refused(
            "a quadrilateral beyond the page",
            pdf(
                &format!("{region}/quads"),
                json!([[0.1, 0.1, 1.2, 0.1, 0.2, 0.2, 0.1, 0.2]]),
            ),
            "field `data.assertion.evidence[0].regions[0].quads[0]`",
        ),
        refused(
            "a page on page 0",
            pdf(&format!("{page}/page"), json!(0)),
            "field `data.assertion.evidence[0].pages[0].page`",
        ),
        refused(
            "a page of no width",
            pdf(&format!("{page}/width"), json!(0)),
            "field `data.assertion.evidence[0].pages[0].width`",
        ),
        refused(
            "a page turned by 45 degrees",
            pdf(&format!("{page}/rotation"), json!(45)),
            "field `data.assertion.evidence[0].pages[0].rotation`",
        ),
        refused(
            "a reading rotation of 360 degrees",
            pdf(&format!("{page}/reading_rotation"), json!(360)),
            "field `data.assertion.evidence[0].pages[0].reading_rotation`",
        ),
        refused(
            "a PDF entry with an element ID",
            pdf(&format!("{entry}/element_id"), json!("ix.1.40")),
            "unexpected field `data.assertion.evidence[0].element_id`",
        ),
        refused(
            "a PDF entry with a pointer",
            pdf(&format!("{entry}/pointer"), json!("/a")),
            "unexpected field `data.assertion.evidence[0].pointer`",
        ),
        refused(
            "a PDF entry with hidden",
            pdf(&format!("{entry}/hidden"), json!(false)),
            "unexpected field `data.assertion.evidence[0].hidden`",
        ),
        refused(
            "a PDF entry with a source line",
            pdf(&format!("{entry}/source_line"), json!(4)),
            "unexpected field `data.assertion.evidence[0].source_line`",
        ),
        refused(
            "a PDF entry worded by its key",
            {
                let body = without_member(fact(), &format!("{entry}/local_name_language"));
                with_member(body, &format!("{entry}/local_name_source"), json!("key"))
            },
            "field `data.assertion.evidence[0].local_name_source`",
        ),
        SweepCase::refused(
            "a wording language with the key as the wording",
            INLINE_FACT_READ,
            with_member(
                inline(),
                &format!("{entry}/local_name_language"),
                json!("sv"),
            ),
            "field `data.assertion.evidence[0].local_name_source`",
        ),
        refused(
            "an available image of another media type",
            pdf(&format!("{image}/media_type"), json!("image/webp")),
            "field `data.assertion.evidence[0].image.media_type`",
        ),
        refused(
            "an available image at three device pixels",
            pdf(&format!("{image}/dpr"), json!(3)),
            "field `data.assertion.evidence[0].image.dpr`",
        ),
        refused(
            "a maximum of four device pixels",
            pdf(&format!("{image}/max_dpr"), json!(4)),
            "field `data.assertion.evidence[0].image.max_dpr`",
        ),
        refused(
            "an image of no width",
            pdf(&format!("{image}/width"), json!(0)),
            "field `data.assertion.evidence[0].image.width`",
        ),
        refused(
            "an image of no footer",
            pdf(&format!("{image}/footer_height"), json!(0)),
            "field `data.assertion.evidence[0].image.footer_height`",
        ),
        refused(
            "a window on page 0",
            pdf(&format!("{image}/window/page"), json!(0)),
            "field `data.assertion.evidence[0].image.window.page`",
        ),
        refused(
            "a window of no height",
            pdf(&format!("{image}/window/h"), json!(0)),
            "field `data.assertion.evidence[0].image.window.h`",
        ),
        refused(
            "an empty highlights on an available image",
            pdf(&format!("{image}/highlights"), json!([])),
            "highlights",
        ),
        refused(
            "a highlight beyond the image",
            pdf(&format!("{image}/highlights/0/y"), json!(1.5)),
            "field `data.assertion.evidence[0].image.highlights[0].y`",
        ),
        refused(
            "a highlight of one rectangle",
            pdf(&format!("{image}/highlights/0/rects"), json!([rect])),
            "rects",
        ),
        SweepCase::refused(
            "an Inline XBRL entry with regions",
            INLINE_FACT_READ,
            with_member(inline(), &format!("{entry}/regions"), json!([])),
            "unexpected field `data.assertion.evidence[0].regions`",
        ),
        SweepCase::refused(
            "an Inline XBRL entry with pages",
            INLINE_FACT_READ,
            with_member(inline(), &format!("{entry}/pages"), json!([])),
            "unexpected field `data.assertion.evidence[0].pages`",
        ),
        SweepCase::refused(
            "an Inline XBRL entry with an image",
            INLINE_FACT_READ,
            with_member(
                inline(),
                &format!("{entry}/image"),
                json!({"status": "pending"}),
            ),
            "unexpected field `data.assertion.evidence[0].image`",
        ),
        SweepCase::refused(
            "an Inline XBRL entry with a text source",
            INLINE_FACT_READ,
            with_member(inline(), &format!("{entry}/text_source"), json!("ocr")),
            "unexpected field `data.assertion.evidence[0].text_source`",
        ),
        SweepCase::refused(
            "an Inline XBRL entry with a unit text",
            INLINE_FACT_READ,
            with_member(inline(), &format!("{entry}/unit_text"), json!("SEK")),
            "unexpected field `data.assertion.evidence[0].unit_text`",
        ),
        SweepCase::refused(
            "an Inline XBRL entry with a table",
            INLINE_FACT_READ,
            with_member(inline(), &format!("{entry}/table"), json!("t")),
            "unexpected field `data.assertion.evidence[0].table`",
        ),
        SweepCase::refused(
            "an Inline XBRL entry with a source line",
            INLINE_FACT_READ,
            with_member(inline(), &format!("{entry}/source_line"), json!(3)),
            "unexpected field `data.assertion.evidence[0].source_line`",
        ),
        SweepCase::refused(
            "an XBRL-XML entry with hidden",
            XBRL_FACT_READ,
            with_member(xbrl(), &format!("{entry}/hidden"), json!(false)),
            "unexpected field `data.assertion.evidence[0].hidden`",
        ),
        SweepCase::refused(
            "an XBRL-XML entry with a section heading",
            XBRL_FACT_READ,
            with_member(
                xbrl(),
                &format!("{entry}/section_heading"),
                json!("Resultat"),
            ),
            "unexpected field `data.assertion.evidence[0].section_heading`",
        ),
        SweepCase::refused(
            "an XBRL-XML entry with a page count",
            XBRL_FACT_READ,
            with_member(xbrl(), &format!("{entry}/page_count"), json!(2)),
            "unexpected field `data.assertion.evidence[0].page_count`",
        ),
        SweepCase::refused(
            "an XBRL-XML entry with a pointer",
            XBRL_FACT_READ,
            with_member(xbrl(), &format!("{entry}/pointer"), json!("/a")),
            "unexpected field `data.assertion.evidence[0].pointer`",
        ),
        SweepCase::refused(
            "an XBRL-XML entry scaled",
            XBRL_FACT_READ,
            with_member(xbrl(), &format!("{entry}/scale"), json!(3)),
            "field `data.assertion.evidence[0].scale`",
        ),
        SweepCase::refused(
            "a source line 0",
            XBRL_FACT_READ,
            with_member(xbrl(), &format!("{entry}/source_line"), json!(0)),
            "field `data.assertion.evidence[0].source_line`",
        ),
        SweepCase::refused(
            "a JSON pointer entry with an element ID",
            REGISTER_FACT_READ,
            with_member(register(), &format!("{entry}/element_id"), json!("e1")),
            "unexpected field `data.assertion.evidence[0].element_id`",
        ),
        SweepCase::refused(
            "a JSON pointer entry with an XPath",
            REGISTER_FACT_READ,
            with_member(register(), &format!("{entry}/xpath"), json!("/a")),
            "unexpected field `data.assertion.evidence[0].xpath`",
        ),
        SweepCase::refused(
            "a JSON pointer entry with hidden",
            REGISTER_FACT_READ,
            with_member(register(), &format!("{entry}/hidden"), json!(false)),
            "unexpected field `data.assertion.evidence[0].hidden`",
        ),
        SweepCase::refused(
            "a JSON pointer entry with a source line",
            REGISTER_FACT_READ,
            with_member(register(), &format!("{entry}/source_line"), json!(1)),
            "unexpected field `data.assertion.evidence[0].source_line`",
        ),
        SweepCase::refused(
            "a JSON pointer entry with a section heading",
            REGISTER_FACT_READ,
            with_member(register(), &format!("{entry}/section_heading"), json!("x")),
            "unexpected field `data.assertion.evidence[0].section_heading`",
        ),
        SweepCase::refused(
            "a JSON pointer entry with an image",
            REGISTER_FACT_READ,
            with_member(
                register(),
                &format!("{entry}/image"),
                json!({"status": "pending"}),
            ),
            "unexpected field `data.assertion.evidence[0].image`",
        ),
        SweepCase::refused(
            "a JSON pointer entry scaled",
            REGISTER_FACT_READ,
            with_member(register(), &format!("{entry}/scale"), json!(3)),
            "field `data.assertion.evidence[0].scale`",
        ),
        SweepCase::refused(
            "an entry of an unknown kind without its display value",
            REGISTER_FACT_READ,
            without_member(
                with_member(register(), &format!("{entry}/kind"), json!("csv_cell")),
                &format!("{entry}/display_value"),
            ),
            "missing field `data.assertion.evidence[0].display_value`",
        ),
        SweepCase::readable(
            "timestamps with a fraction and an offset, a leap day",
            FACT_READ,
            {
                let body = pdf(
                    &format!("{trace}/asserted_at"),
                    json!("2026-04-18T08:02:41.123456+02:00"),
                );
                let body = with_member(
                    body,
                    &format!("{entry}/observed_at"),
                    json!("2026-04-18t06:01:12.5z"),
                );
                with_member(
                    body,
                    &format!("{trace}/valid_time"),
                    json!({"kind": "interval", "from": "2024-01-01", "to": "2024-02-29"}),
                )
            },
        ),
        SweepCase::readable(
            "rectangles and a quadrilateral",
            FACT_READ,
            with_member(
                financial_fact_with_rectangles(),
                &format!("{region}/quads"),
                json!([[0.6182, 0.4127, 0.7013, 0.4127, 0.7013, 0.4246, 0.6182, 0.4246]]),
            ),
        ),
    ];
    cases.push(SweepCase::readable(
        "a hidden Inline XBRL fact without its display value",
        INLINE_FACT_READ,
        {
            let body = with_member(inline(), &format!("{entry}/hidden"), json!(true));
            without_member(body, &format!("{entry}/display_value"))
        },
    ));
    let failures = sweep_failures(cases, "facts").await;
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A closed stdout while the saved file's record is written is the CLI's
/// closed-pipe path, exit 0, in every mode: the verified file is in place,
/// so a script that stops reading early sees no failure and a retry without
/// `--force` is not needed.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_image_record_to_a_closed_pipe_exits_0_with_the_file_saved() {
    let (base_url, _capture, server) = spawn_image_fixture(vec![png_reply(&EVIDENCE_PNG)]).await;
    let directory = image_directory();
    let mut failures = Vec::new();
    for mode in ["json", "jsonl", "csv", "table", "quiet"] {
        let path = directory.join(format!("{mode}.png"));
        let path = path.to_str().unwrap().to_owned();
        let mut arguments: Vec<&str> = if mode == "quiet" {
            vec!["--quiet"]
        } else {
            vec!["--output", mode]
        };
        arguments.extend([
            "facts",
            "evidence-image",
            PDF_FACT_ID,
            EVIDENCE_ID,
            "--out",
            &path,
        ]);
        let output = run_cgd_into_a_closed_pipe(&base_url, &arguments);
        let saved = std::fs::read(&path).ok();
        if output.status.code() != Some(0)
            || stderr(&output).contains("error:")
            || saved.as_deref() != Some(&EVIDENCE_PNG[..])
        {
            failures.push(format!(
                "{mode}: exit {:?}, saved {:?} bytes; stderr: {}",
                output.status.code(),
                saved.map(|bytes| bytes.len()),
                stderr(&output).replace('\n', " | ")
            ));
        }
    }
    server.abort();
    let _ = std::fs::remove_dir_all(&directory);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The configuration root an image test gives `cgd` is reserved by that
/// test alone: a directory already at the next names, as one an earlier
/// process with the same PID left, is never handed to the child, so the
/// test's recursive cleanup leaves it and its file in place.
#[test]
fn image_runs_never_remove_an_existing_configuration_directory() {
    let next = TEST_DIRECTORY_SEQUENCE.load(Ordering::Relaxed);
    let planted = (next..next + 64)
        .map(|sequence| {
            let directory = std::env::temp_dir()
                .join(format!("cgd-contract-{}-{sequence}", std::process::id()));
            match std::fs::create_dir(&directory) {
                Ok(()) => {
                    std::fs::write(directory.join("kept"), b"not this test's").unwrap();
                    Some(directory)
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => None,
                Err(error) => panic!("{error}"),
            }
        })
        .collect::<Vec<_>>();
    let output = run_image(
        "http://127.0.0.1:9/",
        &["fact_not-an-id", EVIDENCE_ID, "--out", "-"],
        &[],
    );
    let mut lost = Vec::new();
    for directory in planted.iter().flatten() {
        if std::fs::read(directory.join("kept")).ok().as_deref() != Some(&b"not this test's"[..]) {
            lost.push(directory.display().to_string());
        }
        let _ = std::fs::remove_dir_all(directory);
    }
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(lost.is_empty(), "removed {lost:?}");
}

/// The response-level notices are written once the response is checked and
/// before stdout, so a consumer that closes its pipe before reading still
/// gets them: the list's incomplete-page and withheld notices and the
/// statement's lifecycle notice, in every mode.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_notices_reach_stderr_when_stdout_is_closed() {
    let mut page = financial_fixture(FINANCIAL_STATEMENT_LIST);
    page["has_more"] = json!(true);
    let mut withdrawn = financial_fixture(FINANCIAL_STATEMENT);
    withdrawn["data"]["lifecycle"]["status"] = json!("withdrawn");
    let (list_url, _list_capture, list_server) =
        spawn_fixture(FINANCIALS_ROUTE, StatusCode::OK, page).await;
    let (statement_url, _capture, statement_server) =
        spawn_fixture(STATEMENT_ROUTE, StatusCode::OK, withdrawn).await;
    let modes: [&[&str]; 5] = [
        &["--output", "json"],
        &["--output", "jsonl"],
        &["--output", "csv"],
        &["--output", "table"],
        &["--quiet"],
    ];
    let mut outputs = Vec::new();
    for mode in modes {
        let list = [mode, &["financials", "list", COMPANY_ID]].concat();
        let statement = [mode, &["financials", "get", INCOME_STATEMENT_ID]].concat();
        outputs.push((
            mode,
            run_cgd_into_a_closed_pipe(&list_url, &list),
            run_cgd_into_a_closed_pipe(&statement_url, &statement),
        ));
    }
    list_server.abort();
    statement_server.abort();

    for (mode, list, statement) in outputs {
        assert_eq!(
            notices(&list),
            [
                "notice: more statements exist than were returned with --limit 100; a higher --limit (at most 200) may return more",
                WITHHELD_NOTICE,
            ],
            "list {mode:?}: {}",
            stderr(&list)
        );
        assert_eq!(
            notices(&statement),
            [LIFECYCLE_NOTICE],
            "get {mode:?}: {}",
            stderr(&statement)
        );
    }
}

const BIDI_NAME: &str = "Example \u{202e}yO\u{202c} \u{2066}AB\u{2069}";
const ESCAPED_BIDI_NAME: &str = "Example \\u{202e}yO\\u{202c} \\u{2066}AB\\u{2069}";

fn is_bidi_control(character: char) -> bool {
    matches!(
        character,
        '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
    )
}

/// Filed wording and a source's terms with a bidi override and an isolate.
fn bidi_wording_statement() -> Value {
    let mut statement = financial_fixture(FINANCIAL_STATEMENT);
    statement["data"]["line_items"][0]["local_name"] = json!(BIDI_NAME);
    statement["data"]["sources"][0]["attribution"] = json!(BIDI_NAME);
    statement
}

fn bidi_source_list() -> Value {
    let mut page = financial_fixture(FINANCIAL_STATEMENT_LIST);
    page["data"][0]["sources"][0]["source"]["system"] = json!(BIDI_NAME);
    page
}

/// Bidi formatting characters can reorder how a row reads, so the tables
/// escape them as control characters are escaped; JSON, and CSV through a
/// pipe, keep them as served.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_tables_escape_bidi_controls() {
    let (statement_url, _capture, statement_server) =
        spawn_fixture(STATEMENT_ROUTE, StatusCode::OK, bidi_wording_statement()).await;
    let (list_url, _list_capture, list_server) =
        spawn_fixture(FINANCIALS_ROUTE, StatusCode::OK, bidi_source_list()).await;
    let statement = |format: &'static str| {
        run_cgd(
            &statement_url,
            ["--output", format, "financials", "get", INCOME_STATEMENT_ID],
        )
    };
    let list = |format: &'static str| {
        run_cgd(
            &list_url,
            ["--output", format, "financials", "list", COMPANY_ID],
        )
    };
    let outputs = [
        (
            statement("table"),
            statement("json"),
            statement("csv"),
            2,
            &["/line_items/0/local_name", "/sources/0/attribution"][..],
        ),
        (
            list("table"),
            list("json"),
            list("csv"),
            1,
            &["/data/0/sources/0/source/system"][..],
        ),
    ];
    statement_server.abort();
    list_server.abort();

    for (table, json_output, csv_output, in_table, pointers) in outputs {
        for output in [&table, &json_output, &csv_output] {
            assert_eq!(output.status.code(), Some(0), "{}", stderr(output));
        }
        let table = String::from_utf8(table.stdout).unwrap();
        assert!(
            !table.chars().any(is_bidi_control),
            "human table contains bidi controls: {table:?}"
        );
        assert_eq!(
            table.matches(ESCAPED_BIDI_NAME).count(),
            in_table,
            "{table}"
        );
        let value: Value = serde_json::from_slice(&json_output.stdout).unwrap();
        for pointer in pointers {
            assert_eq!(value.pointer(pointer).unwrap(), BIDI_NAME, "{pointer}");
        }
        let csv = String::from_utf8(csv_output.stdout).unwrap();
        assert_eq!(csv.matches(BIDI_NAME).count(), 1, "{csv:?}");
        assert!(!csv.contains(ESCAPED_BIDI_NAME), "{csv:?}");
    }
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_csv_escapes_bidi_controls_on_a_tty() {
    if Command::new("script").arg("--version").output().is_err() {
        return;
    }
    let (statement_url, _capture, statement_server) =
        spawn_fixture(STATEMENT_ROUTE, StatusCode::OK, bidi_wording_statement()).await;
    let (list_url, _list_capture, list_server) =
        spawn_fixture(FINANCIALS_ROUTE, StatusCode::OK, bidi_source_list()).await;
    let outputs = [
        run_cgd_in_pty(
            &statement_url,
            ["--output", "csv", "financials", "get", INCOME_STATEMENT_ID],
        ),
        run_cgd_in_pty(
            &list_url,
            ["--output", "csv", "financials", "list", COMPANY_ID],
        ),
    ];
    statement_server.abort();
    list_server.abort();

    for output in outputs {
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let terminal = String::from_utf8(output.stdout).unwrap();
        assert!(
            !terminal.chars().any(is_bidi_control),
            "bidi controls reached the terminal: {terminal:?}"
        );
        assert_eq!(
            terminal.matches(ESCAPED_BIDI_NAME).count(),
            1,
            "{terminal:?}"
        );
    }
}

/// Where each expected cell starts in a table row, in display cells.
fn display_offsets(row: &str, cells: &[&str]) -> Vec<usize> {
    let mut offsets = Vec::new();
    let mut searched = 0;
    for cell in cells {
        let start = searched
            + row[searched..].find(cell).unwrap_or_else(|| {
                panic!("{cell:?} is not in {row:?}");
            });
        offsets.push(unicode_width::UnicodeWidthStr::width(&row[..start]));
        searched = start + cell.len();
    }
    offsets
}

/// A long cell widens its column instead of moving the cells after it: an
/// open kind in the list; a long negative amount, a conflicting line with
/// two fact IDs, a clipped caption, a wide caption and an escaped caption in
/// a statement; a long absent key, a clipped name, a wide name and a name
/// with escaped bidi isolates in its absent keys. Amounts, fact IDs and
/// absent keys are printed whole.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_tables_keep_their_columns_aligned() {
    const AMOUNT: &str = "-123456789012345678901234567890.000012300";
    let mut page = financial_fixture(FINANCIAL_STATEMENT_LIST);
    page["data"][0]["kind"] = json!("cash_flow_statement");
    let mut statement = financial_fixture(FINANCIAL_STATEMENT);
    let lines = &mut statement["data"]["line_items"];
    lines[0]["value"] = json!(AMOUNT);
    lines[1]["name"] = json!("Operating profit or loss for the financial year");
    lines[1]["local_name"] = json!("営業利益（損失）");
    lines[2]["local_name"] = json!("Voitto \u{1b}[31m ennen veroja");
    lines[3]["conflicting_fact_ids"] = json!([
        "fact_50xgvg7x8f51qpjyvfkp7zp3wg",
        "fact_10zrp03205cpxgn282wgkmvkz1"
    ]);
    statement["data"]["absent_line_items"] = json!([
        {
            "key": "total_assets_less_current_liabilities",
            "name": "Total assets less current liabilities",
            "reason": "not_found"
        },
        { "key": "cash_and_cash_equivalents", "name": "現金預金", "reason": "not_found" },
        {
            "key": "inventories",
            "name": "\u{2066}Vaihto-omaisuus\u{2069}",
            "reason": "not_applicable"
        }
    ]);
    let (list_url, _list_capture, list_server) =
        spawn_fixture(FINANCIALS_ROUTE, StatusCode::OK, page).await;
    let (statement_url, _capture, statement_server) =
        spawn_fixture(STATEMENT_ROUTE, StatusCode::OK, statement).await;
    let list_output = run_cgd(
        &list_url,
        ["--output", "table", "financials", "list", COMPANY_ID],
    );
    let statement_output = run_cgd(
        &statement_url,
        [
            "--output",
            "table",
            "financials",
            "get",
            INCOME_STATEMENT_ID,
        ],
    );
    list_server.abort();
    statement_server.abort();

    let list = String::from_utf8(list_output.stdout).unwrap();
    let rows = list.lines().skip(2).collect::<Vec<_>>();
    let expected: [[&str; 7]; 5] = [
        [
            "FINANCIAL ID",
            "KIND",
            "SCOPE",
            "PERIOD",
            "CURRENCY",
            "COMPARATIVE",
            "SOURCE",
        ],
        [
            INCOME_STATEMENT_ID,
            "cash_flow_statement",
            "company",
            "2025-01-01..2025-12-31",
            "EUR",
            "2024-01-01..2024-12-31",
            "prh 2026-04-17",
        ],
        [
            BALANCE_SHEET_ID,
            "balance_sheet",
            "company",
            "at 2025-12-31",
            "EUR",
            "at 2024-12-31",
            "prh 2026-04-17",
        ],
        [
            "fin_2d5g8k1p4s7w0a3c6f9j2n5r8v",
            "income_statement",
            "company",
            "2024-01-01..2024-12-31",
            "EUR",
            "2023-01-01..2023-12-31",
            "prh 2025-04-22",
        ],
        [
            "fin_5tt6vyzbyd0x8wwagjq7q3pcz0",
            "balance_sheet",
            "company",
            "at 2024-12-31",
            "EUR",
            "at 2023-12-31",
            "prh 2025-04-22",
        ],
    ];
    assert_eq!(rows.len(), expected.len(), "{list}");
    let header = display_offsets(rows[0], &expected[0]);
    for (row, cells) in rows.iter().zip(&expected) {
        assert_eq!(display_offsets(row, cells), header, "{list}");
    }

    let table = String::from_utf8(statement_output.stdout).unwrap();
    let rows = table
        .lines()
        .skip_while(|row| !row.starts_with("KEY "))
        .take_while(|row| !row.is_empty())
        .collect::<Vec<_>>();
    let expected: [[&str; 7]; 5] = [
        [
            "KEY",
            "NAME",
            "LOCAL NAME",
            "VALUE",
            "COMPARATIVE",
            "FACT ID",
            "EVIDENCE",
        ],
        [
            "revenue",
            "Revenue",
            "Liikevaihto",
            AMOUNT,
            "39870000",
            "fact_01d4g7k0p3s6w9z2c5f8j1n4r7",
            "p.4",
        ],
        [
            "operating_profit",
            "Operating profit or loss…",
            "営業利益（損失）",
            "-346000",
            "1205000",
            "fact_03f6j9n2r5v8y1b4e7h0m3q6t9",
            "p.4",
        ],
        [
            "profit_before_tax",
            "Profit before tax",
            "Voitto \\u{1b}[31m ennen veroja",
            "n/a",
            "1100000",
            "n/a",
            "n/a",
        ],
        [
            "profit_after_tax",
            "Profit for the period",
            "profit_after_tax",
            "conflicting",
            "n/a",
            "fact_50xgvg7x8f51qpjyvfkp7zp3wg, fact_10zrp03205cpxgn282wgkmvkz1",
            "n/a",
        ],
    ];
    assert_eq!(rows.len(), expected.len(), "{table}");
    let header = display_offsets(rows[0], &expected[0]);
    for (row, cells) in rows.iter().zip(&expected) {
        assert_eq!(display_offsets(row, cells), header, "{table}");
    }

    let rows = table
        .lines()
        .skip_while(|row| !row.starts_with("ABSENT KEY "))
        .collect::<Vec<_>>();
    let expected: [[&str; 3]; 4] = [
        ["ABSENT KEY", "NAME", "REASON"],
        [
            "total_assets_less_current_liabilities",
            "Total assets less curren…",
            "not_found",
        ],
        ["cash_and_cash_equivalents", "現金預金", "not_found"],
        [
            "inventories",
            "\\u{2066}Vaihto-omaisuus\\u{2069}",
            "not_applicable",
        ],
    ];
    assert_eq!(rows.len(), expected.len(), "{table}");
    let header = display_offsets(rows[0], &expected[0]);
    for (row, cells) in rows.iter().zip(&expected) {
        assert_eq!(display_offsets(row, cells), header, "{table}");
    }
}

const LIFECYCLE_NOTICE: &str = "notice: statement lifecycle withdrawn is unrecognized; do not rely on this statement's content";

/// `active` is the only lifecycle served. Another is one stderr notice in
/// every mode, escaped for the terminal, and stdout and the exit stay as
/// for an active statement.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_get_flags_a_lifecycle_it_does_not_recognize() {
    let mut withdrawn = financial_fixture(FINANCIAL_STATEMENT);
    withdrawn["data"]["lifecycle"]["status"] = json!("withdrawn");
    let mut controlled = financial_fixture(FINANCIAL_STATEMENT);
    controlled["data"]["lifecycle"]["status"] = json!("with\u{202e}drawn\u{1b}");
    let (active_url, _active_capture, active_server) = spawn_fixture(
        STATEMENT_ROUTE,
        StatusCode::OK,
        financial_fixture(FINANCIAL_STATEMENT),
    )
    .await;
    let (withdrawn_url, _capture, withdrawn_server) =
        spawn_fixture(STATEMENT_ROUTE, StatusCode::OK, withdrawn.clone()).await;
    let (controlled_url, _controlled_capture, controlled_server) =
        spawn_fixture(STATEMENT_ROUTE, StatusCode::OK, controlled).await;
    let active = financials_in_every_mode(&active_url, "get", INCOME_STATEMENT_ID);
    let unrecognized = financials_in_every_mode(&withdrawn_url, "get", INCOME_STATEMENT_ID);
    let escaped = run_cgd(
        &controlled_url,
        ["--output", "csv", "financials", "get", INCOME_STATEMENT_ID],
    );
    active_server.abort();
    withdrawn_server.abort();
    controlled_server.abort();

    for ((mode, active), (_, unrecognized)) in active.iter().zip(&unrecognized) {
        assert_eq!(active.status.code(), Some(0), "{mode}: {}", stderr(active));
        assert!(notices(active).is_empty(), "{mode}: {}", stderr(active));
        assert_eq!(
            unrecognized.status.code(),
            Some(0),
            "{mode}: {}",
            stderr(unrecognized)
        );
        assert_eq!(notices(unrecognized), [LIFECYCLE_NOTICE], "{mode}");
        match *mode {
            "csv" | "quiet" => assert_eq!(unrecognized.stdout, active.stdout, "{mode}"),
            "table" => assert_eq!(
                String::from_utf8_lossy(&unrecognized.stdout),
                String::from_utf8_lossy(&active.stdout).replace(
                    "lifecycle            active\n",
                    "lifecycle            withdrawn\n"
                )
            ),
            _ => assert_eq!(
                serde_json::from_slice::<Value>(&unrecognized.stdout).unwrap(),
                withdrawn["data"],
                "{mode}"
            ),
        }
    }
    assert_eq!(escaped.status.code(), Some(0), "{}", stderr(&escaped));
    assert_eq!(
        notices(&escaped),
        ["notice: statement lifecycle with\\u{202e}drawn\\u{1b} is unrecognized; do not rely on this statement's content"]
    );
}

/// `--kind` is sent as given, and the API decides which kinds it serves: a
/// kind it refuses is its 400 and exits 2 after one request, and a served
/// kind this version has never seen, read from a list, filters the next.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_list_sends_the_kind_as_given() {
    let mut page = financial_fixture(FINANCIAL_STATEMENT_LIST);
    page["data"] = json!([page["data"][0].clone()]);
    page["data"][0]["kind"] = json!("ifrs17_statement");
    let served_page = page.clone();
    let capture = Capture::default();
    let recorder = capture.clone();
    let handler =
        move |uri: Uri, headers: HeaderMap, Query(query): Query<HashMap<String, String>>| {
            recorder.record("GET", uri.to_string(), &headers, Vec::new());
            let served = query
                .get("kind")
                .is_none_or(|kind| kind == "ifrs17_statement");
            let (status, body) = if served {
                (StatusCode::OK, served_page.clone())
            } else {
                (
                    StatusCode::BAD_REQUEST,
                    problem(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "Invalid request",
                        "query parameters are not valid for this operation: kind",
                    ),
                )
            };
            let mut response_headers = HeaderMap::new();
            response_headers.insert("x-request-id", REQUEST_ID.parse().unwrap());
            async move { (status, response_headers, Json(body)) }
        };
    let (base_url, server) = spawn(Router::new().route(FINANCIALS_ROUTE, get(handler))).await;
    let refused = run_cgd(
        &base_url,
        [
            "--output",
            "json",
            "financials",
            "list",
            COMPANY_ID,
            "--kind",
            "Cash-Flow",
        ],
    );
    let listed = run_cgd(
        &base_url,
        ["--output", "json", "financials", "list", COMPANY_ID],
    );
    let kind = serde_json::from_slice::<Value>(&listed.stdout).unwrap()["data"][0]["kind"]
        .as_str()
        .unwrap()
        .to_owned();
    let filtered = run_cgd_arguments(
        &base_url,
        &[
            "--output",
            "json",
            "financials",
            "list",
            COMPANY_ID,
            "--kind",
            kind.as_str(),
        ],
    );
    server.abort();

    assert_eq!(refused.status.code(), Some(2), "{}", stderr(&refused));
    assert!(refused.stdout.is_empty());
    assert!(
        stderr(&refused).contains(
            "error: Invalid request: query parameters are not valid for this operation: kind\n"
        ),
        "{}",
        stderr(&refused)
    );
    assert_eq!(listed.status.code(), Some(0), "{}", stderr(&listed));
    assert_eq!(kind, "ifrs17_statement");
    assert_eq!(filtered.status.code(), Some(0), "{}", stderr(&filtered));
    assert_eq!(
        serde_json::from_slice::<Value>(&filtered.stdout).unwrap(),
        page
    );
    let requests = capture.0.lock().unwrap();
    assert_eq!(
        requests
            .iter()
            .map(|request| request.path.as_str())
            .collect::<Vec<_>>(),
        [
            format!("/v1/companies/{COMPANY_ID}/financials?limit=100&kind=Cash-Flow"),
            format!("/v1/companies/{COMPANY_ID}/financials?limit=100"),
            format!("/v1/companies/{COMPANY_ID}/financials?limit=100&kind=ifrs17_statement"),
        ]
    );
}

/// `facts get` in each of the five modes, labelled.
fn facts_in_every_mode(base_url: &str, fact_id: &str) -> Vec<(&'static str, Output)> {
    let mut outputs = ["json", "jsonl", "csv", "table"]
        .map(|format| (format, run_fact(base_url, format, fact_id)))
        .to_vec();
    outputs.push((
        "quiet",
        run_cgd(base_url, ["--quiet", "facts", "get", fact_id]),
    ));
    outputs
}

/// The appended columns of a financial fact: the `fact` record's, then the
/// `evidence` record's.
const FINANCIAL_FACT_APPENDED_COLUMNS: &str = "amount,currency,accuracy_basis,decimals,reporting_scope,statement_ids,evidence_id,evidence_kind,evidence_document_id,evidence_display_value,evidence_scale,evidence_negated,evidence_amount,evidence_decimals,evidence_local_name,evidence_local_name_source,evidence_section_heading,evidence_element_id,evidence_xpath,evidence_pointer,evidence_table,evidence_row,evidence_column,evidence_page,evidence_image_status";

/// Example E, a fact read from a PDF filing, in every format: JSON and
/// JSONL are the fact as served; CSV keeps the 53 columns of every fact in
/// their positions and appends the financial ones, with one `fact` record
/// and one `evidence` record and no `event` record; the table prints the
/// trace, the value and the statement, then one block per evidence entry
/// with its regions, page and image; `--quiet` prints the ID. No notice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_financial_fact_follows_the_public_contract_in_every_format() {
    let (base_url, capture, server) = spawn_fixture(
        FACT_ROUTE,
        StatusCode::OK,
        financial_fixture(FINANCIAL_FACT),
    )
    .await;
    let outputs = facts_in_every_mode(&base_url, PDF_FACT_ID);
    server.abort();

    assert_eq!(capture.len(), 5);
    assert_eq!(capture.first().path, format!("/v1/facts/{PDF_FACT_ID}"));
    for (mode, output) in &outputs {
        assert_eq!(output.status.code(), Some(0), "{mode}: {}", stderr(output));
        assert!(notices(output).is_empty(), "{mode}: {}", stderr(output));
    }
    let served = financial_fixture(FINANCIAL_FACT)["data"].clone();
    let [json, jsonl, csv, table, quiet]: [Vec<u8>; 5] = outputs
        .into_iter()
        .map(|(_, output)| output.stdout)
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&json).unwrap(), served);
    let jsonl = String::from_utf8(jsonl).unwrap();
    assert_eq!(jsonl.lines().count(), 1);
    assert_eq!(serde_json::from_str::<Value>(&jsonl).unwrap(), served);
    assert_eq!(
        FACT_CSV_HEADER,
        format!("{FIRST_53_FACT_CSV_COLUMNS},{FINANCIAL_FACT_APPENDED_COLUMNS}\n")
    );
    assert_eq!(
        String::from_utf8(csv).unwrap(),
        format!("{FACT_CSV_HEADER}{FINANCIAL_FACT_CSV_RECORDS}")
    );
    assert_eq!(String::from_utf8(table).unwrap(), FINANCIAL_FACT_TABLE);
    assert_eq!(
        String::from_utf8(quiet).unwrap(),
        format!("{PDF_FACT_ID}\n")
    );
}

/// Examples F to H: two Inline XBRL entries of one value, an XBRL-XML entry
/// and a register JSON entry. Each CSV `evidence` record fills the locator
/// columns of its kind and leaves the page and image status empty; each
/// table block prints the locator its kind carries.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_prints_each_financial_evidence_kind() {
    let cases = [
        (
            FINANCIAL_FACT_INLINE_XBRL,
            INLINE_FACT_ID,
            FINANCIAL_FACT_INLINE_XBRL_CSV_RECORDS,
            &["element ID           ix.1.40", "hidden               no"][..],
        ),
        (
            FINANCIAL_FACT_XBRL,
            XBRL_FACT_ID,
            FINANCIAL_FACT_XBRL_CSV_RECORDS,
            &[
                "XPath                /xbrli:xbrl/itcc-ci:ValoreProduzioneRicaviVenditePrestazioni[1]",
                "source line          212",
            ][..],
        ),
        (
            FINANCIAL_FACT_REGISTER_DATA,
            REGISTER_FACT_ID,
            FINANCIAL_FACT_REGISTER_DATA_CSV_RECORDS,
            &["pointer              /podatki/porocilo/postavke/T047"][..],
        ),
    ];
    for (fixture, fact_id, records, locator_lines) in cases {
        let (base_url, _capture, server) =
            spawn_fixture(FACT_ROUTE, StatusCode::OK, financial_fixture(fixture)).await;
        let outputs = facts_in_every_mode(&base_url, fact_id);
        server.abort();

        for (mode, output) in &outputs {
            assert_eq!(
                output.status.code(),
                Some(0),
                "{fact_id} {mode}: {}",
                stderr(output)
            );
            assert!(notices(output).is_empty(), "{fact_id} {mode}");
        }
        let served = financial_fixture(fixture)["data"].clone();
        assert_eq!(
            serde_json::from_slice::<Value>(&outputs[0].1.stdout).unwrap(),
            served
        );
        assert_eq!(
            String::from_utf8(outputs[2].1.stdout.clone()).unwrap(),
            format!("{FACT_CSV_HEADER}{records}")
        );
        let table = String::from_utf8(outputs[3].1.stdout.clone()).unwrap();
        if fact_id == INLINE_FACT_ID {
            assert_eq!(table, FINANCIAL_FACT_INLINE_XBRL_TABLE);
        }
        for line in locator_lines {
            assert!(
                table.lines().any(|row| row == *line),
                "{fact_id}: {line}\n{table}"
            );
        }
        for absent in ["region ", "page size ", "image ", "EVENT"] {
            assert!(!table.contains(absent), "{fact_id}: {absent}\n{table}");
        }
        assert_eq!(
            String::from_utf8(outputs[4].1.stdout.clone()).unwrap(),
            format!("{fact_id}\n")
        );
    }
}

/// The members every evidence entry carries (`amount`, `scale`, `negated`
/// among them), whatever its kind, the members of the four known kinds, an
/// available image's representation, a known valid time's dates and a
/// current fact's statements are required: without one, a response exits
/// 70 naming the member, with nothing on stdout, in every mode. Each
/// control makes the same deletion under a kind or status this version
/// does not know, and reads as served; the display value is the schema's
/// for every kind but a hidden Inline XBRL fact, so it is no control's
/// deletion.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_refuses_a_financial_fact_without_its_members() {
    let entry = "/data/assertion/evidence/0";
    // (fixture, members to set first, member to delete, expected message)
    let mut refused: Vec<RefusedMemberCase> = vec![
        (FINANCIAL_FACT, vec![], format!("{entry}/amount"), "missing field `amount`".to_owned()),
        (FINANCIAL_FACT, vec![], format!("{entry}/scale"), "missing field `scale`".to_owned()),
        (FINANCIAL_FACT, vec![], format!("{entry}/negated"), "missing field `negated`".to_owned()),
        (
            FINANCIAL_FACT,
            vec![(format!("{entry}/kind"), json!("pdf_page_region_v2"))],
            format!("{entry}/amount"),
            "missing field `amount`".to_owned(),
        ),
        (
            FINANCIAL_FACT,
            vec![],
            "/data/assertion/statements".to_owned(),
            "missing field `data.assertion.statements` (required for a current fact)".to_owned(),
        ),
        (
            FINANCIAL_FACT,
            vec![],
            "/data/assertion/evidence".to_owned(),
            "missing field `evidence`".to_owned(),
        ),
        (
            FINANCIAL_FACT,
            vec![],
            "/data/assertion/valid_time/to".to_owned(),
            "missing field `data.assertion.valid_time.to` (required for an interval valid time)"
                .to_owned(),
        ),
        (
            FINANCIAL_FACT,
            vec![],
            format!("{entry}/image/window"),
            "missing field `data.assertion.evidence[0].image.window` (required for an available image)"
                .to_owned(),
        ),
        (
            FINANCIAL_FACT_INLINE_XBRL,
            vec![],
            format!("{entry}/hidden"),
            "missing field `data.assertion.evidence[0].hidden` (required for inline_xbrl_element)"
                .to_owned(),
        ),
        (
            FINANCIAL_FACT_INLINE_XBRL,
            vec![],
            "/data/assertion/evidence/1/display_value".to_owned(),
            "missing field `data.assertion.evidence[1].display_value` (required for inline_xbrl_element)"
                .to_owned(),
        ),
        (
            FINANCIAL_FACT_XBRL,
            vec![],
            format!("{entry}/display_value"),
            "missing field `data.assertion.evidence[0].display_value` (required for xbrl_xml_element)"
                .to_owned(),
        ),
        (
            FINANCIAL_FACT_REGISTER_DATA,
            vec![],
            format!("{entry}/display_value"),
            "missing field `data.assertion.evidence[0].display_value` (required for json_pointer)"
                .to_owned(),
        ),
        (
            FINANCIAL_FACT_REGISTER_DATA,
            vec![
                (format!("{entry}/table"), json!("T047")),
                (format!("{entry}/row"), json!("12")),
            ],
            format!("{entry}/pointer"),
            "missing field `data.assertion.evidence[0].column` (required with the other parts of a table location)"
                .to_owned(),
        ),
    ];
    for member in [
        "display_value",
        "period_heading",
        "text_source",
        "page_count",
        "regions",
        "pages",
        "image",
    ] {
        refused.push((
            FINANCIAL_FACT,
            vec![],
            format!("{entry}/{member}"),
            format!(
                "missing field `data.assertion.evidence[0].{member}` (required for pdf_page_region)"
            ),
        ));
    }
    for (fixture, settings, deleted, message) in refused {
        let mut body = financial_fixture(fixture);
        for (pointer, value) in &settings {
            set_member(&mut body, pointer, value.clone());
        }
        remove_member(&mut body, &deleted);
        let fact_id = body["data"]["id"].as_str().unwrap().to_owned();
        let (base_url, capture, server) = spawn_fixture(FACT_ROUTE, StatusCode::OK, body).await;
        let outputs = facts_in_every_mode(&base_url, &fact_id);
        server.abort();

        assert_eq!(capture.len(), 5);
        for (mode, output) in outputs {
            let what = format!("without {deleted}, {mode}: {}", stderr(&output));
            assert_eq!(output.status.code(), Some(70), "{what}");
            assert!(output.stdout.is_empty(), "{what}");
            assert!(stderr(&output).contains(&message), "{what}");
        }
    }

    let mut empty = financial_fixture(FINANCIAL_FACT);
    empty["data"]["assertion"]["evidence"] = json!([]);
    let mut regions = financial_fixture(FINANCIAL_FACT);
    regions["data"]["assertion"]["evidence"][0]["regions"] = json!([]);
    for (body, message) in [
        (empty, "empty field `evidence`"),
        (
            regions,
            "missing field `data.assertion.evidence[0].regions` (required for pdf_page_region)",
        ),
    ] {
        let (base_url, _capture, server) = spawn_fixture(FACT_ROUTE, StatusCode::OK, body).await;
        let outputs = facts_in_every_mode(&base_url, PDF_FACT_ID);
        server.abort();
        for (mode, output) in outputs {
            assert_eq!(
                output.status.code(),
                Some(70),
                "{mode}: {}",
                stderr(&output)
            );
            assert!(output.stdout.is_empty());
            assert!(
                stderr(&output).contains(message),
                "{mode}: {}",
                stderr(&output)
            );
        }
    }

    // The same deletions under a kind, status or valid time this version
    // does not know; a hidden Inline XBRL fact has no printed value; a
    // superseded fact names no statement.
    let readable: Vec<ReadableMemberCase> = vec![
        (
            FINANCIAL_FACT,
            vec![(format!("{entry}/kind"), json!("pdf_page_region_v2"))],
            [
                "period_heading",
                "text_source",
                "page_count",
                "regions",
                "pages",
            ]
            .map(|member| format!("{entry}/{member}"))
            .to_vec(),
        ),
        (
            FINANCIAL_FACT,
            vec![(format!("{entry}/image/status"), json!("withdrawn"))],
            vec![
                format!("{entry}/image/window"),
                format!("{entry}/image/width"),
            ],
        ),
        (
            FINANCIAL_FACT,
            vec![("/data/assertion/status".to_owned(), json!("superseded"))],
            vec!["/data/assertion/statements".to_owned()],
        ),
        (
            FINANCIAL_FACT,
            vec![("/data/assertion/status".to_owned(), json!("restated"))],
            vec!["/data/assertion/statements".to_owned()],
        ),
        (
            FINANCIAL_FACT,
            vec![(
                "/data/assertion/valid_time/kind".to_owned(),
                json!("period"),
            )],
            vec!["/data/assertion/valid_time/to".to_owned()],
        ),
        (
            FINANCIAL_FACT_INLINE_XBRL,
            vec![(format!("{entry}/hidden"), json!(true))],
            vec![format!("{entry}/display_value")],
        ),
        (
            FINANCIAL_FACT_REGISTER_DATA,
            vec![
                (format!("{entry}/kind"), json!("csv_cell")),
                (format!("{entry}/table"), json!("T047")),
            ],
            vec![format!("{entry}/pointer")],
        ),
    ];
    for (fixture, settings, deleted) in readable {
        let mut body = financial_fixture(fixture);
        for (pointer, value) in &settings {
            set_member(&mut body, pointer, value.clone());
        }
        for pointer in &deleted {
            remove_member(&mut body, pointer);
        }
        let fact_id = body["data"]["id"].as_str().unwrap().to_owned();
        let (base_url, _capture, server) =
            spawn_fixture(FACT_ROUTE, StatusCode::OK, body.clone()).await;
        let outputs = facts_in_every_mode(&base_url, &fact_id);
        server.abort();
        for (mode, output) in &outputs {
            assert_eq!(
                output.status.code(),
                Some(0),
                "{settings:?} without {deleted:?}, {mode}: {}",
                stderr(output)
            );
        }
        assert_eq!(
            serde_json::from_slice::<Value>(&outputs[0].1.stdout).unwrap(),
            body["data"]
        );
    }
}

/// A fixture, the members set on it first (JSON pointer and value), the
/// member deleted and the message expected.
type RefusedMemberCase = (&'static str, Vec<(String, Value)>, String, String);

/// A fixture, the members set on it first and the members deleted.
type ReadableMemberCase = (&'static str, Vec<(String, Value)>, Vec<String>);

/// Sets the member a JSON pointer names in its object.
fn set_member(value: &mut Value, pointer: &str, member: Value) {
    let (parent, name) = pointer.rsplit_once('/').unwrap();
    value
        .pointer_mut(parent)
        .and_then(Value::as_object_mut)
        .unwrap_or_else(|| panic!("{parent} is not an object in the fixture"))
        .insert(name.to_owned(), member);
}

/// Values this version does not know read as served: an evidence role, an
/// evidence kind with its own members, a statement column, a fact status,
/// an image status, a region role, a page unit and members no version
/// names. Every mode exits 0; the table and CSV print each value as
/// served.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_reads_open_financial_values_this_version_does_not_know() {
    let mut body = financial_fixture(FINANCIAL_FACT);
    let assertion = &mut body["data"]["assertion"];
    assertion["status"] = json!("restated");
    assertion["statements"][0]["column"] = json!("note");
    assertion["future_member"] = json!({"nested": true});
    let pdf = &mut assertion["evidence"][0];
    pdf["image"] = json!({"status": "queued_for_review"});
    let mut footnote = pdf["regions"][4].clone();
    footnote["role"] = json!("footnote");
    pdf["regions"].as_array_mut().unwrap().push(footnote);
    pdf["pages"][0]["unit"] = json!("mm");
    pdf["confidence"] = json!(0.97);
    let mut cell =
        financial_fixture(FINANCIAL_FACT_REGISTER_DATA)["data"]["assertion"]["evidence"][0].clone();
    cell["id"] = json!("hc85g35cemmqqj0b");
    cell["role"] = json!("corroborating");
    cell["kind"] = json!("csv_cell");
    cell["sheet"] = json!("Tuloslaskelma");
    cell.as_object_mut().unwrap().remove("pointer");
    assertion["evidence"].as_array_mut().unwrap().push(cell);

    let (base_url, _capture, server) =
        spawn_fixture(FACT_ROUTE, StatusCode::OK, body.clone()).await;
    let outputs = facts_in_every_mode(&base_url, PDF_FACT_ID);
    server.abort();

    for (mode, output) in &outputs {
        assert_eq!(output.status.code(), Some(0), "{mode}: {}", stderr(output));
        assert!(notices(output).is_empty(), "{mode}: {}", stderr(output));
    }
    assert_eq!(
        serde_json::from_slice::<Value>(&outputs[0].1.stdout).unwrap(),
        body["data"]
    );
    let table = String::from_utf8(outputs[3].1.stdout.clone()).unwrap();
    for line in [
        "status               restated",
        "statement            fin_1c4f7j0n3r6v9z2b5e8h1m4q7t note",
        "role                 primary",
        "image                queued_for_review",
        "region               footnote p.4 x 0.121 y 0.089 w 0.22 h 0.019",
        "page size            p.4 595.276 x 841.89 mm, rotation 0, reading rotation 0",
        "evidence             hc85g35cemmqqj0b",
        "kind                 csv_cell",
    ] {
        assert!(table.lines().any(|row| row == line), "{line}\n{table}");
    }
    let rows = csv_rows(&outputs[2].1);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["status"], "restated");
    assert_eq!(rows[1]["evidence_role"], "primary");
    assert_eq!(rows[1]["evidence_image_status"], "queued_for_review");
    assert_eq!(rows[2]["evidence_kind"], "csv_cell");
    assert_eq!(rows[2]["evidence_pointer"], "");
    assert_eq!(rows[2]["evidence_amount"], "845210.37");
}

/// `data.id` is the fact asked for, whatever its family: another fact,
/// here Example F served for Example E's ID and an ownership fact served
/// for another fact's ID, exits 70 with nothing on stdout in every mode.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_refuses_a_fact_other_than_the_one_asked_for() {
    for (served, requested) in [
        (financial_fixture(FINANCIAL_FACT_INLINE_XBRL), PDF_FACT_ID),
        (company_interest_fact(), UNIT_OF_FACT_ID),
    ] {
        let id = served["data"]["id"].as_str().unwrap().to_owned();
        let (base_url, capture, server) = spawn_fixture(FACT_ROUTE, StatusCode::OK, served).await;
        let outputs = facts_in_every_mode(&base_url, requested);
        server.abort();
        assert_eq!(capture.len(), 5, "{id}");
        for (mode, output) in outputs {
            let what = format!("{id} for {requested}, {mode}: {}", stderr(&output));
            assert_eq!(output.status.code(), Some(70), "{what}");
            assert!(output.stdout.is_empty(), "{what}");
            assert!(
                stderr(&output).contains(&format!(
                    "error: API response does not match the supported public contract: field `data.id` is {id}, not the requested {requested}"
                )),
                "{what}"
            );
        }
    }
}

/// A known status or lifecycle excludes what contradicts it: `statements`
/// lists the readable statements that show the fact now, so a `conflicting`
/// or `superseded` fact has none; a restricted, split or tombstoned fact is
/// its identity alone; only an `available` image carries more than its
/// status. Each contradiction exits 70 naming the member, with nothing on
/// stdout, in every mode. Each control serves the same members under a
/// status or lifecycle this version does not know, which reads as served.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_refuses_a_member_its_known_status_excludes() {
    let refused =
        "error: API response does not match the supported public contract: unexpected field";
    for status in ["conflicting", "superseded"] {
        let mut body = financial_fixture(FINANCIAL_FACT);
        body["data"]["assertion"]["status"] = json!(status);
        assert_fact_refused(
            status,
            body,
            &format!("{refused} `data.assertion.statements` (not served on a {status} fact)"),
        )
        .await;
    }
    for lifecycle in ["restricted", "split", "tombstoned"] {
        let mut body = financial_fixture(FINANCIAL_FACT);
        body["data"]["lifecycle"] = json!(lifecycle);
        assert_fact_refused(
            lifecycle,
            body,
            &format!("{refused} `data.assertion` (not served on a {lifecycle} fact)"),
        )
        .await;
    }
    for status in ["pending", "unavailable", "not_permitted"] {
        let mut body = financial_fixture(FINANCIAL_FACT);
        body["data"]["assertion"]["evidence"][0]["image"]["status"] = json!(status);
        assert_fact_refused(
            status,
            body,
            &format!(
                "{refused} `data.assertion.evidence[0].image.media_type` (not served on a {status} image)"
            ),
        )
        .await;
    }

    let mut body = financial_fixture(FINANCIAL_FACT);
    body["data"]["assertion"]["status"] = json!("superseded");
    remove_member(&mut body, "/data/assertion/statements");
    assert_fact_readable("a superseded fact without statements", body).await;
    let mut body = financial_fixture(FINANCIAL_FACT);
    body["data"]["lifecycle"] = json!("archived");
    assert_fact_readable("an assertion under an unknown lifecycle", body).await;
    let mut body = financial_fixture(FINANCIAL_FACT);
    body["data"]["assertion"]["evidence"][0]["image"]["status"] = json!("expired");
    assert_fact_readable("an image of an unknown status with members", body).await;
    let mut body = financial_fixture(FINANCIAL_FACT);
    body["data"]["assertion"]["evidence"][0]["image"] = json!({"status": "pending"});
    assert_fact_readable("a pending image with its status alone", body).await;
}

/// `facts get` exits 70 with nothing on stdout and names `message` on
/// stderr, in every mode.
async fn assert_fact_refused(case: &str, body: Value, message: &str) {
    let fact_id = body["data"]["id"].as_str().unwrap().to_owned();
    let (base_url, _capture, server) = spawn_fixture(FACT_ROUTE, StatusCode::OK, body).await;
    let outputs = facts_in_every_mode(&base_url, &fact_id);
    server.abort();
    for (mode, output) in outputs {
        assert_eq!(
            output.status.code(),
            Some(70),
            "{case}, {mode}: {}",
            stderr(&output)
        );
        assert!(output.stdout.is_empty(), "{case}, {mode}");
        assert!(
            stderr(&output).contains(message),
            "{case}, {mode}: {}",
            stderr(&output)
        );
    }
}

/// `facts get` exits 0 in every mode, and JSON is the fact as served.
async fn assert_fact_readable(case: &str, body: Value) {
    let fact_id = body["data"]["id"].as_str().unwrap().to_owned();
    let (base_url, _capture, server) =
        spawn_fixture(FACT_ROUTE, StatusCode::OK, body.clone()).await;
    let outputs = facts_in_every_mode(&base_url, &fact_id);
    server.abort();
    for (mode, output) in &outputs {
        assert_eq!(
            output.status.code(),
            Some(0),
            "{case}, {mode}: {}",
            stderr(output)
        );
    }
    assert_eq!(
        serde_json::from_slice::<Value>(&outputs[0].1.stdout).unwrap(),
        body["data"],
        "{case}"
    );
}

/// Every `facts get --output csv` answer has one 78-column header, whatever
/// its family, so the records of two answers concatenate under one header
/// in either order. An ownership, identity-only or unknown-family record
/// keeps its 53 cells and leaves the 25 financial ones empty.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_csv_has_one_header_for_every_family() {
    let mut answers = Vec::new();
    for (body, fact_id) in [
        (company_interest_fact(), COMPANY_INTEREST_FACT_ID),
        (financial_fixture(FINANCIAL_FACT), PDF_FACT_ID),
        (unknown_family_fact(), UNKNOWN_FAMILY_FACT_ID),
    ] {
        let (base_url, _capture, server) = spawn_fixture(FACT_ROUTE, StatusCode::OK, body).await;
        let output = run_fact(&base_url, "csv", fact_id);
        server.abort();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let csv = String::from_utf8(output.stdout).unwrap();
        let (header, records) = csv.split_once('\n').unwrap();
        assert_eq!(format!("{header}\n"), FACT_CSV_HEADER, "{fact_id}");
        answers.push(records.to_owned());
    }
    let [ownership, financial, unknown] = answers.try_into().unwrap();
    for (first, second) in [(&ownership, &financial), (&financial, &ownership)] {
        let joined = format!("{FACT_CSV_HEADER}{first}{second}{unknown}");
        let mut reader = csv::Reader::from_reader(joined.as_bytes());
        assert_eq!(reader.headers().unwrap().len(), 78);
        let records = reader
            .records()
            .map(|record| record.expect("78 fields in every record"))
            .collect::<Vec<_>>();
        // 3 ownership records, 2 financial ones and 1 unknown-family one.
        assert_eq!(records.len(), 6);
        for record in &records {
            assert_eq!(record.len(), 78);
            // The unknown-family fixture is Example E under another family.
            let financial_record = &record[0] == PDF_FACT_ID && &record[4] != "segment_report";
            assert_eq!(
                record.iter().skip(53).all(str::is_empty),
                !financial_record,
                "{record:?}"
            );
        }
    }
    let rows = csv::Reader::from_reader(format!("{FACT_CSV_HEADER}{ownership}").as_bytes())
        .records()
        .map(Result::unwrap)
        .collect::<Vec<_>>();
    assert_eq!(
        rows.iter().map(|row| row[1].to_owned()).collect::<Vec<_>>(),
        ["fact", "event", "evidence"]
    );
    assert_eq!(&rows[0][4], "ownership");
}

/// A `pdf_page_region` entry has a `value`, a `row_label` and a
/// `period_heading` region, a `unit_header` region when its `scale` is not
/// 0 and a `section_heading` region when a section heading is printed, and
/// `pages` gives the geometry of every page a region names. Without one of
/// them the trace exits 70 before any output in every mode. A further role
/// on a second page with that page's geometry, a status-only image, and an
/// entry at scale 0 without a printed section heading stay readable.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_requires_the_regions_and_pages_of_a_pdf_value() {
    let mut control = financial_fixture(FINANCIAL_FACT);
    let entry = &mut control["data"]["assertion"]["evidence"][0];
    let regions = entry["regions"].as_array_mut().unwrap();
    regions.push(json!({"role": "cell", "page": 4, "x": 0.6, "y": 0.41, "w": 0.1, "h": 0.013}));
    regions.push(json!({"role": "footnote", "page": 5, "x": 0.121, "y": 0.9, "w": 0.4, "h": 0.02}));
    entry["pages"].as_array_mut().unwrap().push(json!({
        "page": 5, "width": 595.276, "height": 841.89, "unit": "pt", "rotation": 0
    }));
    assert_fact_readable("a further role on a second page", control.clone()).await;

    let entry = "data.assertion.evidence[0]";
    for role in [
        "value",
        "row_label",
        "period_heading",
        "unit_header",
        "section_heading",
    ] {
        let mut body = control.clone();
        body["data"]["assertion"]["evidence"][0]["regions"]
            .as_array_mut()
            .unwrap()
            .retain(|region| region["role"] != role);
        assert_fact_refused(
            role,
            body,
            &format!(
                "field `{entry}.regions` has no `{role}` region (required for pdf_page_region)"
            ),
        )
        .await;
    }
    let mut body = control.clone();
    body["data"]["assertion"]["evidence"][0]["pages"]
        .as_array_mut()
        .unwrap()
        .truncate(1);
    assert_fact_refused(
        "no geometry for the second page",
        body,
        &format!("field `{entry}.pages` has no page 5, which `{entry}.regions[6]` names"),
    )
    .await;

    let mut body = control.clone();
    let pdf = &mut body["data"]["assertion"]["evidence"][0];
    pdf["scale"] = json!(0);
    pdf.as_object_mut().unwrap().remove("section_heading");
    pdf["regions"]
        .as_array_mut()
        .unwrap()
        .retain(|region| region["role"] != "unit_header" && region["role"] != "section_heading");
    pdf["image"] = json!({"status": "not_permitted"});
    assert_fact_readable("scale 0, no section heading, status-only image", body).await;
}

/// A text-bearing region of a `pdf_page_region` entry takes its text from
/// the entry: a `unit_header` region requires `unit_text`, and a
/// `section_heading` region requires `section_heading`. Without the text,
/// here with `scale` 3 and both regions kept, the trace exits 70 before any
/// output in every mode, as a missing region does. An entry with neither
/// the region nor the text of a unit or a section heading stays readable.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_requires_the_text_of_a_pdf_heading_region() {
    let entry = "data.assertion.evidence[0]";
    for (member, role) in [
        ("unit_text", "unit_header"),
        ("section_heading", "section_heading"),
    ] {
        let mut body = financial_fixture(FINANCIAL_FACT);
        remove_member(&mut body, &format!("/data/assertion/evidence/0/{member}"));
        assert_fact_refused(
            member,
            body,
            &format!(
                "error: API response does not match the supported public contract: missing field `{entry}.{member}` (required with a `{role}` region)"
            ),
        )
        .await;
    }

    let mut no_section = financial_fixture(FINANCIAL_FACT);
    let pdf = &mut no_section["data"]["assertion"]["evidence"][0];
    pdf.as_object_mut().unwrap().remove("section_heading");
    pdf["regions"]
        .as_array_mut()
        .unwrap()
        .retain(|region| region["role"] != "section_heading");
    assert_fact_readable("no printed section heading", no_section).await;
    let mut no_unit = financial_fixture(FINANCIAL_FACT);
    let pdf = &mut no_unit["data"]["assertion"]["evidence"][0];
    pdf["scale"] = json!(0);
    pdf.as_object_mut().unwrap().remove("unit_text");
    pdf["regions"]
        .as_array_mut()
        .unwrap()
        .retain(|region| region["role"] != "unit_header");
    assert_fact_readable("no printed unit", no_unit).await;
}

/// A `json_pointer` entry names a pointer, a complete table location or
/// neither: with a pointer and any part of a table location the trace
/// exits 70 before any output in every mode. A root pointer, a table
/// location alone and no locator stay readable.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_refuses_two_json_locators() {
    let entry = "/data/assertion/evidence/0";
    let table = [("table", "T047"), ("row", "AOP 110"), ("column", "2025")];
    for parts in [&table[..], &table[..1], &table[2..]] {
        let mut body = financial_fixture(FINANCIAL_FACT_REGISTER_DATA);
        for (member, value) in parts {
            set_member(&mut body, &format!("{entry}/{member}"), json!(value));
        }
        assert_fact_refused(
            &format!("pointer with {parts:?}"),
            body,
            "fields `data.assertion.evidence[0].pointer` and `data.assertion.evidence[0].table`, `row`, `column` are mutually exclusive locators of json_pointer",
        )
        .await;
    }

    let mut root = financial_fixture(FINANCIAL_FACT_REGISTER_DATA);
    set_member(&mut root, &format!("{entry}/pointer"), json!(""));
    assert_fact_readable("root pointer", root).await;
    let mut triple = financial_fixture(FINANCIAL_FACT_REGISTER_DATA);
    remove_member(&mut triple, &format!("{entry}/pointer"));
    for (member, value) in table {
        set_member(&mut triple, &format!("{entry}/{member}"), json!(value));
    }
    assert_fact_readable("table location alone", triple).await;
    let mut neither = financial_fixture(FINANCIAL_FACT_REGISTER_DATA);
    remove_member(&mut neither, &format!("{entry}/pointer"));
    assert_fact_readable("no locator", neither).await;
}

/// Every evidence entry's `id` is 16 characters of lowercase Crockford
/// Base32, whatever its kind, as `facts evidence-image` requires: a short
/// or malformed ID in the final entry exits 70 and names the member, with
/// nothing on stdout in every mode. A newly issued 16-character ID reads.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_refuses_a_malformed_evidence_id() {
    let last = "/data/assertion/evidence/1";
    for (case, id, kind) in [
        ("15 characters", "gc85g35cemmqqj0", None),
        ("a letter outside Crockford", "gc85g35cemmqqj0u", None),
        ("uppercase", "GC85G35CEMMQQJ0A", None),
        ("an open kind", "gc85g35cemmqqj0", Some("xbrl_json_fact")),
    ] {
        let mut body = financial_fixture(FINANCIAL_FACT_INLINE_XBRL);
        set_member(&mut body, &format!("{last}/id"), json!(id));
        if let Some(kind) = kind {
            set_member(&mut body, &format!("{last}/kind"), json!(kind));
        }
        assert_fact_refused(
            case,
            body,
            "field `data.assertion.evidence[1].id` is malformed",
        )
        .await;
    }
    let mut body = financial_fixture(FINANCIAL_FACT_INLINE_XBRL);
    set_member(&mut body, &format!("{last}/id"), json!("hc85g35cemmqqj0a"));
    assert_fact_readable("a newly issued ID", body).await;
}

/// Filed wording with terminal and bidirectional controls: the table and
/// CSV on a terminal escape them; JSON and CSV through a pipe keep them.
fn control_wording_fact() -> Value {
    let mut fact = financial_fixture(FINANCIAL_FACT);
    let entry = &mut fact["data"]["assertion"]["evidence"][0];
    entry["local_name"] = json!(CONTROL_NAME);
    entry["section_heading"] = json!(BIDI_NAME);
    fact
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_escapes_terminal_controls_in_financial_wording() {
    let (base_url, _capture, server) =
        spawn_fixture(FACT_ROUTE, StatusCode::OK, control_wording_fact()).await;
    let table = run_fact(&base_url, "table", PDF_FACT_ID);
    let json_output = run_fact(&base_url, "json", PDF_FACT_ID);
    let csv_output = run_fact(&base_url, "csv", PDF_FACT_ID);
    server.abort();

    let table = String::from_utf8(table.stdout).unwrap();
    assert!(
        table
            .chars()
            .all(|c| (!c.is_control() || c == '\n') && !is_bidi_control(c)),
        "human table contains terminal controls: {table:?}"
    );
    assert!(table.contains(&format!("local name           {ESCAPED_CONTROL_NAME}\n")));
    assert!(table.contains(&format!("section heading      {ESCAPED_BIDI_NAME}\n")));
    let value: Value = serde_json::from_slice(&json_output.stdout).unwrap();
    assert_eq!(
        value["assertion"]["evidence"][0]["local_name"],
        CONTROL_NAME
    );
    let rows = csv_rows(&csv_output);
    assert_eq!(rows[1]["evidence_local_name"], CONTROL_NAME);
    assert_eq!(rows[1]["evidence_section_heading"], BIDI_NAME);
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_get_financial_csv_escapes_terminal_controls_on_a_tty() {
    if Command::new("script").arg("--version").output().is_err() {
        return;
    }
    let (base_url, _capture, server) =
        spawn_fixture(FACT_ROUTE, StatusCode::OK, control_wording_fact()).await;
    let output = run_cgd_in_pty(&base_url, ["--output", "csv", "facts", "get", PDF_FACT_ID]);
    server.abort();

    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let terminal = String::from_utf8(output.stdout).unwrap();
    assert!(
        terminal
            .chars()
            .all(|c| (!c.is_control() || matches!(c, '\r' | '\n')) && !is_bidi_control(c)),
        "controls reached the terminal: {terminal:?}"
    );
    assert!(terminal.contains(ESCAPED_CONTROL_NAME), "{terminal:?}");
    assert!(terminal.contains(ESCAPED_BIDI_NAME), "{terminal:?}");
}

const IMAGE_ROUTE: &str = "/v1/facts/{fact_id}/evidence/{evidence_id}/image";
const EVIDENCE_ID: &str = "q89sbh5mbvv1c0dy";
const IMAGE_ACCEPT: &str = "image/png, application/problem+json";

/// A 1×1 PNG standing in for an evidence image.
const EVIDENCE_PNG: [u8; 70] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64, 0x60, 0xf8, 0x5f,
    0x0f, 0x00, 0x02, 0x87, 0x01, 0x80, 0xeb, 0x47, 0xba, 0x92, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn sha256_hex(bytes: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, bytes)
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// One answer of the image route: status, headers and body.
#[derive(Clone)]
struct ImageReply {
    status: StatusCode,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
}

/// The `Content-Disposition` of the route's `200` for the image the tests
/// ask for, which the client checks and never uses as a path.
fn image_disposition() -> String {
    format!("inline; filename=\"{PDF_FACT_ID}-{EVIDENCE_ID}.png\"")
}

/// The route's `200`: the PNG with the headers of §"Evidence image".
fn png_reply(body: &[u8]) -> ImageReply {
    ImageReply {
        status: StatusCode::OK,
        headers: vec![
            ("content-type", "image/png".to_owned()),
            ("etag", format!("\"{}\"", sha256_hex(body))),
            ("cache-control", "private, no-cache".to_owned()),
            ("vary", "Accept".to_owned()),
            ("content-disposition", image_disposition()),
            ("x-content-type-options", "nosniff".to_owned()),
            ("x-request-id", REQUEST_ID.to_owned()),
        ],
        body: body.to_vec(),
    }
}

fn image_problem_reply(
    status: StatusCode,
    code: &str,
    title: &str,
    retryable: bool,
    retry_after: Option<&str>,
) -> ImageReply {
    let mut body = problem(status, code, title, "The evidence image cannot be served.");
    body["retryable"] = json!(retryable);
    body["instance"] = json!(format!(
        "/v1/facts/{PDF_FACT_ID}/evidence/{EVIDENCE_ID}/image"
    ));
    let mut headers = vec![
        ("content-type", "application/problem+json".to_owned()),
        ("cache-control", "no-store".to_owned()),
        ("x-request-id", REQUEST_ID.to_owned()),
    ];
    if let Some(seconds) = retry_after {
        headers.push(("retry-after", seconds.to_owned()));
    }
    ImageReply {
        status,
        headers,
        body: serde_json::to_vec(&body).unwrap(),
    }
}

/// Each request's URI and headers, in order.
#[derive(Clone, Default)]
struct ImageCapture(Arc<Mutex<Vec<(String, HeaderMap)>>>);

impl ImageCapture {
    fn len(&self) -> usize {
        self.0.lock().unwrap().len()
    }

    fn requests(&self) -> Vec<(String, HeaderMap)> {
        self.0.lock().unwrap().clone()
    }
}

/// Serves `replies` in turn on the image route, the last one again for
/// every later request.
async fn spawn_image_fixture(
    replies: Vec<ImageReply>,
) -> (String, ImageCapture, tokio::task::JoinHandle<()>) {
    let capture = ImageCapture::default();
    let recorder = capture.clone();
    let handler = move |uri: Uri, headers: HeaderMap| {
        let recorder = recorder.clone();
        let replies = replies.clone();
        async move {
            let index = {
                let mut requests = recorder.0.lock().unwrap();
                requests.push((uri.to_string(), headers));
                requests.len() - 1
            };
            let reply = replies[index.min(replies.len() - 1)].clone();
            let mut response = axum::response::Response::builder().status(reply.status);
            for (name, value) in reply.headers {
                response = response.header(name, value);
            }
            response.body(axum::body::Body::from(reply.body)).unwrap()
        }
    };
    let (base_url, server) = spawn(Router::new().route(IMAGE_ROUTE, get(handler))).await;
    (base_url, capture, server)
}

/// A fresh empty directory for the files one test writes, created by this
/// call: a name that already exists, as one an earlier process with the
/// same PID left, is skipped for the next, so a test's cleanup removes only
/// what it created.
fn image_directory() -> PathBuf {
    loop {
        let sequence = TEST_DIRECTORY_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let directory =
            std::env::temp_dir().join(format!("cgd-image-{}-{sequence}", std::process::id()));
        match std::fs::create_dir(&directory) {
            Ok(()) => return directory,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => panic!("cannot create {}: {error}", directory.display()),
        }
    }
}

/// `image_directory` reserves a directory this test alone created: one that
/// already exists at the next names, as a directory of an earlier process
/// with the same PID, is never adopted, so its file is neither overwritten
/// nor removed by the test's cleanup.
#[test]
fn image_directory_never_adopts_an_existing_directory() {
    let next = TEST_DIRECTORY_SEQUENCE.load(Ordering::Relaxed);
    let planted = (next..next + 64)
        .map(|sequence| {
            let directory =
                std::env::temp_dir().join(format!("cgd-image-{}-{sequence}", std::process::id()));
            match std::fs::create_dir(&directory) {
                Ok(()) => {
                    std::fs::write(directory.join("image.png"), b"not this test's").unwrap();
                    Some(directory)
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => None,
                Err(error) => panic!("{error}"),
            }
        })
        .collect::<Vec<_>>();
    let reserved = image_directory();
    let adopted = directory_names(&reserved);
    let _ = std::fs::remove_dir(&reserved);
    for directory in planted.iter().flatten() {
        let kept = std::fs::read(directory.join("image.png"));
        let _ = std::fs::remove_dir_all(directory);
        assert_eq!(kept.unwrap(), b"not this test's");
    }
    assert!(adopted.is_empty(), "{reserved:?} holds {adopted:?}");
}

/// The names in `directory`, sorted.
fn directory_names(directory: &std::path::Path) -> Vec<String> {
    let mut names = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    names.sort();
    names
}

/// `cgd … facts evidence-image <arguments>` with extra environment.
fn run_image(base_url: &str, arguments: &[&str], environment: &[(&str, &str)]) -> Output {
    let (mut command, config_root) = configured_cgd_command(base_url, [], environment);
    let output = command
        .args(["facts", "evidence-image"])
        .args(arguments)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(config_root);
    output
}

/// The image is saved to `--out` in every format: the bytes as served, no
/// partial file and no file under the server's name; stdout is the record
/// of the saved file (key and value lines, a JSON object, one JSONL line,
/// CSV with its header, or the path with `--quiet`). The request is a GET
/// of the image route accepting `image/png` and problems, with no content
/// coding and no conditional header; `--highlight` and `--dpr` are sent
/// only when given.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn facts_evidence_image_saves_the_verified_png_in_every_format() {
    let (base_url, capture, server) = spawn_image_fixture(vec![png_reply(&EVIDENCE_PNG)]).await;
    let directory = image_directory();
    let sha256 = sha256_hex(&EVIDENCE_PNG);
    let mut outputs = Vec::new();
    for mode in ["json", "jsonl", "csv", "table", "quiet"] {
        let path = directory.join(format!("{mode}.png"));
        let path = path.to_str().unwrap().to_owned();
        let mode_arguments: &[&str] = if mode == "quiet" {
            &["--quiet"]
        } else {
            &["--output", mode]
        };
        let mut arguments = mode_arguments.to_vec();
        arguments.extend([PDF_FACT_ID, EVIDENCE_ID, "--out", &path]);
        let output = run_image(&base_url, &arguments, &[]);
        outputs.push((mode, path, output));
    }
    let flagged = directory.join("flagged.png");
    let flagged_output = run_image(
        &base_url,
        &[
            PDF_FACT_ID,
            EVIDENCE_ID,
            "--out",
            flagged.to_str().unwrap(),
            "--highlight",
            "none",
            "--dpr",
            "3",
        ],
        &[],
    );
    server.abort();

    assert_eq!(
        flagged_output.status.code(),
        Some(0),
        "{}",
        stderr(&flagged_output)
    );
    for (mode, path, output) in &outputs {
        assert_eq!(output.status.code(), Some(0), "{mode}: {}", stderr(output));
        assert!(!stderr(output).contains("error:"), "{mode}");
        assert!(notices(output).is_empty(), "{mode}");
        assert_eq!(std::fs::read(path).unwrap(), EVIDENCE_PNG, "{mode}");
    }
    assert_eq!(
        directory_names(&directory),
        [
            "csv.png",
            "flagged.png",
            "json.png",
            "jsonl.png",
            "quiet.png",
            "table.png"
        ]
    );
    let record = |path: &str| {
        json!({
            "path": path, "byte_size": 70, "sha256": sha256, "media_type": "image/png",
            "fact_id": PDF_FACT_ID, "evidence_id": EVIDENCE_ID
        })
    };
    let [json, jsonl, csv, table, quiet] = &outputs[..] else {
        unreachable!()
    };
    let json_text = String::from_utf8(json.2.stdout.clone()).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&json_text).unwrap(),
        record(&json.1)
    );
    let positions = [
        "\"path\"",
        "\"byte_size\"",
        "\"sha256\"",
        "\"media_type\"",
        "\"fact_id\"",
        "\"evidence_id\"",
    ]
    .map(|key| json_text.find(key).unwrap());
    assert!(
        positions.windows(2).all(|pair| pair[0] < pair[1]),
        "{json_text}"
    );
    let jsonl_text = String::from_utf8(jsonl.2.stdout.clone()).unwrap();
    assert_eq!(jsonl_text.lines().count(), 1);
    assert_eq!(
        serde_json::from_str::<Value>(&jsonl_text).unwrap(),
        record(&jsonl.1)
    );
    assert_eq!(
        String::from_utf8(csv.2.stdout.clone()).unwrap(),
        format!(
            "path,byte_size,sha256,media_type,fact_id,evidence_id\n{},70,{sha256},image/png,{PDF_FACT_ID},{EVIDENCE_ID}\n",
            csv.1
        )
    );
    assert_eq!(
        String::from_utf8(table.2.stdout.clone()).unwrap(),
        format!(
            "path                 {}\n\
             byte size            70\n\
             SHA-256              {sha256}\n\
             media type           image/png\n\
             fact ID              {PDF_FACT_ID}\n\
             evidence ID          {EVIDENCE_ID}\n",
            table.1
        )
    );
    assert_eq!(
        String::from_utf8(quiet.2.stdout.clone()).unwrap(),
        format!("{}\n", quiet.1)
    );

    let requests = capture.requests();
    assert_eq!(requests.len(), 6);
    let route = format!("/v1/facts/{PDF_FACT_ID}/evidence/{EVIDENCE_ID}/image");
    for (index, (uri, headers)) in requests.iter().enumerate() {
        if index < 5 {
            assert_eq!(uri, &route);
        } else {
            assert_eq!(uri, &format!("{route}?highlight=none&dpr=3"));
        }
        assert_eq!(header(headers, "accept").as_deref(), Some(IMAGE_ACCEPT));
        assert_eq!(
            header(headers, "accept-encoding").as_deref(),
            Some("identity")
        );
        assert_eq!(
            header(headers, "authorization").as_deref(),
            Some(format!("Bearer {API_KEY}").as_str())
        );
        for conditional in ["if-none-match", "if-modified-since", "if-match", "range"] {
            assert!(headers.get(conditional).is_none(), "{conditional}");
        }
    }
    let _ = std::fs::remove_dir_all(directory);
}

/// An existing file at `--out` is replaced only with `--force`. An existing
/// `<PATH>.partial` (another transfer's, or an interrupted run's), a
/// directory, a path in a missing directory and an empty path are refused
/// even with `--force`. Each refusal exits 2 before any request and leaves
/// every file as it was.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_image_refuses_overwrite() {
    let (base_url, capture, server) = spawn_image_fixture(vec![png_reply(&EVIDENCE_PNG)]).await;
    let directory = image_directory();
    let existing = directory.join("existing.png");
    std::fs::write(&existing, b"kept").unwrap();
    let leftover = directory.join("leftover.png");
    let leftover_partial = directory.join("leftover.png.partial");
    std::fs::write(&leftover_partial, b"earlier run").unwrap();
    let missing = directory.join("missing").join("image.png");
    let trailing = format!("{}/", directory.join("new").display());
    let refusals: [(&str, Vec<&str>, &str); 7] = [
        (
            "existing",
            vec!["--out", existing.to_str().unwrap()],
            "exists; pass --force to replace it",
        ),
        (
            "leftover",
            vec!["--out", leftover.to_str().unwrap()],
            "leftover.png.partial exists",
        ),
        (
            "leftover with --force",
            vec!["--out", leftover.to_str().unwrap(), "--force"],
            "it was left alone, also with --force",
        ),
        (
            "directory",
            vec!["--out", directory.to_str().unwrap(), "--force"],
            "is a directory",
        ),
        (
            "missing",
            vec!["--out", missing.to_str().unwrap(), "--force"],
            "does not exist",
        ),
        (
            "trailing separator",
            vec!["--out", &trailing, "--force"],
            "--out must name a file",
        ),
        ("empty", vec!["--out", "", "--force"], "--out <PATH>"),
    ];
    for (case, extra, message) in refusals {
        let mut arguments = vec![PDF_FACT_ID, EVIDENCE_ID];
        arguments.extend(extra);
        let output = run_image(&base_url, &arguments, &[]);
        assert_eq!(output.status.code(), Some(2), "{case}: {}", stderr(&output));
        assert!(output.stdout.is_empty(), "{case}");
        assert!(
            stderr(&output).contains(message),
            "{case}: {}",
            stderr(&output)
        );
        assert_eq!(capture.len(), 0, "{case} made a request");
    }
    assert_eq!(std::fs::read(&existing).unwrap(), b"kept");
    assert_eq!(std::fs::read(&leftover_partial).unwrap(), b"earlier run");
    assert_eq!(
        directory_names(&directory),
        ["existing.png", "leftover.png.partial"]
    );

    let output = run_image(
        &base_url,
        &[
            PDF_FACT_ID,
            EVIDENCE_ID,
            "--out",
            existing.to_str().unwrap(),
            "--force",
        ],
        &[],
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(std::fs::read(&existing).unwrap(), EVIDENCE_PNG);
    server.abort();
    assert_eq!(capture.len(), 1);
    assert_eq!(std::fs::read(&leftover_partial).unwrap(), b"earlier run");
    assert_eq!(
        directory_names(&directory),
        ["existing.png", "leftover.png.partial"]
    );
    let _ = std::fs::remove_dir_all(directory);
}

/// Bytes whose SHA-256 is not the `ETag`: the partial file is removed,
/// nothing reaches stdout or `--out`, and the command exits 70 without a
/// retry, to a file and to a pipe alike.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_image_hash_mismatch_exits_70() {
    let mut reply = png_reply(&EVIDENCE_PNG);
    reply.headers[1].1 = format!("\"{}\"", sha256_hex(b"another image"));
    let (base_url, capture, server) = spawn_image_fixture(vec![reply]).await;
    let directory = image_directory();
    let path = directory.join("image.png");
    let to_file = run_image(
        &base_url,
        &[PDF_FACT_ID, EVIDENCE_ID, "--out", path.to_str().unwrap()],
        &[],
    );
    let to_pipe = run_image(&base_url, &[PDF_FACT_ID, EVIDENCE_ID, "--out", "-"], &[]);
    server.abort();

    for output in [&to_file, &to_pipe] {
        assert_eq!(output.status.code(), Some(70), "{}", stderr(output));
        assert!(output.stdout.is_empty());
        assert!(
            stderr(output).contains("evidence image bytes do not match the response ETag"),
            "{}",
            stderr(output)
        );
    }
    assert_eq!(capture.len(), 2);
    assert!(directory_names(&directory).is_empty());
    let _ = std::fs::remove_dir_all(directory);
}

/// A malformed or wrong-kind fact ID, a malformed evidence ID, a value
/// outside `--highlight` or `--dpr` and a missing `--out` are usage errors
/// before any request.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_image_refuses_malformed_input_before_any_request() {
    let (base_url, capture, server) = spawn_image_fixture(vec![png_reply(&EVIDENCE_PNG)]).await;
    let directory = image_directory();
    let path = directory.join("image.png");
    let path = path.to_str().unwrap();
    let cases: [(Vec<&str>, &str); 11] = [
        (
            vec!["fact_not-a-fact", EVIDENCE_ID, "--out", path],
            "fact ID",
        ),
        (vec![COMPANY_ID, EVIDENCE_ID, "--out", path], "fact ID"),
        (
            vec![PDF_FACT_ID, "Q89SBH5MBVV1C0DY", "--out", path],
            "evidence IDs",
        ),
        (
            vec![PDF_FACT_ID, "q89sbh5mbvv1c0d", "--out", path],
            "evidence IDs",
        ),
        (
            vec![PDF_FACT_ID, "q89sbh5mbvv1c0dyy", "--out", path],
            "evidence IDs",
        ),
        (
            vec![PDF_FACT_ID, "q89sbh5mbvv1c0di", "--out", path],
            "evidence IDs",
        ),
        (
            vec![PDF_FACT_ID, "q89sbh5mbvv1c0du", "--out", path],
            "evidence IDs",
        ),
        (
            vec![PDF_FACT_ID, "q89sbh5mbvv1c0d/", "--out", path],
            "evidence IDs",
        ),
        (
            vec![PDF_FACT_ID, EVIDENCE_ID, "--out", path, "--dpr", "4"],
            "--dpr",
        ),
        (
            vec![
                PDF_FACT_ID,
                EVIDENCE_ID,
                "--out",
                path,
                "--highlight",
                "outline",
            ],
            "--highlight",
        ),
        (vec![PDF_FACT_ID, EVIDENCE_ID], "--out"),
    ];
    for (arguments, message) in cases {
        let output = run_image(&base_url, &arguments, &[]);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{arguments:?}: {}",
            stderr(&output)
        );
        assert!(output.stdout.is_empty(), "{arguments:?}");
        assert!(
            stderr(&output).contains(message),
            "{arguments:?}: {}",
            stderr(&output)
        );
    }
    server.abort();
    assert_eq!(capture.len(), 0);
    assert!(directory_names(&directory).is_empty());
    let _ = std::fs::remove_dir_all(directory);
}

/// `--out -` through a pipe writes the verified PNG alone to stdout, in any
/// output format, and no file.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_image_writes_only_the_png_to_a_pipe() {
    let (base_url, capture, server) = spawn_image_fixture(vec![png_reply(&EVIDENCE_PNG)]).await;
    let plain = run_image(&base_url, &[PDF_FACT_ID, EVIDENCE_ID, "--out", "-"], &[]);
    let (mut command, config_root) = configured_cgd_command(
        &base_url,
        [
            "--output",
            "json",
            "facts",
            "evidence-image",
            PDF_FACT_ID,
            EVIDENCE_ID,
            "--out",
            "-",
        ],
        &[],
    );
    let json_mode = command.output().unwrap();
    let _ = std::fs::remove_dir_all(config_root);
    server.abort();

    for output in [&plain, &json_mode] {
        assert_eq!(output.status.code(), Some(0), "{}", stderr(output));
        assert_eq!(output.stdout, EVIDENCE_PNG);
        assert!(!stderr(output).contains("error:"));
    }
    assert_eq!(capture.len(), 2);
}

/// `--out -` on a terminal exits 2 before any request: stdout is never a
/// terminal for PNG bytes.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_image_refuses_a_terminal_for_stdout() {
    if Command::new("script").arg("--version").output().is_err() {
        return;
    }
    let (base_url, capture, server) = spawn_image_fixture(vec![png_reply(&EVIDENCE_PNG)]).await;
    let output = run_cgd_in_pty(
        &base_url,
        [
            "facts",
            "evidence-image",
            PDF_FACT_ID,
            EVIDENCE_ID,
            "--out",
            "-",
        ],
    );
    server.abort();

    assert_eq!(output.status.code(), Some(2));
    let terminal = String::from_utf8_lossy(&output.stdout);
    assert!(terminal.contains("which is a terminal"), "{terminal:?}");
    assert!(
        !output.stdout.windows(4).any(|window| window == b"\x89PNG"),
        "PNG bytes reached the terminal"
    );
    assert_eq!(capture.len(), 0);
}

/// `quota_exceeded` is not retryable: one request, exit 7, no file, even
/// with a `Retry-After` that fits the deadline (the API's is hours away; a
/// short one shows that the code, not the wait, decides). A retryable
/// `rate_limited` is retried once after its `Retry-After`; a second refusal
/// exits 7, and an image on the retry is saved.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn quota_exceeded_is_not_retried() {
    let quota = image_problem_reply(
        StatusCode::TOO_MANY_REQUESTS,
        "quota_exceeded",
        "Quota exceeded",
        false,
        Some("1"),
    );
    let rate = image_problem_reply(
        StatusCode::TOO_MANY_REQUESTS,
        "rate_limited",
        "Rate limit reached",
        true,
        Some("1"),
    );
    let directory = image_directory();
    let cases = [
        (vec![quota], 1, 7),
        (vec![rate.clone()], 2, 7),
        (vec![rate, png_reply(&EVIDENCE_PNG)], 2, 0),
    ];
    for (index, (replies, requests, exit)) in cases.into_iter().enumerate() {
        let (base_url, capture, server) = spawn_image_fixture(replies).await;
        let path = directory.join(format!("{index}.png"));
        let output = run_image(
            &base_url,
            &[PDF_FACT_ID, EVIDENCE_ID, "--out", path.to_str().unwrap()],
            &[],
        );
        server.abort();
        assert_eq!(
            output.status.code(),
            Some(exit),
            "case {index}: {}",
            stderr(&output)
        );
        assert_eq!(capture.len(), requests, "case {index}");
        assert_eq!(path.exists(), exit == 0, "case {index}");
        if exit == 7 {
            assert!(output.stdout.is_empty());
            assert!(stderr(&output).contains(&format!("request: {REQUEST_ID}")));
        }
    }
    assert_eq!(directory_names(&directory), ["2.png"]);
    let _ = std::fs::remove_dir_all(directory);
}

/// The route's problems exit as the existing table maps them, with nothing
/// on stdout and no file: 400 exits 2, 401 exits 3, 403 exits 4, 404 exits
/// 5, 406 exits 70, 451 exits 4 and names `source_rights_restricted`
/// while 500 and 503 exit 8. A 503 past its deadline exits 9.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_image_problems_map_to_the_documented_exits() {
    let cases = [
        (
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Invalid request",
            2,
        ),
        (
            StatusCode::UNAUTHORIZED,
            "invalid_credential",
            "Invalid credential",
            3,
        ),
        (
            StatusCode::FORBIDDEN,
            "permission_denied",
            "Permission denied",
            4,
        ),
        (StatusCode::NOT_FOUND, "not_found", "Resource not found", 5),
        (
            StatusCode::NOT_ACCEPTABLE,
            "not_acceptable",
            "Not acceptable",
            70,
        ),
        (
            StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS,
            "source_rights_restricted",
            "Source rights restricted",
            4,
        ),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal_error",
            "Internal error",
            8,
        ),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            "dependency_unavailable",
            "Service temporarily unavailable",
            8,
        ),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            "deadline_exceeded",
            "Request deadline exceeded",
            9,
        ),
    ];
    let directory = image_directory();
    for (status, code, title, exit) in cases {
        let (base_url, capture, server) =
            spawn_image_fixture(vec![image_problem_reply(status, code, title, false, None)]).await;
        let path = directory.join("image.png");
        let output = run_image(
            &base_url,
            &[PDF_FACT_ID, EVIDENCE_ID, "--out", path.to_str().unwrap()],
            &[],
        );
        server.abort();
        let diagnostics = stderr(&output);
        assert_eq!(output.status.code(), Some(exit), "{status}: {diagnostics}");
        assert_eq!(capture.len(), 1, "{status}");
        assert!(output.stdout.is_empty(), "{status}");
        assert!(
            diagnostics.contains(&format!("request: {REQUEST_ID}")),
            "{diagnostics}"
        );
        if code == "source_rights_restricted" {
            assert!(
                diagnostics.contains("error: source_rights_restricted: "),
                "{diagnostics}"
            );
        }
        assert!(!diagnostics.contains("private-secret"));
    }
    assert!(directory_names(&directory).is_empty());
    let _ = std::fs::remove_dir_all(directory);
}

/// A `200` whose bytes cannot be verified as the image is refused with exit
/// 70 before any byte is kept, without a retry: no `ETag`, a weak or
/// malformed one, another media type, or any `Content-Encoding`, `identity`
/// included (the route sends none).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_image_refuses_an_unverifiable_response() {
    let digest = sha256_hex(&EVIDENCE_PNG);
    let edits: [(&str, Option<String>, &str); 6] = [
        ("etag", None, "no strong SHA-256 ETag"),
        (
            "etag",
            Some(format!("W/\"{digest}\"")),
            "no strong SHA-256 ETag",
        ),
        ("etag", Some("\"abc\"".to_owned()), "no strong SHA-256 ETag"),
        (
            "content-type",
            Some("application/json".to_owned()),
            "is not image/png",
        ),
        (
            "content-encoding",
            Some("gzip".to_owned()),
            "names a Content-Encoding",
        ),
        (
            "content-encoding",
            Some("identity".to_owned()),
            "names a Content-Encoding",
        ),
    ];
    let directory = image_directory();
    for (name, value, message) in edits {
        let mut reply = png_reply(&EVIDENCE_PNG);
        reply.headers.retain(|(header, _)| *header != name);
        if let Some(value) = value {
            reply.headers.push((name, value));
        }
        let (base_url, capture, server) = spawn_image_fixture(vec![reply]).await;
        let path = directory.join("image.png");
        let output = run_image(
            &base_url,
            &[PDF_FACT_ID, EVIDENCE_ID, "--out", path.to_str().unwrap()],
            &[],
        );
        server.abort();
        assert_eq!(
            output.status.code(),
            Some(70),
            "{name}: {}",
            stderr(&output)
        );
        assert_eq!(capture.len(), 1, "{name}");
        assert!(output.stdout.is_empty());
        assert!(
            stderr(&output).contains(message),
            "{name}: {}",
            stderr(&output)
        );
        assert!(directory_names(&directory).is_empty(), "{name}");
    }
    // The control: the same reply without a Content-Encoding is saved.
    let (base_url, capture, server) = spawn_image_fixture(vec![png_reply(&EVIDENCE_PNG)]).await;
    let path = directory.join("image.png");
    let output = run_image(
        &base_url,
        &[PDF_FACT_ID, EVIDENCE_ID, "--out", path.to_str().unwrap()],
        &[],
    );
    server.abort();
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(capture.len(), 1);
    assert_eq!(std::fs::read(&path).unwrap(), EVIDENCE_PNG);
    let _ = std::fs::remove_dir_all(directory);
}

/// `body` as a Brotli stream (RFC 7932) of one uncompressed meta-block, so
/// the test needs no encoder: the window bits, the meta-block's header with
/// its length, the bytes, and the last, empty meta-block.
fn brotli_stored(body: &[u8]) -> Vec<u8> {
    assert!(!body.is_empty() && body.len() <= 1 << 16);
    // Bit 0: WBITS 16. Bit 1: not the last meta-block. Bits 2 and 3: four
    // nibbles of length. Bits 4 to 19: the length minus one. Bit 20:
    // uncompressed. Then zero padding to the byte boundary.
    let header = ((body.len() as u32 - 1) << 4) | (1 << 20);
    let mut stream = header.to_le_bytes()[..3].to_vec();
    stream.extend_from_slice(body);
    // ISLAST and ISLASTEMPTY.
    stream.push(0b11);
    stream
}

/// The byte client decodes no content coding, also when another crate of
/// the build enables one on the shared reqwest. `cgd` enables gzip alone;
/// a build of `cgd` together with the registry service, which enables
/// Brotli (`cargo test --workspace`, `just test-rust`), has Brotli too, and
/// there a `br` image whose `ETag` is the decoded PNG's was saved while the
/// byte client turned off gzip only. The control tells which build this
/// is: the JSON client asks for `br` exactly when Brotli is built in, and
/// then reads a Brotli-coded fact. In either build the image route's PNG
/// coded with Brotli is refused with exit 70 and nothing kept, with a file
/// and with `--out -`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_image_refuses_a_brotli_coded_image_whatever_the_build_decodes() {
    let fact = FINANCIAL_FACT.as_bytes().to_vec();
    let json_headers = Arc::new(Mutex::new(None));
    let recorder = json_headers.clone();
    let handler = move |headers: HeaderMap| {
        let recorder = recorder.clone();
        let fact = fact.clone();
        async move {
            *recorder.lock().unwrap() = header(&headers, "accept-encoding");
            axum::response::Response::builder()
                .header("content-type", "application/json")
                .header("content-encoding", "br")
                .header("x-request-id", REQUEST_ID)
                .body(axum::body::Body::from(brotli_stored(&fact)))
                .unwrap()
        }
    };
    let (base_url, server) = spawn(Router::new().route(FACT_ROUTE, get(handler))).await;
    let control = run_fact(&base_url, "json", PDF_FACT_ID);
    server.abort();
    let accepted = json_headers.lock().unwrap().clone();
    if accepted.as_deref() == Some("gzip,br") {
        // Brotli is built in: the stream is valid and the JSON client reads it.
        assert_eq!(control.status.code(), Some(0), "{}", stderr(&control));
        assert_eq!(
            serde_json::from_slice::<Value>(&control.stdout).unwrap(),
            financial_fixture(FINANCIAL_FACT)["data"]
        );
    } else {
        // `cgd` built alone: no client of this build decodes Brotli, and the
        // JSON client fails on the coded body.
        assert_eq!(accepted.as_deref(), Some("gzip"));
        assert_eq!(control.status.code(), Some(70), "{}", stderr(&control));
        assert!(control.stdout.is_empty());
    }

    let mut reply = png_reply(&EVIDENCE_PNG);
    reply.body = brotli_stored(&EVIDENCE_PNG);
    reply.headers.push(("content-encoding", "br".to_owned()));
    let directory = image_directory();
    let path = directory.join("image.png");
    let (base_url, capture, server) = spawn_image_fixture(vec![reply]).await;
    let outputs = [
        run_image(
            &base_url,
            &[PDF_FACT_ID, EVIDENCE_ID, "--out", path.to_str().unwrap()],
            &[],
        ),
        run_image(&base_url, &[PDF_FACT_ID, EVIDENCE_ID, "--out", "-"], &[]),
    ];
    server.abort();
    for (request, output) in capture.requests().iter().zip(&outputs) {
        let what = stderr(output);
        assert_eq!(output.status.code(), Some(70), "{what}");
        assert!(output.stdout.is_empty(), "{what}");
        assert!(what.contains("names a Content-Encoding"), "{what}");
        assert_eq!(
            header(&request.1, "accept-encoding").as_deref(),
            Some("identity")
        );
    }
    assert_eq!(capture.len(), 2);
    assert!(directory_names(&directory).is_empty());
    let _ = std::fs::remove_dir_all(directory);
}

/// The `Content-Disposition` of a `200` names the image asked for,
/// `<fact_id>-<evidence_id>.png`: an image named for another fact or entry,
/// for no fact, or without the header is refused before any byte is kept.
/// Each output mode with a file, and `--out -`, exits 70 with nothing on
/// stdout and nothing left in the directory.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_image_refuses_an_image_of_other_ids() {
    let dispositions = [
        None,
        Some("inline; filename=\"../server-chosen.png\"".to_owned()),
        Some(format!(
            "inline; filename=\"{INLINE_FACT_ID}-{EVIDENCE_ID}.png\""
        )),
        Some(format!(
            "inline; filename=\"{PDF_FACT_ID}-h3yqt28atbpw02rw.png\""
        )),
    ];
    let directory = image_directory();
    let path = directory.join("image.png");
    let path = path.to_str().unwrap();
    for disposition in dispositions {
        let mut reply = png_reply(&EVIDENCE_PNG);
        reply
            .headers
            .retain(|(header, _)| *header != "content-disposition");
        if let Some(value) = disposition.clone() {
            reply.headers.push(("content-disposition", value));
        }
        let (base_url, capture, server) = spawn_image_fixture(vec![reply]).await;
        let mut outputs = Vec::new();
        for mode in [
            &["--output", "json"][..],
            &["--output", "jsonl"],
            &["--output", "csv"],
            &["--output", "table"],
            &["--quiet"],
        ] {
            let arguments = [
                mode,
                &[
                    "facts",
                    "evidence-image",
                    PDF_FACT_ID,
                    EVIDENCE_ID,
                    "--out",
                    path,
                ],
            ]
            .concat();
            outputs.push((
                format!("{mode:?}"),
                run_cgd_arguments(&base_url, &arguments),
            ));
        }
        outputs.push((
            "--out -".to_owned(),
            run_image(&base_url, &[PDF_FACT_ID, EVIDENCE_ID, "--out", "-"], &[]),
        ));
        server.abort();
        for (mode, output) in outputs {
            let what = format!("{disposition:?}, {mode}: {}", stderr(&output));
            assert_eq!(output.status.code(), Some(70), "{what}");
            assert!(output.stdout.is_empty(), "{what}");
            assert!(
                stderr(&output).contains(&format!(
                    "error: the evidence image response does not name the image asked for, {PDF_FACT_ID}-{EVIDENCE_ID}.png"
                )),
                "{what}"
            );
            assert!(directory_names(&directory).is_empty(), "{what}");
        }
        assert_eq!(capture.len(), 6, "{disposition:?}");
    }
    let _ = std::fs::remove_dir_all(directory);
}

/// Answers every connection with `response` verbatim and closes it,
/// counting the connections.
async fn spawn_raw_http(
    response: Vec<u8>,
) -> (String, Arc<AtomicU64>, tokio::task::JoinHandle<()>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let connections = Arc::new(AtomicU64::new(0));
    let counter = connections.clone();
    let handle = tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            counter.fetch_add(1, Ordering::SeqCst);
            let response = response.clone();
            tokio::spawn(async move {
                let mut request = Vec::new();
                let mut buffer = [0_u8; 1024];
                while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                    match stream.read(&mut buffer).await {
                        Ok(0) | Err(_) => return,
                        Ok(read) => request.extend_from_slice(&buffer[..read]),
                    }
                }
                let _ = stream.write_all(&response).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    (format!("http://{address}/"), connections, handle)
}

/// A body cut short of its `Content-Length` is a failed transfer: retried
/// once, then exit 8 with no file. A body over the 16 MiB response limit,
/// by its `Content-Length` or as it streams, exits 70 with no file and no
/// partial file.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_image_refuses_a_truncated_or_oversized_body() {
    let digest = sha256_hex(&EVIDENCE_PNG);
    let disposition = image_disposition();
    let head = |length: usize| {
        format!(
            "HTTP/1.1 200 OK\r\ncontent-type: image/png\r\ncontent-disposition: {disposition}\r\netag: \"{digest}\"\r\ncontent-length: {length}\r\nx-request-id: {REQUEST_ID}\r\nconnection: close\r\n\r\n"
        )
        .into_bytes()
    };
    let mut truncated = head(EVIDENCE_PNG.len());
    truncated.extend_from_slice(&EVIDENCE_PNG[..20]);
    let mut declared_oversized = head(16 * 1024 * 1024 + 1);
    declared_oversized.extend_from_slice(&EVIDENCE_PNG);
    let directory = image_directory();
    for (case, response, connections, exit, message) in [
        (
            "truncated",
            truncated,
            2,
            8,
            "cannot read the Coragrid API response",
        ),
        (
            "declared",
            declared_oversized,
            1,
            70,
            "exceeds the 16 MiB safety limit",
        ),
    ] {
        let (base_url, count, server) = spawn_raw_http(response).await;
        let path = directory.join("image.png");
        let output = run_image(
            &base_url,
            &[PDF_FACT_ID, EVIDENCE_ID, "--out", path.to_str().unwrap()],
            &[],
        );
        server.abort();
        assert_eq!(
            output.status.code(),
            Some(exit),
            "{case}: {}",
            stderr(&output)
        );
        assert_eq!(count.load(Ordering::SeqCst), connections, "{case}");
        assert!(
            stderr(&output).contains(message),
            "{case}: {}",
            stderr(&output)
        );
        assert!(output.stdout.is_empty());
        assert!(directory_names(&directory).is_empty(), "{case}");
    }

    // Seventeen chunks of 1 MiB, chunked, with the ETag of their bytes.
    let chunk = vec![0x42_u8; 1024 * 1024];
    let mut whole = Vec::new();
    for _ in 0..17 {
        whole.extend_from_slice(&chunk);
    }
    let whole_digest = sha256_hex(&whole);
    let streamed = move || {
        let chunk = chunk.clone();
        let whole_digest = whole_digest.clone();
        async move {
            let chunks = futures_util::stream::iter(
                (0..17).map(move |_| Ok::<_, std::convert::Infallible>(Bytes::from(chunk.clone()))),
            );
            axum::response::Response::builder()
                .header("content-type", "image/png")
                .header("content-disposition", image_disposition())
                .header("etag", format!("\"{whole_digest}\""))
                .header("x-request-id", REQUEST_ID)
                .body(axum::body::Body::from_stream(chunks))
                .unwrap()
        }
    };
    let (base_url, server) = spawn(Router::new().route(IMAGE_ROUTE, get(streamed))).await;
    let path = directory.join("image.png");
    let output = run_image(
        &base_url,
        &[PDF_FACT_ID, EVIDENCE_ID, "--out", path.to_str().unwrap()],
        &[],
    );
    server.abort();
    assert_eq!(output.status.code(), Some(70), "{}", stderr(&output));
    assert!(stderr(&output).contains("exceeds the 16 MiB safety limit"));
    assert!(directory_names(&directory).is_empty());
    let _ = std::fs::remove_dir_all(directory);
}

/// A redirect is not followed, to another host or anywhere: the command
/// exits 70, the other host gets no request and nothing is saved.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_image_does_not_follow_a_redirect() {
    let (target_url, target, target_server) =
        spawn_image_fixture(vec![png_reply(&EVIDENCE_PNG)]).await;
    let redirect = ImageReply {
        status: StatusCode::FOUND,
        headers: vec![
            (
                "location",
                format!("{target_url}v1/facts/{PDF_FACT_ID}/evidence/{EVIDENCE_ID}/image"),
            ),
            ("x-request-id", REQUEST_ID.to_owned()),
        ],
        body: Vec::new(),
    };
    let (base_url, source, source_server) = spawn_image_fixture(vec![redirect]).await;
    let directory = image_directory();
    let path = directory.join("image.png");
    let output = run_image(
        &base_url,
        &[PDF_FACT_ID, EVIDENCE_ID, "--out", path.to_str().unwrap()],
        &[],
    );
    source_server.abort();
    target_server.abort();

    assert_eq!(output.status.code(), Some(70), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("unexpected HTTP 302"),
        "{}",
        stderr(&output)
    );
    assert_eq!(source.len(), 1);
    assert_eq!(target.len(), 0);
    assert!(directory_names(&directory).is_empty());
    assert!(!stderr(&output).contains("private-secret"));
    let _ = std::fs::remove_dir_all(directory);
}

/// Serves the PNG in `chunks` pieces, `pause` apart, with its ETag.
fn slow_png(chunks: usize, pause: Duration) -> Router {
    let handler = move || async move {
        let pieces = EVIDENCE_PNG
            .chunks(EVIDENCE_PNG.len().div_ceil(chunks))
            .map(|piece| piece.to_vec())
            .collect::<Vec<_>>();
        let stream =
            futures_util::stream::unfold(pieces.into_iter(), move |mut pieces| async move {
                let piece = pieces.next()?;
                tokio::time::sleep(pause).await;
                Some((
                    Ok::<_, std::convert::Infallible>(Bytes::from(piece)),
                    pieces,
                ))
            });
        axum::response::Response::builder()
            .header("content-type", "image/png")
            .header("content-disposition", image_disposition())
            .header("etag", format!("\"{}\"", sha256_hex(&EVIDENCE_PNG)))
            .header("x-request-id", REQUEST_ID)
            .body(axum::body::Body::from_stream(stream))
            .unwrap()
    };
    Router::new().route(IMAGE_ROUTE, get(handler))
}

/// A slow body that ends within `--timeout` is saved; one that would end
/// after it exits 9 at the deadline, leaving no file and no partial file.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_image_slow_body_within_and_beyond_the_deadline() {
    let directory = image_directory();
    let (base_url, server) = spawn(slow_png(4, Duration::from_millis(150))).await;
    let path = directory.join("within.png");
    let within = run_image(
        &base_url,
        &[PDF_FACT_ID, EVIDENCE_ID, "--out", path.to_str().unwrap()],
        &[("CGD_TIMEOUT", "5s")],
    );
    server.abort();
    assert_eq!(within.status.code(), Some(0), "{}", stderr(&within));
    assert_eq!(std::fs::read(&path).unwrap(), EVIDENCE_PNG);

    let (base_url, server) = spawn(slow_png(7, Duration::from_millis(400))).await;
    let path = directory.join("beyond.png");
    let started = std::time::Instant::now();
    let beyond = run_image(
        &base_url,
        &[PDF_FACT_ID, EVIDENCE_ID, "--out", path.to_str().unwrap()],
        &[("CGD_TIMEOUT", "700ms")],
    );
    let elapsed = started.elapsed();
    server.abort();
    assert_eq!(beyond.status.code(), Some(9), "{}", stderr(&beyond));
    assert!(
        stderr(&beyond).contains("exceeded 700ms"),
        "{}",
        stderr(&beyond)
    );
    assert!(elapsed < Duration::from_secs(2), "{elapsed:?}");
    assert!(beyond.stdout.is_empty());
    assert_eq!(directory_names(&directory), ["within.png"]);
    let _ = std::fs::remove_dir_all(directory);
}

/// An interrupt while the bytes arrive exits 130 and removes the partial
/// file.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_image_interrupted_removes_the_partial_file() {
    let handler = || async {
        let first = futures_util::stream::once(async {
            Ok::<_, std::convert::Infallible>(Bytes::from_static(&EVIDENCE_PNG[..20]))
        });
        let stream = futures_util::StreamExt::chain(first, futures_util::stream::pending());
        axum::response::Response::builder()
            .header("content-type", "image/png")
            .header("content-disposition", image_disposition())
            .header("etag", format!("\"{}\"", sha256_hex(&EVIDENCE_PNG)))
            .header("x-request-id", REQUEST_ID)
            .body(axum::body::Body::from_stream(stream))
            .unwrap()
    };
    let (base_url, server) = spawn(Router::new().route(IMAGE_ROUTE, get(handler))).await;
    let directory = image_directory();
    let path = directory.join("image.png");
    let partial = directory.join("image.png.partial");
    let (mut command, config_root) = configured_cgd_command(
        &base_url,
        [
            "facts",
            "evidence-image",
            PDF_FACT_ID,
            EVIDENCE_ID,
            "--out",
            path.to_str().unwrap(),
        ],
        &[("CGD_TIMEOUT", "30s")],
    );
    let child = command
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::fs::metadata(&partial).map_or(true, |metadata| metadata.len() < 20) {
        assert!(
            std::time::Instant::now() < deadline,
            "no partial file appeared"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let delivered = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(delivered.success());
    let output = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::task::spawn_blocking(move || child.wait_with_output().unwrap()),
    )
    .await
    .expect("cgd did not stop after SIGINT")
    .unwrap();
    server.abort();
    let _ = std::fs::remove_dir_all(config_root);

    assert_eq!(output.status.code(), Some(130), "{}", stderr(&output));
    assert!(output.stdout.is_empty());
    assert!(directory_names(&directory).is_empty());
    let _ = std::fs::remove_dir_all(directory);
}

/// A consumer of `--out -` that keeps its pipe open and never reads does not
/// stop a Ctrl-C: the verified PNG, larger than the pipe's buffer, fills the
/// pipe, and the command still exits 130. The test learns that the first
/// bytes were written by waiting for the pipe to become readable, which
/// consumes nothing.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_image_to_a_stalled_stdout_reader_stops_on_ctrl_c() {
    let body = [&EVIDENCE_PNG[..], &[0; 4 * 1024 * 1024][..]].concat();
    let (base_url, capture, server) = spawn_image_fixture(vec![png_reply(&body)]).await;
    let (reader, writer) = std::io::pipe().unwrap();
    let reader =
        tokio::net::unix::pipe::Receiver::from_owned_fd(std::os::fd::OwnedFd::from(reader))
            .unwrap();
    let (mut command, config_root) = configured_cgd_command(&base_url, [], &[]);
    let mut child = command
        .args([
            "facts",
            "evidence-image",
            PDF_FACT_ID,
            EVIDENCE_ID,
            "--out",
            "-",
        ])
        .stdout(writer)
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // `command` holds the parent's copy of the pipe's write end.
    drop(command);
    tokio::time::timeout(Duration::from_secs(10), reader.readable())
        .await
        .expect("cgd wrote nothing to stdout")
        .unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(i32::try_from(child.id()).unwrap()),
        nix::sys::signal::Signal::SIGINT,
    )
    .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if std::time::Instant::now() > deadline {
            break None;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    if status.is_none() {
        child.kill().unwrap();
        child.wait().unwrap();
    }
    server.abort();
    let _ = std::fs::remove_dir_all(config_root);
    drop(reader);

    let status = status.expect("cgd did not stop after SIGINT while its stdout reader stalled");
    assert_eq!(status.code(), Some(130));
    assert_eq!(capture.len(), 1);
}

/// A Ctrl-C as soon as `<PATH>.partial` is reserved, before any response,
/// exits 130 and removes it, every time: the interruption is listened for
/// before the reservation is made. Repeated, because a listener registered
/// too late loses only the schedules that signal in between.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_image_interrupted_before_the_response_removes_the_partial_file() {
    let requests = Arc::new(AtomicU64::new(0));
    let counted = requests.clone();
    let handler = move || {
        let counted = counted.clone();
        async move {
            counted.fetch_add(1, Ordering::SeqCst);
            std::future::pending::<axum::response::Response>().await
        }
    };
    let (base_url, server) = spawn(Router::new().route(IMAGE_ROUTE, get(handler))).await;
    const ATTEMPTS: u64 = 25;
    for attempt in 1..=ATTEMPTS {
        let directory = image_directory();
        let path = directory.join("image.png");
        let partial = directory.join("image.png.partial");
        let (child, config_root) = spawn_image(
            &base_url,
            &[PDF_FACT_ID, EVIDENCE_ID, "--out", path.to_str().unwrap()],
            &[("CGD_TIMEOUT", "30s")],
        );
        let pid = nix::unistd::Pid::from_raw(i32::try_from(child.id()).unwrap());
        tokio::task::spawn_blocking(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while std::fs::symlink_metadata(&partial).is_err() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "no partial file appeared"
                );
                std::hint::spin_loop();
            }
            nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGINT).unwrap();
        })
        .await
        .unwrap();
        let output = finish(child, config_root).await;
        assert_eq!(
            output.status.code(),
            Some(130),
            "attempt {attempt}: {:?} {}",
            output.status,
            stderr(&output)
        );
        assert!(output.stdout.is_empty(), "attempt {attempt}");
        assert!(
            directory_names(&directory).is_empty(),
            "attempt {attempt}: {:?}",
            directory_names(&directory)
        );
        let _ = std::fs::remove_dir_all(directory);
    }
    server.abort();
    assert!(requests.load(Ordering::SeqCst) <= ATTEMPTS);
}

/// The image route, holding each transfer after its first 20 bytes until
/// `release` is notified, then sending the rest. `etag` names the SHA-256
/// the response states. Counts the requests.
fn held_png(release: Arc<tokio::sync::Notify>, etag: String, requests: Arc<AtomicU64>) -> Router {
    let handler = move || {
        let release = release.clone();
        let etag = etag.clone();
        let requests = requests.clone();
        async move {
            requests.fetch_add(1, Ordering::SeqCst);
            let first = futures_util::stream::once(async {
                Ok::<_, std::convert::Infallible>(Bytes::from_static(&EVIDENCE_PNG[..20]))
            });
            let rest = futures_util::stream::once(async move {
                release.notified().await;
                Ok::<_, std::convert::Infallible>(Bytes::from_static(&EVIDENCE_PNG[20..]))
            });
            axum::response::Response::builder()
                .header("content-type", "image/png")
                .header("content-disposition", image_disposition())
                .header("content-length", EVIDENCE_PNG.len().to_string())
                .header("etag", format!("\"{etag}\""))
                .header("x-request-id", REQUEST_ID)
                .body(axum::body::Body::from_stream(
                    futures_util::StreamExt::chain(first, rest),
                ))
                .unwrap()
        }
    };
    Router::new().route(IMAGE_ROUTE, get(handler))
}

/// `cgd … facts evidence-image <arguments>` started in the background, its
/// stdout and stderr piped.
fn spawn_image(
    base_url: &str,
    arguments: &[&str],
    environment: &[(&str, &str)],
) -> (std::process::Child, PathBuf) {
    let (mut command, config_root) = configured_cgd_command(base_url, [], environment);
    let child = command
        .args(["facts", "evidence-image"])
        .args(arguments)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    (child, config_root)
}

/// Waits until `partial` holds the first 20 bytes of a held transfer.
async fn wait_for_held_transfer(partial: &std::path::Path) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while std::fs::metadata(partial).map_or(true, |metadata| metadata.len() < 20) {
        assert!(
            std::time::Instant::now() < deadline,
            "no partial file appeared"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn finish(child: std::process::Child, config_root: PathBuf) -> Output {
    let output = tokio::time::timeout(
        Duration::from_secs(15),
        tokio::task::spawn_blocking(move || child.wait_with_output().unwrap()),
    )
    .await
    .expect("cgd did not finish")
    .unwrap();
    let _ = std::fs::remove_dir_all(config_root);
    output
}

/// A saved file's JSON record agrees with the bytes on disk: its size and
/// SHA-256 are those of the file, which holds the PNG as served.
fn assert_record_describes_the_file(output: &Output, path: &std::path::Path) {
    let record: Value = serde_json::from_slice(&output.stdout).unwrap();
    let saved = std::fs::read(path).unwrap();
    assert_eq!(record["path"], path.to_str().unwrap());
    assert_eq!(record["byte_size"], saved.len());
    assert_eq!(record["sha256"], sha256_hex(&saved));
    assert_eq!(saved, EVIDENCE_PNG);
}

/// Two saves to one `--out` that overlap, with and without `--force` on
/// either: the second finds `<PATH>.partial` reserved by the first and
/// exits 2 before any request, leaving it alone; the first saves the PNG,
/// and its record's size and SHA-256 describe the saved bytes. When the
/// first transfer fails, it removes only its own partial file and nothing
/// is saved.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_image_overlapping_saves_publish_only_verified_bytes() {
    for (first_force, second_force, verified) in [
        (false, false, true),
        (true, true, true),
        (false, true, true),
        (true, false, true),
        (false, true, false),
    ] {
        let case = format!(
            "first --force {first_force}, second --force {second_force}, verified {verified}"
        );
        let release = Arc::new(tokio::sync::Notify::new());
        let requests = Arc::new(AtomicU64::new(0));
        let etag = if verified {
            sha256_hex(&EVIDENCE_PNG)
        } else {
            sha256_hex(b"another image")
        };
        let (base_url, server) = spawn(held_png(release.clone(), etag, requests.clone())).await;
        let directory = image_directory();
        let path = directory.join("image.png");
        let partial = directory.join("image.png.partial");
        let arguments = |force: bool| {
            let mut arguments = vec![PDF_FACT_ID, EVIDENCE_ID, "--out", path.to_str().unwrap()];
            if force {
                arguments.push("--force");
            }
            arguments
        };
        let environment = [("CGD_OUTPUT", "json"), ("CGD_TIMEOUT", "10s")];
        let (first, config_root) = spawn_image(&base_url, &arguments(first_force), &environment);
        wait_for_held_transfer(&partial).await;
        let held = std::fs::read(&partial).unwrap();

        // A held second transfer would end at its own deadline.
        let second = run_image(
            &base_url,
            &arguments(second_force),
            &[("CGD_OUTPUT", "json"), ("CGD_TIMEOUT", "2s")],
        );
        assert_eq!(second.status.code(), Some(2), "{case}: {}", stderr(&second));
        assert!(second.stdout.is_empty(), "{case}");
        assert!(
            stderr(&second)
                .contains("image.png.partial exists: another cgd may be saving this image"),
            "{case}: {}",
            stderr(&second)
        );
        assert_eq!(requests.load(Ordering::SeqCst), 1, "{case}");
        assert_eq!(std::fs::read(&partial).unwrap(), held, "{case}");

        release.notify_one();
        let first = finish(first, config_root).await;
        server.abort();
        if verified {
            assert_eq!(first.status.code(), Some(0), "{case}: {}", stderr(&first));
            assert_record_describes_the_file(&first, &path);
            assert_eq!(directory_names(&directory), ["image.png"], "{case}");
        } else {
            assert_eq!(first.status.code(), Some(70), "{case}: {}", stderr(&first));
            assert!(first.stdout.is_empty(), "{case}");
            assert!(directory_names(&directory).is_empty(), "{case}");
        }
        let _ = std::fs::remove_dir_all(directory);
    }
}

/// A file created at `--out` while the image is fetched is kept: the save
/// exits 2 after its one request, writes no record and removes its partial
/// file. With `--force` the late regular file is replaced.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_image_keeps_a_destination_created_during_the_transfer() {
    for force in [false, true] {
        let release = Arc::new(tokio::sync::Notify::new());
        let requests = Arc::new(AtomicU64::new(0));
        let (base_url, server) = spawn(held_png(
            release.clone(),
            sha256_hex(&EVIDENCE_PNG),
            requests.clone(),
        ))
        .await;
        let directory = image_directory();
        let path = directory.join("image.png");
        let mut arguments = vec![PDF_FACT_ID, EVIDENCE_ID, "--out", path.to_str().unwrap()];
        if force {
            arguments.push("--force");
        }
        let (child, config_root) = spawn_image(&base_url, &arguments, &[("CGD_OUTPUT", "json")]);
        wait_for_held_transfer(&directory.join("image.png.partial")).await;
        std::fs::write(&path, b"created meanwhile").unwrap();
        release.notify_one();
        let output = finish(child, config_root).await;
        server.abort();
        assert_eq!(requests.load(Ordering::SeqCst), 1);
        if force {
            assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
            assert_record_describes_the_file(&output, &path);
        } else {
            assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
            assert!(output.stdout.is_empty());
            assert!(
                stderr(&output).contains("appeared while the image was fetched and was kept"),
                "{}",
                stderr(&output)
            );
            assert_eq!(std::fs::read(&path).unwrap(), b"created meanwhile");
        }
        assert_eq!(directory_names(&directory), ["image.png"]);
        let _ = std::fs::remove_dir_all(directory);
    }
}

/// `command` run by `sh` under `umask`.
#[cfg(unix)]
fn with_umask(command: &Command, umask: &str) -> Command {
    let mut shell = Command::new("sh");
    shell
        .arg("-c")
        .arg(format!("umask {umask} && exec \"$0\" \"$@\""))
        .arg(command.get_program())
        .args(command.get_args());
    for (key, value) in command.get_envs() {
        match value {
            Some(value) => shell.env(key, value),
            None => shell.env_remove(key),
        };
    }
    shell
}

#[cfg(unix)]
fn file_mode(path: &std::path::Path) -> u32 {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::symlink_metadata(path)
        .unwrap()
        .permissions()
        .mode()
        & 0o7777
}

/// The partial file and the saved file are private to the user (`0600`)
/// under the umasks 022, 002 and 077, from before the first byte arrives;
/// a forced replacement of a regular file also respects the owner read and
/// write bits seen by the final check.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_image_saves_a_private_file() {
    for umask in ["022", "002", "077"] {
        let release = Arc::new(tokio::sync::Notify::new());
        let requests = Arc::new(AtomicU64::new(0));
        let (base_url, server) = spawn(held_png(
            release.clone(),
            sha256_hex(&EVIDENCE_PNG),
            requests,
        ))
        .await;
        let directory = image_directory();
        let path = directory.join("image.png");
        let partial = directory.join("image.png.partial");
        let (command, config_root) = configured_cgd_command(
            &base_url,
            [
                "facts",
                "evidence-image",
                PDF_FACT_ID,
                EVIDENCE_ID,
                "--out",
                path.to_str().unwrap(),
            ],
            &[],
        );
        let child = with_umask(&command, umask)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        wait_for_held_transfer(&partial).await;
        assert_eq!(
            file_mode(&partial),
            0o600,
            "partial file under umask {umask}"
        );
        release.notify_one();
        let output = finish(child, config_root).await;
        server.abort();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert_eq!(file_mode(&path), 0o600, "saved file under umask {umask}");
        let _ = std::fs::remove_dir_all(directory);
    }

    let (base_url, _capture, server) = spawn_image_fixture(vec![png_reply(&EVIDENCE_PNG)]).await;
    let directory = image_directory();
    for (before, after) in [
        (0o600, 0o600),
        (0o644, 0o600),
        (0o640, 0o600),
        (0o400, 0o400),
    ] {
        use std::os::unix::fs::PermissionsExt as _;
        let path = directory.join(format!("replaced-{before:o}.png"));
        std::fs::write(&path, b"earlier").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(before)).unwrap();
        let (command, config_root) = configured_cgd_command(
            &base_url,
            [
                "facts",
                "evidence-image",
                PDF_FACT_ID,
                EVIDENCE_ID,
                "--out",
                path.to_str().unwrap(),
                "--force",
            ],
            &[],
        );
        let output = with_umask(&command, "022").output().unwrap();
        let _ = std::fs::remove_dir_all(config_root);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert_eq!(std::fs::read(&path).unwrap(), EVIDENCE_PNG);
        assert_eq!(file_mode(&path), after, "replacing a {before:o} file");
    }
    server.abort();
    let _ = std::fs::remove_dir_all(directory);
}

/// When the pre-request check finds a named pipe, socket or device at
/// `--out`, the command exits 2 with either force setting and leaves that
/// entry in place.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_image_never_replaces_a_special_file() {
    use std::os::unix::fs::FileTypeExt as _;
    let (base_url, capture, server) = spawn_image_fixture(vec![png_reply(&EVIDENCE_PNG)]).await;
    let directory = image_directory();
    let fifo = directory.join("pipe.png");
    assert!(Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success());
    let socket = directory.join("socket.png");
    let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let device = PathBuf::from("/dev/null");
    let kind_of = |path: &PathBuf| {
        let kind = std::fs::symlink_metadata(path).unwrap().file_type();
        if kind.is_fifo() {
            "named pipe"
        } else if kind.is_socket() {
            "socket"
        } else if kind.is_char_device() {
            "character device"
        } else {
            "other"
        }
    };
    let cases = [
        (&fifo, "named pipe"),
        (&socket, "socket"),
        (&device, "character device"),
    ];
    for (path, kind) in cases {
        for force in [false, true] {
            let mut arguments = vec![PDF_FACT_ID, EVIDENCE_ID, "--out", path.to_str().unwrap()];
            if force {
                arguments.push("--force");
            }
            let output = run_image(&base_url, &arguments, &[]);
            let case = format!("{} with --force {force}", path.display());
            assert_eq!(output.status.code(), Some(2), "{case}: {}", stderr(&output));
            assert!(output.stdout.is_empty(), "{case}");
            assert!(
                stderr(&output).contains("is not a regular file")
                    && stderr(&output).contains("pass --out - and redirect stdout"),
                "{case}: {}",
                stderr(&output)
            );
            assert_eq!(kind_of(path), kind, "{case}");
        }
    }
    server.abort();
    assert_eq!(capture.len(), 0);
    assert_eq!(directory_names(&directory), ["pipe.png", "socket.png"]);
    let _ = std::fs::remove_dir_all(directory);
}

/// The record names the saved file by the exact path given: a file name
/// with a tab (a Unicode name on Windows, where a tab is reserved) is saved
/// under that name, JSON and JSONL spell it as JSON does, and `--quiet`
/// prints the path as given when redirected; the table escapes a tab.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_image_record_names_the_exact_path() {
    let (base_url, _capture, server) = spawn_image_fixture(vec![png_reply(&EVIDENCE_PNG)]).await;
    let directory = image_directory();
    let filename = if cfg!(windows) {
        "operating profit – été.png"
    } else {
        "operating\tprofit.png"
    };
    let path = directory.join(filename);
    let shown = path.to_str().unwrap();
    let mut outputs = Vec::new();
    for mode in [
        &["--output", "json"][..],
        &["--output", "jsonl"],
        &["--quiet"],
        &["--output", "table"],
    ] {
        let mut arguments = vec![PDF_FACT_ID, EVIDENCE_ID, "--out", shown, "--force"];
        arguments.extend(mode);
        let output = run_image(&base_url, &arguments, &[]);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{mode:?}: {}",
            stderr(&output)
        );
        assert_eq!(std::fs::read(&path).unwrap(), EVIDENCE_PNG);
        outputs.push(String::from_utf8(output.stdout).unwrap());
    }
    server.abort();
    let [json, jsonl, quiet, table]: [String; 4] = outputs.try_into().unwrap();
    assert_eq!(serde_json::from_str::<Value>(&json).unwrap()["path"], shown);
    assert_eq!(
        serde_json::from_str::<Value>(&jsonl).unwrap()["path"],
        shown
    );
    assert_eq!(quiet, format!("{shown}\n"));
    assert!(
        table
            .lines()
            .any(|line| line == format!("path                 {}", shown.replace('\t', "\\t"))),
        "{table}"
    );
    assert_eq!(directory_names(&directory), [filename]);
    let _ = std::fs::remove_dir_all(directory);
}

/// A path that is not UTF-8 cannot be named exactly by the record, so it
/// exits 2 before any request and nothing is written.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_image_refuses_a_path_the_record_cannot_name() {
    use std::os::unix::ffi::OsStrExt as _;
    let (base_url, capture, server) = spawn_image_fixture(vec![png_reply(&EVIDENCE_PNG)]).await;
    let directory = image_directory();
    let path = directory.join(std::ffi::OsStr::from_bytes(b"image-\xff.png"));
    let (mut command, config_root) = configured_cgd_command(&base_url, [], &[]);
    let output = command
        .args([
            "--output",
            "json",
            "facts",
            "evidence-image",
            PDF_FACT_ID,
            EVIDENCE_ID,
            "--out",
        ])
        .arg(&path)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(config_root);
    server.abort();
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(output.stdout.is_empty());
    assert!(
        stderr(&output).contains("is not valid UTF-8"),
        "{}",
        stderr(&output)
    );
    assert_eq!(capture.len(), 0);
    assert!(directory_names(&directory).is_empty());
    let _ = std::fs::remove_dir_all(directory);
}

/// A denial whose problem body is cut off cannot say whether it may be
/// retried, so it is not: one request, the exit of its HTTP status with the
/// header's request ID, and nothing on stdout. A complete `quota_exceeded`
/// is not retried even when it says `retryable: true`; a complete
/// `rate_limited` is retried once, but only once it has been read as this
/// response's problem: one whose request ID differs from the header's is
/// refused after one request and exits 70.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_image_does_not_retry_a_cut_off_denial() {
    for (status, reason, code, exit, message) in [
        (
            429,
            "Too Many Requests",
            "quota_exceeded",
            7,
            "Coragrid API rate limit reached",
        ),
        (
            403,
            "Forbidden",
            "insufficient_scope",
            4,
            "Coragrid API denied access",
        ),
    ] {
        let body = image_problem_reply(
            StatusCode::from_u16(status).unwrap(),
            code,
            reason,
            false,
            Some("0"),
        )
        .body;
        let mut response = format!(
            "HTTP/1.1 {status} {reason}\r\ncontent-type: application/problem+json\r\ncontent-length: {}\r\nx-request-id: {REQUEST_ID}\r\nretry-after: 0\r\n\r\n",
            body.len() + 100
        )
        .into_bytes();
        response.extend_from_slice(&body[..body.len() / 2]);
        let (base_url, connections, server) = spawn_raw_http(response).await;
        let directory = image_directory();
        let path = directory.join("image.png");
        let output = run_image(
            &base_url,
            &[PDF_FACT_ID, EVIDENCE_ID, "--out", path.to_str().unwrap()],
            &[("CGD_TIMEOUT", "10s")],
        );
        server.abort();
        assert_eq!(
            output.status.code(),
            Some(exit),
            "{status}: {}",
            stderr(&output)
        );
        assert_eq!(connections.load(Ordering::SeqCst), 1, "{status}");
        assert!(output.stdout.is_empty());
        assert!(
            stderr(&output).contains(&format!(
                "{message} (request {REQUEST_ID}); its problem body was cut off"
            )),
            "{status}: {}",
            stderr(&output)
        );
        assert!(directory_names(&directory).is_empty());
        let _ = std::fs::remove_dir_all(directory);
    }

    for (code, header_request_id, requests, exit) in [
        ("quota_exceeded", REQUEST_ID, 1, 7),
        ("rate_limited", REQUEST_ID, 2, 7),
        ("rate_limited", "req_014d2pf2dbsqqg28t5cy4tqkfg", 1, 70),
    ] {
        let case = format!("{code}, header request ID {header_request_id}");
        let mut reply = image_problem_reply(
            StatusCode::TOO_MANY_REQUESTS,
            code,
            "Too many requests",
            true,
            Some("0"),
        );
        for (name, value) in &mut reply.headers {
            if *name == "x-request-id" {
                *value = header_request_id.to_owned();
            }
        }
        let (base_url, capture, server) = spawn_image_fixture(vec![reply]).await;
        let output = run_image(
            &base_url,
            &[PDF_FACT_ID, EVIDENCE_ID, "--out", "-"],
            &[("CGD_TIMEOUT", "10s")],
        );
        server.abort();
        assert_eq!(
            output.status.code(),
            Some(exit),
            "{case}: {}",
            stderr(&output)
        );
        assert_eq!(capture.len(), requests, "{case}");
        assert!(output.stdout.is_empty(), "{case}");
        if exit == 70 {
            assert!(
                stderr(&output)
                    .contains("RFC 9457 problem request ID does not match the response header"),
                "{case}: {}",
                stderr(&output)
            );
        }
    }
}

/// A refused file name with bidirectional controls and a newline prints one
/// escaped diagnostic line, before any request; a problem's request ID is
/// escaped alike.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_image_escapes_bidirectional_controls_in_diagnostics() {
    let (base_url, capture, server) = spawn_image_fixture(vec![png_reply(&EVIDENCE_PNG)]).await;
    let directory = image_directory();
    let path = directory.join("image\u{2066}\u{202e}gnp.\nexe.png");
    std::fs::write(&path, b"kept").unwrap();
    let output = run_image(
        &base_url,
        &[PDF_FACT_ID, EVIDENCE_ID, "--out", path.to_str().unwrap()],
        &[],
    );
    server.abort();
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert_eq!(capture.len(), 0);
    let diagnostic = stderr(&output);
    // Besides the loopback endpoint's warning, one line.
    let lines = diagnostic
        .lines()
        .filter(|line| !line.starts_with("warning: using explicitly configured API endpoint"))
        .collect::<Vec<_>>();
    assert_eq!(lines.len(), 1, "{diagnostic}");
    assert!(lines[0].starts_with("error: --out "), "{diagnostic}");
    assert!(
        diagnostic.contains("image\\u{2066}\\u{202e}gnp.\\nexe.png exists"),
        "{diagnostic}"
    );
    assert!(
        !diagnostic.contains(['\u{2066}', '\u{202e}']),
        "{diagnostic}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"kept");
    let _ = std::fs::remove_dir_all(directory);

    let mut reply = image_problem_reply(
        StatusCode::NOT_FOUND,
        "not_found",
        "Resource not found",
        false,
        None,
    );
    reply.headers.retain(|(name, _)| *name != "x-request-id");
    let mut body: Value = serde_json::from_slice(&reply.body).unwrap();
    body["request_id"] = json!("req_\u{202e}014d2pf2dbsqqg28t5cy4tqkff");
    reply.body = serde_json::to_vec(&body).unwrap();
    let (base_url, _capture, server) = spawn_image_fixture(vec![reply]).await;
    let output = run_image(&base_url, &[PDF_FACT_ID, EVIDENCE_ID, "--out", "-"], &[]);
    server.abort();
    assert_eq!(output.status.code(), Some(5), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("request: req_\\u{202e}014d2pf2dbsqqg28t5cy4tqkff\n"),
        "{}",
        stderr(&output)
    );
    assert!(!stderr(&output).contains('\u{202e}'), "{}", stderr(&output));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn document_get_is_metadata_only_and_preserves_additive_json() {
    async fn handler(
        State(capture): State<Capture>,
        Path(document_id): Path<String>,
        headers: HeaderMap,
    ) -> Json<Value> {
        capture.record(
            "GET",
            format!("/v1/documents/{document_id}"),
            &headers,
            Vec::new(),
        );
        let mut value = json!({
            "data": {
                "id": DOCUMENT_ID,
                "object": "document",
                "lifecycle": {"status": "active"},
                "company_id": COMPANY_ID,
                "source": {
                    "system": "official_company_register",
                    "record_id": "filing-2025-001"
                },
                "document_type": "annual_accounts",
                "title": "Example Robotics Oy annual accounts 2025",
                "collected_at": "2026-07-15T07:00:00Z",
                "availability": "metadata_only",
                "access": {"metadata": true, "bytes": false}
            }
        });
        value["data"]["future_public_field"] = json!({"preserved": true});
        Json(value)
    }

    let capture = Capture::default();
    let (base_url, server) = spawn(
        Router::new()
            .route("/v1/documents/{document_id}", get(handler))
            .with_state(capture.clone()),
    )
    .await;
    let output = run_cgd(
        &base_url,
        [
            "--output",
            "json",
            "documents",
            "get",
            DOCUMENT_ID,
            "--metadata",
        ],
    );
    server.abort();

    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["id"], DOCUMENT_ID);
    assert_eq!(value["access"]["metadata"], true);
    assert_eq!(value["access"]["bytes"], false);
    assert_eq!(value["future_public_field"]["preserved"], true);
    let request = capture.one();
    assert_eq!(request.path, format!("/v1/documents/{DOCUMENT_ID}"));
    assert!(request.body.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn search_jsonl_is_one_public_item_per_line_and_uses_the_reviewed_body() {
    async fn handler(
        State(capture): State<Capture>,
        method: Method,
        headers: HeaderMap,
        body: Bytes,
    ) -> Json<Value> {
        capture.record(
            method.as_str(),
            "/v1/companies/search".to_owned(),
            &headers,
            body.to_vec(),
        );
        Json(json!({
            "data": [{
                "id": COMPANY_ID,
                "object": "company",
                "lifecycle": {"status": "active"},
                "name": "Example Robotics Oy",
                "country_code": "FI",
                "relevance_score": 0.91,
                "additive": "kept"
            }],
            "next_cursor": null,
            "future_page_metadata": {"safe_to_ignore": true}
        }))
    }

    let capture = Capture::default();
    let (base_url, server) = spawn(
        Router::new()
            .route("/v1/companies/search", any(handler))
            .with_state(capture.clone()),
    )
    .await;
    let output = run_cgd(
        &base_url,
        [
            "--output",
            "jsonl",
            "companies",
            "search",
            "--query",
            "Nordic robotics",
            "--mode",
            "structured",
            "--address-country",
            "fi",
            "--jurisdiction",
            "ca",
            "--status",
            "Active",
            "--limit",
            "25",
        ],
    );
    server.abort();

    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let lines = String::from_utf8(output.stdout).unwrap();
    assert_eq!(lines.lines().count(), 1);
    let item: Value = serde_json::from_str(lines.trim_end()).unwrap();
    assert_eq!(item["id"], COMPANY_ID);
    assert_eq!(item["additive"], "kept");

    let request = capture.one();
    assert_uncoded_query(&request);
    assert_eq!(request.path, "/v1/companies/search");
    let expected_authorization = format!("Bearer {API_KEY}");
    assert_eq!(
        request.authorization.as_deref(),
        Some(expected_authorization.as_str())
    );
    assert_eq!(
        request.accept.as_deref(),
        Some("application/json, application/problem+json")
    );
    assert_eq!(request.content_type.as_deref(), Some("application/json"));
    assert_eq!(
        request.user_agent.as_deref(),
        Some(concat!("cgd/", env!("CARGO_PKG_VERSION")))
    );
    let request: Value = serde_json::from_slice(&request.body).unwrap();
    assert_eq!(request["query"], "Nordic robotics");
    assert_eq!(request["mode"], "structured");
    assert_eq!(request["filters"]["address_countries"], json!(["FI"]));
    assert_eq!(request["filters"]["jurisdiction"], "CA");
    assert_eq!(request["filters"]["company_status"], json!(["active"]));
    assert_eq!(request["include"], json!(["profile"]));
    assert_eq!(request["limit"], 25);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn search_all_preserves_cursor_bound_limit_and_truncates_final_page_locally() {
    async fn handler(
        State(capture): State<Capture>,
        method: Method,
        headers: HeaderMap,
        body: Bytes,
    ) -> Json<Value> {
        capture.record(
            method.as_str(),
            "/v1/companies/search".to_owned(),
            &headers,
            body.to_vec(),
        );
        let (start, next_cursor) = match capture.len() {
            1 => (0, "cursor-page-2"),
            2 => (25, "cursor-page-3"),
            request_count => panic!("unexpected search request {request_count}"),
        };
        let data = (start..start + 25)
            .map(|index| {
                json!({
                    "id": COMPANY_ID,
                    "object": "company",
                    "lifecycle": {"status": "active"},
                    "name": format!("Company {index}")
                })
            })
            .collect::<Vec<_>>();

        Json(json!({
            "data": data,
            "next_cursor": next_cursor
        }))
    }

    let capture = Capture::default();
    let (base_url, server) = spawn(
        Router::new()
            .route("/v1/companies/search", any(handler))
            .with_state(capture.clone()),
    )
    .await;
    let output = run_cgd(
        &base_url,
        [
            "--output",
            "json",
            "companies",
            "search",
            "--address-country",
            "fi",
            "--limit",
            "25",
            "--all",
            "--max-results",
            "30",
        ],
    );
    server.abort();

    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["data"].as_array().unwrap().len(), 30);
    assert!(value["next_cursor"].is_null());

    let requests = capture.0.lock().unwrap();
    assert_eq!(requests.len(), 2);
    requests.iter().for_each(assert_uncoded_query);
    let first: Value = serde_json::from_slice(&requests[0].body).unwrap();
    let second: Value = serde_json::from_slice(&requests[1].body).unwrap();
    assert_eq!(first["limit"], 25);
    assert!(first["cursor"].is_null());
    assert_eq!(second["limit"], 25);
    assert_eq!(second["cursor"], "cursor-page-2");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn search_all_follows_advancing_cursors_across_empty_pages() {
    async fn handler(State(capture): State<Capture>) -> Json<Value> {
        capture.record(
            "QUERY",
            "/v1/companies/search".to_owned(),
            &HeaderMap::new(),
            Vec::new(),
        );
        let request_count = capture.len();
        Json(json!({
            "data": [],
            "next_cursor": (request_count < 3).then(|| format!("fresh-cursor-{request_count}"))
        }))
    }

    let capture = Capture::default();
    let (base_url, server) = spawn(
        Router::new()
            .route("/v1/companies/search", any(handler))
            .with_state(capture.clone()),
    )
    .await;
    let output = run_cgd(
        &base_url,
        [
            "--output",
            "json",
            "companies",
            "search",
            "--address-country",
            "fi",
            "--all",
            "--max-results",
            "30",
        ],
    );
    server.abort();

    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        json!({"data": [], "next_cursor": null})
    );
    assert_eq!(capture.len(), 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn search_all_bounds_fresh_continuation_cursors() {
    async fn handler(State(capture): State<Capture>) -> Json<Value> {
        capture.record(
            "QUERY",
            "/v1/companies/search".to_owned(),
            &HeaderMap::new(),
            Vec::new(),
        );
        Json(json!({
            "data": [],
            "next_cursor": format!("fresh-cursor-{}", capture.len())
        }))
    }

    let capture = Capture::default();
    let (base_url, server) = spawn(
        Router::new()
            .route("/v1/companies/search", any(handler))
            .with_state(capture.clone()),
    )
    .await;
    let output = run_cgd(
        &base_url,
        [
            "--output",
            "json",
            "companies",
            "search",
            "--address-country",
            "fi",
            "--all",
            "--max-results",
            "1",
        ],
    );
    server.abort();

    assert_eq!(output.status.code(), Some(70));
    assert!(stderr(&output).contains("API pagination exceeded the 2-page safety limit"));
    assert_eq!(capture.len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn read_only_search_retries_a_retryable_problem_and_replays_the_same_body() {
    async fn handler(
        State(state): State<RetryState>,
        method: Method,
        headers: HeaderMap,
        body: Bytes,
    ) -> axum::response::Response {
        state.capture.record(
            method.as_str(),
            "/v1/companies/search".to_owned(),
            &headers,
            body.to_vec(),
        );
        let attempt = state.attempts.fetch_add(1, Ordering::SeqCst);
        let mut response_headers = HeaderMap::new();
        response_headers.insert(
            "x-request-id",
            "req_014d2pf2dbsqqg28t5cy4tqkff".parse().unwrap(),
        );
        response_headers.insert("retry-after", "0".parse().unwrap());
        if attempt == 0 {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                response_headers,
                Json(json!({
                    "type": "https://coragrid.com/problems/dependency-unavailable",
                    "title": "Service temporarily unavailable",
                    "status": 503,
                    "detail": "A required Coragrid service is temporarily unavailable.",
                    "instance": "/v1/companies/search",
                    "request_id": "req_014d2pf2dbsqqg28t5cy4tqkff",
                    "code": "dependency_unavailable",
                    "retryable": true
                })),
            )
                .into_response();
        }

        (
            StatusCode::OK,
            response_headers,
            Json(json!({
                "data": [{
                    "id": COMPANY_ID,
                    "object": "company",
                    "lifecycle": {"status": "active"},
                    "name": "Example Robotics Oy",
                    "relevance_score": 0.91
                }],
                "next_cursor": null
            })),
        )
            .into_response()
    }

    let state = RetryState::default();
    let (base_url, server) = spawn(
        Router::new()
            .route("/v1/companies/search", any(handler))
            .with_state(state.clone()),
    )
    .await;
    let output = run_cgd(
        &base_url,
        [
            "--output",
            "json",
            "companies",
            "search",
            "--query",
            "Nordic robotics",
        ],
    );
    server.abort();

    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(state.attempts.load(Ordering::SeqCst), 2);
    assert_eq!(state.capture.len(), 2);
    let requests = state.capture.0.lock().unwrap();
    requests.iter().for_each(assert_uncoded_query);
    assert_eq!(requests[0].body, requests[1].body);
    assert_eq!(requests[0].authorization, requests[1].authorization);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_api_bypasses_ambient_proxy_configuration() {
    async fn api_handler(Path(company_id): Path<String>) -> Json<Value> {
        Json(json!({
            "data": {
                "id": company_id,
                "object": "company",
                "lifecycle": {"status": "active"},
                "name": "Direct Loopback Company"
            }
        }))
    }

    async fn proxy_handler(
        State(capture): State<Capture>,
        request: axum::extract::Request,
    ) -> StatusCode {
        capture.record(
            request.method().as_str(),
            request.uri().to_string(),
            request.headers(),
            Vec::new(),
        );
        StatusCode::BAD_GATEWAY
    }

    let (base_url, api_server) =
        spawn(Router::new().route("/v1/companies/{company_id}", get(api_handler))).await;
    let proxy_capture = Capture::default();
    let (proxy_url, proxy_server) = spawn(
        Router::new()
            .fallback(proxy_handler)
            .with_state(proxy_capture.clone()),
    )
    .await;
    let output = run_cgd_with_env(
        &base_url,
        ["--output", "json", "companies", "get", COMPANY_ID],
        &[
            ("HTTP_PROXY", proxy_url.as_str()),
            ("http_proxy", proxy_url.as_str()),
            ("NO_PROXY", ""),
            ("no_proxy", ""),
        ],
    );
    api_server.abort();
    proxy_server.abort();

    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(proxy_capture.len(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remote_https_honors_system_proxy_without_leaking_bearer_on_connect() {
    async fn proxy_handler(
        State(capture): State<Capture>,
        request: axum::extract::Request,
    ) -> StatusCode {
        capture.record(
            request.method().as_str(),
            request.uri().to_string(),
            request.headers(),
            Vec::new(),
        );
        StatusCode::BAD_GATEWAY
    }

    let proxy_capture = Capture::default();
    let (proxy_url, proxy_server) = spawn(
        Router::new()
            .fallback(proxy_handler)
            .with_state(proxy_capture.clone()),
    )
    .await;
    let output = run_cgd_with_env(
        "https://api.coragrid.invalid/",
        ["auth", "status"],
        &[
            ("HTTPS_PROXY", proxy_url.as_str()),
            ("https_proxy", proxy_url.as_str()),
            ("NO_PROXY", ""),
            ("no_proxy", ""),
        ],
    );
    proxy_server.abort();

    assert_eq!(output.status.code(), Some(8));
    assert!(proxy_capture.len() >= 1);
    let request = proxy_capture.first();
    assert_eq!(request.method, "CONNECT");
    assert_eq!(request.path, "api.coragrid.invalid:443");
    assert!(request.authorization.is_none());
    assert!(!stderr(&output).contains("private-secret"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn configured_timeout_is_one_total_request_deadline() {
    async fn handler() -> Json<Value> {
        tokio::time::sleep(Duration::from_secs(5)).await;
        Json(json!({"data": {}}))
    }

    let (base_url, server) = spawn(Router::new().route("/v1/me", get(handler))).await;
    let started = std::time::Instant::now();
    let output = run_cgd_with_env(&base_url, ["auth", "status"], &[("CGD_TIMEOUT", "100ms")]);
    server.abort();

    assert_eq!(output.status.code(), Some(9));
    assert!(output.stdout.is_empty());
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(stderr(&output).contains("exceeded 100ms"));
    assert!(!stderr(&output).contains("private-secret"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deadline_503_respects_retry_after_attempt_limit_and_total_deadline() {
    async fn handler(
        State((state, slow_retry)): State<(RetryState, bool)>,
        method: Method,
        headers: HeaderMap,
        body: Bytes,
    ) -> (StatusCode, HeaderMap, Json<Value>) {
        state.capture.record(
            method.as_str(),
            "/v1/companies/search".to_owned(),
            &headers,
            body.to_vec(),
        );
        if state.attempts.fetch_add(1, Ordering::SeqCst) > 0 && slow_retry {
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
        let mut headers = HeaderMap::new();
        headers.insert("retry-after", "1".parse().unwrap());
        headers.insert("content-type", "application/problem+json".parse().unwrap());
        headers.insert(
            "x-request-id",
            "req_014d2pf2dbsqqg28t5cy4tqkff".parse().unwrap(),
        );
        (
            StatusCode::SERVICE_UNAVAILABLE,
            headers,
            Json(json!({
                "type": "https://coragrid.com/problems/deadline-exceeded",
                "title": "Request deadline exceeded", "status": 503,
                "detail": "The operation did not complete before its deadline.",
                "instance": "/v1/companies/search",
                "request_id": "req_014d2pf2dbsqqg28t5cy4tqkff",
                "code": "deadline_exceeded", "retryable": true
            })),
        )
    }

    // Retry-After cannot fit; one permitted retry; slow retry consumes only the
    // remaining budget. No case may reset the timeout or make a third attempt.
    // The cases share nothing, so they run at once.
    let cases = [("100ms", false, 1), ("3s", false, 2), ("1500ms", true, 2)].map(
        |(timeout, slow_retry, attempts)| {
            tokio::spawn(async move {
                let state = RetryState::default();
                let (base_url, server) = spawn(
                    Router::new()
                        .route("/v1/companies/search", any(handler))
                        .with_state((state.clone(), slow_retry)),
                )
                .await;
                let started = std::time::Instant::now();
                let output = tokio::task::spawn_blocking(move || {
                    run_cgd_with_env(
                        &base_url,
                        ["companies", "search", "--query", "Nordic robotics"],
                        &[("CGD_TIMEOUT", timeout)],
                    )
                })
                .await
                .unwrap();
                let elapsed = started.elapsed();
                server.abort();
                (timeout, slow_retry, attempts, state, output, elapsed)
            })
        },
    );
    for case in cases {
        let (timeout, slow_retry, attempts, state, output, elapsed) = case.await.unwrap();
        assert_eq!(
            output.status.code(),
            Some(9),
            "{timeout}: {}",
            stderr(&output)
        );
        assert_eq!(state.attempts.load(Ordering::SeqCst), attempts, "{timeout}");
        assert!(elapsed < Duration::from_secs(3), "{timeout}: {elapsed:?}");
        if attempts == 2 {
            assert!(elapsed >= Duration::from_secs(1), "{timeout}: {elapsed:?}");
        }
        if slow_retry {
            assert!(
                stderr(&output).contains("Coragrid API request exceeded "),
                "{}",
                stderr(&output)
            );
        } else {
            assert!(stderr(&output).contains("req_014d2pf2dbsqqg28t5cy4tqkff"));
        }
        assert!(output.stdout.is_empty());
        assert!(!stderr(&output).contains("private-secret"));
        let requests = state.capture.0.lock().unwrap();
        requests.iter().for_each(assert_uncoded_query);
        for request in requests.iter().skip(1) {
            assert_eq!(request.body, requests[0].body);
            assert_eq!(request.authorization, requests[0].authorization);
        }
    }
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn headless_signals_cancel_the_in_flight_request_with_exit_130() {
    for signal in ["-INT", "-TERM"] {
        assert_headless_signal(signal).await;
    }
}

#[cfg(unix)]
async fn assert_headless_signal(signal: &str) {
    async fn handler(
        State(state): State<SlowState>,
        method: Method,
        headers: HeaderMap,
        _body: Bytes,
    ) -> Json<Value> {
        *state.method.lock().unwrap() = Some(method.as_str().to_owned());
        *state.content_encoding.lock().unwrap() = header(&headers, "content-encoding");
        state.entered.notify_one();
        std::future::pending::<Json<Value>>().await
    }

    let state = SlowState::default();
    let (base_url, server) = spawn(
        Router::new()
            .route("/v1/companies/resolve", any(handler))
            .with_state(state.clone()),
    )
    .await;
    let (mut command, config_root) = configured_cgd_command(
        &base_url,
        ["resolve", "Example Robotics Oy"],
        &[("CGD_TIMEOUT", "30s")],
    );
    let child = command
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), state.entered.notified())
        .await
        .expect("cgd did not start the request");
    assert_eq!(state.method.lock().unwrap().as_deref(), Some("QUERY"));
    assert!(state.content_encoding.lock().unwrap().is_none());
    let delivered = Command::new("kill")
        .args([signal, &child.id().to_string()])
        .status()
        .unwrap();
    assert!(delivered.success());
    let output = tokio::time::timeout(
        Duration::from_secs(2),
        tokio::task::spawn_blocking(move || child.wait_with_output().unwrap()),
    )
    .await
    .unwrap_or_else(|_| panic!("cgd did not stop after {signal}"))
    .unwrap();
    server.abort();
    let _ = std::fs::remove_dir_all(config_root);

    assert_eq!(output.status.code(), Some(130));
    assert!(output.stdout.is_empty());
    assert!(!stderr(&output).contains("error:"));
    assert!(!stderr(&output).contains("private-secret"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rfc9457_rate_limit_maps_to_stable_exit_code_and_redacted_diagnostics() {
    async fn handler(
        State(capture): State<Capture>,
        method: Method,
        headers: HeaderMap,
        body: Bytes,
    ) -> (StatusCode, HeaderMap, Json<Value>) {
        capture.record(
            method.as_str(),
            "/v1/companies/resolve".to_owned(),
            &headers,
            body.to_vec(),
        );
        let mut response_headers = HeaderMap::new();
        response_headers.insert(
            "x-request-id",
            "req_014d2pf2dbsqqg28t5cy4tqkff".parse().unwrap(),
        );
        response_headers.insert("retry-after", "0".parse().unwrap());
        (
            StatusCode::TOO_MANY_REQUESTS,
            response_headers,
            Json(json!({
                "type": "https://coragrid.com/problems/rate-limited",
                "title": "Request rate limited",
                "status": 429,
                "detail": "The request cannot be admitted right now.",
                "instance": "/v1/companies/resolve",
                "request_id": "req_014d2pf2dbsqqg28t5cy4tqkff",
                "code": "rate_limited",
                "retryable": true,
                "future_problem_member": "ignored"
            })),
        )
    }

    let capture = Capture::default();
    let (base_url, server) = spawn(
        Router::new()
            .route("/v1/companies/resolve", any(handler))
            .with_state(capture.clone()),
    )
    .await;
    let output = run_cgd(
        &base_url,
        [
            "resolve",
            "Example Robotics Oy",
            "--address-country",
            "fi",
            "--jurisdiction",
            "ca-qc",
        ],
    );
    server.abort();

    assert_eq!(output.status.code(), Some(7));
    assert!(output.stdout.is_empty());
    let diagnostics = stderr(&output);
    assert!(diagnostics.contains("Request rate limited"));
    assert!(diagnostics.contains("req_014d2pf2dbsqqg28t5cy4tqkff"));
    assert!(!diagnostics.contains("private-secret"));
    let expected_authorization = format!("Bearer {API_KEY}");
    assert_eq!(capture.len(), 2);
    let request = capture.first();
    assert_uncoded_query(&request);
    assert_eq!(request.path, "/v1/companies/resolve");
    assert_eq!(
        request.authorization.as_deref(),
        Some(expected_authorization.as_str())
    );
    assert_eq!(
        request.accept.as_deref(),
        Some("application/json, application/problem+json")
    );
    assert_eq!(request.content_type.as_deref(), Some("application/json"));
    assert_eq!(
        request.user_agent.as_deref(),
        Some(concat!("cgd/", env!("CARGO_PKG_VERSION")))
    );
    let body: Value = serde_json::from_slice(&request.body).unwrap();
    assert_eq!(body["name"], "Example Robotics Oy");
    assert_eq!(body["address_country"], "FI");
    assert_eq!(body["jurisdiction"], "CA-QC");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn query_redirects_are_not_followed_and_credentials_are_not_forwarded() {
    #[derive(Clone)]
    struct RedirectState {
        capture: Capture,
        location: String,
    }

    async fn redirect_handler(
        State(state): State<RedirectState>,
        method: Method,
        headers: HeaderMap,
        body: Bytes,
    ) -> (StatusCode, HeaderMap) {
        state.capture.record(
            method.as_str(),
            "/v1/companies/resolve".to_owned(),
            &headers,
            body.to_vec(),
        );
        let mut response_headers = HeaderMap::new();
        response_headers.insert("location", state.location.parse().unwrap());
        (StatusCode::TEMPORARY_REDIRECT, response_headers)
    }

    async fn redirect_target(
        State(capture): State<Capture>,
        request: axum::extract::Request,
    ) -> StatusCode {
        capture.record(
            request.method().as_str(),
            request.uri().path().to_owned(),
            request.headers(),
            Vec::new(),
        );
        StatusCode::OK
    }

    let target_capture = Capture::default();
    let (target_url, target_server) = spawn(
        Router::new()
            .fallback(redirect_target)
            .with_state(target_capture.clone()),
    )
    .await;
    let source_capture = Capture::default();
    let state = RedirectState {
        capture: source_capture.clone(),
        location: format!("{target_url}v1/companies/resolve"),
    };
    let (base_url, source_server) = spawn(
        Router::new()
            .route("/v1/companies/resolve", any(redirect_handler))
            .with_state(state),
    )
    .await;
    let output = run_cgd(&base_url, ["resolve", "Example Robotics Oy"]);
    source_server.abort();
    target_server.abort();

    assert_eq!(output.status.code(), Some(70));
    assert_eq!(source_capture.len(), 1);
    let request = source_capture.one();
    assert_uncoded_query(&request);
    assert_eq!(target_capture.len(), 0);
    assert!(!stderr(&output).contains("private-secret"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rfc9457_problem_families_map_to_stable_compiled_cli_exits() {
    #[derive(Clone, Copy)]
    struct ProblemCase {
        status: StatusCode,
        code: &'static str,
        exit: i32,
    }

    async fn handler(State(case): State<ProblemCase>) -> (StatusCode, HeaderMap, Json<Value>) {
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-request-id",
            "req_014d2pf2dbsqqg28t5cy4tqkff".parse().unwrap(),
        );
        (
            case.status,
            headers,
            Json(json!({
                "type": format!("https://coragrid.com/problems/{}", case.code),
                "title": "Fixture problem",
                "status": case.status.as_u16(),
                "detail": "A bounded public error fixture.",
                "instance": format!("/v1/companies/{COMPANY_ID}"),
                "request_id": "req_014d2pf2dbsqqg28t5cy4tqkff",
                "code": case.code,
                "retryable": false,
                "future_problem_member": "ignored"
            })),
        )
    }

    let cases = [
        ProblemCase {
            status: StatusCode::BAD_REQUEST,
            code: "invalid_request",
            exit: 2,
        },
        ProblemCase {
            status: StatusCode::PAYLOAD_TOO_LARGE,
            code: "payload_too_large",
            exit: 2,
        },
        ProblemCase {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            code: "validation_failed",
            exit: 2,
        },
        ProblemCase {
            status: StatusCode::UNAUTHORIZED,
            code: "authentication_required",
            exit: 3,
        },
        ProblemCase {
            status: StatusCode::FORBIDDEN,
            code: "permission_denied",
            exit: 4,
        },
        ProblemCase {
            status: StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS,
            code: "source_rights_restricted",
            exit: 4,
        },
        ProblemCase {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            exit: 5,
        },
        ProblemCase {
            status: StatusCode::CONFLICT,
            code: "conflict",
            exit: 6,
        },
        ProblemCase {
            status: StatusCode::TOO_MANY_REQUESTS,
            code: "rate_limited",
            exit: 7,
        },
        ProblemCase {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: "internal_error",
            exit: 8,
        },
        ProblemCase {
            status: StatusCode::BAD_GATEWAY,
            code: "dependency_unavailable",
            exit: 8,
        },
        ProblemCase {
            status: StatusCode::SERVICE_UNAVAILABLE,
            code: "dependency_unavailable",
            exit: 8,
        },
        ProblemCase {
            status: StatusCode::REQUEST_TIMEOUT,
            code: "request_timeout",
            exit: 9,
        },
        ProblemCase {
            status: StatusCode::GATEWAY_TIMEOUT,
            code: "deadline_exceeded",
            exit: 9,
        },
        ProblemCase {
            status: StatusCode::SERVICE_UNAVAILABLE,
            code: "deadline_exceeded",
            exit: 9,
        },
        ProblemCase {
            status: StatusCode::NOT_ACCEPTABLE,
            code: "not_acceptable",
            exit: 70,
        },
    ];

    for case in cases {
        let (base_url, server) = spawn(
            Router::new()
                .route("/v1/companies/{company_id}", get(handler))
                .with_state(case),
        )
        .await;
        let output = run_cgd(&base_url, ["companies", "get", COMPANY_ID]);
        server.abort();

        assert_eq!(
            output.status.code(),
            Some(case.exit),
            "HTTP {}: {}",
            case.status,
            stderr(&output)
        );
        assert!(output.stdout.is_empty());
        let diagnostics = stderr(&output);
        // A 451 names its code where other problems name their title.
        let named = if case.status == StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS {
            case.code
        } else {
            "Fixture problem"
        };
        assert!(
            diagnostics.contains(&format!(
                "error: {named}: A bounded public error fixture.\n"
            )),
            "{diagnostics}"
        );
        assert!(diagnostics.contains("request: req_014d2pf2dbsqqg28t5cy4tqkff\n"));
        assert!(!diagnostics.contains("private-secret"));
    }
}

#[test]
fn non_tty_entry_never_emits_terminal_control_sequences() {
    let bare = Command::new(env!("CARGO_BIN_EXE_cgd"))
        .env("TERM", "xterm-256color")
        .env_remove("CI")
        .output()
        .unwrap();
    assert_eq!(bare.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&bare.stdout).contains("Usage: cgd"));
    assert!(!bare.stdout.contains(&0x1b));

    let explicit = Command::new(env!("CARGO_BIN_EXE_cgd"))
        .arg("tui")
        .env("TERM", "xterm-256color")
        .env_remove("CI")
        .output()
        .unwrap();
    assert_eq!(explicit.status.code(), Some(2));
    assert!(explicit.stdout.is_empty());
    assert!(!explicit.stderr.contains(&0x1b));
}

#[test]
fn bare_help_and_help_flags_print_the_same_help() {
    let bare = Command::new(env!("CARGO_BIN_EXE_cgd")).output().unwrap();
    assert_eq!(bare.status.code(), Some(0), "{}", stderr(&bare));
    for argument in ["help", "--help", "-h"] {
        let output = Command::new(env!("CARGO_BIN_EXE_cgd"))
            .arg(argument)
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(0),
            "{argument}: {}",
            stderr(&output)
        );
        assert_eq!(output.stdout, bare.stdout, "{argument}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn bare_entry_prints_help_instead_of_the_tui_in_a_pseudo_terminal() {
    if Command::new("script").arg("--version").output().is_err() {
        return;
    }
    let binary = env!("CARGO_BIN_EXE_cgd").replace('\'', "'\\''");
    let output = Command::new("script")
        .args(["-qefc", &format!("'{binary}'"), "/dev/null"])
        .env("TERM", "xterm-256color")
        .env_remove("CI")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(String::from_utf8_lossy(&output.stdout).contains("Usage:"));
    assert!(!output
        .stdout
        .windows(b"\x1b[?1049h".len())
        .any(|window| window == b"\x1b[?1049h"));
}

#[test]
fn required_shell_completions_are_nonempty_and_byte_deterministic() {
    for shell in ["bash", "zsh", "fish", "powershell"] {
        let generate = || {
            Command::new(env!("CARGO_BIN_EXE_cgd"))
                .args(["completions", shell])
                .env_remove("CORAGRID_API_KEY")
                .env_remove("CORAGRID_ACCESS_TOKEN")
                .output()
                .unwrap()
        };
        let first = generate();
        let second = generate();
        assert_eq!(first.status.code(), Some(0), "{shell}: {}", stderr(&first));
        assert_eq!(
            second.status.code(),
            Some(0),
            "{shell}: {}",
            stderr(&second)
        );
        assert!(!first.stdout.is_empty(), "{shell} completion is empty");
        assert_eq!(first.stdout, second.stdout, "{shell} completion drifted");
        assert!(first.stderr.is_empty(), "{shell}: {}", stderr(&first));
        assert!(second.stderr.is_empty(), "{shell}: {}", stderr(&second));
    }
}

#[test]
fn config_commands_create_select_and_list_validated_profiles() {
    let config_root = isolated_config_root();
    let invoke = |arguments: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_cgd"))
            .args(arguments)
            .env_remove("CORAGRID_API_KEY")
            .env_remove("CORAGRID_ACCESS_TOKEN")
            .env_remove("CORAGRID_PROFILE")
            .env_remove("CORAGRID_API_BASE_URL")
            .env("XDG_CONFIG_HOME", &config_root)
            .env("APPDATA", &config_root)
            .env("HOME", &config_root)
            .output()
            .unwrap()
    };

    let set = invoke(&[
        "--profile",
        "team",
        "--output",
        "json",
        "config",
        "set",
        "api-base-url",
        "https://api.example.test",
    ]);
    assert_eq!(set.status.code(), Some(0), "{}", stderr(&set));
    let value: Value = serde_json::from_slice(&set.stdout).unwrap();
    assert_eq!(value["api_base_url"], "https://api.example.test/");

    let selected = invoke(&["config", "use", "team"]);
    assert_eq!(selected.status.code(), Some(0), "{}", stderr(&selected));
    let profiles = invoke(&["--output", "json", "config", "profiles"]);
    assert_eq!(profiles.status.code(), Some(0), "{}", stderr(&profiles));
    let value: Value = serde_json::from_slice(&profiles.stdout).unwrap();
    assert_eq!(value["current_profile"], "team");
    assert_eq!(value["profiles"], json!(["default", "team"]));

    let written = std::fs::read_to_string(isolated_config_file(&config_root)).unwrap();
    assert!(written.contains("current_profile = \"team\""));
    assert!(!written.to_ascii_lowercase().contains("secret"));
    let _ = std::fs::remove_dir_all(config_root);
}

#[test]
fn interactive_login_refuses_non_tty_and_local_logout_is_idempotent() {
    let config_root = isolated_config_root();
    let invoke = |arguments: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_cgd"))
            .args(arguments)
            .env_remove("CORAGRID_API_KEY")
            .env_remove("CORAGRID_ACCESS_TOKEN")
            .env("XDG_CONFIG_HOME", &config_root)
            .env("APPDATA", &config_root)
            .env("HOME", &config_root)
            .output()
            .unwrap()
    };

    let login = invoke(&["auth", "login"]);
    assert_eq!(login.status.code(), Some(2));
    assert!(stderr(&login).contains("requires an interactive terminal"));
    assert!(!isolated_config_file(&config_root).exists());

    let logout = invoke(&["--output", "json", "auth", "logout"]);
    assert_eq!(logout.status.code(), Some(0), "{}", stderr(&logout));
    let value: Value = serde_json::from_slice(&logout.stdout).unwrap();
    assert_eq!(value["status"], "already_logged_out_local");
    assert_eq!(value["environment_credential_active"], false);
    let _ = std::fs::remove_dir_all(config_root);
}

#[cfg(target_os = "linux")]
#[test]
fn normal_tui_exit_leaves_the_alternate_screen_in_a_pseudo_terminal() {
    use std::io::Write as _;
    use std::process::Stdio;
    use std::thread;
    use std::time::{Duration, Instant};

    if Command::new("script").arg("--version").output().is_err() {
        return;
    }
    let binary = env!("CARGO_BIN_EXE_cgd").replace('\'', "'\\''");
    let command_line = format!("'{binary}' tui --no-mouse --theme mono");
    let config_root = isolated_config_root();
    let mut child = Command::new("script")
        .args(["-qefc", &command_line, "/dev/null"])
        .env("TERM", "xterm-256color")
        .env_remove("CI")
        .env_remove("CORAGRID_API_KEY")
        .env_remove("CORAGRID_ACCESS_TOKEN")
        .env("XDG_CONFIG_HOME", &config_root)
        .env("HOME", &config_root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    thread::sleep(Duration::from_millis(300));
    // Ratatui asks the terminal for its cursor position during initialization.
    // util-linux script allocates a PTY but is not a terminal emulator, so
    // provide the canonical row/column response before the quit key.
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"\x1b[1;1R\x11")
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            panic!("cgd TUI did not exit after Ctrl+Q");
        }
        thread::sleep(Duration::from_millis(25));
    }
    let output = child.wait_with_output().unwrap();
    let _ = std::fs::remove_dir_all(config_root);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_alternate_screen_restored(&output.stdout);
}

#[cfg(target_os = "linux")]
#[test]
fn sigterm_tui_exit_restores_the_alternate_screen() {
    use std::io::Write as _;
    use std::process::Stdio;
    use std::thread;
    use std::time::{Duration, Instant};

    if Command::new("script").arg("--version").output().is_err() {
        return;
    }
    let binary = env!("CARGO_BIN_EXE_cgd").replace('\'', "'\\''");
    let config_root = isolated_config_root();
    std::fs::create_dir_all(&config_root).unwrap();
    let pid_file = config_root.join("tui.pid");
    let pid_path = pid_file.to_string_lossy().replace('\'', "'\\''");
    let command_line =
        format!("echo $$ > '{pid_path}'; exec '{binary}' tui --no-mouse --theme mono");
    let mut child = Command::new("script")
        .args(["-qefc", &command_line, "/dev/null"])
        .env("TERM", "xterm-256color")
        .env_remove("CI")
        .env_remove("CORAGRID_API_KEY")
        .env_remove("CORAGRID_ACCESS_TOKEN")
        .env("XDG_CONFIG_HOME", &config_root)
        .env("HOME", &config_root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    let pid = loop {
        if let Ok(value) = std::fs::read_to_string(&pid_file) {
            break value.trim().to_owned();
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            panic!("cgd TUI did not publish its child PID");
        }
        thread::sleep(Duration::from_millis(25));
    };
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(b"\x1b[1;1R").unwrap();
    thread::sleep(Duration::from_millis(300));
    let signal = Command::new("kill")
        .args(["-TERM", pid.as_str()])
        .status()
        .unwrap();
    assert!(signal.success());
    drop(stdin);

    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            panic!("cgd TUI did not exit after SIGTERM");
        }
        thread::sleep(Duration::from_millis(25));
    }
    let output = child.wait_with_output().unwrap();
    let _ = std::fs::remove_dir_all(config_root);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_alternate_screen_restored(&output.stdout);
}

#[cfg(target_os = "linux")]
#[test]
fn sigtstp_and_sigcont_restore_then_reenter_the_alternate_screen() {
    use std::io::Write as _;
    use std::process::Stdio;
    use std::thread;
    use std::time::{Duration, Instant};

    if Command::new("script").arg("--version").output().is_err() {
        return;
    }
    let binary = env!("CARGO_BIN_EXE_cgd").replace('\'', "'\\''");
    let config_root = isolated_config_root();
    std::fs::create_dir_all(&config_root).unwrap();
    let pid_file = config_root.join("tui.pid");
    let pid_path = pid_file.to_string_lossy().replace('\'', "'\\''");
    let command_line =
        format!("echo $$ > '{pid_path}'; exec '{binary}' tui --no-mouse --theme mono");
    let mut child = Command::new("script")
        .args(["-qefc", &command_line, "/dev/null"])
        .env("TERM", "xterm-256color")
        .env_remove("CI")
        .env_remove("CORAGRID_API_KEY")
        .env_remove("CORAGRID_ACCESS_TOKEN")
        .env("XDG_CONFIG_HOME", &config_root)
        .env("HOME", &config_root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    let pid = loop {
        if let Ok(value) = std::fs::read_to_string(&pid_file) {
            break value.trim().to_owned();
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            panic!("cgd TUI did not publish its child PID");
        }
        thread::sleep(Duration::from_millis(25));
    };
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(b"\x1b[1;1R").unwrap();
    thread::sleep(Duration::from_millis(300));
    // Until cgd installs its handler, SIGTSTP takes its default action,
    // which the kernel discards for the orphaned process group `script`
    // starts, and the TUI never suspends.
    let sigtstp = 1_u64 << (nix::sys::signal::Signal::SIGTSTP as i32 - 1);
    let catches_sigtstp = || {
        std::fs::read_to_string(format!("/proc/{pid}/status"))
            .ok()
            .and_then(|status| {
                status
                    .lines()
                    .find_map(|line| line.strip_prefix("SigCgt:"))
                    .and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok())
            })
            .is_some_and(|mask| mask & sigtstp != 0)
    };
    while !catches_sigtstp() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            panic!("cgd TUI did not install its SIGTSTP handler");
        }
        thread::sleep(Duration::from_millis(25));
    }
    assert!(Command::new("kill")
        .args(["-TSTP", &pid])
        .status()
        .unwrap()
        .success());

    // `script` stops itself once it sees its child stop, and resumes the
    // child when continued. Continue only after both have stopped: a SIGCONT
    // that reaches `script` before its own stop is lost, and `script` then
    // stays stopped and never exits.
    let script_pid = child.id().to_string();
    let stopped = |pid: &str| {
        let process_state = Command::new("ps")
            .args(["-o", "stat=", "-p", pid])
            .output()
            .unwrap();
        String::from_utf8_lossy(&process_state.stdout)
            .trim_start()
            .starts_with('T')
    };
    loop {
        let tui_stopped = stopped(&pid);
        if tui_stopped && stopped(&script_pid) {
            break;
        }
        if Instant::now() >= deadline {
            let _ = Command::new("kill").args(["-KILL", &pid]).status();
            let _ = child.kill();
            if tui_stopped {
                panic!("script did not stop with the suspended cgd TUI");
            }
            panic!("cgd TUI did not suspend");
        }
        thread::sleep(Duration::from_millis(25));
    }

    assert!(Command::new("kill")
        .args(["-CONT", &script_pid, &pid])
        .status()
        .unwrap()
        .success());
    // Re-entry clears the terminal and asks for the cursor position again.
    // `script` allocates a PTY but is not a terminal emulator, so answer the
    // query just as the normal-exit and SIGTERM fixtures do at first entry.
    stdin.write_all(b"\x1b[1;1R").unwrap();
    thread::sleep(Duration::from_millis(300));
    let exit_deadline = Instant::now() + Duration::from_secs(5);
    assert!(Command::new("kill")
        .args(["-TERM", &pid])
        .status()
        .unwrap()
        .success());
    drop(stdin);

    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= exit_deadline {
            let process_state = Command::new("ps")
                .args(["-o", "stat=", "-p", &pid])
                .output()
                .unwrap();
            let _ = child.kill();
            panic!(
                "cgd TUI did not exit after resume; state={}",
                String::from_utf8_lossy(&process_state.stdout).trim()
            );
        }
        thread::sleep(Duration::from_millis(25));
    }
    let output = child.wait_with_output().unwrap();
    let _ = std::fs::remove_dir_all(config_root);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_alternate_screen_cycle(&output.stdout);
}

/// The ownership view through the compiled binary in a real PTY at 120 × 32:
/// query, candidates, the Finnish company, `h`, scroll, a resize to 80 × 24
/// and to 60 × 12, where Enter shows the selected interest's fields and `q`
/// returns to the list, the Swedish company's empty lists, a key refused
/// with 403 (the locked notice) and then 451 (a failure, as officers), and a
/// clean exit with the terminal restored. The fixtures are the ownership
/// command tests' local synthetic Finnish company, with banded rows and a
/// control character in the statement's name.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ownership_view_journey_in_a_pseudo_terminal() {
    if Command::new("script").arg("--version").output().is_err() {
        return;
    }
    let refusal = Arc::new(AtomicU64::new(0));
    let capture = Capture::default();
    let (base_url, server) =
        spawn(ownership_journey_router(capture.clone(), refusal.clone())).await;
    let tui = PtyTui::spawn(&base_url);

    tui.wait_for("the caller check", |screen| screen.contains("● ready"));
    tui.send(b"Example Robotics\r");
    tui.wait_for("the candidates", |screen| screen.contains("companies · 2"));
    tui.send(b"\r");
    tui.wait_for("the Finnish company", |screen| {
        screen.contains("┌ canonical company") && screen.contains("Example Robotics Oy")
    });
    tui.send(b"h");
    let screen = tui.wait_for("the ownership view", |screen| {
        screen.contains("ownership · Example Robotics Oy · 2 beneficial-owner rows · 4 holder rows")
    });
    let position = |needle: &str| {
        screen
            .lines()
            .position(|line| line.contains(needle))
            .unwrap_or_else(|| panic!("{needle} missing\n{screen}"))
    };
    let order = [
        "› owner     computed       Example Owner",
        "  owner     declared       Example Owner",
        "  interest  person         Example Owner",
        "  interest  company        Example Robotics AB",
        "  interest  statement_only Example Parent Oy",
        "  statement stated         Example \\u{1b}]52;c;YXVkaXQ=\\u{7}",
    ]
    .map(position);
    assert!(order.is_sorted(), "owners, interests, statement\n{screen}");
    assert!(screen.contains("│computation          verified · 2026-07-15T08:00:00.000000Z"));
    assert!(screen.contains("FI 7654321-2                  10..25  25.."));
    assert!(screen.contains("NO 999999999                  0.5     ..50"));
    assert!(screen.contains("│threshold            FI >25"));
    assert!(
        !screen.contains("│fact "),
        "an owner row shows no fact\n{screen}"
    );
    assert!(screen.contains(" 2 beneficial-owner rows · 4 holder rows"));

    tui.send(b"\x1b[F");
    let screen = tui.wait_for("the last row", |screen| screen.contains("› statement"));
    assert!(
        screen.contains("│reason               not_found"),
        "{screen}"
    );
    tui.send(b"\x1b[A");
    let screen = tui.wait_for("the banded interest", |screen| {
        screen.contains("› interest  statement_only")
    });
    assert!(
        screen.contains("│fact                 fact_044d2pf2dbsqqg28t5cy4tqkff"),
        "{screen}"
    );

    tui.resize(80, 24);
    let screen = tui.wait_for("the narrow view", |screen| {
        !screen.contains("ID OR KEY") && screen.contains("› interest  statement_only")
    });
    assert_eq!(screen.lines().count(), 24, "{screen}");
    assert!(
        screen.contains("│ID or key            FI 7654321-2"),
        "{screen}"
    );
    assert!(
        screen.contains(" Enter: all fields "),
        "the cut pane names Enter\n{screen}"
    );

    // The smallest size has no room for the pane: Enter shows the fields.
    tui.resize(60, 12);
    let screen = tui.wait_for("the smallest view", |screen| {
        screen.lines().count() == 12
            && screen.contains("› interest  statement_only")
            && screen.contains(" Enter: all fields ")
    });
    assert!(!screen.contains("selected · "), "{screen}");
    tui.send(b"\r");
    let screen = tui.wait_for("the interest's fields", |screen| {
        screen.contains(" of 12 · Esc list ")
    });
    assert!(
        screen.contains("│fact                 fact_044d2pf2dbsqqg28t5cy4tqkff")
            && screen.contains("│ID or key            FI 7654321-2"),
        "{screen}"
    );
    tui.send(b"\x1b[F");
    tui.wait_for("the interest's last field", |screen| {
        screen.contains("│source               synthetic_trade_register")
    });
    tui.send(b"q");
    tui.wait_for("the list again", |screen| {
        screen.contains("› interest  statement_only") && !screen.contains("Esc list")
    });
    tui.resize(120, 32);
    tui.wait_for("the wide view again", |screen| screen.contains("ID OR KEY"));

    tui.send(b"\x1b");
    tui.wait_for("the company again", |screen| {
        screen.contains("┌ canonical company")
    });
    tui.send(b"\x1b");
    tui.wait_for("the candidates again", |screen| {
        screen.contains("companies · 2")
    });
    tui.send(b"\x1b[B\r");
    tui.wait_for("the Swedish company", |screen| {
        screen.contains("┌ canonical company") && screen.contains("Example Robotics AB")
    });
    tui.send(b"h");
    let screen = tui.wait_for("the empty view", |screen| {
        screen.contains("0 beneficial-owner rows · 0 holder rows")
    });
    assert!(screen.contains("│computation          none: no run has processed this company yet"));
    assert!(screen.contains("No beneficial owner or holder rows are served for this company."));

    refusal.store(403, Ordering::SeqCst);
    tui.send(b"r");
    let screen = tui.wait_for("the locked notice", |screen| screen.contains("│Locked"));
    assert!(
        screen.contains(" both ownership requests returned 403"),
        "{screen}"
    );
    refusal.store(451, Ordering::SeqCst);
    tui.send(b"r");
    let screen = tui.wait_for("the refusal", |screen| {
        screen.contains(" failed: source_rights_restricted")
    });
    assert!(
        screen.contains("│Locked"),
        "a failure keeps the view\n{screen}"
    );

    tui.send(b"\x11");
    let (status, transcript, stty) = tui.finish();
    server.abort();
    assert_eq!(status, Some(0));
    assert_alternate_screen_restored(&transcript);
    assert!(
        !transcript.windows(4).any(|window| window == b"\x1b]52"),
        "a name reached the terminal as a control sequence"
    );
    let modes = stty.split_whitespace().collect::<Vec<_>>();
    assert!(
        modes.contains(&"icanon") && modes.contains(&"echo"),
        "raw mode was not restored: {stty}"
    );

    let paths = capture
        .0
        .lock()
        .unwrap()
        .iter()
        .map(|request| request.path.clone())
        .filter(|path| path.contains("ownership") || path.contains("beneficial-owners"))
        .collect::<Vec<_>>();
    for company in [COMPANY_ID, SECOND_COMPANY_ID] {
        for route in ["ownership", "beneficial-owners"] {
            assert!(
                paths.contains(&format!("/v1/companies/{company}/{route}?limit=200")),
                "{paths:?}"
            );
        }
    }
}

/// The routes the journey reads: the caller, search, the Finnish and the
/// Swedish companies and their ownership lists, which answer the problem of
/// `refusal` (403 or 451) once it is set.
#[cfg(target_os = "linux")]
fn ownership_journey_router(capture: Capture, refusal: Arc<AtomicU64>) -> Router {
    fn company(company_id: &str) -> Value {
        let (name, country) = if company_id == COMPANY_ID {
            ("Example Robotics Oy", "FI")
        } else {
            ("Example Robotics AB", "SE")
        };
        json!({
            "id": company_id,
            "object": "company",
            "lifecycle": {"status": "active"},
            "name": name,
            "country_code": country
        })
    }
    let lists = move |route: &'static str| {
        let capture = capture.clone();
        let refusal = refusal.clone();
        move |uri: Uri, headers: HeaderMap, Path(company_id): Path<String>| {
            let capture = capture.clone();
            let refusal = refusal.clone();
            async move {
                capture.record("GET", uri.to_string(), &headers, Vec::new());
                let finnish = company_id == COMPANY_ID;
                let body = match (refusal.load(Ordering::SeqCst), route) {
                    (403, _) => problem(
                        StatusCode::FORBIDDEN,
                        "permission_denied",
                        "Permission denied",
                        "This credential lacks the scope the request needs.",
                    ),
                    (451, _) => problem(
                        StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS,
                        "source_rights_restricted",
                        "Source rights restricted",
                        "A source of this list is not cleared for this use, so none of the list is served.",
                    ),
                    (_, "ownership") if finnish => {
                        let mut page = ownership_page();
                        page["data"][3]["stated"]["name"] = json!(CONTROL_NAME);
                        page
                    }
                    (_, "beneficial-owners") if finnish => beneficial_owner_page(),
                    (_, route) => json!({
                        "object": if route == "ownership" {
                            "ownership_interest_list"
                        } else {
                            "beneficial_owner_list"
                        },
                        "requested_company_id": company_id,
                        "company_id": company_id,
                        "data": [],
                        "has_more": false
                    }),
                };
                let status = match refusal.load(Ordering::SeqCst) {
                    0 => StatusCode::OK,
                    status => StatusCode::from_u16(status as u16).unwrap(),
                };
                let mut response_headers = HeaderMap::new();
                response_headers.insert("x-request-id", REQUEST_ID.parse().unwrap());
                (status, response_headers, Json(body))
            }
        }
    };
    Router::new()
        .route(
            "/v1/me",
            get(|| async {
                Json(json!({"data": {
                    "object": "caller",
                    "credential_id": "key_014d2pf2dbsqqg28t5cy4tqkff",
                    "organization_id": "org_014d2pf2dbsqqg28t5cy4tqkff",
                    "principal_type": "service",
                    "scopes": ["companies:read", "ownership:read"],
                    "limits": {"max_search_results": 50}
                }}))
            }),
        )
        .route(
            "/v1/companies/search",
            any(|| async {
                let mut finnish = company(COMPANY_ID);
                finnish["relevance_score"] = json!(0.95);
                let mut swedish = company(SECOND_COMPANY_ID);
                swedish["relevance_score"] = json!(0.85);
                Json(json!({"data": [finnish, swedish], "next_cursor": null}))
            }),
        )
        .route(
            "/v1/companies/{company_id}",
            get(|Path(company_id): Path<String>| async move {
                Json(json!({"data": company(&company_id)}))
            }),
        )
        .route(
            "/v1/companies/{company_id}/ownership",
            get(lists("ownership")),
        )
        .route(
            "/v1/companies/{company_id}/beneficial-owners",
            get(lists("beneficial-owners")),
        )
}

/// The financials view in a real PTY at 120 × 32, 80 × 24 and 60 × 12: a
/// search, the Finnish company with `f` in its key help, its statement list
/// with the withheld count and the selected statement's source, Example C
/// with its comparison column, a line with both of its facts, Example E's
/// evidence as text without any image, a comparative-only line, a
/// conflicting line that names no fact, a fact the API refuses (a failure
/// that keeps the line), Example D's absent key at each size, Example B's
/// Inline XBRL statement and Example F's elements, then the list refused
/// with 451 (the view's own message) and served empty, and a clean exit with
/// the terminal restored. A filed wording with a control sequence and a bidi
/// isolate is shown escaped. The fixtures are the in-file copies of the
/// shared contract fixtures.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_view_journey_in_a_pseudo_terminal() {
    if Command::new("script").arg("--version").output().is_err() {
        return;
    }
    let list_answer = Arc::new(AtomicU64::new(0));
    let capture = Capture::default();
    let (base_url, server) = spawn(financials_journey_router(
        capture.clone(),
        list_answer.clone(),
    ))
    .await;
    let tui = PtyTui::spawn(&base_url);
    // The whitespace-separated words of the first row whose cells, after
    // the border and the selection mark, begin with `first`.
    let row = |screen: &str, first: &str| -> Vec<String> {
        screen
            .lines()
            .map(|line| {
                line.trim_start_matches('│')
                    .trim_start_matches("› ")
                    .trim_start()
            })
            .find(|line| line.starts_with(first))
            .unwrap_or_else(|| panic!("no row {first}\n{screen}"))
            .trim_end_matches('│')
            .split_whitespace()
            .map(str::to_owned)
            .collect()
    };

    tui.wait_for("the caller check", |screen| screen.contains("● ready"));
    tui.send(b"Example Robotics\r");
    tui.wait_for("the candidates", |screen| screen.contains("companies · 2"));
    tui.send(b"\r");
    let screen = tui.wait_for("the Finnish company", |screen| {
        screen.contains("┌ canonical company") && screen.contains("Example Robotics Oy")
    });
    assert!(
        screen.contains("Press f for financial statements."),
        "{screen}"
    );
    assert!(screen.contains(" f financials "), "{screen}");

    tui.send(b"f");
    let screen = tui.wait_for("the statement list", |screen| {
        screen.contains("┌ financials · Example Robotics Oy · 4 statements")
    });
    assert!(
        screen.contains(
            "│withheld             2 statements: none of their sources is cleared for financial values"
        ),
        "{screen}"
    );
    let order = [
        "› fin_1c4f7j0n3r6v9z2b5e8h1m4q7t income_statement company 2025-01-01..2025-12-31 EUR      2024-01-01..2024-12-31",
        "  fin_1wyzs612stap7h8rxj62kdtn2v balance_sheet    company at 2025-12-31          EUR      at 2024-12-31",
        "  fin_2d5g8k1p4s7w0a3c6f9j2n5r8v income_statement company 2024-01-01..2024-12-31 EUR      2023-01-01..2023-12-31",
        "  fin_5tt6vyzbyd0x8wwagjq7q3pcz0 balance_sheet    company at 2024-12-31          EUR      at 2023-12-31",
    ]
    .map(|needle| {
        screen
            .lines()
            .position(|line| line.contains(needle))
            .unwrap_or_else(|| panic!("{needle} missing\n{screen}"))
    });
    assert!(order.is_sorted(), "newest first\n{screen}");
    assert!(
        screen.contains(
            "│source               prh · pdf · filed 2026-04-17 · doc_014d2pf2dbsqqg28t5cy4tqkff"
        ),
        "{screen}"
    );

    tui.send(b"\r");
    let screen = tui.wait_for("Example C", |screen| {
        screen.contains(
            "┌ statement · income_statement · 2025-01-01..2025-12-31 · fin_1c4f7j0n3r6v9z2b5e8h1m4q7t",
        )
    });
    assert!(
        screen.contains("│comparative period   2024-01-01..2024-12-31"),
        "{screen}"
    );
    assert_eq!(
        row(&screen, "KEY"),
        [
            "KEY",
            "NAME",
            "LOCAL",
            "NAME",
            "VALUE",
            "COMPARATIVE",
            "EVIDENCE"
        ]
    );
    assert_eq!(
        row(&screen, "revenue "),
        [
            "revenue",
            "Revenue",
            "Liikevaihto",
            "42100000",
            "39870000",
            "p.4"
        ]
    );
    assert_eq!(
        row(&screen, "operating_profit "),
        [
            "operating_profit",
            "Operating",
            "profit",
            "Liikevoitto",
            "(-tappio)",
            "-346000",
            "1205000",
            "p.4"
        ]
    );
    assert_eq!(
        row(&screen, "profit_after_tax "),
        [
            "profit_after_tax",
            "Profit",
            "for",
            "the",
            "period",
            "profit_after_tax",
            "conflicting",
            "n/a",
            "n/a"
        ]
    );
    let comparative_only = row(&screen, "profit_before_tax ");
    assert_eq!(
        comparative_only[comparative_only.len() - 3..],
        ["n/a", "1100000", "n/a"],
        "{screen}"
    );
    assert!(
        comparative_only.iter().any(|word| word.contains("\\u{1b}")),
        "the filed wording is escaped\n{screen}"
    );

    tui.send(b"\x1b[B\r");
    let screen = tui.wait_for("the operating loss line", |screen| {
        screen.contains("┌ line · operating_profit · fin_1c4f7j0n3r6v9z2b5e8h1m4q7t")
    });
    for field in [
        "│local name           Liikevoitto (-tappio)",
        "│state                reported",
        "│value                -346000",
        "│accuracy             inferred, decimals -3",
        "│comparative          1205000",
        "│currency             EUR",
        "│evidence             q89sbh5mbvv1c0dy",
        "│kind                 pdf_page_region",
        "│locator              p.4",
        "│image                available",
    ] {
        assert!(screen.contains(field), "{field}\n{screen}");
    }
    assert_eq!(
        row(&screen, "own period"),
        [
            "own",
            "period",
            "-346000",
            "fact_03f6j9n2r5v8y1b4e7h0m3q6t9"
        ]
    );
    // The facts table's column is as wide as `comparative`; the line's own
    // `comparative` field is padded to the label width.
    assert_eq!(
        row(&screen, "comparative 1"),
        ["comparative", "1205000", "fact_04g7k0p3s6w9z2c5f8j1n4r7v0"]
    );

    tui.send(b"\r");
    let screen = tui.wait_for("Example E's evidence", |screen| {
        screen.contains("┌ evidence · own period · fact_03f6j9n2r5v8y1b4e7h0m3q6t9")
    });
    assert!(screen.contains("│amount               -346000"), "{screen}");
    assert!(
        screen.contains("│statement            fin_1c4f7j0n3r6v9z2b5e8h1m4q7t own_period"),
        "{screen}"
    );
    tui.send(b"\x1b[F");
    let screen = tui.wait_for("the end of the entry", |screen| {
        screen.contains("│image file           cgd facts evidence-image")
    });
    for field in [
        "│display value        (346)",
        "│scale                3",
        "│negated              no",
        "│unit text            1 000 EUR",
        "│section heading      Tuloslaskelma",
        "│period heading       1.1.–31.12.2025",
        "│region               value p.4 x 0.6182 y 0.4127 w 0.0831 h 0.0119",
        "│page size            p.4 595.276 x 841.89 pt, rotation 0, reading rotation 0",
        "│image                available",
        "│image file           cgd facts evidence-image fact_03f6j9n2r5v8y1b4e7h0m3q6t9 q89sbh5mbvv1c0dy --out <path>",
    ] {
        assert!(screen.contains(field), "{field}\n{screen}");
    }
    assert!(
        !screen.contains("image size") && !screen.contains("image highlight"),
        "the image is a status, never drawn or planned here\n{screen}"
    );

    // The comparison column's fact is not served: its refusal has a screen
    // of its own, and the line is shown again from a fresh statement.
    tui.send(b"\x1b");
    tui.wait_for("the line again", |screen| {
        screen.contains("┌ line · operating_profit")
    });
    tui.send(b"\x1b[B\r");
    let screen = tui.wait_for("the refusal", |screen| {
        screen.contains(" failed: Resource not found")
    });
    assert!(
        screen.contains("Refused (404): this fact is not served.")
            && !screen.contains("1205000")
            && !screen.contains("x8a7b58dkcv4ad9e"),
        "{screen}"
    );
    tui.send(b"\x1b");
    tui.wait_for("the line from a fresh statement", |screen| {
        screen.contains("┌ line · operating_profit") && screen.contains("1205000")
    });

    tui.send(b"\x1b");
    tui.wait_for("Example C again", |screen| {
        screen.contains("┌ statement · income_statement")
    });
    tui.send(b"\x1b[B\r");
    let screen = tui.wait_for("the comparative-only line", |screen| {
        screen.contains("┌ line · profit_before_tax")
    });
    assert!(
        screen.contains("│state                comparative_only"),
        "{screen}"
    );
    assert!(screen.contains("│value                n/a"), "{screen}");
    assert!(
        screen.contains(
            "│local name           Voitto ennen veroja \\u{1b}]52;c;YXVkaXQ=\\u{7} \\u{2066}"
        ),
        "{screen}"
    );
    assert_eq!(
        row(&screen, "comparative 1"),
        ["comparative", "1100000", "fact_05h8m1q4t7x0a3d6g9k2n5r8w1"]
    );
    tui.send(b"\x1b");
    tui.wait_for("Example C again", |screen| {
        screen.contains("┌ statement · income_statement")
    });
    tui.send(b"\x1b[B\r");
    let screen = tui.wait_for("the conflicting line", |screen| {
        screen.contains("┌ line · profit_after_tax")
    });
    assert!(
        screen.contains("│state                conflicting"),
        "{screen}"
    );
    assert!(
        screen.contains("│value                conflicting"),
        "{screen}"
    );
    assert!(
        screen.contains("No fact is named for this line."),
        "{screen}"
    );
    assert!(screen.contains("Esc statement · F1 help"), "{screen}");

    tui.send(b"\x1b");
    tui.wait_for("Example C again", |screen| {
        screen.contains("┌ statement · income_statement")
    });
    tui.send(b"\x1b");
    tui.wait_for("the list again", |screen| {
        screen.contains("┌ financials · Example Robotics Oy")
    });
    tui.send(b"\x1b[B\r");
    let screen = tui.wait_for("Example D", |screen| {
        screen.contains("┌ statement · balance_sheet · at 2025-12-31")
    });
    assert_eq!(
        row(&screen, "total_assets "),
        [
            "total_assets",
            "Total",
            "assets",
            "Vastaavaa",
            "yhteensä",
            "18420000",
            "17902000",
            "p.5"
        ]
    );
    assert_eq!(
        row(&screen, "cash_and_cash_equivalents"),
        [
            "cash_and_cash_equivalents",
            "Cash",
            "and",
            "cash",
            "equivalents",
            "not_found"
        ]
    );
    tui.resize(80, 24);
    let screen = tui.wait_for("Example D at 80 × 24", |screen| {
        screen.lines().count() == 24 && screen.contains("cash_and_cash_equivalents")
    });
    assert_eq!(
        row(&screen, "KEY"),
        ["KEY", "LOCAL", "NAME", "VALUE", "COMPARATIVE"]
    );
    assert_eq!(
        row(&screen, "total_assets "),
        [
            "total_assets",
            "Vastaavaa",
            "yhteensä",
            "18420000",
            "17902000"
        ]
    );
    tui.resize(60, 12);
    let screen = tui.wait_for("Example D at 60 × 12", |screen| {
        screen.lines().count() == 12 && screen.contains("total_assets")
    });
    assert_eq!(row(&screen, "KEY"), ["KEY", "VALUE", "COMPARATIVE"]);
    assert_eq!(
        row(&screen, "total_assets "),
        ["total_assets", "18420000", "17902000"]
    );
    tui.resize(120, 32);
    tui.wait_for("the wide view again", |screen| screen.contains("EVIDENCE"));

    tui.send(b"\x1b");
    tui.wait_for("the list again", |screen| {
        screen.contains("┌ financials · Example Robotics Oy")
    });
    tui.send(b"\x1b");
    tui.wait_for("the company again", |screen| {
        screen.contains("┌ canonical company")
    });
    tui.send(b"\x1b");
    tui.wait_for("the candidates again", |screen| {
        screen.contains("companies · 2")
    });
    tui.send(b"\x1b[B\r");
    tui.wait_for("the Swedish company", |screen| {
        screen.contains("┌ canonical company") && screen.contains("Example Demo AB")
    });
    tui.send(b"f");
    let screen = tui.wait_for("the first-year list", |screen| {
        screen.contains("┌ financials · Example Demo AB · 2 statements")
    });
    assert!(
        !screen.contains("│withheld"),
        "nothing is withheld\n{screen}"
    );
    tui.send(b"\r");
    let screen = tui.wait_for("Example B", |screen| {
        screen.contains("┌ statement · income_statement · 2025-02-14..2026-04-30")
    });
    assert!(screen.contains("│comparative period   n/a"), "{screen}");
    assert!(
        screen.contains("│currency             SEK · se_k2"),
        "{screen}"
    );
    assert_eq!(
        row(&screen, "revenue "),
        ["revenue", "Revenue", "revenue", "305295", "n/a", "#ix.1.40"]
    );
    tui.send(b"\r");
    tui.wait_for("the revenue line", |screen| {
        screen.contains("┌ line · revenue")
    });
    tui.send(b"\r");
    tui.wait_for("Example F's evidence", |screen| {
        screen.contains("┌ evidence · own period · fact_6wx6s1b6fmmvccfrjjswsqmrje")
    });
    tui.send(b"\x1b[F");
    let screen = tui.wait_for("the last entry", |screen| screen.contains("│hidden "));
    assert!(
        screen.contains("│kind                 inline_xbrl_element"),
        "{screen}"
    );
    assert!(screen.contains("│element ID           ix."), "{screen}");
    assert!(
        !screen.contains("│region ") && !screen.contains("│image "),
        "an Inline XBRL entry has no region and no image\n{screen}"
    );

    list_answer.store(451, Ordering::SeqCst);
    tui.send(b"\x1b");
    tui.wait_for("the line again", |screen| {
        screen.contains("┌ line · revenue")
    });
    tui.send(b"\x1b");
    tui.wait_for("Example B again", |screen| {
        screen.contains("┌ statement · income_statement")
    });
    tui.send(b"\x1b");
    tui.wait_for("the list again", |screen| {
        screen.contains("┌ financials · Example Demo AB")
    });
    tui.send(b"r");
    let screen = tui.wait_for("the withheld list", |screen| {
        screen.contains("│Withheld (451): no statement of this company is served.")
            && settled(screen)
    });
    assert!(
        screen.contains("│source_rights_restricted: The company's matching financial statements"),
        "{screen}"
    );
    assert!(screen.contains("r refresh · Esc company"), "{screen}");
    list_answer.store(1, Ordering::SeqCst);
    tui.send(b"r");
    let screen = tui.wait_for("the empty list", |screen| {
        screen.contains("No financial statements are served for this company.")
    });
    assert!(
        screen.contains("┌ financials · Example Demo AB · 0 statements"),
        "{screen}"
    );

    tui.send(b"\x11");
    let (status, transcript, stty) = tui.finish();
    server.abort();
    assert_eq!(status, Some(0));
    assert_alternate_screen_restored(&transcript);
    assert!(
        !transcript.windows(4).any(|window| window == b"\x1b]52")
            && !transcript
                .windows(3)
                .any(|window| window == "\u{2066}".as_bytes()),
        "a filed wording reached the terminal unescaped"
    );
    let modes = stty.split_whitespace().collect::<Vec<_>>();
    assert!(
        modes.contains(&"icanon") && modes.contains(&"echo"),
        "raw mode was not restored: {stty}"
    );

    let paths = capture
        .0
        .lock()
        .unwrap()
        .iter()
        .map(|request| request.path.clone())
        .collect::<Vec<_>>();
    for path in [
        format!("/v1/companies/{COMPANY_ID}/financials?limit=200"),
        format!("/v1/companies/{DEMO_COMPANY_ID}/financials?limit=200"),
        format!("/v1/financials/{INCOME_STATEMENT_ID}"),
        format!("/v1/financials/{BALANCE_SHEET_ID}"),
        format!("/v1/financials/{INLINE_STATEMENT_ID}"),
        format!("/v1/facts/{PDF_FACT_ID}"),
        format!("/v1/facts/{INLINE_FACT_ID}"),
        "/v1/facts/fact_04g7k0p3s6w9z2c5f8j1n4r7v0".to_owned(),
    ] {
        assert!(paths.contains(&path), "{path} not requested: {paths:?}");
    }
    assert!(
        !paths.iter().any(|path| path.contains("/image")),
        "the view requests no image: {paths:?}"
    );
}

/// The routes the financials journey reads: the caller, search, the Finnish
/// company (Example A's list; Examples C and D) and the demo company
/// (Example A's first-year list; Example B), and the facts of Examples E and
/// F; any other fact is not found. The statement list answers 451 while
/// `list_answer` is 451, and an empty list while it is 1.
#[cfg(target_os = "linux")]
fn financials_journey_router(capture: Capture, list_answer: Arc<AtomicU64>) -> Router {
    fn company(company_id: &str) -> Value {
        let (name, country) = if company_id == COMPANY_ID {
            ("Example Robotics Oy", "FI")
        } else {
            ("Example Demo AB", "SE")
        };
        json!({
            "id": company_id,
            "object": "company",
            "lifecycle": {"status": "active"},
            "name": name,
            "country_code": country
        })
    }
    let reply = |status: StatusCode, body: Value| {
        let mut headers = HeaderMap::new();
        headers.insert("x-request-id", REQUEST_ID.parse().unwrap());
        (status, headers, Json(body))
    };
    let not_found = || {
        problem(
            StatusCode::NOT_FOUND,
            "not_found",
            "Resource not found",
            "The requested resource was not found or is not visible.",
        )
    };
    let lists = {
        let capture = capture.clone();
        move |uri: Uri, headers: HeaderMap, Path(company_id): Path<String>| {
            let capture = capture.clone();
            let list_answer = list_answer.clone();
            async move {
                capture.record("GET", uri.to_string(), &headers, Vec::new());
                match list_answer.load(Ordering::SeqCst) {
                    451 => reply(
                        StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS,
                        problem(
                            StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS,
                            "source_rights_restricted",
                            "Source rights restricted",
                            "The company's matching financial statements come only from sources not cleared for this use, so none is served.",
                        ),
                    ),
                    1 => reply(
                        StatusCode::OK,
                        json!({
                            "object": "financial_statement_list",
                            "requested_company_id": company_id,
                            "company_id": company_id,
                            "data": [],
                            "has_more": false
                        }),
                    ),
                    _ if company_id == COMPANY_ID => {
                        reply(StatusCode::OK, financial_fixture(FINANCIAL_STATEMENT_LIST))
                    }
                    _ => reply(
                        StatusCode::OK,
                        financial_fixture(FINANCIAL_STATEMENT_LIST_FIRST_YEAR),
                    ),
                }
            }
        }
    };
    let statements = {
        let capture = capture.clone();
        move |uri: Uri, headers: HeaderMap, Path(financial_id): Path<String>| {
            let capture = capture.clone();
            async move {
                capture.record("GET", uri.to_string(), &headers, Vec::new());
                match financial_id.as_str() {
                    INCOME_STATEMENT_ID => {
                        let mut statement = financial_fixture(FINANCIAL_STATEMENT);
                        statement["data"]["line_items"][2]["local_name"] =
                            json!("Voitto ennen veroja \u{1b}]52;c;YXVkaXQ=\u{7} \u{2066}");
                        reply(StatusCode::OK, statement)
                    }
                    BALANCE_SHEET_ID => reply(
                        StatusCode::OK,
                        financial_fixture(FINANCIAL_STATEMENT_ABSENT_LINE),
                    ),
                    INLINE_STATEMENT_ID => reply(
                        StatusCode::OK,
                        financial_fixture(FINANCIAL_STATEMENT_INLINE_XBRL),
                    ),
                    _ => reply(StatusCode::NOT_FOUND, not_found()),
                }
            }
        }
    };
    let facts = move |uri: Uri, headers: HeaderMap, Path(fact_id): Path<String>| {
        let capture = capture.clone();
        async move {
            capture.record("GET", uri.to_string(), &headers, Vec::new());
            match fact_id.as_str() {
                PDF_FACT_ID => reply(StatusCode::OK, financial_fixture(FINANCIAL_FACT)),
                INLINE_FACT_ID => reply(
                    StatusCode::OK,
                    financial_fixture(FINANCIAL_FACT_INLINE_XBRL),
                ),
                _ => reply(StatusCode::NOT_FOUND, not_found()),
            }
        }
    };
    Router::new()
        .route(
            "/v1/me",
            get(|| async {
                Json(json!({"data": {
                    "object": "caller",
                    "credential_id": "key_014d2pf2dbsqqg28t5cy4tqkff",
                    "organization_id": "org_014d2pf2dbsqqg28t5cy4tqkff",
                    "principal_type": "service",
                    "scopes": ["companies:read", "facts:read", "financials:read"],
                    "limits": {"max_search_results": 50}
                }}))
            }),
        )
        .route(
            "/v1/companies/search",
            any(|| async {
                let mut finnish = company(COMPANY_ID);
                finnish["relevance_score"] = json!(0.95);
                let mut demo = company(DEMO_COMPANY_ID);
                demo["relevance_score"] = json!(0.85);
                Json(json!({"data": [finnish, demo], "next_cursor": null}))
            }),
        )
        .route(
            "/v1/companies/{company_id}",
            get(|Path(company_id): Path<String>| async move {
                Json(json!({"data": company(&company_id)}))
            }),
        )
        .route(FINANCIALS_ROUTE, get(lists))
        .route(STATEMENT_ROUTE, get(statements))
        .route("/v1/facts/{fact_id}", get(facts))
}

/// The financial routes of the terminal refusal tests: the synthetic
/// Examples A, C, D and E, each answer
/// replaceable by path, all of them optionally late. Every answer carries a
/// request ID that names its route and how many of that route's requests
/// came before it; a replaced problem keeps its own. An answer can also be
/// a refusal whose body cannot say so ([`BrokenBody`]).
#[cfg(target_os = "linux")]
#[derive(Clone, Default)]
struct FinancialAnswers(Arc<Mutex<FinancialAnswerState>>);

#[cfg(target_os = "linux")]
#[derive(Default)]
struct FinancialAnswerState {
    replaced: HashMap<String, (StatusCode, Value)>,
    broken: HashMap<String, (StatusCode, BrokenBody)>,
    first_broken: HashMap<String, (StatusCode, BrokenBody)>,
    stalled: HashMap<String, StatusCode>,
    /// Paths answered never: the request waits until cgd's deadline.
    hung: std::collections::HashSet<String>,
    /// Paths whose connection is cut before any answer is sent.
    reset: std::collections::HashSet<String>,
    /// Scripted paths: each request takes the next step, the last step
    /// answers every later request.
    steps: HashMap<String, std::collections::VecDeque<Step>>,
    delay: Duration,
    served: HashMap<&'static str, u64>,
}

#[cfg(target_os = "linux")]
impl FinancialAnswers {
    fn replace(&self, path: &str, status: StatusCode, body: Value) {
        self.0
            .lock()
            .unwrap()
            .replaced
            .insert(path.to_owned(), (status, body));
    }

    /// `path` refused with `status` and a body that cannot say so.
    fn break_refusal(&self, path: &str, status: StatusCode, body: BrokenBody) {
        self.0
            .lock()
            .unwrap()
            .broken
            .insert(path.to_owned(), (status, body));
    }

    fn restore(&self, path: &str) {
        let mut state = self.0.lock().unwrap();
        state.replaced.remove(path);
        state.broken.remove(path);
        state.hung.remove(path);
        state.reset.remove(path);
        state.steps.remove(path);
    }

    /// `path`'s requests take `steps` in order; the last answers the rest.
    fn script(&self, path: &str, steps: impl IntoIterator<Item = Step>) {
        self.0
            .lock()
            .unwrap()
            .steps
            .insert(path.to_owned(), steps.into_iter().collect());
    }

    /// `path` is never answered.
    fn hang(&self, path: &str) {
        self.0.lock().unwrap().hung.insert(path.to_owned());
    }

    /// `path`'s connection is cut before any answer is sent.
    fn reset(&self, path: &str) {
        self.0.lock().unwrap().reset.insert(path.to_owned());
    }

    fn delay(&self, delay: Duration) {
        self.0.lock().unwrap().delay = delay;
    }

    /// How many requests `path` has had.
    fn requests(capture: &Capture, path: &str) -> usize {
        capture
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|request| request.path.split('?').next() == Some(path))
            .count()
    }

    async fn answer(
        &self,
        capture: &Capture,
        kind: &'static str,
        uri: Uri,
        headers: HeaderMap,
        fixture: Option<Value>,
    ) -> axum::response::Response {
        capture.record("GET", uri.to_string(), &headers, Vec::new());
        let (delay, mut replaced, mut broken, mut stalled, mut hung, mut reset, count, step) = {
            let mut state = self.0.lock().unwrap();
            let count = state.served.entry(kind).or_insert(0);
            *count += 1;
            let count = *count;
            let step = state.steps.get_mut(uri.path()).and_then(|steps| {
                if steps.len() > 1 {
                    steps.pop_front()
                } else {
                    steps.front().copied()
                }
            });
            (
                state.delay,
                state.replaced.get(uri.path()).cloned(),
                state
                    .first_broken
                    .remove(uri.path())
                    .or_else(|| state.broken.get(uri.path()).copied()),
                state.stalled.get(uri.path()).copied(),
                state.hung.contains(uri.path()),
                state.reset.contains(uri.path()),
                count,
                step,
            )
        };
        match step {
            None | Some(Step::Serve) => {}
            Some(Step::Refuse(status)) => {
                let code = match status.as_u16() {
                    401 => "unauthenticated",
                    403 => "permission_denied",
                    404 => "not_found",
                    _ => "source_rights_restricted",
                };
                replaced = Some((status, financial_refusal(status, code)));
            }
            Some(Step::Broken(status, body)) => broken = Some((status, body)),
            Some(Step::Stall(status)) => stalled = Some(status),
            Some(Step::Hang) => hung = true,
            Some(Step::Reset) => reset = true,
        }
        if hung {
            std::future::pending::<()>().await;
        }
        if reset {
            // The body fails before any byte of the answer is written, so
            // the connection closes without a status line.
            let cut = futures_util::stream::once(async {
                Err::<Bytes, _>(std::io::Error::other("the connection is reset"))
            });
            return axum::response::Response::builder()
                .body(axum::body::Body::from_stream(cut))
                .unwrap();
        }
        if kind != "company" && !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        if let Some(status) = stalled {
            use futures_util::StreamExt as _;
            let partial =
                futures_util::stream::iter([Ok::<_, std::io::Error>(Bytes::from_static(b"{"))])
                    .chain(futures_util::stream::pending());
            return axum::response::Response::builder()
                .status(status)
                .header("content-length", 100)
                .body(axum::body::Body::from_stream(partial))
                .unwrap();
        }
        if let Some((status, body)) = broken {
            return broken_refusal(status, body);
        }
        let (status, body) = replaced.unwrap_or_else(|| match fixture {
            Some(body) => (StatusCode::OK, body),
            None => (
                StatusCode::NOT_FOUND,
                problem(
                    StatusCode::NOT_FOUND,
                    "not_found",
                    "Resource not found",
                    "The requested resource was not found or is not visible.",
                ),
            ),
        });
        let request_id = body["request_id"]
            .as_str()
            .map_or_else(|| format!("req_{kind}_{count}"), str::to_owned);
        let mut response_headers = HeaderMap::new();
        response_headers.insert("x-request-id", request_id.parse().unwrap());
        (status, response_headers, Json(body)).into_response()
    }
}

/// One answer of a scripted path ([`FinancialAnswers::script`]).
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug)]
enum Step {
    /// The route's own answer.
    Serve,
    /// A readable refusal with this status.
    Refuse(StatusCode),
    /// This status with a body broken as [`BrokenBody`] says.
    Broken(StatusCode, BrokenBody),
    /// This status line and one byte of the body, then nothing more.
    Stall(StatusCode),
    /// No answer at all.
    Hang,
    /// The connection cut before a status line.
    Reset,
}

/// How a refusal's body fails to say so: the problem cut off, no
/// body at all, a positional array, plain text, a readable problem that
/// names another status or another request ID than the response, or the
/// problem's length declared and the connection cut halfway through it.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug)]
enum BrokenBody {
    Cut,
    Empty,
    Positional,
    Text,
    OtherStatus,
    OtherRequestId,
    LostInTransit,
}

/// A financial refusal with `status` whose body is broken as `body` says;
/// the header carries [`REQUEST_ID`].
#[cfg(target_os = "linux")]
fn broken_refusal(status: StatusCode, body: BrokenBody) -> axum::response::Response {
    let code = match status.as_u16() {
        401 => "unauthenticated",
        403 => "permission_denied",
        404 => "not_found",
        _ => "source_rights_restricted",
    };
    let mut problem = financial_refusal(status, code);
    let whole = serde_json::to_vec(&problem).unwrap();
    let half = whole[..whole.len() / 2].to_vec();
    let response = axum::response::Response::builder()
        .status(status)
        .header("x-request-id", REQUEST_ID);
    let (content_type, bytes) = match body {
        BrokenBody::Cut => ("application/problem+json", half),
        BrokenBody::Empty => ("application/problem+json", Vec::new()),
        BrokenBody::Positional => {
            // A derived Problem decoder accepts this exact order.
            let values = [
                "type",
                "title",
                "status",
                "detail",
                "instance",
                "request_id",
                "code",
                "retryable",
            ]
            .map(|key| &problem[key]);
            (
                "application/problem+json",
                serde_json::to_vec(&values).unwrap(),
            )
        }
        BrokenBody::Text => (
            "text/plain; charset=utf-8",
            format!("{} Refused\n", status.as_u16()).into_bytes(),
        ),
        BrokenBody::OtherStatus => {
            problem["status"] = json!(if status == StatusCode::FORBIDDEN {
                404
            } else {
                403
            });
            (
                "application/problem+json",
                serde_json::to_vec(&problem).unwrap(),
            )
        }
        BrokenBody::OtherRequestId => {
            problem["request_id"] = json!("req_7zzzzzzzzzzzzzzzzzzzzzzzzz");
            (
                "application/problem+json",
                serde_json::to_vec(&problem).unwrap(),
            )
        }
        BrokenBody::LostInTransit => {
            // Half of the body is flushed with the status before the
            // connection is cut: the status arrives, the problem does not.
            let chunks = futures_util::stream::unfold(Some(half), |half| async move {
                match half {
                    Some(half) => Some((Ok(Bytes::from(half)), None)),
                    None => {
                        tokio::time::sleep(Duration::from_millis(200)).await;
                        Some((Err(std::io::Error::other("the connection is cut")), None))
                    }
                }
            });
            return response
                .header("content-type", "application/problem+json")
                .header("content-length", whole.len())
                .body(axum::body::Body::from_stream(chunks))
                .unwrap();
        }
    };
    response
        .header("content-type", content_type)
        .body(axum::body::Body::from(bytes))
        .unwrap()
}

/// The router of the terminal refusal tests over [`FinancialAnswers`]:
/// the caller, search (the Finnish and the demo company), each company, the
/// Finnish company's list, Examples C and D, and Example E's fact; any other
/// statement or fact is not found.
#[cfg(target_os = "linux")]
fn financials_review_router(capture: Capture, answers: FinancialAnswers) -> Router {
    let company = |company_id: &str| {
        let (name, country) = if company_id == COMPANY_ID {
            ("Example Robotics Oy", "FI")
        } else {
            ("Example Demo AB", "SE")
        };
        json!({
            "id": company_id, "object": "company", "lifecycle": {"status": "active"},
            "name": name, "country_code": country
        })
    };
    let companies = {
        let (capture, answers) = (capture.clone(), answers.clone());
        move |uri: Uri, headers: HeaderMap, Path(company_id): Path<String>| {
            let (capture, answers) = (capture.clone(), answers.clone());
            let body = json!({"data": company(&company_id)});
            async move {
                answers
                    .answer(&capture, "company", uri, headers, Some(body))
                    .await
            }
        }
    };
    let lists = {
        let (capture, answers) = (capture.clone(), answers.clone());
        move |uri: Uri, headers: HeaderMap, Path(company_id): Path<String>| {
            let (capture, answers) = (capture.clone(), answers.clone());
            let body =
                (company_id == COMPANY_ID).then(|| financial_fixture(FINANCIAL_STATEMENT_LIST));
            async move { answers.answer(&capture, "list", uri, headers, body).await }
        }
    };
    let statements = {
        let (capture, answers) = (capture.clone(), answers.clone());
        move |uri: Uri, headers: HeaderMap, Path(financial_id): Path<String>| {
            let (capture, answers) = (capture.clone(), answers.clone());
            let body = match financial_id.as_str() {
                INCOME_STATEMENT_ID => Some(financial_fixture(FINANCIAL_STATEMENT)),
                BALANCE_SHEET_ID => Some(financial_fixture(FINANCIAL_STATEMENT_ABSENT_LINE)),
                _ => None,
            };
            async move {
                answers
                    .answer(&capture, "statement", uri, headers, body)
                    .await
            }
        }
    };
    let facts = move |uri: Uri, headers: HeaderMap, Path(fact_id): Path<String>| {
        let (capture, answers) = (capture.clone(), answers.clone());
        let body = (fact_id == PDF_FACT_ID).then(|| financial_fixture(FINANCIAL_FACT));
        async move { answers.answer(&capture, "fact", uri, headers, body).await }
    };
    Router::new()
        .route(
            "/v1/me",
            get(|| async {
                Json(json!({"data": {
                    "object": "caller",
                    "credential_id": "key_014d2pf2dbsqqg28t5cy4tqkff",
                    "organization_id": "org_014d2pf2dbsqqg28t5cy4tqkff",
                    "principal_type": "service",
                    "scopes": ["companies:read", "facts:read", "financials:read"],
                    "limits": {"max_search_results": 50}
                }}))
            }),
        )
        .route(
            "/v1/companies/search",
            any(move || async move {
                let mut finnish = company(COMPANY_ID);
                finnish["relevance_score"] = json!(0.95);
                let mut demo = company(DEMO_COMPANY_ID);
                demo["relevance_score"] = json!(0.85);
                Json(json!({"data": [finnish, demo], "next_cursor": null}))
            }),
        )
        .route("/v1/companies/{company_id}", get(companies))
        .route(FINANCIALS_ROUTE, get(lists))
        .route(STATEMENT_ROUTE, get(statements))
        .route("/v1/facts/{fact_id}", get(facts))
}

/// A financials regression's terminal: the compiled `cgd tui` against
/// [`financials_review_router`], on the Finnish company's view; `None`
/// without util-linux `script`.
#[cfg(target_os = "linux")]
async fn financials_review_tui() -> Option<(
    PtyTui,
    FinancialAnswers,
    Capture,
    tokio::task::JoinHandle<()>,
)> {
    financials_review_tui_with_env(&[]).await
}

#[cfg(target_os = "linux")]
async fn financials_review_tui_with_env(
    environment: &[(&str, &str)],
) -> Option<(
    PtyTui,
    FinancialAnswers,
    Capture,
    tokio::task::JoinHandle<()>,
)> {
    if Command::new("script").arg("--version").output().is_err() {
        return None;
    }
    let (capture, answers) = (Capture::default(), FinancialAnswers::default());
    let (base_url, server) =
        spawn(financials_review_router(capture.clone(), answers.clone())).await;
    let tui = PtyTui::spawn_with_env(&base_url, environment);
    tui.wait_for("the caller check", |screen| screen.contains("● ready"));
    tui.send(b"Example Robotics\r");
    tui.wait_for("the candidates", |screen| screen.contains("companies · 2"));
    tui.send(b"\r");
    tui.wait_for("the Finnish company", |screen| {
        screen.contains("┌ canonical company") && screen.contains("Example Robotics Oy")
    });
    Some((tui, answers, capture, server))
}

/// The final error of the operation can be a timeout or a retry failure.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn known_refusal_survives_a_body_deadline_or_unsuccessful_retry() {
    for final_answer in ["deadline", "service unavailable", "invalid page"] {
        let Some((tui, answers, capture, server)) =
            financials_review_tui_with_env(&[("CGD_TIMEOUT", "1s")]).await
        else {
            return;
        };
        let path = format!("/v1/companies/{COMPANY_ID}/financials");
        tui.send(b"f");
        tui.wait_for("served list", |s| s.contains(INCOME_STATEMENT_ID));
        let before = FinancialAnswers::requests(&capture, &path);
        if final_answer == "deadline" {
            answers
                .0
                .lock()
                .unwrap()
                .stalled
                .insert(path.clone(), StatusCode::FORBIDDEN);
        } else {
            answers.0.lock().unwrap().first_broken.insert(
                path.clone(),
                (StatusCode::FORBIDDEN, BrokenBody::LostInTransit),
            );
            if final_answer == "invalid page" {
                let mut page = financial_fixture(FINANCIAL_STATEMENT_LIST);
                page["requested_company_id"] = json!(DEMO_COMPANY_ID);
                answers.replace(&path, StatusCode::OK, page);
            } else {
                answers.replace(
                    &path,
                    StatusCode::SERVICE_UNAVAILABLE,
                    financial_refusal(StatusCode::SERVICE_UNAVAILABLE, "service_unavailable"),
                );
            }
        }
        tui.send(b"r");
        let frame = tui.wait_for("completed refresh failure", |s| {
            status_line(s).contains(" failed: ")
        });
        assert!(
            frame.contains("┌ canonical company") && !frame.contains(INCOME_STATEMENT_ID),
            "{final_answer}\n{frame}"
        );
        assert_eq!(
            FinancialAnswers::requests(&capture, &path) - before,
            if final_answer == "deadline" { 1 } else { 2 }
        );
        finish_financials_review(tui, server);
    }
}

/// Ends a financials regression's terminal: Ctrl+Q exits 0 and the terminal
/// is restored.
#[cfg(target_os = "linux")]
fn finish_financials_review(tui: PtyTui, server: tokio::task::JoinHandle<()>) -> Vec<u8> {
    tui.send(b"\x11");
    let (status, transcript, stty) = tui.finish();
    server.abort();
    assert_eq!(status, Some(0));
    assert_alternate_screen_restored(&transcript);
    let modes = stty.split_whitespace().collect::<Vec<_>>();
    assert!(
        modes.contains(&"icanon") && modes.contains(&"echo"),
        "raw mode was not restored: {stty}"
    );
    transcript
}

/// The text inside the overlay box titled `title`, one string with its
/// lines joined by spaces and runs of whitespace collapsed.
#[cfg(target_os = "linux")]
fn overlay_text(screen: &str, title: &str) -> String {
    let lines = screen
        .lines()
        .map(|line| line.chars().collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let heading = format!("┌ {title}");
    let (top, left) = lines
        .iter()
        .enumerate()
        .find_map(|(index, line)| {
            let text = line.iter().collect::<String>();
            text.find(&heading)
                .map(|byte| (index, text[..byte].chars().count()))
        })
        .unwrap_or_else(|| panic!("no overlay {title}\n{screen}"));
    let right = lines[top]
        .iter()
        .skip(left + 1)
        .position(|cell| *cell == '┐')
        .map(|offset| left + 1 + offset)
        .unwrap_or_else(|| panic!("the overlay {title} has no right edge\n{screen}"));
    lines[top + 1..]
        .iter()
        .take_while(|line| line.get(left) != Some(&'└'))
        .map(|line| {
            line.get(left + 1..right.min(line.len()))
                .unwrap_or_default()
                .iter()
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The first `A–B of N` position on the line of the screen holding `marker`.
#[cfg(target_os = "linux")]
fn position(screen: &str, marker: &str) -> Option<(usize, usize, usize)> {
    let line = screen.lines().find(|line| line.contains(marker))?;
    let words = line.split_whitespace().collect::<Vec<_>>();
    words.windows(3).find_map(|window| {
        let (first, last) = window[0].split_once('–')?;
        if window[1] != "of" {
            return None;
        }
        Some((
            first.parse().ok()?,
            last.parse().ok()?,
            window[2].parse().ok()?,
        ))
    })
}

/// Whether no read is running: the header shows `● ready`, not a spinner.
/// A refusal's screen can show while its read still runs (its status line
/// arrived, its body did not yet), and a key pressed then cancels the read.
#[cfg(target_os = "linux")]
fn settled(screen: &str) -> bool {
    screen
        .lines()
        .next()
        .is_some_and(|header| header.contains("● ready"))
}

/// The status line: the next-to-last line of the screen.
#[cfg(target_os = "linux")]
fn status_line(screen: &str) -> &str {
    let lines = screen.lines().collect::<Vec<_>>();
    lines[lines.len().saturating_sub(2)]
}

/// The key line: the last line of the screen.
#[cfg(target_os = "linux")]
fn key_line(screen: &str) -> &str {
    screen.lines().last().unwrap_or_default()
}

/// A problem refusing a financial read with `status`.
#[cfg(target_os = "linux")]
fn financial_refusal(status: StatusCode, code: &str) -> Value {
    problem(
        status,
        code,
        "Refused",
        "The resource is not visible to this credential.",
    )
}

/// The company view after a refused refresh: the refusal on the status line
/// and nothing the financials view had shown.
#[cfg(target_os = "linux")]
fn on_company_refused(tui: &PtyTui, what: &str) -> String {
    let screen = tui.wait_for(what, |screen| {
        screen.contains("┌ canonical company") && status_line(screen).contains(" failed: Refused")
    });
    for served in [
        "fin_1c4f7j0n3r6v9z2b5e8h1m4q7t",
        "42100000",
        "39870000",
        "-346000",
        "q89sbh5mbvv1c0dy",
    ] {
        assert!(!screen.contains(served), "{what}: {served}\n{screen}");
    }
    screen
}

/// The list: served, then refused with 404 on its refresh, it closes
/// on the company, and `f` reads it anew rather than showing it again.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_refused_list_refresh_drops_the_list() {
    let Some((tui, answers, capture, server)) = financials_review_tui().await else {
        return;
    };
    let list_path = format!("/v1/companies/{COMPANY_ID}/financials");
    tui.send(b"f");
    tui.wait_for("the list", |screen| {
        screen.contains("┌ financials · Example Robotics Oy · 4 statements")
    });
    answers.replace(
        &list_path,
        StatusCode::NOT_FOUND,
        financial_refusal(StatusCode::NOT_FOUND, "not_found"),
    );
    tui.send(b"r");
    on_company_refused(&tui, "the refused list refresh");
    // The fresh request's refusal reads differently, so that it is on the
    // screen, and its read over, before the answer is restored and the next
    // `f` is sent.
    answers.replace(
        &list_path,
        StatusCode::NOT_FOUND,
        problem(
            StatusCode::NOT_FOUND,
            "not_found",
            "Refused again",
            "The resource is still not visible to this credential.",
        ),
    );
    let before = FinancialAnswers::requests(&capture, &list_path);
    tui.send(b"f");
    tui.wait_for("a fresh list request answered", |screen| {
        FinancialAnswers::requests(&capture, &list_path) == before + 1
            && status_line(screen).contains(" failed: Refused again")
    });
    on_company_refused(&tui, "the list still refused");
    answers.restore(&list_path);
    tui.send(b"f");
    tui.wait_for("the list served again", |screen| {
        screen.contains("┌ financials · Example Robotics Oy · 4 statements")
    });
    finish_financials_review(tui, server);
}

/// The statement: served, then refused with 403 on its refresh, it
/// closes on the company with the list it was opened from, Enter there
/// opens nothing, and it opens again only through new requests; refused on
/// that open, it closes on the company again.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_refused_statement_refresh_drops_the_statement() {
    let Some((tui, answers, capture, server)) = financials_review_tui().await else {
        return;
    };
    let statement_path = format!("/v1/financials/{INCOME_STATEMENT_ID}");
    tui.send(b"f");
    tui.wait_for("the list", |screen| screen.contains("┌ financials"));
    tui.send(b"\r");
    tui.wait_for("Example C", |screen| {
        screen.contains("┌ statement · income_statement") && screen.contains("42100000")
    });
    answers.replace(
        &statement_path,
        StatusCode::FORBIDDEN,
        financial_refusal(StatusCode::FORBIDDEN, "permission_denied"),
    );
    tui.send(b"r");
    on_company_refused(&tui, "the refused statement refresh");
    tui.send(b"\r");
    on_company_refused(&tui, "Enter on the company");
    let before = FinancialAnswers::requests(&capture, &statement_path);
    tui.send(b"f");
    tui.wait_for("the list read again", |screen| {
        screen.contains("┌ financials · Example Robotics Oy · 4 statements")
    });
    tui.send(b"\r");
    tui.wait_for("the statement refused on a fresh request", |_| {
        FinancialAnswers::requests(&capture, &statement_path) == before + 1
    });
    // A refused open closes the view too: the list names the statement and
    // is served under the same scopes.
    on_company_refused(&tui, "the statement refused on a fresh request");
    finish_financials_review(tui, server);
}

/// The fact: served, then refused with 404 on its refresh, it closes
/// on the company with the line and statement that carry its value; F2
/// says what closed.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_refused_fact_refresh_drops_the_fact() {
    let Some((tui, answers, _capture, server)) = financials_review_tui().await else {
        return;
    };
    tui.send(b"f");
    tui.wait_for("the list", |screen| screen.contains("┌ financials"));
    tui.send(b"\r");
    tui.wait_for("Example C", |screen| {
        screen.contains("┌ statement · income_statement")
    });
    tui.send(b"\x1b[B\r");
    tui.wait_for("the operating loss line", |screen| {
        screen.contains("┌ line · operating_profit")
    });
    tui.send(b"\r");
    tui.wait_for("Example E", |screen| {
        screen.contains("│amount               -346000")
    });
    answers.replace(
        &format!("/v1/facts/{PDF_FACT_ID}"),
        StatusCode::NOT_FOUND,
        financial_refusal(StatusCode::NOT_FOUND, "not_found"),
    );
    tui.send(b"r");
    on_company_refused(&tui, "the refused fact refresh");
    tui.send(b"\x1bOQ");
    let screen = tui.wait_for("the error details", |screen| {
        screen.contains("┌ error details")
    });
    let details = overlay_text(&screen, "error details");
    assert!(
        details.contains("Refused: The resource is not visible to this credential.")
            && details.contains("financials view closed"),
        "{details}"
    );
    tui.send(b"\x1b");
    tui.wait_for("the company again", |screen| {
        !screen.contains("┌ error details")
    });
    finish_financials_review(tui, server);
}

/// What the line and statement showed of a fact the API withholds, its
/// amount and its evidence entry: shown again only from a fresh statement
/// response. The fact's own withheld screen names the fact asked for.
#[cfg(target_os = "linux")]
fn shows_withheld_values(screen: &str) -> bool {
    ["-346000", "q89sbh5mbvv1c0dy"]
        .iter()
        .any(|served| screen.contains(served))
}

/// A valid `451 source_rights_restricted` on a fact withholds what the
/// cached statement showed of it. The fact's screen says so; Back from it
/// reads the statement again instead of drawing the cached line, and while
/// that read is pending the withheld screen stays, with no amount, locator
/// or fact ID of the line. A fresh statement that no longer serves the line
/// opens without it. When the fresh read is refused with 451, the statement
/// shows its own withheld screen, and Back reads the list again, which no
/// longer names it (`financials_withheld_statement_invalidates_the_cached_list`).
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_withheld_fact_invalidates_the_cached_statement() {
    let Some((tui, answers, capture, server)) = financials_review_tui().await else {
        return;
    };
    let statement_path = format!("/v1/financials/{INCOME_STATEMENT_ID}");
    let withheld = || {
        (
            StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS,
            financial_refusal(
                StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS,
                "source_rights_restricted",
            ),
        )
    };
    tui.send(b"f");
    tui.wait_for("the list", |screen| screen.contains("┌ financials"));
    tui.send(b"\r");
    tui.wait_for("Example C", |screen| {
        screen.contains("┌ statement · income_statement") && screen.contains("-346000")
    });
    tui.send(b"\x1b[B\r");
    tui.wait_for("the operating loss line", |screen| {
        screen.contains("┌ line · operating_profit")
            && screen.contains("│value                -346000")
    });
    let (status, body) = withheld();
    answers.replace(&format!("/v1/facts/{PDF_FACT_ID}"), status, body);
    tui.send(b"\r");
    tui.wait_for("the withheld fact", |screen| {
        screen.contains("Withheld (451)") && settled(screen)
    });

    let mut fresh = financial_fixture(FINANCIAL_STATEMENT);
    fresh["data"]["line_items"]
        .as_array_mut()
        .unwrap()
        .retain(|line| line["key"] != "operating_profit");
    answers.replace(&statement_path, StatusCode::OK, fresh);
    answers.delay(Duration::from_millis(1500));
    let before = FinancialAnswers::requests(&capture, &statement_path);
    tui.send(b"\x1b");
    let pending = tui.wait_for("the fresh statement read", |screen| {
        status_line(screen).contains("loading financial statement")
            || !screen.contains("Withheld (451)")
    });
    assert!(
        pending.contains("Withheld (451)") && !shows_withheld_values(&pending),
        "pending: the withheld screen stays and shows no withheld value\n{pending}"
    );
    answers.delay(Duration::ZERO);
    let screen = tui.wait_for("the fresh statement", |screen| {
        screen.contains("┌ statement · income_statement")
            && status_line(screen).contains("line operating_profit is no longer served")
    });
    assert!(!shows_withheld_values(&screen), "{screen}");
    assert!(screen.contains("42100000"), "{screen}");
    assert_eq!(
        FinancialAnswers::requests(&capture, &statement_path),
        before + 1
    );

    // Revenue's fact withheld too, and the fresh statement then refused.
    let (status, body) = withheld();
    answers.replace("/v1/facts/fact_01d4g7k0p3s6w9z2c5f8j1n4r7", status, body);
    // The selection kept its row, the next line's; revenue is above it.
    tui.send(b"\x1b[A\r");
    tui.wait_for("the revenue line", |screen| {
        screen.contains("┌ line · revenue")
    });
    tui.send(b"\r");
    tui.wait_for("the withheld revenue fact", |screen| {
        screen.contains("Withheld (451)") && settled(screen)
    });
    let (status, body) = withheld();
    answers.replace(&statement_path, status, body);
    tui.send(b"\x1b");
    let screen = tui.wait_for("the statement withheld", |screen| {
        screen.contains("┌ statement · fin_1c4f7j0n3r6v9z2b5e8h1m4q7t")
            && screen.contains("Withheld (451): this statement is not served.")
            && settled(screen)
    });
    assert!(
        !screen.contains("42100000") && !screen.contains("39870000"),
        "{screen}"
    );
    back_reads_the_list_again(&tui, &answers, &capture);
    finish_financials_review(tui, server);
}

/// Whether the list's first row, Example C, or its details are on the
/// screen: its ID anywhere but in the title of its own withheld screen. Its
/// source details (the document, the register and the filing date) are
/// Example D's too, which the same filing supplies.
#[cfg(target_os = "linux")]
fn shows_withheld_row(screen: &str) -> bool {
    screen.lines().any(|line| {
        (line.contains(INCOME_STATEMENT_ID) || line.contains("fin_1c4f7j0n3r6v"))
            && !line.contains(&format!("┌ statement · {INCOME_STATEMENT_ID}"))
    })
}

/// The Finnish company's list without Example C, which a 451 withholds, as
/// a fresh list counts it.
#[cfg(target_os = "linux")]
fn list_without_example_c() -> Value {
    let mut list = financial_fixture(FINANCIAL_STATEMENT_LIST);
    list["data"]
        .as_array_mut()
        .unwrap()
        .retain(|item| item["financial_id"] != INCOME_STATEMENT_ID);
    list["withheld_statements"] = json!(3);
    list
}

/// From the withheld statement's screen, Esc reads the list again: while
/// that read is pending the withheld screen stays, with no list whose row
/// or source details could be reached, and the fresh list, which leaves the
/// statement out, is what is shown and what Tab details.
#[cfg(target_os = "linux")]
fn back_reads_the_list_again(tui: &PtyTui, answers: &FinancialAnswers, capture: &Capture) {
    let list_path = format!("/v1/companies/{COMPANY_ID}/financials");
    answers.replace(&list_path, StatusCode::OK, list_without_example_c());
    answers.delay(Duration::from_millis(1500));
    let before = FinancialAnswers::requests(capture, &list_path);
    tui.send(b"\x1b");
    let pending = tui.wait_for("the fresh list read", |screen| {
        status_line(screen).contains("loading financial statements")
            || !screen.contains("Withheld (451)")
    });
    assert!(
        pending.contains("Withheld (451): this statement is not served.")
            && !pending.contains("┌ financials")
            && !shows_withheld_row(&pending)
            && !pending.contains("doc_014d2pf2dbsqqg28t5cy4tqkff")
            && !pending.contains("2026-04-17"),
        "pending: the withheld screen stays, no list or source details\n{pending}"
    );
    answers.delay(Duration::ZERO);
    let screen = tui.wait_for("the fresh list", |screen| {
        screen.contains("┌ financials · Example Robotics Oy · 3 statements")
    });
    assert!(!shows_withheld_row(&screen), "{screen}");
    assert_eq!(FinancialAnswers::requests(capture, &list_path), before + 1);
    tui.send(b"\t");
    let screen = tui.wait_for("the first row's details", |screen| {
        screen.contains("┌ statement details")
    });
    let details = overlay_text(&screen, "statement details");
    assert!(
        details.contains(BALANCE_SHEET_ID) && !shows_withheld_row(&details),
        "{details}"
    );
    tui.send(b"\x1b");
    tui.wait_for("the list again", |screen| {
        !screen.contains("┌ statement details")
    });
    answers.restore(&list_path);
}

/// A valid 451 on a statement withdraws it from the list, which
/// omits a statement with no cleared source, so the cached list is dropped
/// with it, on an open, on `r` on the statement and on `r` on one of its
/// lines. Back reads the list again and shows no row of it until a fresh
/// list arrives; a fresh read that fails without a refusal leaves no list to
/// show, and the view closes on the company with the failure.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_withheld_statement_invalidates_the_cached_list() {
    let Some((tui, answers, capture, server)) = financials_review_tui().await else {
        return;
    };
    let statement_path = format!("/v1/financials/{INCOME_STATEMENT_ID}");
    let withhold = || {
        answers.replace(
            &statement_path,
            StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS,
            financial_refusal(
                StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS,
                "source_rights_restricted",
            ),
        );
    };
    let list = |tui: &PtyTui| {
        tui.wait_for("the list", |screen| {
            screen.contains("┌ financials · Example Robotics Oy · 4 statements")
        });
    };
    let withheld = |tui: &PtyTui, what: &str| {
        tui.wait_for(what, |screen| {
            screen.contains("Withheld (451): this statement is not served.") && settled(screen)
        });
    };

    // Opened.
    tui.send(b"f");
    list(&tui);
    withhold();
    tui.send(b"\r");
    withheld(&tui, "the withheld statement");
    back_reads_the_list_again(&tui, &answers, &capture);

    // `r` on the statement.
    answers.restore(&statement_path);
    tui.send(b"\x1b");
    tui.wait_for("the company", |screen| {
        screen.contains("┌ canonical company")
    });
    tui.send(b"f");
    list(&tui);
    tui.send(b"\r");
    tui.wait_for("Example C", |screen| {
        screen.contains("┌ statement · income_statement") && screen.contains("42100000")
    });
    withhold();
    tui.send(b"r");
    withheld(&tui, "the statement withheld on its refresh");
    back_reads_the_list_again(&tui, &answers, &capture);

    // `r` on a line.
    answers.restore(&statement_path);
    tui.send(b"\x1b");
    tui.wait_for("the company", |screen| {
        screen.contains("┌ canonical company")
    });
    tui.send(b"f");
    list(&tui);
    tui.send(b"\r");
    tui.wait_for("Example C", |screen| {
        screen.contains("┌ statement · income_statement") && screen.contains("42100000")
    });
    tui.send(b"\r");
    tui.wait_for("the revenue line", |screen| {
        screen.contains("┌ line · revenue")
    });
    withhold();
    tui.send(b"r");
    withheld(&tui, "the statement withheld on the line's refresh");

    // The fresh list fails without a refusal: no list is left to show.
    answers.replace(
        &format!("/v1/companies/{COMPANY_ID}/financials"),
        StatusCode::INTERNAL_SERVER_ERROR,
        problem(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal_error",
            "Internal error",
            "The list could not be read.",
        ),
    );
    tui.send(b"\x1b");
    let screen = tui.wait_for("the company", |screen| {
        screen.contains("┌ canonical company")
            && status_line(screen).contains(" failed: Internal error")
    });
    assert!(!shows_withheld_row(&screen), "{screen}");
    finish_financials_review(tui, server);
}

/// A statement opened from the list and refused with 401, 403 or
/// 404 says that the list, served under the same scopes and naming it, may
/// no longer be served either: the view closes on the company, as a refused
/// refresh does, and `f` reads the list anew. A fact opened from a line and
/// refused with 401 does the same.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_refused_open_closes_the_view_when_its_parent_may_be_withdrawn() {
    let Some((tui, answers, capture, server)) = financials_review_tui().await else {
        return;
    };
    let list_path = format!("/v1/companies/{COMPANY_ID}/financials");
    let statement_path = format!("/v1/financials/{INCOME_STATEMENT_ID}");
    for (status, code) in [
        (StatusCode::NOT_FOUND, "not_found"),
        (StatusCode::FORBIDDEN, "permission_denied"),
        (StatusCode::UNAUTHORIZED, "unauthenticated"),
    ] {
        tui.send(b"f");
        tui.wait_for("the list", |screen| {
            screen.contains("┌ financials · Example Robotics Oy · 4 statements")
        });
        answers.replace(&statement_path, status, financial_refusal(status, code));
        tui.send(b"\r");
        let screen = on_company_refused(&tui, &format!("the statement refused with {status}"));
        assert!(!shows_withheld_row(&screen), "{status}\n{screen}");
        answers.restore(&statement_path);
        let before = FinancialAnswers::requests(&capture, &list_path);
        tui.send(b"f");
        tui.wait_for("a fresh list", |screen| {
            FinancialAnswers::requests(&capture, &list_path) == before + 1
                && screen.contains("┌ financials · Example Robotics Oy · 4 statements")
        });
        tui.send(b"\x1b");
        tui.wait_for("the company", |screen| {
            screen.contains("┌ canonical company")
        });
    }

    tui.send(b"f");
    tui.wait_for("the list", |screen| screen.contains("┌ financials"));
    tui.send(b"\r");
    tui.wait_for("Example C", |screen| {
        screen.contains("┌ statement · income_statement")
    });
    tui.send(b"\x1b[B\r");
    tui.wait_for("the operating loss line", |screen| {
        screen.contains("┌ line · operating_profit")
    });
    answers.replace(
        &format!("/v1/facts/{PDF_FACT_ID}"),
        StatusCode::UNAUTHORIZED,
        financial_refusal(StatusCode::UNAUTHORIZED, "unauthenticated"),
    );
    tui.send(b"\r");
    on_company_refused(&tui, "the fact refused with 401");
    finish_financials_review(tui, server);
}

/// A fact opened from a line and refused with 404 (document
/// rights can hide a financial value) or 403 keeps the generic refusal, on
/// a screen of its own, and drops the cached statement, whose line shows the
/// fact's value, document and locator. Back reads the statement again: the
/// line is shown again only if the fresh statement still serves it, as for a
/// caller who may read the statement but not the fact, and otherwise the
/// statement opens without it.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_refused_fact_open_reads_the_statement_again() {
    let Some((tui, answers, capture, server)) = financials_review_tui().await else {
        return;
    };
    let statement_path = format!("/v1/financials/{INCOME_STATEMENT_ID}");
    let fact_path = format!("/v1/facts/{PDF_FACT_ID}");
    tui.send(b"f");
    tui.wait_for("the list", |screen| screen.contains("┌ financials"));
    tui.send(b"\r");
    tui.wait_for("Example C", |screen| {
        screen.contains("┌ statement · income_statement")
    });
    tui.send(b"\x1b[B\r");
    tui.wait_for("the operating loss line", |screen| {
        screen.contains("┌ line · operating_profit")
            && screen.contains("│value                -346000")
    });

    for (status, code) in [
        (StatusCode::NOT_FOUND, "not_found"),
        (StatusCode::FORBIDDEN, "permission_denied"),
    ] {
        answers.replace(&fact_path, status, financial_refusal(status, code));
        tui.send(b"\r");
        let screen = tui.wait_for("the refused fact", |screen| {
            screen.contains(&format!("Refused ({})", status.as_u16())) && settled(screen)
        });
        assert!(
            screen.contains("this fact is not served.")
                && screen.contains("Refused: The resource is not visible to this credential.")
                && status_line(&screen).contains(" failed: Refused")
                && !shows_withheld_values(&screen),
            "{status}: the generic refusal, no value of the line\n{screen}"
        );
        answers.delay(Duration::from_millis(1500));
        let before = FinancialAnswers::requests(&capture, &statement_path);
        tui.send(b"\x1b");
        let pending = tui.wait_for("the fresh statement read", |screen| {
            status_line(screen).contains("loading financial statement")
                || !screen.contains("this fact is not served.")
        });
        assert!(
            pending.contains("this fact is not served.") && !shows_withheld_values(&pending),
            "{status}: pending, the refused screen stays\n{pending}"
        );
        answers.delay(Duration::ZERO);
        tui.wait_for("the line from the fresh statement", |screen| {
            screen.contains("┌ line · operating_profit")
                && screen.contains("│value                -346000")
        });
        assert_eq!(
            FinancialAnswers::requests(&capture, &statement_path),
            before + 1
        );
    }

    // The fresh statement no longer serves the line.
    answers.replace(
        &fact_path,
        StatusCode::NOT_FOUND,
        financial_refusal(StatusCode::NOT_FOUND, "not_found"),
    );
    let mut fresh = financial_fixture(FINANCIAL_STATEMENT);
    fresh["data"]["line_items"]
        .as_array_mut()
        .unwrap()
        .retain(|line| line["key"] != "operating_profit");
    answers.replace(&statement_path, StatusCode::OK, fresh);
    tui.send(b"\r");
    tui.wait_for("the refused fact", |screen| {
        screen.contains("Refused (404)") && settled(screen)
    });
    tui.send(b"\x1b");
    let screen = tui.wait_for("the statement without the line", |screen| {
        screen.contains("┌ statement · income_statement")
            && status_line(screen).contains("line operating_profit is no longer served")
    });
    assert!(!shows_withheld_values(&screen), "{screen}");
    finish_financials_review(tui, server);
}

/// Whether the statement's lifecycle warning is on the screen.
#[cfg(target_os = "linux")]
fn warns_of_the_lifecycle(screen: &str) -> bool {
    screen
        .lines()
        .any(|line| line.contains("withdrawn") && line.contains("do not rely"))
}

/// A statement whose lifecycle is not `active` keeps its warning on a row of
/// its own wherever its amounts are shown: on the statement and on a line,
/// at 120 × 32 and at 60 × 12, where the header gives way to the lines.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_unknown_lifecycle_keeps_its_warning_row() {
    let Some((tui, answers, _capture, server)) = financials_review_tui().await else {
        return;
    };
    let mut withdrawn = financial_fixture(FINANCIAL_STATEMENT);
    withdrawn["data"]["lifecycle"]["status"] = json!("withdrawn");
    answers.replace(
        &format!("/v1/financials/{INCOME_STATEMENT_ID}"),
        StatusCode::OK,
        withdrawn,
    );
    tui.send(b"f");
    tui.wait_for("the list", |screen| screen.contains("┌ financials"));
    tui.send(b"\r");
    let screen = tui.wait_for("the withdrawn statement", |screen| {
        screen.contains("┌ statement · income_statement") && screen.contains("42100000")
    });
    assert!(
        warns_of_the_lifecycle(&screen),
        "statement 120 × 32\n{screen}"
    );
    tui.send(b"\x1b[B\r");
    let screen = tui.wait_for("its operating loss line", |screen| {
        screen.contains("┌ line · operating_profit")
    });
    assert!(warns_of_the_lifecycle(&screen), "line 120 × 32\n{screen}");

    tui.resize(60, 12);
    let small = |screen: &str| {
        screen.lines().count() == 12 && screen.lines().all(|line| line.chars().count() <= 60)
    };
    let screen = tui.wait_for("the line at 60 × 12", |screen| {
        small(screen) && screen.contains("┌ line · operating_profit")
    });
    assert!(warns_of_the_lifecycle(&screen), "line 60 × 12\n{screen}");
    tui.send(b"\x1b");
    let screen = tui.wait_for("the statement at 60 × 12", |screen| {
        small(screen) && screen.contains("┌ statement · income_statement")
    });
    assert!(screen.contains("42100000"), "{screen}");
    assert!(
        warns_of_the_lifecycle(&screen),
        "statement 60 × 12\n{screen}"
    );

    // The balance sheet's absent key takes the rows the header had left.
    let mut sheet = financial_fixture(FINANCIAL_STATEMENT_ABSENT_LINE);
    sheet["data"]["lifecycle"]["status"] = json!("withdrawn");
    answers.replace(
        &format!("/v1/financials/{BALANCE_SHEET_ID}"),
        StatusCode::OK,
        sheet,
    );
    tui.send(b"\x1b");
    tui.wait_for("the list at 60 × 12", |screen| {
        small(screen) && screen.contains("┌ financials")
    });
    tui.send(b"\x1b[B\r");
    let screen = tui.wait_for("the balance sheet at 60 × 12", |screen| {
        small(screen) && screen.contains("┌ statement · balance_sheet")
    });
    assert!(
        warns_of_the_lifecycle(&screen),
        "balance sheet 60 × 12\n{screen}"
    );
    finish_financials_review(tui, server);
}

/// A line says what its two amounts are for and where its evidence is from:
/// the statement's period beside `value` and its comparative period beside
/// `comparative`, and the source system of the selected fact's evidence
/// document, matched to the statement's sources without a fact read.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_line_names_its_periods_and_its_evidence_source() {
    let Some((tui, answers, capture, server)) = financials_review_tui().await else {
        return;
    };
    let statement_path = format!("/v1/financials/{INCOME_STATEMENT_ID}");
    let mut statement = financial_fixture(FINANCIAL_STATEMENT);
    statement["data"]["period_start"] = json!("2025-02-14");
    statement["data"]["period_end"] = json!("2026-04-30");
    statement["data"]["sources"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "document_id": "doc_5rrjy3m28gkfha1m83s529kq4g",
            "source": {"system": "prh_previous_filing"},
            "format": "pdf", "filed_on": "2025-04-22", "language": "fi",
            "licence": "CC-BY-4.0", "attribution": "Lähde: Patentti- ja rekisterihallitus"
        }));
    statement["data"]["line_items"][1]["comparative"]["evidence"]["document_id"] =
        json!("doc_5rrjy3m28gkfha1m83s529kq4g");
    answers.replace(&statement_path, StatusCode::OK, statement);
    tui.send(b"f");
    tui.wait_for("the list", |screen| screen.contains("┌ financials"));
    tui.send(b"\r");
    tui.wait_for("the statement", |screen| {
        screen.contains("┌ statement · income_statement")
    });
    tui.send(b"\x1b[B\r");
    let screen = tui.wait_for("the operating loss line", |screen| {
        screen.contains("┌ line · operating_profit")
    });
    for field in [
        "│value                -346000",
        "│period               2025-02-14..2026-04-30",
        "│comparative          1205000",
        "│comparative period   2024-01-01..2024-12-31",
        "│document             doc_014d2pf2dbsqqg28t5cy4tqkff",
        "│source system        prh ",
    ] {
        assert!(screen.contains(field), "{field}\n{screen}");
    }
    tui.send(b"\x1b[B");
    let screen = tui.wait_for("the comparative's evidence", |screen| {
        screen.contains("│document             doc_5rrjy3m28gkfha1m83s529kq4g")
    });
    assert!(
        screen.contains("│source system        prh_previous_filing"),
        "{screen}"
    );
    assert_eq!(
        FinancialAnswers::requests(&capture, "/v1/facts/fact_03f6j9n2r5v8y1b4e7h0m3q6t9"),
        0
    );
    finish_financials_review(tui, server);
}

/// Any other failure: a statement whose refresh fails with 503 stays,
/// labelled as the previous response.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_failed_refresh_labels_the_previous_response() {
    let Some((tui, answers, _capture, server)) = financials_review_tui().await else {
        return;
    };
    tui.send(b"f");
    tui.wait_for("the list", |screen| screen.contains("┌ financials"));
    tui.send(b"\r");
    tui.wait_for("Example C", |screen| {
        screen.contains("┌ statement · income_statement")
    });
    answers.replace(
        &format!("/v1/financials/{INCOME_STATEMENT_ID}"),
        StatusCode::SERVICE_UNAVAILABLE,
        financial_refusal(StatusCode::SERVICE_UNAVAILABLE, "service_unavailable"),
    );
    tui.send(b"r");
    let screen = tui.wait_for("the failed refresh", |screen| {
        status_line(screen).contains(" failed: Refused")
    });
    assert!(
        screen.contains("│previous response; refresh failed")
            && screen.contains("┌ statement · income_statement")
            && screen.contains("42100000"),
        "{screen}"
    );
    finish_financials_review(tui, server);
}

/// Two exact decimals longer than their columns at 60 × 12 are
/// printed whole, each under its label, on the statement and on the line;
/// no shortened prefix stands as a cell.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_long_decimals_print_whole_at_60_by_12() {
    let Some((tui, answers, _capture, server)) = financials_review_tui().await else {
        return;
    };
    const VALUE: &str = "-12345678901234567890.1234567890";
    const COMPARATIVE: &str = "-98765432109876543210.0123456789";
    let mut statement = financial_fixture(FINANCIAL_STATEMENT);
    statement["data"]["line_items"][0]["value"] = json!(VALUE);
    statement["data"]["line_items"][0]["comparative"]["value"] = json!(COMPARATIVE);
    answers.replace(
        &format!("/v1/financials/{INCOME_STATEMENT_ID}"),
        StatusCode::OK,
        statement,
    );
    tui.resize(60, 12);
    tui.wait_for("the company at 60 × 12", |screen| {
        screen.lines().count() == 12 && screen.contains("┌ canonical company")
    });
    let whole_only = |screen: &str, what: &str| {
        for (amount, prefix) in [(VALUE, "-1234567890"), (COMPARATIVE, "-9876543210")] {
            assert_eq!(
                screen.matches(prefix).count(),
                screen.matches(amount).count(),
                "{what}: a part of {amount} stands alone\n{screen}"
            );
        }
    };
    tui.send(b"f");
    tui.wait_for("the list", |screen| screen.contains("┌ financials"));
    tui.send(b"\r");
    let screen = tui.wait_for("the statement", |screen| {
        screen.contains("┌ statement · income_statement")
    });
    for field in [
        "│› key         revenue",
        &format!("│  value       {VALUE}"),
        &format!("│  comparative {COMPARATIVE}"),
    ] {
        assert!(screen.contains(field), "{field}\n{screen}");
    }
    whole_only(&screen, "the statement");

    tui.send(b"\r");
    let screen = tui.wait_for("the line", |screen| screen.contains("┌ line · revenue"));
    for field in [
        "│› column  own period",
        &format!("│  value   {VALUE}"),
        "│  fact id fact_01d4g7k0p3s6w9z2c5f8j1n4r7",
    ] {
        assert!(screen.contains(field), "{field}\n{screen}");
    }
    whole_only(&screen, "the line");
    tui.send(b"\x1b[B");
    let screen = tui.wait_for("the comparative fact", |screen| {
        screen.contains("│› column  comparative")
    });
    assert!(
        screen.contains(&format!("│  value   {COMPARATIVE}"))
            && screen.contains("│  fact id fact_02e5h8m1q4t7x0a3d6g9k2n5r8"),
        "{screen}"
    );
    whole_only(&screen, "the comparative fact");
    finish_financials_review(tui, server);
}

/// The absent keys follow the lines in the selection. At 60 × 12 End
/// reaches Example D's absent key with its reason, Enter shows it whole,
/// and End reaches the last of six.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_absent_keys_are_reachable_at_60_by_12() {
    let Some((tui, answers, _capture, server)) = financials_review_tui().await else {
        return;
    };
    tui.resize(60, 12);
    tui.wait_for("the company at 60 × 12", |screen| {
        screen.lines().count() == 12 && screen.contains("┌ canonical company")
    });
    tui.send(b"f");
    tui.wait_for("the list", |screen| screen.contains("┌ financials"));
    tui.send(b"\x1b[B\r");
    tui.wait_for("Example D", |screen| {
        screen.contains("┌ statement · balance_sheet")
    });
    tui.send(b"\x1b[F");
    let screen = tui.wait_for("the absent key", |screen| {
        screen.contains("│› cash_and_cash_equivalents")
    });
    assert!(
        screen.contains("not_found") && screen.contains("Enter: absent key"),
        "{screen}"
    );
    tui.send(b"\r");
    let screen = tui.wait_for("the absent key whole", |screen| {
        screen.contains("┌ absent key")
    });
    let details = overlay_text(&screen, "absent key");
    assert!(
        details.contains("absent key cash_and_cash_equivalents")
            && details.contains("name Cash and cash equivalents")
            && details.contains("reason not_found"),
        "{details}"
    );
    tui.send(b"\x1b");
    tui.wait_for("the statement again", |screen| {
        !screen.contains("┌ absent key")
    });

    let mut statement = financial_fixture(FINANCIAL_STATEMENT_ABSENT_LINE);
    // Keys are lowercase letters and underscores, so the six are lettered.
    statement["data"]["absent_line_items"] = ('a'..='f')
        .map(|letter| {
            json!({"key": format!("absent_key_{letter}"),
                "name": format!("Absent key {letter}"), "reason": "not_found"})
        })
        .collect();
    answers.replace(
        &format!("/v1/financials/{BALANCE_SHEET_ID}"),
        StatusCode::OK,
        statement,
    );
    tui.send(b"r");
    tui.wait_for("six absent keys", |screen| {
        status_line(screen).contains("3 lines · 6 absent keys")
    });
    tui.send(b"\x1b[F");
    let screen = tui.wait_for("the last absent key", |screen| {
        screen.contains("│› absent_key_f")
    });
    assert!(screen.contains("not_found"), "{screen}");
    finish_financials_review(tui, server);
}

/// A line's fields scroll apart from its facts. A long filed
/// wording's last word and every field after it are reached with End at
/// 120 × 32, and by page at 60 × 12, while the selected fact stays shown.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_line_fields_scroll_to_their_end() {
    let Some((tui, answers, _capture, server)) = financials_review_tui().await else {
        return;
    };
    let mut statement = financial_fixture(FINANCIAL_STATEMENT);
    statement["data"]["line_items"][0]["local_name"] = json!(format!(
        "Filed {}END_OF_CAPTION",
        "caption with clauses ".repeat(150)
    ));
    answers.replace(
        &format!("/v1/financials/{INCOME_STATEMENT_ID}"),
        StatusCode::OK,
        statement,
    );
    tui.send(b"f");
    tui.wait_for("the list", |screen| screen.contains("┌ financials"));
    tui.send(b"\r");
    tui.wait_for("the statement", |screen| {
        screen.contains("┌ statement · income_statement")
    });
    tui.send(b"\r");
    let screen = tui.wait_for("the line", |screen| screen.contains("┌ line · revenue"));
    assert!(
        !screen.contains("END_OF_CAPTION"),
        "the wording overflows the viewport\n{screen}"
    );
    tui.send(b"\x1b[F");
    let screen = tui.wait_for("the end of the fields", |screen| {
        screen.contains("END_OF_CAPTION")
    });
    assert!(
        position(&screen, " fields ").is_some_and(|(_, last, total)| last == total),
        "{screen}"
    );
    for field in [
        "│local name language  fi",
        "│state                reported",
        "│accuracy             inferred, decimals -3",
        "│currency             EUR",
        "│image                available",
        "│› own period",
    ] {
        assert!(screen.contains(field), "{field}\n{screen}");
    }

    tui.resize(60, 12);
    tui.wait_for("the line at 60 × 12", |screen| {
        screen.lines().count() == 12 && screen.contains("┌ line · revenue")
    });
    tui.send(b"\x1b[H");
    let mut screen = tui.wait_for("the top of the fields", |screen| {
        position(screen, " fields ").is_some_and(|(first, _, _)| first == 1)
    });
    let mut seen = String::new();
    for _ in 0..200 {
        seen.push_str(&screen);
        seen.push('\n');
        let (first, last, total) = position(&screen, " fields ").unwrap();
        if last == total {
            break;
        }
        tui.send(b"\x1b[6~");
        screen = tui.wait_for("the next page of fields", |screen| {
            position(screen, " fields ").is_some_and(|(next, _, _)| next > first)
        });
    }
    for field in [
        "END_OF_CAPTION",
        "│local name language  fi",
        "│state                reported",
        "│currency             EUR",
        "│image                available",
    ] {
        assert!(
            seen.contains(field),
            "{field} was never shown at 60 × 12\n{seen}"
        );
    }
    let screen = tui.wait_for("the selected fact", |screen| {
        screen.contains("│› own period")
    });
    assert!(
        screen.contains("fact_01d4g7k0p3s6w9z2c5f8j1n4r7"),
        "{screen}"
    );
    finish_financials_review(tui, server);
}

/// While a financial read is pending, `/` cancels it before the
/// query opens, and the arrows do not move the selection its answer opens
/// from: Esc returns to the statement and the fact that were opened.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_navigation_waits_for_a_pending_read() {
    let Some((tui, answers, _capture, server)) = financials_review_tui().await else {
        return;
    };
    answers.delay(Duration::from_millis(1200));
    tui.send(b"f");
    tui.wait_for("the pending list", |screen| {
        status_line(screen).contains("loading financial statements")
    });
    tui.send(b"/");
    tui.wait_for("the query", |screen| {
        screen.contains("Tab switches mode · editing")
    });
    std::thread::sleep(Duration::from_millis(2000));
    let screen = tui.wait_for("the query still", |screen| {
        screen.contains("Tab switches mode · editing")
    });
    assert!(
        !screen.contains("┌ financials") && status_line(&screen).contains("request cancelled"),
        "the cancelled list reopened\n{screen}"
    );

    tui.send(b"\x1b[B\r");
    tui.wait_for("the company again", |screen| {
        screen.contains("┌ canonical company")
    });
    tui.send(b"f");
    tui.wait_for("the list", |screen| {
        screen.contains("┌ financials") && !status_line(screen).contains("loading")
    });
    tui.send(b"\r");
    tui.wait_for("the pending statement", |screen| {
        status_line(screen).contains("loading financial statement")
    });
    tui.send(b"\x1b[B");
    tui.wait_for("Example C", |screen| {
        screen.contains("┌ statement · income_statement")
    });
    tui.send(b"\x1b");
    let screen = tui.wait_for("the list again", |screen| screen.contains("┌ financials"));
    assert!(
        screen.contains("│› fin_1c4f7j0n3r6v9z2b5e8h1m4q7t income_statement"),
        "the statement opened is the one selected\n{screen}"
    );

    tui.send(b"\r");
    tui.wait_for("Example C again", |screen| {
        screen.contains("┌ statement · income_statement")
            && !status_line(screen).contains("loading")
    });
    tui.send(b"\x1b[B\r");
    tui.wait_for("the operating loss line", |screen| {
        screen.contains("┌ line · operating_profit")
    });
    tui.send(b"\r");
    tui.wait_for("the pending fact", |screen| {
        status_line(screen).contains("loading the fact")
    });
    tui.send(b"\x1b[B");
    tui.wait_for("Example E", |screen| {
        screen.contains("┌ evidence · own period · fact_03f6j9n2r5v8y1b4e7h0m3q6t9")
    });
    tui.send(b"\x1b");
    let screen = tui.wait_for("the line again", |screen| {
        screen.contains("┌ line · operating_profit")
    });
    assert!(
        screen.contains("│› own period  -346000 fact_03f6j9n2r5v8y1b4e7h0m3q6t9"),
        "the fact opened is the one selected\n{screen}"
    );
    finish_financials_review(tui, server);
}

/// A refusal other than 451 reaches the status line escaped: its
/// tab, bidi isolates, newline and ESC as escapes, with the text after the
/// newline shown, and none of them raw in the terminal's input.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_problem_text_is_escaped_on_the_status_line() {
    let Some((tui, answers, _capture, server)) = financials_review_tui().await else {
        return;
    };
    answers.replace(
        &format!("/v1/companies/{COMPANY_ID}/financials"),
        StatusCode::NOT_FOUND,
        problem(
            StatusCode::NOT_FOUND,
            "not_found",
            "Problem",
            "before\tM\u{2066}B\u{2069}\nC\u{1b}!after",
        ),
    );
    tui.send(b"f");
    let screen = tui.wait_for("the refusal", |screen| {
        status_line(screen).contains(" failed: ")
    });
    assert!(
        status_line(&screen)
            .contains(r" failed: Problem: before\tM\u{2066}B\u{2069}\nC\u{1b}!after"),
        "{screen}"
    );
    assert!(
        status_line(&screen).contains("request req_014d2pf2dbsqqg28t5cy4tqkff"),
        "{screen}"
    );
    let transcript = finish_financials_review(tui, server);
    assert!(
        !transcript
            .windows(3)
            .any(|window| window == "\u{2066}".as_bytes())
            && !transcript.windows(2).any(|window| window == b"\x1b!"),
        "a problem's text reached the terminal unescaped"
    );
}

/// A load that fails validation names F2, which shows its whole
/// reason, the field path included, wrapped; Esc closes it on the same
/// screen.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_error_details_show_the_whole_reason() {
    let Some((tui, answers, _capture, server)) = financials_review_tui().await else {
        return;
    };
    let mut statement = financial_fixture(FINANCIAL_STATEMENT);
    statement["data"]["line_items"][0]
        .as_object_mut()
        .unwrap()
        .remove("value");
    answers.replace(
        &format!("/v1/financials/{INCOME_STATEMENT_ID}"),
        StatusCode::OK,
        statement,
    );
    tui.send(b"f");
    tui.wait_for("the list", |screen| screen.contains("┌ financials"));
    tui.send(b"\r");
    let screen = tui.wait_for("the failure", |screen| {
        status_line(screen).contains(" failed: API response does not match")
    });
    assert!(key_line(&screen).contains("F2 error details"), "{screen}");
    tui.send(b"\x1bOQ");
    let screen = tui.wait_for("the error details", |screen| {
        screen.contains("┌ error details")
    });
    let details = overlay_text(&screen, "error details");
    assert!(
        details.contains(
            "failed API response does not match the supported public contract: missing field \
             `data.line_items[0].value` (required on a reported line)"
        ) && details.contains("request req_statement_1"),
        "{details}"
    );
    tui.send(b"\x1b");
    let screen = tui.wait_for("the list again", |screen| {
        !screen.contains("┌ error details")
    });
    assert!(screen.contains("┌ financials"), "{screen}");
    finish_financials_review(tui, server);
}

/// The view opens only the statement and the fact asked for: a statement
/// row whose read answers another statement (Example B for Example C's ID)
/// fails on the status line, names both IDs in its error details and keeps
/// the list; a line's fact read that answers another fact fails the same
/// way and keeps the line.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_view_refuses_an_answer_for_another_id() {
    let Some((tui, answers, _capture, server)) = financials_review_tui().await else {
        return;
    };
    let statement = format!("/v1/financials/{INCOME_STATEMENT_ID}");
    answers.replace(
        &statement,
        StatusCode::OK,
        financial_fixture(FINANCIAL_STATEMENT_INLINE_XBRL),
    );
    let refused =
        |screen: &str| status_line(screen).contains(" failed: API response does not match");
    let details = |tui: &PtyTui| {
        tui.send(b"\x1bOQ");
        let screen = tui.wait_for("the error details", |screen| {
            screen.contains("┌ error details")
        });
        let details = overlay_text(&screen, "error details");
        tui.send(b"\x1b");
        tui.wait_for("the error details closed", |screen| {
            !screen.contains("┌ error details")
        });
        details
    };
    tui.send(b"f");
    tui.wait_for("the list", |screen| screen.contains("┌ financials"));
    tui.send(b"\r");
    let screen = tui.wait_for("the refused statement", refused);
    assert!(
        screen.contains("┌ financials") && !screen.contains("┌ statement ·"),
        "{screen}"
    );
    let text = details(&tui);
    assert!(
        text.contains(&format!(
            "field `data.id` is {INLINE_STATEMENT_ID}, not the requested {INCOME_STATEMENT_ID}"
        )),
        "{text}"
    );

    answers.restore(&statement);
    tui.send(b"\r");
    tui.wait_for("Example C", |screen| {
        screen.contains("┌ statement · income_statement")
    });
    tui.send(b"\x1b[B\r");
    tui.wait_for("the operating loss line", |screen| {
        screen.contains("┌ line · operating_profit")
    });
    answers.replace(
        &format!("/v1/facts/{PDF_FACT_ID}"),
        StatusCode::OK,
        financial_fixture(FINANCIAL_FACT_INLINE_XBRL),
    );
    tui.send(b"\r");
    let screen = tui.wait_for("the refused fact", refused);
    assert!(screen.contains("┌ line · operating_profit"), "{screen}");
    let text = details(&tui);
    assert!(
        text.contains(&format!(
            "field `data.id` is {INLINE_FACT_ID}, not the requested {PDF_FACT_ID}"
        )),
        "{text}"
    );
    finish_financials_review(tui, server);
}

/// A line whose known state contradicts its members is refused as the
/// headless command refuses it: Example C's revenue relabelled `conflicting`
/// with its value kept fails on the status line and keeps the list. A
/// state this version does not know reads as served, and the statement,
/// which has no state column, prints it after the exact amount at 120 × 32
/// and at 60 × 12; the line prints it in its state row, beside the plain
/// amount.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_view_refuses_a_contradictory_line_and_shows_an_unknown_state() {
    let Some((tui, answers, _capture, server)) = financials_review_tui().await else {
        return;
    };
    let statement = format!("/v1/financials/{INCOME_STATEMENT_ID}");
    let with_state = |state: &str| {
        let mut body = financial_fixture(FINANCIAL_STATEMENT);
        body["data"]["line_items"][0]["state"] = json!(state);
        body
    };
    answers.replace(&statement, StatusCode::OK, with_state("conflicting"));
    tui.send(b"f");
    tui.wait_for("the list", |screen| screen.contains("┌ financials"));
    tui.send(b"\r");
    let screen = tui.wait_for("the refused statement", |screen| {
        status_line(screen).contains(" failed: API response does not match")
    });
    assert!(!screen.contains("┌ statement ·"), "{screen}");
    tui.send(b"\x1bOQ");
    let screen = tui.wait_for("the error details", |screen| {
        screen.contains("┌ error details")
    });
    let details = overlay_text(&screen, "error details");
    assert!(
        details.contains(
            "unexpected field `data.line_items[0].value` (not served on a conflicting line)"
        ),
        "{details}"
    );
    tui.send(b"\x1b");
    tui.wait_for("the list again", |screen| {
        !screen.contains("┌ error details")
    });

    answers.replace(&statement, StatusCode::OK, with_state("restated"));
    tui.send(b"\r");
    let screen = tui.wait_for("Example C, restated", |screen| {
        screen.contains("┌ statement · income_statement")
    });
    assert!(screen.contains("42100000 (restated)"), "{screen}");
    tui.send(b"\r");
    let screen = tui.wait_for("the revenue line", |screen| {
        screen.contains("┌ line · revenue")
    });
    assert!(
        screen
            .lines()
            .any(|line| line.contains("state") && line.contains("restated")),
        "{screen}"
    );
    assert!(!screen.contains("(restated)"), "{screen}");
    tui.send(b"\x1b");
    tui.wait_for("the statement again", |screen| {
        screen.contains("┌ statement · income_statement")
    });
    tui.resize(60, 12);
    let screen = tui.wait_for("the statement at 60 × 12", |screen| {
        screen.lines().count() == 12 && screen.contains("┌ statement")
    });
    assert!(screen.contains("42100000 (restated)"), "{screen}");
    finish_financials_review(tui, server);
}

/// Back on a financial screen, the status line shows that screen's
/// own summary and request ID, after a served child, a 451 and a failure;
/// back from a refused fact or a withheld statement, the screen read again
/// shows its fresh request's.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_back_navigation_restores_each_screens_status() {
    let Some((tui, answers, _capture, server)) = financials_review_tui().await else {
        return;
    };
    let status = |what: &str, notice: &str, request: &str| {
        let screen = tui.wait_for(what, |screen| {
            let status = status_line(screen);
            status.contains(notice) && status.contains(request)
        });
        assert!(!status_line(&screen).contains("failed"), "{what}\n{screen}");
    };
    tui.send(b"f");
    status(
        "the list",
        " 4 statements · 2 withheld",
        "request req_list_1",
    );
    tui.send(b"\r");
    status(
        "the statement",
        " 4 lines · 0 absent keys",
        "request req_statement_1",
    );
    tui.send(b"\x1b");
    status(
        "back on the list from the statement",
        " 4 statements · 2 withheld",
        "request req_list_1",
    );
    tui.send(b"\r");
    status(
        "the statement again",
        " 4 lines · 0 absent keys",
        "request req_statement_2",
    );
    tui.send(b"\x1b[B\r");
    status(
        "the line",
        " reported line · 2 facts",
        "request req_statement_2",
    );
    tui.send(b"\r");
    status("the evidence", " 1 evidence entry", "request req_fact_1");
    tui.send(b"\x1b");
    status(
        "back on the line",
        " reported line · 2 facts",
        "request req_statement_2",
    );
    tui.send(b"\x1b[B\r");
    tui.wait_for("the refused comparative fact", |screen| {
        status_line(screen).contains(" failed: Resource not found")
    });
    // Back from the refused fact reads its statement again for the line.
    tui.send(b"\x1b");
    status(
        "back on the line from a fresh statement",
        " reported line · 2 facts",
        "request req_statement_3",
    );
    tui.send(b"\x1b");
    status(
        "back on the statement",
        " 4 lines · 0 absent keys",
        "request req_statement_3",
    );
    tui.send(b"\x1b");
    status(
        "back on the list",
        " 4 statements · 2 withheld",
        "request req_list_1",
    );

    answers.replace(
        &format!("/v1/financials/{INCOME_STATEMENT_ID}"),
        StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS,
        problem(
            StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS,
            "source_rights_restricted",
            "Source rights restricted",
            "This statement's sources are not cleared for this use.",
        ),
    );
    tui.send(b"\r");
    status(
        "the withheld statement",
        " statement withheld: source_rights_restricted",
        "request req_014d2pf2dbsqqg28t5cy4tqkff",
    );
    // Back from the withheld statement reads the list again.
    tui.send(b"\x1b");
    status(
        "back on the list from the 451",
        " 4 statements · 2 withheld",
        "request req_list_2",
    );
    tui.send(b"\x1b");
    let screen = tui.wait_for("back on the company", |screen| {
        screen.contains("┌ canonical company")
    });
    let status = status_line(&screen);
    assert!(
        status.contains(" ready") && status.contains("request req_company_1"),
        "{screen}"
    );
    finish_financials_review(tui, server);
}

/// `r` on a line reads its statement again and shows the line as
/// served now, keeping the selected fact; a line no longer served returns
/// to the statement, which says so.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_r_on_a_line_reads_its_statement_again() {
    let Some((tui, answers, capture, server)) = financials_review_tui().await else {
        return;
    };
    let statement_path = format!("/v1/financials/{INCOME_STATEMENT_ID}");
    tui.send(b"f");
    tui.wait_for("the list", |screen| screen.contains("┌ financials"));
    tui.send(b"\r");
    tui.wait_for("Example C", |screen| {
        screen.contains("┌ statement · income_statement")
    });
    tui.send(b"\x1b[B\r");
    tui.wait_for("the operating loss line", |screen| {
        screen.contains("┌ line · operating_profit")
    });
    tui.send(b"\x1b[B");
    tui.wait_for("the comparative fact", |screen| {
        screen.contains("│› comparative 1205000")
    });

    let mut changed = financial_fixture(FINANCIAL_STATEMENT);
    changed["data"]["line_items"][1]["local_name"] = json!("Refreshed caption");
    answers.replace(&statement_path, StatusCode::OK, changed);
    let before = FinancialAnswers::requests(&capture, &statement_path);
    tui.send(b"r");
    let screen = tui.wait_for("the refreshed line", |screen| {
        screen.contains("│local name           Refreshed caption")
    });
    assert_eq!(
        FinancialAnswers::requests(&capture, &statement_path),
        before + 1
    );
    assert!(
        screen.contains("┌ line · operating_profit")
            && screen.contains("│› comparative 1205000 fact_04g7k0p3s6w9z2c5f8j1n4r7v0"),
        "{screen}"
    );

    let mut removed = financial_fixture(FINANCIAL_STATEMENT);
    removed["data"]["line_items"]
        .as_array_mut()
        .unwrap()
        .remove(1);
    answers.replace(&statement_path, StatusCode::OK, removed);
    tui.send(b"r");
    let screen = tui.wait_for("the statement without the line", |screen| {
        screen.contains("┌ statement · income_statement")
    });
    assert!(
        status_line(&screen).contains(" line operating_profit is no longer served · 3 lines"),
        "{screen}"
    );
    assert!(
        !screen
            .lines()
            .any(|line| line.starts_with("│  operating_profit")
                || line.starts_with("│› operating_profit")),
        "{screen}"
    );
    assert_eq!(
        FinancialAnswers::requests(&capture, &statement_path),
        before + 2
    );
    finish_financials_review(tui, server);
}

/// Tab on the list shows the selected statement whole at 60 × 12:
/// its ID, comparison period, source and the list's notes; and every source
/// of a statement with more of them than the pane beneath has room for.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_statement_details_are_reachable_at_every_size() {
    let Some((tui, answers, _capture, server)) = financials_review_tui().await else {
        return;
    };
    // Every page of the overlay titled `title`, its text joined.
    let scrolled = |title: &str| {
        let mut screen = tui.wait_for("the details", |screen| {
            screen.contains(&format!("┌ {title}"))
        });
        let mut seen = String::new();
        for _ in 0..100 {
            seen.push_str(&overlay_text(&screen, title));
            seen.push(' ');
            let Some((first, last, total)) = position(&screen, "Esc close") else {
                break;
            };
            if last == total {
                break;
            }
            tui.send(b"\x1b[6~");
            screen = tui.wait_for("the next page of details", |screen| {
                position(screen, "Esc close").is_some_and(|(next, _, _)| next > first)
            });
        }
        seen
    };
    tui.resize(60, 12);
    tui.wait_for("the company at 60 × 12", |screen| {
        screen.lines().count() == 12 && screen.contains("┌ canonical company")
    });
    tui.send(b"f");
    tui.wait_for("the list", |screen| screen.contains("┌ financials"));
    tui.send(b"\t");
    let seen = scrolled("statement details");
    for field in [
        "statement fin_1c4f7j0n3r6v9z2b5e8h1m4q7t",
        "comparative period 2024-01-01..2024-12-31",
        "accounting standard n/a",
        "source prh · pdf · filed 2026-04-17 · doc_014d2pf2dbsqqg28t5cy4tqkff",
        "withheld 2 statements: none of their sources is cleared for financial values",
    ] {
        assert!(seen.contains(field), "{field}\n{seen}");
    }
    tui.send(b"\x1b");
    let screen = tui.wait_for("the list again", |screen| {
        !screen.contains("┌ statement details")
    });
    assert!(screen.contains("│› income_statement"), "{screen}");
    tui.send(b"\x1b");

    let mut list = financial_fixture(FINANCIAL_STATEMENT_LIST);
    let source = list["data"][0]["sources"][0].clone();
    list["data"][0]["sources"] = (0..30)
        .map(|index| {
            let mut source = source.clone();
            source["document_id"] = json!(format!("doc_{index:026}"));
            source
        })
        .collect();
    answers.replace(
        &format!("/v1/companies/{COMPANY_ID}/financials"),
        StatusCode::OK,
        list,
    );
    tui.wait_for("back on the company before resizing", |screen| {
        screen.contains("┌ canonical company")
    });
    tui.resize(120, 32);
    tui.wait_for("the company at 120 × 32", |screen| {
        screen.lines().count() == 32 && screen.contains("┌ canonical company")
    });
    tui.send(b"f");
    let screen = tui.wait_for("the list of many sources", |screen| {
        screen.contains("┌ financials")
    });
    assert!(
        !screen.contains("doc_00000000000000000000000029"),
        "the pane beneath has no room for every source\n{screen}"
    );
    tui.send(b"\t");
    let seen = scrolled("statement details");
    for index in [0, 15, 29] {
        let document = format!("doc_{index:026}");
        assert!(seen.contains(&document), "{document}\n{seen}");
    }
    finish_financials_review(tui, server);
}

/// Page keys move by the rows the viewport shows. Example E at
/// 60 × 12 shows lines 1 to 6; PgDn shows 7 to 12 and PgUp 1 to 6 again.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_page_keys_move_by_the_viewport() {
    let Some((tui, _answers, _capture, server)) = financials_review_tui().await else {
        return;
    };
    tui.resize(60, 12);
    tui.wait_for("the company at 60 × 12", |screen| {
        screen.lines().count() == 12 && screen.contains("┌ canonical company")
    });
    tui.send(b"f");
    tui.wait_for("the list", |screen| screen.contains("┌ financials"));
    tui.send(b"\r");
    tui.wait_for("Example C", |screen| {
        screen.contains("┌ statement · income_statement")
    });
    tui.send(b"\x1b[B\r");
    tui.wait_for("the line", |screen| {
        screen.contains("┌ line · operating_profit")
    });
    tui.send(b"\r");
    let screen = tui.wait_for("Example E", |screen| {
        screen.contains("┌ evidence · own period")
    });
    let total = screen
        .split(" 1–6 of ")
        .nth(1)
        .and_then(|rest| rest.split(' ').next())
        .unwrap_or_else(|| panic!("no position 1–6\n{screen}"))
        .to_owned();
    tui.send(b"\x1b[6~");
    tui.wait_for("the next page", |screen| {
        screen.contains(&format!(" 7–12 of {total} "))
    });
    tui.send(b"\x1b[5~");
    tui.wait_for("the first page again", |screen| {
        screen.contains(&format!(" 1–6 of {total} "))
    });
    finish_financials_review(tui, server);
}

/// The company's evidence pane points to a statement line for fact
/// evidence.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn company_evidence_pane_points_to_a_statement_line() {
    let Some((tui, _answers, _capture, server)) = financials_review_tui().await else {
        return;
    };
    let screen = tui.wait_for("the company", |screen| screen.contains("┌ evidence"));
    let pane = screen
        .lines()
        .filter_map(|line| line.split("││").nth(1))
        .collect::<Vec<_>>()
        .join(" ")
        .replace('│', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        pane.contains(
            "Open a statement line to inspect its fact evidence. Full document bytes remain \
             governance-gated."
        ) && !pane.contains("Fact resources"),
        "{pane}"
    );
    finish_financials_review(tui, server);
}

/// The company's key line keeps F1 help from 77 columns and Ctrl+Q
/// quit from 103, where the longer wording fits.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn company_key_line_keeps_its_shortcuts_where_they_fit() {
    let Some((tui, _answers, _capture, server)) = financials_review_tui().await else {
        return;
    };
    for (columns, shown, hidden) in [
        (76, "f financials · Esc back ", "F1 help"),
        (77, "f financials · Esc back · F1 help ", "Ctrl+Q"),
        (102, "r refresh · Esc back · F1 help ", "Ctrl+Q"),
        (103, "r refresh · Esc back · F1 help · Ctrl+Q quit ", ""),
    ] {
        tui.resize(columns, 24);
        let screen = tui.wait_for(&format!("the company at {columns} columns"), |screen| {
            screen.lines().count() == 24
                && screen.lines().all(|line| line.chars().count() <= columns)
                && key_line(screen).contains("o officers")
        });
        let keys = key_line(&screen);
        assert!(keys.ends_with(shown.trim_end()), "{columns}: {keys}");
        assert!(
            hidden.is_empty() || !keys.contains(hidden),
            "{columns}: {keys}"
        );
    }
    finish_financials_review(tui, server);
}

/// The rows of a line's fields the screen shows, under the line's top
/// border and its previous-response label: `count` rows, each without the
/// block's edges and trailing blanks.
#[cfg(target_os = "linux")]
fn line_field_rows(screen: &str, count: usize) -> Vec<String> {
    let lines = screen.lines().collect::<Vec<_>>();
    let top = lines
        .iter()
        .position(|line| line.starts_with("┌ line · "))
        .unwrap_or_else(|| panic!("no line view\n{screen}"));
    let mut first = top + 1;
    if lines[first].contains("previous response; refresh failed") {
        first += 1;
    }
    lines[first..first + count]
        .iter()
        .map(|line| {
            line.chars()
                .skip(1)
                .collect::<String>()
                .trim_end()
                .trim_end_matches('│')
                .trim_end()
                .to_owned()
        })
        .collect()
}

/// The text of the field labelled `label` among a line's field rows: its
/// first row after the label and every continuation row joined, as wrapped
/// within words, so an amount is joined whole.
#[cfg(target_os = "linux")]
fn line_field(rows: &[String], label: &str) -> String {
    let mut value = String::new();
    let mut inside = false;
    for row in rows {
        let head = row.chars().take(21).collect::<String>();
        let rest = row.chars().skip(21).collect::<String>();
        if !head.trim().is_empty() {
            if inside {
                break;
            }
            inside = head.trim() == label;
        }
        if inside {
            value.push_str(rest.trim_end());
        }
    }
    value
}

/// At 60 × 12 a selected fact taller than the line's body leaves
/// the line's fields a row of their own. Paged one row at a time, they
/// give both exact amounts whole, the end of the filed wording and the
/// compact reference, before and after a refresh that fails with 503.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_line_fields_keep_a_row_beside_a_tall_fact() {
    let Some((tui, answers, _capture, server)) = financials_review_tui().await else {
        return;
    };
    let value = format!("-{}.1234501", "8".repeat(145));
    let comparative = format!("-{}.7654309", "7".repeat(145));
    let statement_path = format!("/v1/financials/{INCOME_STATEMENT_ID}");
    let mut statement = financial_fixture(FINANCIAL_STATEMENT);
    let line = &mut statement["data"]["line_items"][0];
    line["value"] = json!(value);
    line["comparative"]["value"] = json!(comparative);
    line["local_name"] = json!(format!(
        "Filed {}END_WORDING",
        "caption with clauses ".repeat(20)
    ));
    answers.replace(&statement_path, StatusCode::OK, statement);
    tui.resize(60, 12);
    tui.wait_for("the company at 60 × 12", |screen| {
        screen.lines().count() == 12 && screen.contains("┌ canonical company")
    });
    tui.send(b"f");
    tui.wait_for("the list", |screen| screen.contains("┌ financials"));
    tui.send(b"\r");
    tui.wait_for("the statement", |screen| {
        screen.contains("┌ statement · income_statement")
    });
    tui.send(b"\r");
    tui.wait_for("the line", |screen| screen.contains("┌ line · revenue"));
    // Every field row, paged from the first; each page shows one at least.
    let fields = |what: &str| {
        tui.send(b"\x1b[H");
        let mut screen = tui.wait_for(what, |screen| {
            screen.contains("┌ line · revenue")
                && position(screen, " fields ").is_some_and(|(first, _, _)| first == 1)
        });
        let mut rows = Vec::new();
        for _ in 0..200 {
            let (first, last, total) = position(&screen, " fields ").unwrap();
            assert!(first <= last, "{what}: no field row is shown\n{screen}");
            rows.resize(total, None);
            for (index, row) in (first..=last).zip(line_field_rows(&screen, last + 1 - first)) {
                rows[index - 1] = Some(row);
            }
            if last == total {
                break;
            }
            tui.send(b"\x1b[6~");
            screen = tui.wait_for("the next row of fields", |screen| {
                position(screen, " fields ").is_some_and(|(next, _, _)| next > first)
            });
        }
        let rows = rows
            .into_iter()
            .map(|row| row.unwrap_or_else(|| panic!("{what}: a field row was never shown")))
            .collect::<Vec<_>>();
        assert_eq!(line_field(&rows, "value"), value, "{what}\n{rows:#?}");
        assert_eq!(
            line_field(&rows, "comparative"),
            comparative,
            "{what}\n{rows:#?}"
        );
        assert!(
            line_field(&rows, "local name").ends_with("END_WORDING"),
            "{what}\n{rows:#?}"
        );
        assert_eq!(line_field(&rows, "currency"), "EUR", "{what}\n{rows:#?}");
        assert_eq!(
            line_field(&rows, "evidence"),
            "h3yqt28atbpw02rw",
            "{what}\n{rows:#?}"
        );
        assert_eq!(line_field(&rows, "image"), "available", "{what}\n{rows:#?}");
        assert!(rows.last().is_some_and(|row| row.starts_with("image ")));
    };
    fields("the fields at 60 × 12");
    answers.replace(
        &statement_path,
        StatusCode::SERVICE_UNAVAILABLE,
        financial_refusal(StatusCode::SERVICE_UNAVAILABLE, "service_unavailable"),
    );
    tui.send(b"r");
    tui.wait_for("the failed refresh", |screen| {
        status_line(screen).contains(" failed: Refused")
            && screen.contains("│previous response; refresh failed")
            && screen.contains("┌ line · revenue")
    });
    fields("the previous response's fields at 60 × 12");
    finish_financials_review(tui, server);
}

/// After a refresh that fails with 503, the statement details
/// (Tab on the list) and an absent key's details (Enter on the statement)
/// carry the previous-response label in their top border on their first
/// and last page; a served refresh clears it, and the error details keep
/// their own title.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_stale_details_are_labelled_as_the_previous_response() {
    let Some((tui, answers, _capture, server)) = financials_review_tui().await else {
        return;
    };
    const LABEL: &str = "previous response; refresh failed";
    let unavailable = financial_refusal(StatusCode::SERVICE_UNAVAILABLE, "service_unavailable");
    let list_path = format!("/v1/companies/{COMPANY_ID}/financials");
    let balance_path = format!("/v1/financials/{BALANCE_SHEET_ID}");
    let border = |screen: &str, title: &str| {
        screen
            .lines()
            .find(|line| line.contains(&format!("┌ {title}")))
            .unwrap_or_else(|| panic!("no overlay {title}\n{screen}"))
            .to_owned()
    };
    // The overlay titled `title` scrolled to its last and its first page:
    // the label in its top border on both when `labelled`.
    let extremes = |title: &str, labelled: bool| {
        for (what, key, at_end) in [
            ("the last page", b"\x1b[F", true),
            ("the first page", b"\x1b[H", false),
        ] {
            tui.send(key);
            let screen = tui.wait_for(what, |screen| {
                screen.contains(&format!("┌ {title}"))
                    && position(screen, "Esc close").is_some_and(|(first, last, total)| {
                        if at_end {
                            last == total
                        } else {
                            first == 1
                        }
                    })
            });
            assert_eq!(
                border(&screen, title).contains(LABEL),
                labelled,
                "{title}, {what}\n{screen}"
            );
        }
    };
    tui.resize(60, 12);
    tui.wait_for("the company at 60 × 12", |screen| {
        screen.lines().count() == 12 && screen.contains("┌ canonical company")
    });
    tui.send(b"f");
    tui.wait_for("the list", |screen| screen.contains("┌ financials"));
    answers.replace(
        &list_path,
        StatusCode::SERVICE_UNAVAILABLE,
        unavailable.clone(),
    );
    tui.send(b"r");
    tui.wait_for("the failed list refresh", |screen| {
        status_line(screen).contains(" failed: Refused") && screen.contains(&format!("│{LABEL}"))
    });
    tui.send(b"\t");
    extremes("statement details", true);
    tui.send(b"\x1b");
    tui.wait_for("the list again", |screen| {
        !screen.contains("┌ statement details")
    });
    tui.send(b"\x1bOQ");
    let screen = tui.wait_for("the error details", |screen| {
        screen.contains("┌ error details")
    });
    assert!(
        !border(&screen, "error details").contains(LABEL),
        "{screen}"
    );
    tui.send(b"\x1b");
    tui.wait_for("the list again", |screen| {
        !screen.contains("┌ error details")
    });
    answers.restore(&list_path);
    tui.send(b"r");
    tui.wait_for("the served list refresh", |screen| {
        status_line(screen).contains("4 statements") && !screen.contains(LABEL)
    });
    tui.send(b"\t");
    extremes("statement details", false);
    tui.send(b"\x1b");
    tui.wait_for("the list again", |screen| {
        !screen.contains("┌ statement details")
    });

    let mut statement = financial_fixture(FINANCIAL_STATEMENT_ABSENT_LINE);
    statement["data"]["absent_line_items"][0]["name"] = json!(format!(
        "{}END_NAME",
        "Cash and cash equivalents ".repeat(12)
    ));
    answers.replace(&balance_path, StatusCode::OK, statement);
    tui.send(b"\x1b[B\r");
    tui.wait_for("Example D", |screen| {
        screen.contains("┌ statement · balance_sheet")
    });
    answers.replace(&balance_path, StatusCode::SERVICE_UNAVAILABLE, unavailable);
    tui.send(b"r");
    tui.wait_for("the failed statement refresh", |screen| {
        status_line(screen).contains(" failed: Refused") && screen.contains(&format!("│{LABEL}"))
    });
    tui.send(b"\x1b[F");
    tui.wait_for("the absent key", |screen| {
        screen.contains("│› cash_and_cash_equivalents")
    });
    tui.send(b"\r");
    extremes("absent key", true);
    let screen = tui.wait_for("the end of the name", |screen| {
        screen.contains("┌ absent key")
    });
    assert!(overlay_text(&screen, "absent key").contains("absent key cash_and_cash_equivalents"));
    finish_financials_review(tui, server);
}

/// After a refresh of the statement fails, a line opened from
/// the statement still shown carries that statement's request ID; the
/// failed response's ID stays in the error details, and Esc shows the
/// statement's ID again.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financials_local_line_shows_its_statements_request_id() {
    let Some((tui, answers, _capture, server)) = financials_review_tui().await else {
        return;
    };
    tui.send(b"f");
    tui.wait_for("the list", |screen| screen.contains("┌ financials"));
    tui.send(b"\r");
    tui.wait_for("Example C", |screen| {
        screen.contains("┌ statement · income_statement")
            && status_line(screen).contains("request req_statement_1")
    });
    answers.replace(
        &format!("/v1/financials/{INCOME_STATEMENT_ID}"),
        StatusCode::SERVICE_UNAVAILABLE,
        financial_refusal(StatusCode::SERVICE_UNAVAILABLE, "service_unavailable"),
    );
    tui.send(b"r");
    tui.wait_for("the failed refresh", |screen| {
        let status = status_line(screen);
        status.contains(" failed: Refused") && status.contains(&format!("request {REQUEST_ID}"))
    });
    tui.send(b"\r");
    let screen = tui.wait_for("the line", |screen| {
        screen.contains("┌ line · revenue")
            && status_line(screen).contains("reported line · 2 facts")
    });
    let status = status_line(&screen);
    assert!(
        status.contains("request req_statement_1") && !status.contains(REQUEST_ID),
        "{screen}"
    );
    tui.send(b"\x1bOQ");
    let screen = tui.wait_for("the error details", |screen| {
        screen.contains("┌ error details")
    });
    assert!(
        overlay_text(&screen, "error details").contains(&format!("request {REQUEST_ID}")),
        "{screen}"
    );
    tui.send(b"\x1b");
    tui.wait_for("the line again", |screen| {
        !screen.contains("┌ error details")
            && screen.contains("┌ line · revenue")
            && status_line(screen).contains("request req_statement_1")
    });
    tui.send(b"\x1b");
    tui.wait_for("the statement again", |screen| {
        screen.contains("┌ statement · income_statement")
            && status_line(screen).contains("request req_statement_1")
    });
    finish_financials_review(tui, server);
}

/// F1 lists the financials view's keys on its four screens, and
/// F2 alone on the company while a failed financial load can be shown;
/// search, the company and authentication list the controls they listed
/// before the view.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financial_keys_are_listed_in_help_on_the_financial_screens_only() {
    let Some((tui, answers, _capture, server)) = financials_review_tui().await else {
        return;
    };
    const ORDINARY: &str = "Coragrid terminal controls Query \
        Tab modes · Enter submit · ←/→ move · Ctrl+W word \
        Home/End · Backspace/Delete · Ctrl+U clear · ↓ results Results and views \
        ↑/↓ or j/k select · PgUp/PgDn · Enter open · / query \
        g/G first/last · o officers · i identifiers · h ownership · r refresh \
        f financials · a auth · Esc back Global \
        F1 help · Ctrl+C cancel/exit · Ctrl+Q quit · Ctrl+Z suspend (Unix) \
        Headless parity includes cgd documents get <doc_id> --metadata";
    let with = |keys: &str| ORDINARY.replace("Esc back Global", &format!("Esc back {keys} Global"));
    let financial = with("Tab statement details · PgUp/PgDn line fields · F2 error details");
    let help = |what: &str, expected: &str| {
        tui.send(b"\x1bOP");
        let screen = tui.wait_for(what, |screen| screen.contains("┌ help"));
        assert_eq!(overlay_text(&screen, "help"), expected, "{what}\n{screen}");
        tui.send(b"\x1b");
        tui.wait_for("help closed", |screen| !screen.contains("┌ help"));
    };
    help("help on the company", ORDINARY);
    tui.send(b"a");
    tui.wait_for("authentication", |screen| {
        screen.contains("┌ authentication")
    });
    help("help on authentication", ORDINARY);
    tui.send(b"\x1b");
    tui.wait_for("search", |screen| screen.contains("companies · 2"));
    help("help on search", ORDINARY);
    tui.send(b"\r");
    tui.wait_for("the company", |screen| {
        screen.contains("┌ canonical company")
    });
    tui.send(b"f");
    tui.wait_for("the list", |screen| screen.contains("┌ financials"));
    help("help on the list", &financial);
    tui.send(b"\r");
    tui.wait_for("Example C", |screen| {
        screen.contains("┌ statement · income_statement")
    });
    help("help on the statement", &financial);
    tui.send(b"\x1b[B\r");
    tui.wait_for("the line", |screen| {
        screen.contains("┌ line · operating_profit")
    });
    help("help on the line", &financial);
    tui.send(b"\r");
    tui.wait_for("Example E", |screen| {
        screen.contains("┌ evidence · own period")
    });
    help("help on the evidence", &financial);
    tui.send(b"\x1b");
    tui.wait_for("the line", |screen| {
        screen.contains("┌ line · operating_profit")
    });
    tui.send(b"\x1b");
    tui.wait_for("the statement", |screen| {
        screen.contains("┌ statement · income_statement")
    });
    tui.send(b"\x1b");
    tui.wait_for("the list", |screen| {
        screen.contains("┌ financials · Example Robotics Oy")
    });
    answers.replace(
        &format!("/v1/companies/{COMPANY_ID}/financials"),
        StatusCode::NOT_FOUND,
        financial_refusal(StatusCode::NOT_FOUND, "not_found"),
    );
    tui.send(b"r");
    on_company_refused(&tui, "the refused list refresh");
    help(
        "help on the company with a failed load",
        &with("F2 error details"),
    );
    finish_financials_review(tui, server);
}

/// From each details overlay, scrolled from its first line, F1
/// and `?` open help, and closing help shows the overlay again at the same
/// line. Only the key that opened an overlay, Esc and `q` close it; the
/// other openers do nothing there, and Ctrl+Q quits from it.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financial_details_keep_help_and_close_only_on_their_keys() {
    let Some((tui, answers, _capture, server)) = financials_review_tui().await else {
        return;
    };
    let balance_path = format!("/v1/financials/{BALANCE_SHEET_ID}");
    // The overlay titled `title`, help closed, with its first line `first`.
    let at = |what: &str, title: &str, first: usize| {
        tui.wait_for(what, |screen| {
            screen.contains(&format!("┌ {title}"))
                && !screen.contains("┌ help")
                && position(screen, "Esc close").is_some_and(|(shown, _, _)| shown == first)
        });
    };
    // Scrolled by a line: help and back with F1 and Esc, then with `?`;
    // each other opener, then a line down, which the overlay takes.
    let check = |title: &str, inert: [&[u8]; 2], opener: &[u8], reopen: &[u8]| {
        tui.send(b"\x1b[B");
        at("the overlay scrolled", title, 2);
        for (open, close) in [(&b"\x1bOP"[..], &b"\x1b"[..]), (b"?", b"?")] {
            tui.send(open);
            tui.wait_for("help over the overlay", |screen| {
                screen.contains("┌ help") && !screen.contains(&format!("┌ {title}"))
            });
            tui.send(close);
            at("the overlay again at the same line", title, 2);
        }
        for (index, key) in inert.into_iter().enumerate() {
            tui.send(key);
            tui.send(b"\x1b[B");
            at("the overlay, the other opener ignored", title, 3 + index);
        }
        for close in [opener, b"q", b"\x1b"] {
            tui.send(close);
            tui.wait_for("the overlay closed", |screen| {
                !screen.contains(&format!("┌ {title}"))
            });
            tui.send(reopen);
            at("the overlay reopened", title, 1);
        }
    };
    tui.resize(60, 12);
    tui.wait_for("the company at 60 × 12", |screen| {
        screen.lines().count() == 12 && screen.contains("┌ canonical company")
    });
    tui.send(b"f");
    tui.wait_for("the list", |screen| screen.contains("┌ financials"));
    tui.send(b"\t");
    at("the statement details", "statement details", 1);
    check("statement details", [b"\r", b"\x1bOQ"], b"\t", b"\t");
    tui.send(b"\x1b");
    tui.wait_for("the list again", |screen| {
        !screen.contains("┌ statement details") && screen.contains("│› income_statement")
    });

    let mut statement = financial_fixture(FINANCIAL_STATEMENT_ABSENT_LINE);
    statement["data"]["absent_line_items"][0]["name"] = json!(format!(
        "{}END_NAME",
        "Cash and cash equivalents ".repeat(12)
    ));
    answers.replace(&balance_path, StatusCode::OK, statement);
    tui.send(b"\x1b[B\r");
    tui.wait_for("Example D", |screen| {
        screen.contains("┌ statement · balance_sheet")
    });
    tui.send(b"\x1b[F");
    tui.wait_for("the absent key", |screen| {
        screen.contains("│› cash_and_cash_equivalents")
    });
    tui.send(b"\r");
    at("the absent key's details", "absent key", 1);
    check("absent key", [b"\t", b"\x1bOQ"], b"\r", b"\r");
    tui.send(b"\x1b");
    tui.wait_for("the statement again", |screen| {
        !screen.contains("┌ absent key") && screen.contains("│› cash_and_cash_equivalents")
    });

    answers.replace(
        &balance_path,
        StatusCode::SERVICE_UNAVAILABLE,
        problem(
            StatusCode::SERVICE_UNAVAILABLE,
            "service_unavailable",
            "Unavailable",
            &format!(
                "{}END_DETAIL",
                "The statement store is being rebuilt; try again later. ".repeat(4)
            ),
        ),
    );
    tui.send(b"r");
    tui.wait_for("the failed refresh", |screen| {
        status_line(screen).contains(" failed: Unavailable")
    });
    tui.send(b"\x1bOQ");
    at("the error details", "error details", 1);
    check("error details", [b"\t", b"\r"], b"\x1bOQ", b"\x1bOQ");
    finish_financials_review(tui, server);
}

/// The compiled `cgd tui` in a util-linux `script` PTY sized 120 × 32, with
/// a reader thread applying what it writes to a [`PtyScreen`].
#[cfg(target_os = "linux")]
struct PtyTui {
    child: std::process::Child,
    stdin: Arc<Mutex<std::process::ChildStdin>>,
    screen: Arc<Mutex<PtyScreen>>,
    reader: Option<std::thread::JoinHandle<()>>,
    config_root: PathBuf,
}

/// A failed assertion would otherwise leave `script` running, and cgd with
/// it: killing `script` hangs up the PTY, which ends cgd. After `finish`
/// has reaped `script`, only the configuration directory is left to remove.
#[cfg(target_os = "linux")]
impl Drop for PtyTui {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.config_root);
    }
}

#[cfg(target_os = "linux")]
impl PtyTui {
    fn spawn(base_url: &str) -> Self {
        Self::spawn_with_env(base_url, &[])
    }

    fn spawn_with_env(base_url: &str, environment: &[(&str, &str)]) -> Self {
        use std::io::{Read as _, Write as _};
        use std::process::Stdio;

        let (cgd, config_root) = configured_cgd_command(
            base_url,
            ["tui", "--no-mouse", "--theme", "mono"],
            environment,
        );
        std::fs::create_dir_all(&config_root).unwrap();
        let quote =
            |word: &std::ffi::OsStr| format!("'{}'", word.to_string_lossy().replace('\'', "'\\''"));
        let cgd_line = std::iter::once(cgd.get_program())
            .chain(cgd.get_args())
            .map(quote)
            .collect::<Vec<_>>()
            .join(" ");
        // The shell outlives cgd to record the terminal modes it left behind.
        let command_line = format!(
            "tty > {tty}; stty cols 120 rows 32; {cgd_line}; status=$?; stty -a > {stty}; exit $status",
            tty = quote(config_root.join("tty").as_os_str()),
            stty = quote(config_root.join("stty").as_os_str()),
        );
        let mut script = Command::new("script");
        script
            .args(["-qefc", &command_line, "/dev/null"])
            .env("TERM", "xterm-256color")
            .env_remove("CI")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (key, value) in cgd.get_envs() {
            match value {
                Some(value) => script.env(key, value),
                None => script.env_remove(key),
            };
        }
        let mut child = script.spawn().unwrap();
        let stdin = Arc::new(Mutex::new(child.stdin.take().unwrap()));
        let screen = Arc::new(Mutex::new(PtyScreen::new(120, 32)));
        let mut stdout = child.stdout.take().unwrap();
        let reader = {
            let stdin = stdin.clone();
            let screen = screen.clone();
            std::thread::spawn(move || {
                let mut buffer = [0; 8192];
                while let Ok(read @ 1..) = stdout.read(&mut buffer) {
                    let replies = screen.lock().unwrap().feed(&buffer[..read]);
                    if !replies.is_empty() {
                        let _ = stdin.lock().unwrap().write_all(&replies);
                    }
                }
            })
        };
        Self {
            child,
            stdin,
            screen,
            reader: Some(reader),
            config_root,
        }
    }

    fn send(&self, keys: &[u8]) {
        use std::io::Write as _;
        let mut stdin = self.stdin.lock().unwrap();
        stdin.write_all(keys).unwrap();
        stdin.flush().unwrap();
    }

    /// The last complete frame once `shown` holds of it, within ten seconds.
    /// On a busy host the reader sees the top of a frame long before its last
    /// row, so a frame counts once cgd has ended it (ratatui hides or shows
    /// the cursor last). After `resize`, bytes of a frame cgd wrote for the
    /// old size can still arrive and end with that marker; in the journey
    /// nothing changes between a wait and the next resize, so such a frame
    /// draws no cells.
    fn wait_for(&self, what: &str, shown: impl Fn(&str) -> bool) -> String {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            let screen = self.screen.lock().unwrap().frame.clone();
            if shown(&screen) {
                return screen;
            }
            if std::time::Instant::now() >= deadline {
                panic!("{what} was not shown:\n{screen}");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Resizes the PTY in one `TIOCSWINSZ`, as a terminal window does, so
    /// cgd gets one SIGWINCH. `stty cols C rows R` sets the two sizes in two
    /// calls: cgd could draw a frame at the size between them, and the second
    /// signal could reach cgd together with the next key, which crossterm
    /// 0.29 then leaves unread until more input arrives. One signal can still
    /// do that when cgd has not read it yet; the harness cannot see that.
    fn resize(&self, columns: usize, rows: usize) {
        use std::os::fd::AsRawFd as _;
        use std::os::unix::fs::OpenOptionsExt as _;

        let tty = std::fs::read_to_string(self.config_root.join("tty")).unwrap();
        let tty = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(nix::libc::O_NOCTTY)
            .open(tty.trim())
            .unwrap();
        self.screen.lock().unwrap().resize(columns, rows);
        let size = nix::libc::winsize {
            ws_row: rows.try_into().unwrap(),
            ws_col: columns.try_into().unwrap(),
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // SAFETY: `tty` is open for the call and TIOCSWINSZ only reads `size`.
        let resized = unsafe { nix::libc::ioctl(tty.as_raw_fd(), nix::libc::TIOCSWINSZ, &size) };
        assert_eq!(resized, 0, "{}", std::io::Error::last_os_error());
    }

    /// Waits for cgd to exit; its status, every byte it wrote and the
    /// terminal modes it left.
    fn finish(mut self) -> (Option<i32>, Vec<u8>, String) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            if std::time::Instant::now() >= deadline {
                let _ = self.child.kill();
                panic!(
                    "cgd TUI did not exit:\n{}",
                    self.screen.lock().unwrap().text()
                );
            }
            std::thread::sleep(Duration::from_millis(25));
        };
        if let Some(reader) = self.reader.take() {
            reader.join().unwrap();
        }
        let stty = std::fs::read_to_string(self.config_root.join("stty")).unwrap_or_default();
        let transcript = std::mem::take(&mut self.screen.lock().unwrap().transcript);
        (status.code(), transcript, stty)
    }
}

/// Enough of a VT100 screen for ratatui's crossterm backend: printable
/// text, cursor movement and erasure; SGR and modes are ignored, OSC and DCS
/// strings skipped, and the cursor-position query answered as a terminal
/// answers it.
#[cfg(target_os = "linux")]
struct PtyScreen {
    columns: usize,
    rows: usize,
    cells: Vec<Vec<char>>,
    row: usize,
    column: usize,
    pending: Vec<u8>,
    transcript: Vec<u8>,
    /// The text at the end of the last complete frame. cgd's frame reaches
    /// the PTY in several writes (its stdout flushes every 1 KiB), and
    /// ratatui ends every frame by hiding or showing the cursor.
    frame: String,
}

#[cfg(target_os = "linux")]
impl PtyScreen {
    fn new(columns: usize, rows: usize) -> Self {
        Self {
            columns,
            rows,
            cells: vec![vec![' '; columns]; rows],
            row: 0,
            column: 0,
            pending: Vec::new(),
            transcript: Vec::new(),
            frame: String::new(),
        }
    }

    fn resize(&mut self, columns: usize, rows: usize) {
        *self = Self {
            pending: std::mem::take(&mut self.pending),
            transcript: std::mem::take(&mut self.transcript),
            ..Self::new(columns, rows)
        };
    }

    fn text(&self) -> String {
        self.cells
            .iter()
            .map(|row| row.iter().collect::<String>().trim_end().to_owned())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Applies `bytes` and returns the terminal's answers.
    fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.transcript.extend_from_slice(bytes);
        self.pending.extend_from_slice(bytes);
        let data = std::mem::take(&mut self.pending);
        let mut replies = Vec::new();
        let mut index = 0;
        while index < data.len() {
            let rest = &data[index..];
            let consumed = match rest[0] {
                0x1b => match escape_length(rest) {
                    Some(length) => {
                        self.escape(&rest[..length], &mut replies);
                        length
                    }
                    None => break,
                },
                b'\r' => {
                    self.column = 0;
                    1
                }
                b'\n' => {
                    self.row = (self.row + 1).min(self.rows - 1);
                    1
                }
                byte if byte < 0x20 || byte == 0x7f => 1,
                byte => {
                    let length = match byte {
                        0xf0.. => 4,
                        0xe0.. => 3,
                        0xc0.. => 2,
                        _ => 1,
                    };
                    if rest.len() < length {
                        break;
                    }
                    let character = std::str::from_utf8(&rest[..length])
                        .ok()
                        .and_then(|text| text.chars().next())
                        .unwrap_or('\u{fffd}');
                    if self.row < self.rows && self.column < self.columns {
                        self.cells[self.row][self.column] = character;
                    }
                    self.column += 1;
                    length
                }
            };
            index += consumed;
        }
        self.pending = data[index..].to_vec();
        replies
    }

    fn escape(&mut self, sequence: &[u8], replies: &mut Vec<u8>) {
        if sequence.get(1) != Some(&b'[') {
            return;
        }
        let parameters = String::from_utf8_lossy(&sequence[2..sequence.len() - 1]).into_owned();
        let numbers = parameters
            .trim_start_matches('?')
            .split(';')
            .map(|number| number.parse::<usize>().unwrap_or(0))
            .collect::<Vec<_>>();
        let at = |index: usize| numbers.get(index).copied().filter(|n| *n > 0).unwrap_or(1);
        let blank_from = |cells: &mut Vec<Vec<char>>, row: usize, column: usize| {
            if let Some(line) = cells.get_mut(row) {
                line.iter_mut().skip(column).for_each(|cell| *cell = ' ');
            }
        };
        match sequence[sequence.len() - 1] {
            b'H' | b'f' => {
                self.row = (at(0) - 1).min(self.rows - 1);
                self.column = at(1) - 1;
            }
            b'J' if numbers[0] >= 2 => self.cells = vec![vec![' '; self.columns]; self.rows],
            b'J' => {
                blank_from(&mut self.cells, self.row, self.column);
                for row in self.row + 1..self.rows {
                    blank_from(&mut self.cells, row, 0);
                }
            }
            b'K' if numbers[0] == 2 => blank_from(&mut self.cells, self.row, 0),
            b'K' => blank_from(&mut self.cells, self.row, self.column),
            b'A' => self.row = self.row.saturating_sub(at(0)),
            b'B' => self.row = (self.row + at(0)).min(self.rows - 1),
            b'C' => self.column += at(0),
            b'D' => self.column = self.column.saturating_sub(at(0)),
            b'G' => self.column = at(0) - 1,
            b'h' | b'l' if parameters == "?25" => self.frame = self.text(),
            b'n' if parameters == "6" => replies.extend_from_slice(
                format!("\x1b[{};{}R", self.row + 1, self.column + 1).as_bytes(),
            ),
            _ => {}
        }
    }
}

/// The length of the escape sequence `bytes` starts with, or `None` while it
/// is incomplete.
#[cfg(target_os = "linux")]
fn escape_length(bytes: &[u8]) -> Option<usize> {
    match bytes.get(1)? {
        b'[' => bytes
            .iter()
            .skip(2)
            .position(|byte| (0x40..=0x7e).contains(byte))
            .map(|position| position + 3),
        b']' | b'P' => (2..bytes.len()).find_map(|index| match bytes[index] {
            0x07 => Some(index + 1),
            0x1b if bytes.get(index + 1) == Some(&b'\\') => Some(index + 2),
            _ => None,
        }),
        b'(' | b')' => (bytes.len() >= 3).then_some(3),
        _ => Some(2),
    }
}

#[cfg(target_os = "linux")]
fn assert_alternate_screen_restored(output: &[u8]) {
    let enter = output
        .windows(b"\x1b[?1049h".len())
        .position(|window| window == b"\x1b[?1049h")
        .expect("TUI did not enter the alternate screen");
    let leave = output
        .windows(b"\x1b[?1049l".len())
        .rposition(|window| window == b"\x1b[?1049l")
        .expect("TUI did not leave the alternate screen");
    assert!(leave > enter, "alternate-screen exit preceded entry");
}

#[cfg(target_os = "linux")]
fn assert_alternate_screen_cycle(output: &[u8]) {
    let enter = b"\x1b[?1049h";
    let leave = b"\x1b[?1049l";
    let positions = |needle: &[u8]| {
        output
            .windows(needle.len())
            .enumerate()
            .filter_map(|(index, window)| (window == needle).then_some(index))
            .collect::<Vec<_>>()
    };
    let enters = positions(enter);
    let leaves = positions(leave);
    assert!(
        enters.len() >= 2,
        "TUI did not reenter the alternate screen"
    );
    assert!(
        leaves.len() >= 2,
        "TUI did not leave the alternate screen twice"
    );
    assert!(
        enters[0] < leaves[0] && leaves[0] < enters[1] && enters[1] < *leaves.last().unwrap(),
        "alternate-screen suspend/resume sequence is out of order"
    );
}

async fn spawn(router: Router) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    (format!("http://{address}/"), handle)
}

fn run_cgd<const N: usize>(base_url: &str, arguments: [&str; N]) -> Output {
    run_cgd_with_env(base_url, arguments, &[])
}

fn run_cgd_with_env<const N: usize>(
    base_url: &str,
    arguments: [&str; N],
    environment: &[(&str, &str)],
) -> Output {
    let (mut command, config_root) = configured_cgd_command(base_url, arguments, environment);
    let output = command.output().unwrap();
    let _ = std::fs::remove_dir_all(config_root);
    output
}

/// `run_cgd` on a pseudo-terminal: util-linux `script` copies what reaches
/// the terminal, stdout and stderr alike, to its own stdout.
#[cfg(target_os = "linux")]
fn run_cgd_in_pty<const N: usize>(base_url: &str, arguments: [&str; N]) -> Output {
    let (cgd, config_root) = configured_cgd_command(base_url, arguments, &[]);
    let command_line = std::iter::once(cgd.get_program())
        .chain(cgd.get_args())
        .map(|word| format!("'{}'", word.to_string_lossy().replace('\'', "'\\''")))
        .collect::<Vec<_>>()
        .join(" ");
    let mut script = Command::new("script");
    script.args(["-qefc", &command_line, "/dev/null"]);
    for (key, value) in cgd.get_envs() {
        match value {
            Some(value) => script.env(key, value),
            None => script.env_remove(key),
        };
    }
    let output = script.output().unwrap();
    let _ = std::fs::remove_dir_all(config_root);
    output
}

fn configured_cgd_command<const N: usize>(
    base_url: &str,
    arguments: [&str; N],
    environment: &[(&str, &str)],
) -> (Command, PathBuf) {
    let config_root = isolated_config_root();
    let mut command = Command::new(env!("CARGO_BIN_EXE_cgd"));
    command
        .args(arguments)
        .env("CORAGRID_API_BASE_URL", base_url)
        .env("CORAGRID_API_KEY", API_KEY)
        .env_remove("CORAGRID_ACCESS_TOKEN")
        .env_remove("CORAGRID_PROFILE")
        .env_remove("CORAGRID_WORKSPACE")
        .env_remove("CGD_OUTPUT")
        .env_remove("CGD_TIMEOUT")
        .env("XDG_CONFIG_HOME", &config_root)
        .env("APPDATA", &config_root)
        .env("HOME", &config_root);
    for key in [
        "HTTP_PROXY",
        "http_proxy",
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
        "NO_PROXY",
        "no_proxy",
    ] {
        command.env_remove(key);
    }
    command.envs(environment.iter().copied());
    (command, config_root)
}

/// A fresh empty configuration root, created by this call: a name that
/// already exists, as one an earlier process with the same PID left, is
/// skipped for the next, so a test's recursive cleanup removes only what it
/// reserved.
fn isolated_config_root() -> PathBuf {
    loop {
        let sequence = TEST_DIRECTORY_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("cgd-contract-{}-{sequence}", std::process::id()));
        match std::fs::create_dir(&root) {
            Ok(()) => return root,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => panic!("cannot create {}: {error}", root.display()),
        }
    }
}

#[cfg(target_os = "macos")]
fn isolated_config_file(config_root: &std::path::Path) -> PathBuf {
    config_root
        .join("Library")
        .join("Application Support")
        .join("com.Coragrid.cgd")
        .join("config.toml")
}

#[cfg(target_os = "windows")]
fn isolated_config_file(config_root: &std::path::Path) -> PathBuf {
    config_root
        .join("Coragrid")
        .join("cgd")
        .join("config")
        .join("config.toml")
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn isolated_config_file(config_root: &std::path::Path) -> PathBuf {
    config_root.join("cgd").join("config.toml")
}

fn header(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn notices(output: &Output) -> Vec<String> {
    stderr(output)
        .lines()
        .filter(|line| line.starts_with("notice: "))
        .map(str::to_owned)
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn positional_problem_uses_the_http_fallback() {
    let body = json!([
        "about:blank",
        "Synthetic",
        404,
        "positional detail",
        "/v1/facts/test",
        "req_014d2pf2dbsqqg28t5cy4tqkff",
        "not_found",
        false
    ]);
    let (url, _, server) = spawn_fixture(FACT_ROUTE, StatusCode::NOT_FOUND, body).await;
    let output = run_fact(&url, "json", UNKNOWN_FAMILY_FACT_ID);
    server.abort();
    assert_eq!(output.status.code(), Some(5));
    assert!(output.stdout.is_empty());
    assert!(
        stderr(&output).contains("Coragrid resource was not found"),
        "{}",
        stderr(&output)
    );
    assert!(!stderr(&output).contains("positional detail"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financial_wording_source_obeys_conditional_constants() {
    let mut line = financial_fixture(FINANCIAL_STATEMENT);
    line["data"]["line_items"][0]["local_name_source"] = json!("taxonomy");
    line["data"]["line_items"][0]["local_name_language"] = json!("fi");
    let mut conflict = financial_fixture(FINANCIAL_STATEMENT);
    let row = &mut conflict["data"]["line_items"][0];
    for key in [
        "value",
        "accuracy",
        "fact_id",
        "evidence",
        "comparative",
        "local_name_language",
    ] {
        row.as_object_mut().unwrap().remove(key);
    }
    row["state"] = json!("conflicting");
    row["local_name_source"] = json!("taxonomy");
    let cases = vec![
        SweepCase::refused(
            "language with a taxonomy label",
            STATEMENT_READ,
            line,
            "local_name_source",
        ),
        SweepCase::refused(
            "conflicting line with a taxonomy label",
            STATEMENT_READ,
            conflict,
            "local_name_source",
        ),
    ];
    let failures = sweep_failures(cases, "financials").await;
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financial_fact_requires_ordered_evidence_roles() {
    let mut body = financial_fixture(FINANCIAL_FACT);
    let mut second = body["data"]["assertion"]["evidence"][0].clone();
    second["id"] = json!("0000000000000001");
    body["data"]["assertion"]["evidence"]
        .as_array_mut()
        .unwrap()
        .push(second);
    let first = with_member(
        financial_fixture(FINANCIAL_FACT),
        "/data/assertion/evidence/0/role",
        json!("corroborating"),
    );
    let ordered = with_member(
        body.clone(),
        "/data/assertion/evidence/1/role",
        json!("corroborating"),
    );
    let cases = vec![
        SweepCase::refused(
            "sole corroborating entry",
            FACT_READ,
            first,
            "evidence[0].role",
        ),
        SweepCase::refused("two primary entries", FACT_READ, body, "evidence[1].role"),
        SweepCase::readable("ordered evidence", FACT_READ, ordered),
    ];
    let failures = sweep_failures(cases, "facts").await;
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financial_fact_rejects_timeless_and_checks_new_period_dates() {
    let cases = [
        (json!({"kind":"timeless"}), "valid_time.kind"),
        (
            json!({"kind":"future_period","from":"yesterday"}),
            "valid_time.from",
        ),
    ]
    .into_iter()
    .map(|(time, member)| {
        SweepCase::refused(
            "invalid financial period",
            FACT_READ,
            with_member(
                financial_fixture(FINANCIAL_FACT),
                "/data/assertion/valid_time",
                time,
            ),
            member,
        )
    })
    .collect();
    let failures = sweep_failures(cases, "facts").await;
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financial_pdf_wording_requires_the_filing() {
    let mut body = financial_fixture(FINANCIAL_FACT);
    let entry = &mut body["data"]["assertion"]["evidence"][0];
    entry.as_object_mut().unwrap().remove("local_name_language");
    entry["local_name_source"] = json!("taxonomy");
    let failures = sweep_failures(
        vec![SweepCase::refused(
            "PDF caption from a taxonomy",
            FACT_READ,
            body,
            "local_name_source",
        )],
        "facts",
    )
    .await;
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn financial_timestamp_places_the_leap_second_in_utc() {
    let stamp = |value: &str| {
        with_member(
            financial_fixture(FINANCIAL_FACT),
            "/data/assertion/asserted_at",
            json!(value),
        )
    };
    let cases = vec![
        SweepCase::refused(
            "at noon",
            FACT_READ,
            stamp("2016-12-31T12:35:60Z"),
            "asserted_at",
        ),
        SweepCase::refused(
            "midmonth",
            FACT_READ,
            stamp("2016-12-20T23:59:60Z"),
            "asserted_at",
        ),
        SweepCase::readable("UTC month end", FACT_READ, stamp("2016-12-31T23:59:60Z")),
        SweepCase::readable(
            "next local day",
            FACT_READ,
            stamp("2017-01-01T05:29:60+05:30"),
        ),
        SweepCase::readable(
            "western offset",
            FACT_READ,
            stamp("2016-12-31T18:59:60-05:00"),
        ),
    ];
    let failures = sweep_failures(cases, "facts").await;
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refused_company_refresh_discards_the_company_and_its_financial_views() {
    let Some((tui, answers, capture, server)) = financials_review_tui().await else {
        return;
    };
    tui.send(b"f");
    tui.wait_for("financial rows", |s| {
        s.contains("┌ financials") && s.contains(INCOME_STATEMENT_ID)
    });
    tui.send(b"\x1b");
    tui.wait_for("company", |s| s.contains("┌ canonical company"));
    let path = format!("/v1/companies/{COMPANY_ID}");
    answers.replace(
        &path,
        StatusCode::NOT_FOUND,
        financial_refusal(StatusCode::NOT_FOUND, "not_found"),
    );
    tui.send(b"r");
    tui.wait_for("refused company removed", |s| {
        s.contains("failed:")
            && !s.contains("Example Robotics Oy")
            && !s.contains("┌ canonical company")
    });
    let lists = FinancialAnswers::requests(&capture, &format!("{path}/financials"));
    tui.send(b"if");
    tui.wait_for("keys go into the discovery query", |s| {
        s.contains("Roboticsif")
    });
    assert_eq!(
        FinancialAnswers::requests(&capture, &format!("{path}/financials")),
        lists
    );
    finish_financials_review(tui, server);
}

/// A refused read of the company itself, here `r` on the
/// company answered `status`: what the view had of it is gone. Its detail
/// and its cached statement list are not shown, its row leaves the search
/// results, and the keys that open its officers, ownership, identifiers and
/// financial screens go into the search query instead, reading nothing; the
/// generic refusal is on the status line. Searching again, a served read
/// shows the company again.
#[cfg(target_os = "linux")]
async fn assert_refused_company_read_drops_its_screens(status: StatusCode, code: &str) {
    let Some((tui, answers, capture, server)) = financials_review_tui().await else {
        return;
    };
    let path = format!("/v1/companies/{COMPANY_ID}");
    let lists = format!("{path}/financials");
    tui.send(b"f");
    tui.wait_for("the cached statement list", |screen| {
        screen.contains("┌ financials") && screen.contains(INCOME_STATEMENT_ID)
    });
    tui.send(b"\x1b");
    tui.wait_for("the company", |screen| {
        screen.contains("┌ canonical company")
    });
    answers.replace(&path, status, financial_refusal(status, code));
    tui.send(b"r");
    let screen = tui.wait_for(&format!("the company refused with {status}"), |screen| {
        status_line(screen).contains(" failed: ") && !screen.contains("┌ canonical company")
    });
    assert!(
        !screen.contains("Example Robotics Oy")
            && screen.contains("companies · 1")
            && screen.contains("Example Demo AB")
            && status_line(&screen).contains("The resource is not visible"),
        "{status}: the company and its row are gone and the refusal is shown\n{screen}"
    );
    let before = FinancialAnswers::requests(&capture, &lists);
    tui.send(b"ohif");
    let screen = tui.wait_for("the keys in the search query", |screen| {
        screen.contains("Roboticsohif")
    });
    for view in ["┌ financials", "┌ officers", "┌ ownership", "┌ identifiers"] {
        assert!(!screen.contains(view), "{status}: {view}\n{screen}");
    }
    assert_eq!(
        FinancialAnswers::requests(&capture, &lists),
        before,
        "{status}: f read no list"
    );
    answers.restore(&path);
    tui.send(b"\x7f\x7f\x7f\x7f\r");
    tui.wait_for("the search served again", |screen| {
        screen.contains("companies · 2")
    });
    tui.send(b"\r");
    tui.wait_for("the company served again", |screen| {
        screen.contains("┌ canonical company") && screen.contains("Example Robotics Oy")
    });
    finish_financials_review(tui, server);
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refused_company_read_with_401_drops_its_screens() {
    assert_refused_company_read_drops_its_screens(StatusCode::UNAUTHORIZED, "unauthenticated")
        .await;
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refused_company_read_with_403_drops_its_screens() {
    assert_refused_company_read_drops_its_screens(StatusCode::FORBIDDEN, "permission_denied").await;
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refused_company_read_with_404_drops_its_screens() {
    assert_refused_company_read_drops_its_screens(StatusCode::NOT_FOUND, "not_found").await;
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refused_company_read_with_451_drops_its_screens() {
    assert_refused_company_read_drops_its_screens(
        StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS,
        "source_rights_restricted",
    )
    .await;
}

/// What a refusal refreshes in the refresh tests.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug)]
enum RefreshedRead {
    List,
    Statement,
    Fact,
}

#[cfg(target_os = "linux")]
fn broken_refusal_diagnostic(status: StatusCode, body: BrokenBody) -> &'static str {
    match body {
        BrokenBody::OtherStatus => "does not match HTTP status",
        BrokenBody::OtherRequestId => "problem request ID does not match",
        BrokenBody::LostInTransit => "cannot read the Coragrid API response",
        _ => match status.as_u16() {
            401 => "Coragrid API rejected the credential",
            403 => "Coragrid API denied access",
            404 => "Coragrid resource was not found",
            _ => "Coragrid API returned unexpected HTTP 451",
        },
    }
}

/// A financial screen refreshed with a refusal whose body cannot say
/// so ([`BrokenBody`]) counts the refusal by its HTTP status, as a readable
/// one: a 401, 403 or 404 closes the view on the company, a 451 shows the
/// withheld screen of what it withholds, and nothing the refusal can have
/// withdrawn stays on screen, labelled as a previous response or not. The
/// status line, or the withheld screen, says what could not be read, and a
/// fresh answer serves the screen again.
#[cfg(target_os = "linux")]
async fn assert_broken_refusal_counts_by_its_status(
    read: RefreshedRead,
    status: StatusCode,
    body: BrokenBody,
) {
    let Some((tui, answers, _capture, server)) = financials_review_tui().await else {
        return;
    };
    let case = format!("the {read:?} refreshed with {status} and a {body:?} body");
    let path = match read {
        RefreshedRead::List => format!("/v1/companies/{COMPANY_ID}/financials"),
        RefreshedRead::Statement => format!("/v1/financials/{INCOME_STATEMENT_ID}"),
        RefreshedRead::Fact => format!("/v1/facts/{PDF_FACT_ID}"),
    };
    let list = |screen: &str| screen.contains("┌ financials · Example Robotics Oy · 4 statements");
    let statement = |screen: &str| {
        screen.contains("┌ statement · income_statement") && screen.contains("42100000")
    };
    let fact = |screen: &str| screen.contains("│amount               -346000");
    tui.send(b"f");
    tui.wait_for("the list", list);
    if !matches!(read, RefreshedRead::List) {
        tui.send(b"\r");
        tui.wait_for("Example C", statement);
    }
    if matches!(read, RefreshedRead::Fact) {
        tui.send(b"\x1b[B\r");
        tui.wait_for("the operating loss line", |screen| {
            screen.contains("┌ line · operating_profit")
        });
        tui.send(b"\r");
        tui.wait_for("Example E", fact);
    }
    answers.break_refusal(&path, status, body);
    tui.send(b"r");
    let said = broken_refusal_diagnostic(status, body);
    let screen = if status == StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS {
        let withheld = match read {
            RefreshedRead::List => "Withheld (451): no statement of this company is served.",
            RefreshedRead::Statement => "Withheld (451): this statement is not served.",
            RefreshedRead::Fact => "Withheld (451): this fact is not served.",
        };
        tui.wait_for(&case, |screen| {
            screen.contains(withheld) && screen.contains(said)
        })
    } else {
        tui.wait_for(&case, |screen| {
            screen.contains("┌ canonical company")
                && status_line(screen).contains(" failed: ")
                && status_line(screen).contains(said)
        })
    };
    for withdrawn in [
        "previous response; refresh failed",
        "fin_1wyzs612stap7h8rxj62kdtn2v",
        "42100000",
        "39870000",
        "-346000",
        "q89sbh5mbvv1c0dy",
    ] {
        assert!(!screen.contains(withdrawn), "{case}: {withdrawn}\n{screen}");
    }
    // A fresh answer serves the screen again: `r` on the withheld screen,
    // `f` on the company.
    answers.restore(&path);
    if status == StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS {
        tui.send(b"r");
        match read {
            RefreshedRead::List => tui.wait_for("the list served again", list),
            RefreshedRead::Statement => tui.wait_for("the statement served again", statement),
            RefreshedRead::Fact => tui.wait_for("the fact served again", fact),
        };
    } else {
        tui.send(b"f");
        tui.wait_for("the list read anew", list);
    }
    finish_financials_review(tui, server);
}

/// The company's own read refused with a body that cannot say so is
/// counted by its status, as a readable refusal: the company leaves the
/// results, its screens are dropped, the search shows the failure, keys
/// reach no screen of it, and a fresh read serves it again.
#[cfg(target_os = "linux")]
async fn assert_broken_company_refusal_drops_its_screens(status: StatusCode, body: BrokenBody) {
    let Some((tui, answers, capture, server)) = financials_review_tui().await else {
        return;
    };
    let case = format!("the company refused with {status} and a {body:?} body");
    let path = format!("/v1/companies/{COMPANY_ID}");
    let lists = format!("{path}/financials");
    tui.send(b"f");
    tui.wait_for("the cached statement list", |screen| {
        screen.contains("┌ financials") && screen.contains(INCOME_STATEMENT_ID)
    });
    tui.send(b"\x1b");
    tui.wait_for("the company", |screen| {
        screen.contains("┌ canonical company")
    });
    answers.break_refusal(&path, status, body);
    tui.send(b"r");
    let screen = tui.wait_for(&case, |screen| {
        status_line(screen).contains(" failed: ")
            && status_line(screen).contains(broken_refusal_diagnostic(status, body))
            && !screen.contains("┌ canonical company")
    });
    assert!(
        !screen.contains("Example Robotics Oy")
            && screen.contains("companies · 1")
            && screen.contains("Example Demo AB"),
        "{case}: the company is still served\n{screen}"
    );
    let before = FinancialAnswers::requests(&capture, &lists);
    tui.send(b"f");
    let screen = tui.wait_for("f in the search query", |screen| {
        screen.contains("Roboticsf")
    });
    assert!(!screen.contains("┌ financials"), "{case}: f\n{screen}");
    assert_eq!(
        FinancialAnswers::requests(&capture, &lists),
        before,
        "{case}"
    );
    answers.restore(&path);
    tui.send(b"\x7f\r");
    tui.wait_for("the search served again", |screen| {
        screen.contains("companies · 2")
    });
    tui.send(b"\r");
    tui.wait_for("the company served again", |screen| {
        screen.contains("┌ canonical company") && screen.contains("Example Robotics Oy")
    });
    finish_financials_review(tui, server);
}

/// One regression per refusal status and broken body; the read refreshed
/// rotates so that each status meets the list, the statement and the fact.
macro_rules! broken_refusal_cases {
    ($($name:ident: $read:ident, $status:ident, $body:ident;)*) => {$(
        #[cfg(target_os = "linux")]
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn $name() {
            assert_broken_refusal_counts_by_its_status(
                RefreshedRead::$read,
                StatusCode::$status,
                BrokenBody::$body,
            )
            .await;
        }
    )*};
}

broken_refusal_cases! {
    refusal_401_cut_off_on_a_list_refresh_counts_by_its_status: List, UNAUTHORIZED, Cut;
    refusal_401_empty_on_a_statement_refresh_counts_by_its_status: Statement, UNAUTHORIZED, Empty;
    refusal_401_positional_on_a_fact_refresh_counts_by_its_status: Fact, UNAUTHORIZED, Positional;
    refusal_401_plain_text_on_a_list_refresh_counts_by_its_status: List, UNAUTHORIZED, Text;
    refusal_401_naming_another_status_on_a_statement_refresh_counts_by_its_status: Statement, UNAUTHORIZED, OtherStatus;
    refusal_401_naming_another_request_on_a_fact_refresh_counts_by_its_status: Fact, UNAUTHORIZED, OtherRequestId;
    refusal_401_lost_in_transit_on_a_list_refresh_counts_by_its_status: List, UNAUTHORIZED, LostInTransit;
    refusal_403_cut_off_on_a_statement_refresh_counts_by_its_status: Statement, FORBIDDEN, Cut;
    refusal_403_empty_on_a_fact_refresh_counts_by_its_status: Fact, FORBIDDEN, Empty;
    refusal_403_positional_on_a_list_refresh_counts_by_its_status: List, FORBIDDEN, Positional;
    refusal_403_plain_text_on_a_statement_refresh_counts_by_its_status: Statement, FORBIDDEN, Text;
    refusal_403_naming_another_status_on_a_fact_refresh_counts_by_its_status: Fact, FORBIDDEN, OtherStatus;
    refusal_403_naming_another_request_on_a_list_refresh_counts_by_its_status: List, FORBIDDEN, OtherRequestId;
    refusal_403_lost_in_transit_on_a_statement_refresh_counts_by_its_status: Statement, FORBIDDEN, LostInTransit;
    refusal_404_cut_off_on_a_fact_refresh_counts_by_its_status: Fact, NOT_FOUND, Cut;
    refusal_404_empty_on_a_list_refresh_counts_by_its_status: List, NOT_FOUND, Empty;
    refusal_404_positional_on_a_statement_refresh_counts_by_its_status: Statement, NOT_FOUND, Positional;
    refusal_404_plain_text_on_a_fact_refresh_counts_by_its_status: Fact, NOT_FOUND, Text;
    refusal_404_naming_another_status_on_a_list_refresh_counts_by_its_status: List, NOT_FOUND, OtherStatus;
    refusal_404_naming_another_request_on_a_statement_refresh_counts_by_its_status: Statement, NOT_FOUND, OtherRequestId;
    refusal_404_lost_in_transit_on_a_fact_refresh_counts_by_its_status: Fact, NOT_FOUND, LostInTransit;
    refusal_451_cut_off_on_a_list_refresh_counts_by_its_status: List, UNAVAILABLE_FOR_LEGAL_REASONS, Cut;
    refusal_451_empty_on_a_statement_refresh_counts_by_its_status: Statement, UNAVAILABLE_FOR_LEGAL_REASONS, Empty;
    refusal_451_positional_on_a_fact_refresh_counts_by_its_status: Fact, UNAVAILABLE_FOR_LEGAL_REASONS, Positional;
    refusal_451_plain_text_on_a_list_refresh_counts_by_its_status: List, UNAVAILABLE_FOR_LEGAL_REASONS, Text;
    refusal_451_naming_another_status_on_a_statement_refresh_counts_by_its_status: Statement, UNAVAILABLE_FOR_LEGAL_REASONS, OtherStatus;
    refusal_451_naming_another_request_on_a_fact_refresh_counts_by_its_status: Fact, UNAVAILABLE_FOR_LEGAL_REASONS, OtherRequestId;
    refusal_451_lost_in_transit_on_a_list_refresh_counts_by_its_status: List, UNAVAILABLE_FOR_LEGAL_REASONS, LostInTransit;
}

/// The company's own read: each broken body once, with the status whose
/// readable refusal it would be.
macro_rules! broken_company_refusal_cases {
    ($($name:ident: $status:ident, $body:ident;)*) => {$(
        #[cfg(target_os = "linux")]
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn $name() {
            assert_broken_company_refusal_drops_its_screens(StatusCode::$status, BrokenBody::$body)
                .await;
        }
    )*};
}

broken_company_refusal_cases! {
    company_refused_451_cut_off_drops_its_screens: UNAVAILABLE_FOR_LEGAL_REASONS, Cut;
    company_refused_451_empty_drops_its_screens: UNAVAILABLE_FOR_LEGAL_REASONS, Empty;
    company_refused_451_positional_drops_its_screens: UNAVAILABLE_FOR_LEGAL_REASONS, Positional;
    company_refused_451_plain_text_drops_its_screens: UNAVAILABLE_FOR_LEGAL_REASONS, Text;
    company_refused_404_naming_another_status_drops_its_screens: NOT_FOUND, OtherStatus;
    company_refused_403_naming_another_request_drops_its_screens: FORBIDDEN, OtherRequestId;
    company_refused_401_lost_in_transit_drops_its_screens: UNAUTHORIZED, LostInTransit;
}

/// The view's other screens (search, resolve, officers, the document,
/// ownership and the caller): the routes their regressions read, every
/// answer replaceable, hung or reset by path as [`FinancialAnswers`]
/// answers it. Search and resolve find the Finnish and the demo company;
/// the Finnish company has officers, an ownership pair and a document.
#[cfg(target_os = "linux")]
fn other_screens_router(capture: Capture, answers: FinancialAnswers) -> Router {
    fn company(company_id: &str) -> Value {
        let (name, country) = if company_id == COMPANY_ID {
            ("Example Robotics Oy", "FI")
        } else {
            ("Example Demo AB", "SE")
        };
        json!({
            "id": company_id, "object": "company", "lifecycle": {"status": "active"},
            "name": name, "country_code": country
        })
    }
    fn fixture(path: &str) -> Value {
        let company_id = path
            .split('/')
            .find(|segment| segment.starts_with("co_"))
            .unwrap_or(COMPANY_ID);
        match path.rsplit('/').next().unwrap_or_default() {
            "me" => json!({"data": {
                "object": "caller",
                "credential_id": "key_014d2pf2dbsqqg28t5cy4tqkff",
                "organization_id": "org_014d2pf2dbsqqg28t5cy4tqkff",
                "principal_type": "service",
                "scopes": ["companies:read", "documents:read", "ownership:read"],
                "limits": {"max_search_results": 50}
            }}),
            "search" => {
                let mut finnish = company(COMPANY_ID);
                finnish["relevance_score"] = json!(0.95);
                let mut demo = company(DEMO_COMPANY_ID);
                demo["relevance_score"] = json!(0.85);
                json!({"data": [finnish, demo], "next_cursor": null})
            }
            "resolve" => json!({"data": {
                "object": "company_resolution",
                "status": "ambiguous",
                "result": null,
                "candidates": [
                    {"id": COMPANY_ID, "name": "Example Robotics Oy",
                     "address_country": "FI", "match_reasons": ["name"]},
                    {"id": DEMO_COMPANY_ID, "name": "Example Demo AB",
                     "address_country": "SE", "match_reasons": ["name"]}
                ]
            }}),
            "officers" => json!({
                "object": "company_officer_list",
                "requested_company_id": company_id,
                "company_id": company_id,
                "data": [{
                    "object": "company_officer",
                    "name": "Example Officer Person",
                    "roles": ["Chief executive officer"],
                    "appointed_on": "2024-01-15",
                    "source": {
                        "system": "official_company_register",
                        "observed_at": "2026-07-15T07:00:00Z"
                    }
                }],
                "has_more": false
            }),
            "ownership" => ownership_page(),
            "beneficial-owners" => beneficial_owner_page(),
            segment if segment.starts_with("doc_") => json!({"data": {
                "id": DOCUMENT_ID,
                "object": "document",
                "lifecycle": {"status": "active"},
                "company_id": COMPANY_ID,
                "source": {
                    "system": "official_company_register",
                    "record_id": "filing-2025-001"
                },
                "document_type": "annual_accounts",
                "title": "Example Robotics Oy annual accounts 2025",
                "collected_at": "2026-07-15T07:00:00Z",
                "availability": "metadata_only",
                "access": {"metadata": true, "bytes": false}
            }}),
            _ => json!({"data": company(company_id)}),
        }
    }
    let answer = |kind: &'static str| {
        let (capture, answers) = (capture.clone(), answers.clone());
        move |uri: Uri, headers: HeaderMap| {
            let (capture, answers) = (capture.clone(), answers.clone());
            async move {
                let body = fixture(uri.path());
                answers
                    .answer(&capture, kind, uri, headers, Some(body))
                    .await
            }
        }
    };
    Router::new()
        .route("/v1/me", get(answer("caller")))
        .route("/v1/companies/search", any(answer("search")))
        .route("/v1/companies/resolve", any(answer("resolve")))
        .route("/v1/companies/{company_id}", get(answer("company")))
        .route(
            "/v1/companies/{company_id}/officers",
            get(answer("officers")),
        )
        .route(
            "/v1/companies/{company_id}/ownership",
            get(answer("ownership")),
        )
        .route(
            "/v1/companies/{company_id}/beneficial-owners",
            get(answer("owners")),
        )
        .route("/v1/documents/{document_id}", get(answer("document")))
}

/// A screen of the view other than the company and its financial screens.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OtherScreen {
    Search,
    Resolve,
    Officers,
    Document,
    Ownership,
    BeneficialOwners,
    /// The search results, then the caller checked again with `a`.
    Caller,
}

/// How the read that refreshes a screen is answered.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug)]
enum OtherAnswer {
    /// A readable refusal with this status.
    Refused(u16),
    /// A problem with this status that is no refusal (a 5xx, a 429).
    Failed(u16),
    /// No answer before cgd's deadline.
    Timeout,
    /// The connection cut before a status line.
    Reset,
}

#[cfg(target_os = "linux")]
impl OtherScreen {
    /// The path its refresh reads.
    fn path(self) -> String {
        match self {
            Self::Search => "/v1/companies/search".to_owned(),
            Self::Resolve => "/v1/companies/resolve".to_owned(),
            Self::Officers => format!("/v1/companies/{COMPANY_ID}/officers"),
            Self::Document => format!("/v1/documents/{DOCUMENT_ID}"),
            Self::Ownership => format!("/v1/companies/{COMPANY_ID}/ownership"),
            Self::BeneficialOwners => format!("/v1/companies/{COMPANY_ID}/beneficial-owners"),
            Self::Caller => "/v1/me".to_owned(),
        }
    }

    /// Text that only the screen's served answer shows.
    fn served(self) -> &'static [&'static str] {
        match self {
            Self::Search | Self::Resolve | Self::Caller => {
                &["Example Demo AB", "Example Robotics Oy"]
            }
            Self::Officers => &["Example Officer Person"],
            Self::Document => &["annual accounts 2025", "filing-2025-001"],
            Self::Ownership => &["Example Parent Oy", "Example Nordic Holding AS"],
            Self::BeneficialOwners => &["Example Owner", "2 beneficial-owner rows"],
        }
    }

    /// Opens the screen with its served answer.
    fn open(self, tui: &PtyTui) {
        let served = |screen: &str| self.served().iter().all(|text| screen.contains(text));
        tui.wait_for("the caller check", |screen| screen.contains("● ready"));
        let mode = |name: &str| {
            tui.send(b"\t");
            tui.wait_for(name, |s| {
                s.contains(&format!("┌ {name} · Tab switches mode"))
            });
        };
        match self {
            Self::Resolve => mode("resolve"),
            Self::Document => {
                mode("resolve");
                mode("document");
            }
            _ => {}
        }
        let query = if self == Self::Document {
            DOCUMENT_ID
        } else {
            "Example Robotics"
        };
        tui.send(format!("\x1b[200~{query}\x1b[201~").as_bytes());
        tui.wait_for("complete query", |s| s.contains(query));
        tui.send(b"\r");
        if matches!(
            self,
            Self::Officers | Self::Ownership | Self::BeneficialOwners
        ) {
            tui.wait_for("the candidates", |screen| screen.contains("companies · 2"));
            tui.send(b"\r");
            tui.wait_for("the Finnish company", |screen| {
                screen.contains("┌ canonical company") && screen.contains("Example Robotics Oy")
            });
            tui.send(if self == Self::Officers { b"o" } else { b"h" });
        }
        tui.wait_for(&format!("the {self:?} screen"), served);
    }
}

/// A refresh of one of the view's other screens answered `answer`. A
/// refusal (401, 403, 404, 451) drops what that read had served: search
/// and resolve their candidates and preview, officers their rows (back to
/// the company), the document its metadata (back to the query), ownership
/// the old pair (back to the company), and a caller check refused with
/// 401 the previous caller's search results. Any other failure keeps the
/// screen with the failure on the status line. Either way a fresh answer
/// serves the screen again.
#[cfg(target_os = "linux")]
async fn assert_other_screen_answer(screen: OtherScreen, answer: OtherAnswer) {
    if Command::new("script").arg("--version").output().is_err() {
        return;
    }
    let case = format!("{screen:?} answered {answer:?}");
    let (capture, answers) = (Capture::default(), FinancialAnswers::default());
    let (base_url, server) = spawn(other_screens_router(capture, answers.clone())).await;
    let environment: &[(&str, &str)] = match answer {
        OtherAnswer::Timeout => &[("CGD_TIMEOUT", "2s")],
        _ => &[],
    };
    let tui = PtyTui::spawn_with_env(&base_url, environment);
    screen.open(&tui);
    let path = screen.path();
    let owners = format!("/v1/companies/{COMPANY_ID}/beneficial-owners");
    let refused = matches!(answer, OtherAnswer::Refused(_));
    match answer {
        OtherAnswer::Refused(status) | OtherAnswer::Failed(status) => {
            let status = StatusCode::from_u16(status).unwrap();
            let code = match status.as_u16() {
                401 => "unauthenticated",
                403 => "permission_denied",
                404 => "not_found",
                451 => "source_rights_restricted",
                429 => "rate_limited",
                _ => "service_unavailable",
            };
            answers.replace(&path, status, financial_refusal(status, code));
            if screen == OtherScreen::Ownership && status == StatusCode::FORBIDDEN {
                // A 403 alone locks its list beside a served sibling; beside
                // one that fails otherwise the pair cannot be shown.
                answers.replace(
                    &owners,
                    StatusCode::SERVICE_UNAVAILABLE,
                    financial_refusal(StatusCode::SERVICE_UNAVAILABLE, "service_unavailable"),
                );
            }
        }
        OtherAnswer::Timeout => answers.hang(&path),
        OtherAnswer::Reset => answers.reset(&path),
    }
    tui.send(if screen == OtherScreen::Caller {
        b"a"
    } else {
        b"r"
    });
    let mut shown = tui.wait_for(&case, |shown| status_line(shown).contains(" failed: "));
    if screen == OtherScreen::Caller {
        assert!(
            shown.contains("┌ authentication"),
            "{case}: the caller screen\n{shown}"
        );
        tui.send(b"\x1b");
        shown = tui.wait_for(&format!("{case}: Esc"), |shown| {
            shown.contains("Tab switches mode")
        });
    }
    let kept = screen
        .served()
        .iter()
        .filter(|text| shown.contains(*text))
        .count();
    if refused {
        assert_eq!(
            kept, 0,
            "{case}: what the refused read had served is still shown\n{shown}"
        );
        match screen {
            OtherScreen::Officers | OtherScreen::Ownership | OtherScreen::BeneficialOwners => {
                assert!(
                    shown.contains("┌ canonical company"),
                    "{case}: not back on the company\n{shown}"
                )
            }
            _ => assert!(
                shown.contains("Tab switches mode"),
                "{case}: not on the query\n{shown}"
            ),
        }
    } else {
        assert_eq!(
            kept,
            screen.served().len(),
            "{case}: a failure that is no refusal dropped the screen\n{shown}"
        );
    }
    // A fresh answer serves the screen again: its rows, and the status line
    // no longer failed or loading. After a failed caller check a read first
    // asks for the check again (`a` on the authentication screen).
    answers.restore(&path);
    answers.restore(&owners);
    let fresh = |shown: &str| {
        let status = status_line(shown);
        screen.served().iter().all(|text| shown.contains(text))
            && !status.contains("failed")
            && !status.contains('…')
    };
    let again: &[u8] = match (screen, refused) {
        (OtherScreen::Officers, true) => b"o",
        (OtherScreen::Ownership | OtherScreen::BeneficialOwners, true) => b"h",
        (_, true) => b"\r",
        (_, false) => b"r",
    };
    if screen == OtherScreen::Caller {
        tui.send(again);
        tui.wait_for(&format!("{case}: the check asked for"), |shown| {
            shown.contains("┌ authentication")
        });
        tui.send(b"a");
        tui.wait_for(&format!("{case}: the caller checked"), |shown| {
            shown.contains("authenticated") && !status_line(shown).contains("failed")
        });
        tui.send(b"\x1b");
        tui.wait_for(&format!("{case}: the search"), |shown| {
            shown.contains("Tab switches mode")
        });
    }
    let kind = match screen {
        OtherScreen::Caller | OtherScreen::Search => "search",
        OtherScreen::Resolve => "resolve",
        OtherScreen::Document => "document",
        OtherScreen::Officers => "officers",
        OtherScreen::Ownership | OtherScreen::BeneficialOwners => "ownership",
    };
    let next_count = answers
        .0
        .lock()
        .unwrap()
        .served
        .get(kind)
        .copied()
        .unwrap_or(0)
        + 1;
    let request = format!("request req_{kind}_{next_count}");
    tui.send(again);
    tui.wait_for(&format!("{case}: served again"), |shown| {
        fresh(shown) && status_line(shown).contains(&request)
    });
    finish_financials_review(tui, server);
}

/// One regression per screen and answer: each refusal status drops what
/// the read had served, each failure that is no refusal keeps it.
macro_rules! other_screen_cases {
    ($($name:ident: $screen:ident, $answer:expr;)*) => {$(
        #[cfg(target_os = "linux")]
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn $name() {
            assert_other_screen_answer(OtherScreen::$screen, $answer).await;
        }
    )*};
}

other_screen_cases! {
    search_refused_with_401_drops_its_results: Search, OtherAnswer::Refused(401);
    search_refused_with_403_drops_its_results: Search, OtherAnswer::Refused(403);
    search_refused_with_404_drops_its_results: Search, OtherAnswer::Refused(404);
    search_refused_with_451_drops_its_results: Search, OtherAnswer::Refused(451);
    search_failing_with_503_keeps_its_results: Search, OtherAnswer::Failed(503);
    search_failing_with_429_keeps_its_results: Search, OtherAnswer::Failed(429);
    search_timing_out_keeps_its_results: Search, OtherAnswer::Timeout;
    search_reset_keeps_its_results: Search, OtherAnswer::Reset;
    resolve_refused_with_401_drops_its_candidates: Resolve, OtherAnswer::Refused(401);
    resolve_refused_with_403_drops_its_candidates: Resolve, OtherAnswer::Refused(403);
    resolve_refused_with_404_drops_its_candidates: Resolve, OtherAnswer::Refused(404);
    resolve_refused_with_451_drops_its_candidates: Resolve, OtherAnswer::Refused(451);
    resolve_failing_with_503_keeps_its_candidates: Resolve, OtherAnswer::Failed(503);
    resolve_failing_with_429_keeps_its_candidates: Resolve, OtherAnswer::Failed(429);
    resolve_timing_out_keeps_its_candidates: Resolve, OtherAnswer::Timeout;
    resolve_reset_keeps_its_candidates: Resolve, OtherAnswer::Reset;
    officers_refused_with_401_drop_their_rows: Officers, OtherAnswer::Refused(401);
    officers_refused_with_403_drop_their_rows: Officers, OtherAnswer::Refused(403);
    officers_refused_with_404_drop_their_rows: Officers, OtherAnswer::Refused(404);
    officers_refused_with_451_drop_their_rows: Officers, OtherAnswer::Refused(451);
    officers_failing_with_503_keep_their_rows: Officers, OtherAnswer::Failed(503);
    officers_failing_with_429_keep_their_rows: Officers, OtherAnswer::Failed(429);
    officers_timing_out_keep_their_rows: Officers, OtherAnswer::Timeout;
    officers_reset_keep_their_rows: Officers, OtherAnswer::Reset;
    document_refused_with_401_drops_its_metadata: Document, OtherAnswer::Refused(401);
    document_refused_with_403_drops_its_metadata: Document, OtherAnswer::Refused(403);
    document_refused_with_404_drops_its_metadata: Document, OtherAnswer::Refused(404);
    document_refused_with_451_drops_its_metadata: Document, OtherAnswer::Refused(451);
    document_failing_with_503_keeps_its_metadata: Document, OtherAnswer::Failed(503);
    document_failing_with_429_keeps_its_metadata: Document, OtherAnswer::Failed(429);
    document_timing_out_keeps_its_metadata: Document, OtherAnswer::Timeout;
    document_reset_keeps_its_metadata: Document, OtherAnswer::Reset;
    beneficial_owners_refused_with_451_drops_the_pair: BeneficialOwners, OtherAnswer::Refused(451);
    caller_forbidden_keeps_the_search_results: Caller, OtherAnswer::Failed(403);
    caller_not_found_keeps_the_search_results: Caller, OtherAnswer::Failed(404);
    caller_rights_restricted_keeps_the_search_results: Caller, OtherAnswer::Failed(451);
    ownership_refused_with_401_drops_the_pair: Ownership, OtherAnswer::Refused(401);
    ownership_refused_with_403_beside_a_failure_drops_the_pair: Ownership, OtherAnswer::Refused(403);
    ownership_refused_with_404_drops_the_pair: Ownership, OtherAnswer::Refused(404);
    ownership_refused_with_451_drops_the_pair: Ownership, OtherAnswer::Refused(451);
    ownership_failing_with_503_keeps_the_pair: Ownership, OtherAnswer::Failed(503);
    ownership_failing_with_429_keeps_the_pair: Ownership, OtherAnswer::Failed(429);
    ownership_timing_out_keeps_the_pair: Ownership, OtherAnswer::Timeout;
    ownership_reset_keeps_the_pair: Ownership, OtherAnswer::Reset;
    caller_refused_with_401_drops_the_search_results: Caller, OtherAnswer::Refused(401);
    caller_failing_with_503_keeps_the_search_results: Caller, OtherAnswer::Failed(503);
    caller_failing_with_429_keeps_the_search_results: Caller, OtherAnswer::Failed(429);
    caller_timing_out_keeps_the_search_results: Caller, OtherAnswer::Timeout;
    caller_reset_keeps_the_search_results: Caller, OtherAnswer::Reset;
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_caller_retry_after_401_drops_the_previous_results() {
    if Command::new("script").arg("--version").output().is_err() {
        return;
    }
    for status in [
        StatusCode::FORBIDDEN,
        StatusCode::NOT_FOUND,
        StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS,
        StatusCode::OK,
    ] {
        let answers = FinancialAnswers::default();
        let capture = Capture::default();
        let (url, server) = spawn(other_screens_router(capture.clone(), answers.clone())).await;
        let tui = PtyTui::spawn(&url);
        OtherScreen::Search.open(&tui);
        let path = "/v1/me";
        let before = FinancialAnswers::requests(&capture, path);
        answers.0.lock().unwrap().first_broken.insert(
            path.to_owned(),
            (StatusCode::UNAUTHORIZED, BrokenBody::LostInTransit),
        );
        let body = match status {
            StatusCode::OK => json!({"data": {
                "object": "caller",
                "credential_id": "key_014d2pf2dbsqqg28t5cy4tqkff",
                "organization_id": "org_014d2pf2dbsqqg28t5cy4tqkff",
                "principal_type": "service",
                "scopes": ["companies:read"],
                "limits": {"max_search_results": 0}
            }}),
            StatusCode::FORBIDDEN => financial_refusal(status, "permission_denied"),
            StatusCode::NOT_FOUND => financial_refusal(status, "not_found"),
            _ => financial_refusal(status, "source_rights_restricted"),
        };
        answers.replace(path, status, body);
        tui.send(b"a");
        tui.wait_for("failed identity retry", |s| {
            s.contains("┌ authentication") && status_line(s).contains(" failed: ")
        });
        assert_eq!(FinancialAnswers::requests(&capture, path) - before, 2);
        tui.send(b"\x1b");
        let s = tui.wait_for("back to search", |s| s.contains("Tab switches mode"));
        assert!(s.contains("companies · 0"), "401 followed by {status}\n{s}");
        finish_financials_review(tui, server);
    }
}

/// A read of the view whose refusal is known before the read ends: its
/// response's status line arrives, its body does not (yet).
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PendingRead {
    Search,
    Resolve,
    Company,
    Officers,
    Document,
    Ownership,
    /// The caller check (`a`) over the search results.
    Caller,
    List,
    Statement,
    Fact,
}

#[cfg(target_os = "linux")]
impl PendingRead {
    /// The path the refreshing read asks for.
    fn path(self) -> String {
        match self {
            Self::Search => OtherScreen::Search.path(),
            Self::Resolve => OtherScreen::Resolve.path(),
            Self::Company => format!("/v1/companies/{COMPANY_ID}"),
            Self::Officers => OtherScreen::Officers.path(),
            Self::Document => OtherScreen::Document.path(),
            Self::Ownership => OtherScreen::Ownership.path(),
            Self::Caller => OtherScreen::Caller.path(),
            Self::List => format!("/v1/companies/{COMPANY_ID}/financials"),
            Self::Statement => format!("/v1/financials/{INCOME_STATEMENT_ID}"),
            Self::Fact => format!("/v1/facts/{PDF_FACT_ID}"),
        }
    }

    /// What a refusal of the read withdraws: shown before, gone after.
    fn withdrawn(self) -> &'static [&'static str] {
        match self {
            Self::Search | Self::Resolve | Self::Caller => {
                &["Example Demo AB", "Example Robotics Oy"]
            }
            Self::Company => &["┌ canonical company", "Example Robotics Oy"],
            Self::Officers => OtherScreen::Officers.served(),
            Self::Document => OtherScreen::Document.served(),
            Self::Ownership => OtherScreen::Ownership.served(),
            Self::List => &[
                "fin_1wyzs612stap7h8rxj62kdtn2v",
                "fin_1c4f7j0n3r6v9z2b5e8h1m4q7t",
            ],
            Self::Statement => &["42100000", "39870000", "fin_1wyzs612stap7h8rxj62kdtn2v"],
            Self::Fact => &["-346000", "q89sbh5mbvv1c0dy", "42100000"],
        }
    }

    /// What the read's own screen shows, which a failure that is no
    /// refusal keeps.
    fn shown(self) -> &'static [&'static str] {
        match self {
            Self::Statement => &["42100000", "39870000"],
            Self::Fact => &["-346000", "q89sbh5mbvv1c0dy"],
            _ => self.withdrawn(),
        }
    }

    /// The key that reads it again.
    fn key(self) -> &'static [u8] {
        if self == Self::Caller {
            b"a"
        } else {
            b"r"
        }
    }

    /// The view with the read's content served, and the server it reads.
    async fn open(
        self,
    ) -> Option<(
        PtyTui,
        FinancialAnswers,
        Capture,
        tokio::task::JoinHandle<()>,
    )> {
        if Command::new("script").arg("--version").output().is_err() {
            return None;
        }
        if matches!(self, Self::List | Self::Statement | Self::Fact) {
            let (tui, answers, capture, server) = financials_review_tui().await?;
            tui.send(b"f");
            tui.wait_for("the list", |screen| {
                screen.contains("┌ financials · Example Robotics Oy · 4 statements")
            });
            if self != Self::List {
                tui.send(b"\r");
                tui.wait_for("Example C", |screen| {
                    screen.contains("┌ statement · income_statement") && screen.contains("42100000")
                });
            }
            if self == Self::Fact {
                tui.send(b"\x1b[B\r");
                tui.wait_for("the operating loss line", |screen| {
                    screen.contains("┌ line · operating_profit")
                });
                tui.send(b"\r");
                tui.wait_for("Example E", |screen| {
                    screen.contains("│amount               -346000")
                });
            }
            return Some((tui, answers, capture, server));
        }
        let (capture, answers) = (Capture::default(), FinancialAnswers::default());
        let (base_url, server) =
            spawn(other_screens_router(capture.clone(), answers.clone())).await;
        let tui = PtyTui::spawn(&base_url);
        match self {
            Self::Search | Self::Caller => OtherScreen::Search.open(&tui),
            Self::Resolve => OtherScreen::Resolve.open(&tui),
            Self::Officers => OtherScreen::Officers.open(&tui),
            Self::Document => OtherScreen::Document.open(&tui),
            Self::Ownership => OtherScreen::Ownership.open(&tui),
            _ => {
                OtherScreen::Search.open(&tui);
                tui.wait_for("the candidates", |screen| screen.contains("companies · 2"));
                tui.send(b"\r");
                tui.wait_for("the Finnish company", |screen| {
                    screen.contains("┌ canonical company") && screen.contains("Example Robotics Oy")
                });
            }
        }
        Some((tui, answers, capture, server))
    }
}

/// After a caller check is cancelled, the search the results were read on.
#[cfg(target_os = "linux")]
fn back_to_the_search(tui: &PtyTui, case: &str) -> String {
    tui.send(b"\x1b");
    tui.wait_for(&format!("{case}: the search"), |screen| {
        screen.contains("Tab switches mode")
    })
}

/// A read whose response's status line is a refusal while its body never
/// arrives: what the refusal can have withdrawn goes while the read is
/// still pending, and a cancellation with Esc leaves it gone.
#[cfg(target_os = "linux")]
async fn assert_refusal_withdraws_before_the_read_ends(read: PendingRead, status: u16) {
    let Some((tui, answers, _capture, server)) = read.open().await else {
        return;
    };
    let case = format!("{read:?} refused with {status}, its body pending");
    let gone = |screen: &str| read.withdrawn().iter().all(|text| !screen.contains(text));
    answers.script(
        &read.path(),
        [Step::Stall(StatusCode::from_u16(status).unwrap())],
    );
    tui.send(read.key());
    if read == PendingRead::Caller {
        tui.wait_for(
            &format!("{case}: the refusal applied while pending"),
            |screen| status_line(screen).contains(&format!("refused with HTTP {status}")),
        );
    } else {
        tui.wait_for(
            &format!("{case}: what the refusal withdrew is still shown while its read is pending"),
            gone,
        );
    }
    tui.send(b"\x1b");
    let mut shown = tui.wait_for(&format!("{case}: Esc"), |screen| {
        status_line(screen).contains("request cancelled")
            || status_line(screen).contains("verification cancelled")
            || screen.contains("authentication verification cancelled")
    });
    if read == PendingRead::Caller {
        shown = back_to_the_search(&tui, &case);
    }
    for text in read.withdrawn() {
        assert!(
            !shown.contains(text),
            "{case}: {text} is shown after Esc\n{shown}"
        );
    }
    finish_financials_review(tui, server);
}

/// A read that is no refusal (a 5xx or a 429 whose body breaks, so that the
/// client's retry proves it read the status; no answer; a reset) keeps what
/// the view showed, also when it is cancelled with Esc.
#[cfg(target_os = "linux")]
async fn assert_no_refusal_keeps_the_content(read: PendingRead, answer: OtherAnswer) {
    let Some((tui, answers, capture, server)) = read.open().await else {
        return;
    };
    let case = format!("{read:?} answered {answer:?}");
    let path = read.path();
    let before = FinancialAnswers::requests(&capture, &path);
    match answer {
        OtherAnswer::Failed(status) => answers.script(
            &path,
            [
                Step::Broken(
                    StatusCode::from_u16(status).unwrap(),
                    BrokenBody::LostInTransit,
                ),
                Step::Hang,
            ],
        ),
        OtherAnswer::Timeout => answers.script(&path, [Step::Hang]),
        OtherAnswer::Reset => answers.script(&path, [Step::Reset]),
        OtherAnswer::Refused(_) => unreachable!("a control is no refusal"),
    }
    tui.send(read.key());
    let mut shown = match answer {
        OtherAnswer::Reset => tui.wait_for(&format!("{case}: the failure"), |screen| {
            status_line(screen).contains(" failed: ")
        }),
        _ => {
            let requests = if matches!(answer, OtherAnswer::Failed(_)) {
                2
            } else {
                1
            };
            tui.wait_for(&format!("{case}: the request sent"), |_| {
                FinancialAnswers::requests(&capture, &path) >= before + requests
            });
            tui.send(b"\x1b");
            tui.wait_for(&format!("{case}: Esc"), |screen| {
                status_line(screen).contains("cancelled")
                    || screen.contains("verification cancelled")
            })
        }
    };
    if read == PendingRead::Caller {
        shown = back_to_the_search(&tui, &case);
    }
    for text in read.shown() {
        assert!(shown.contains(text), "{case}: {text} was dropped\n{shown}");
    }
    finish_financials_review(tui, server);
}

/// A statement or fact refresh refused on its first attempt, whose body is
/// lost in transit, and served on the client's retry: the served answer is
/// shown, and Back reads the parent the refusal withdrew (the list above the
/// statement, the statement above the fact) again instead of showing its
/// cached copy; here that read is withheld with 451.
#[cfg(target_os = "linux")]
async fn assert_served_retry_reads_the_parent_again(read: PendingRead, status: u16) {
    let Some((tui, answers, capture, server)) = read.open().await else {
        return;
    };
    let case = format!("{read:?} refused with {status}, then served on the retry");
    let path = read.path();
    let attempts = FinancialAnswers::requests(&capture, &path);
    answers.script(
        &path,
        [
            Step::Broken(
                StatusCode::from_u16(status).unwrap(),
                BrokenBody::LostInTransit,
            ),
            Step::Serve,
        ],
    );
    let served = |screen: &str| match read {
        PendingRead::Statement => {
            screen.contains("┌ statement · income_statement") && screen.contains("42100000")
        }
        _ => screen.contains("│amount               -346000"),
    };
    tui.send(b"r");
    tui.wait_for(&format!("{case}: the served retry"), |screen| {
        let status = status_line(screen);
        FinancialAnswers::requests(&capture, &path) >= attempts + 2
            && served(screen)
            && !status.contains('…')
            && !status.contains("failed")
            && !status.contains("refused with")
    });
    let (parent, withdrawn): (String, &[&str]) = match read {
        PendingRead::Statement => (
            format!("/v1/companies/{COMPANY_ID}/financials"),
            &[
                "fin_1wyzs612stap7h8rxj62kdtn2v",
                "fin_1c4f7j0n3r6v9z2b5e8h1m4q7t",
            ],
        ),
        _ => (
            format!("/v1/financials/{INCOME_STATEMENT_ID}"),
            &["-346000", "42100000"],
        ),
    };
    let before = FinancialAnswers::requests(&capture, &parent);
    answers.script(
        &parent,
        [Step::Refuse(StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS)],
    );
    tui.send(b"\x1b");
    let shown = tui.wait_for(
        &format!("{case}: Back shows the parent the refusal withdrew without reading it again"),
        |screen| {
            FinancialAnswers::requests(&capture, &parent) > before
                && screen.contains("Withheld (451)")
        },
    );
    for text in withdrawn {
        assert!(
            !shown.contains(text),
            "{case}: {text} is shown after Back\n{shown}"
        );
    }
    finish_financials_review(tui, server);
}

macro_rules! pending_refusal_cases {
    ($($name:ident: $read:ident, $status:expr;)*) => {$(
        #[cfg(target_os = "linux")]
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn $name() {
            assert_refusal_withdraws_before_the_read_ends(PendingRead::$read, $status).await;
        }
    )*};
}

macro_rules! pending_control_cases {
    ($($name:ident: $read:ident, $answer:expr;)*) => {$(
        #[cfg(target_os = "linux")]
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn $name() {
            assert_no_refusal_keeps_the_content(PendingRead::$read, $answer).await;
        }
    )*};
}

macro_rules! served_retry_cases {
    ($($name:ident: $read:ident, $status:expr;)*) => {$(
        #[cfg(target_os = "linux")]
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn $name() {
            assert_served_retry_reads_the_parent_again(PendingRead::$read, $status).await;
        }
    )*};
}

pending_refusal_cases! {
    search_refused_401_withdraws_before_its_read_ends: Search, 401;
    search_refused_403_withdraws_before_its_read_ends: Search, 403;
    search_refused_404_withdraws_before_its_read_ends: Search, 404;
    search_refused_451_withdraws_before_its_read_ends: Search, 451;
    resolve_refused_401_withdraws_before_its_read_ends: Resolve, 401;
    resolve_refused_403_withdraws_before_its_read_ends: Resolve, 403;
    resolve_refused_404_withdraws_before_its_read_ends: Resolve, 404;
    resolve_refused_451_withdraws_before_its_read_ends: Resolve, 451;
    company_refused_401_withdraws_before_its_read_ends: Company, 401;
    company_refused_403_withdraws_before_its_read_ends: Company, 403;
    company_refused_404_withdraws_before_its_read_ends: Company, 404;
    company_refused_451_withdraws_before_its_read_ends: Company, 451;
    officers_refused_401_withdraws_before_its_read_ends: Officers, 401;
    officers_refused_403_withdraws_before_its_read_ends: Officers, 403;
    officers_refused_404_withdraws_before_its_read_ends: Officers, 404;
    officers_refused_451_withdraws_before_its_read_ends: Officers, 451;
    document_refused_401_withdraws_before_its_read_ends: Document, 401;
    document_refused_403_withdraws_before_its_read_ends: Document, 403;
    document_refused_404_withdraws_before_its_read_ends: Document, 404;
    document_refused_451_withdraws_before_its_read_ends: Document, 451;
    ownership_refused_401_withdraws_before_its_read_ends: Ownership, 401;
    ownership_refused_403_withdraws_before_its_read_ends: Ownership, 403;
    ownership_refused_404_withdraws_before_its_read_ends: Ownership, 404;
    ownership_refused_451_withdraws_before_its_read_ends: Ownership, 451;
    list_refused_401_withdraws_before_its_read_ends: List, 401;
    list_refused_403_withdraws_before_its_read_ends: List, 403;
    list_refused_404_withdraws_before_its_read_ends: List, 404;
    list_refused_451_withdraws_before_its_read_ends: List, 451;
    statement_refused_401_withdraws_before_its_read_ends: Statement, 401;
    statement_refused_403_withdraws_before_its_read_ends: Statement, 403;
    statement_refused_404_withdraws_before_its_read_ends: Statement, 404;
    statement_refused_451_withdraws_before_its_read_ends: Statement, 451;
    fact_refused_401_withdraws_before_its_read_ends: Fact, 401;
    fact_refused_403_withdraws_before_its_read_ends: Fact, 403;
    fact_refused_404_withdraws_before_its_read_ends: Fact, 404;
    fact_refused_451_withdraws_before_its_read_ends: Fact, 451;
    caller_refused_401_withdraws_before_its_read_ends: Caller, 401;
}

pending_control_cases! {
    search_failing_503_keeps_its_content_while_pending: Search, OtherAnswer::Failed(503);
    search_failing_429_keeps_its_content_while_pending: Search, OtherAnswer::Failed(429);
    search_unanswered_keeps_its_content_when_cancelled: Search, OtherAnswer::Timeout;
    search_reset_keeps_its_content: Search, OtherAnswer::Reset;
    resolve_failing_503_keeps_its_content_while_pending: Resolve, OtherAnswer::Failed(503);
    resolve_failing_429_keeps_its_content_while_pending: Resolve, OtherAnswer::Failed(429);
    resolve_unanswered_keeps_its_content_when_cancelled: Resolve, OtherAnswer::Timeout;
    resolve_reset_keeps_its_content: Resolve, OtherAnswer::Reset;
    company_failing_503_keeps_its_content_while_pending: Company, OtherAnswer::Failed(503);
    company_failing_429_keeps_its_content_while_pending: Company, OtherAnswer::Failed(429);
    company_unanswered_keeps_its_content_when_cancelled: Company, OtherAnswer::Timeout;
    company_reset_keeps_its_content: Company, OtherAnswer::Reset;
    officers_failing_503_keeps_its_content_while_pending: Officers, OtherAnswer::Failed(503);
    officers_failing_429_keeps_its_content_while_pending: Officers, OtherAnswer::Failed(429);
    officers_unanswered_keeps_its_content_when_cancelled: Officers, OtherAnswer::Timeout;
    officers_reset_keeps_its_content: Officers, OtherAnswer::Reset;
    document_failing_503_keeps_its_content_while_pending: Document, OtherAnswer::Failed(503);
    document_failing_429_keeps_its_content_while_pending: Document, OtherAnswer::Failed(429);
    document_unanswered_keeps_its_content_when_cancelled: Document, OtherAnswer::Timeout;
    document_reset_keeps_its_content: Document, OtherAnswer::Reset;
    ownership_failing_503_keeps_its_content_while_pending: Ownership, OtherAnswer::Failed(503);
    ownership_failing_429_keeps_its_content_while_pending: Ownership, OtherAnswer::Failed(429);
    ownership_unanswered_keeps_its_content_when_cancelled: Ownership, OtherAnswer::Timeout;
    ownership_reset_keeps_its_content: Ownership, OtherAnswer::Reset;
    list_failing_503_keeps_its_content_while_pending: List, OtherAnswer::Failed(503);
    list_failing_429_keeps_its_content_while_pending: List, OtherAnswer::Failed(429);
    list_unanswered_keeps_its_content_when_cancelled: List, OtherAnswer::Timeout;
    list_reset_keeps_its_content: List, OtherAnswer::Reset;
    statement_failing_503_keeps_its_content_while_pending: Statement, OtherAnswer::Failed(503);
    statement_failing_429_keeps_its_content_while_pending: Statement, OtherAnswer::Failed(429);
    statement_unanswered_keeps_its_content_when_cancelled: Statement, OtherAnswer::Timeout;
    statement_reset_keeps_its_content: Statement, OtherAnswer::Reset;
    fact_failing_503_keeps_its_content_while_pending: Fact, OtherAnswer::Failed(503);
    fact_failing_429_keeps_its_content_while_pending: Fact, OtherAnswer::Failed(429);
    fact_unanswered_keeps_its_content_when_cancelled: Fact, OtherAnswer::Timeout;
    fact_reset_keeps_its_content: Fact, OtherAnswer::Reset;
    caller_failing_503_keeps_its_content_while_pending: Caller, OtherAnswer::Failed(503);
    caller_failing_429_keeps_its_content_while_pending: Caller, OtherAnswer::Failed(429);
    caller_unanswered_keeps_its_content_when_cancelled: Caller, OtherAnswer::Timeout;
    caller_reset_keeps_its_content: Caller, OtherAnswer::Reset;
}

served_retry_cases! {
    statement_refused_401_then_served_reads_its_parent_again: Statement, 401;
    statement_refused_403_then_served_reads_its_parent_again: Statement, 403;
    statement_refused_404_then_served_reads_its_parent_again: Statement, 404;
    statement_refused_451_then_served_reads_its_parent_again: Statement, 451;
    fact_refused_401_then_served_reads_its_parent_again: Fact, 401;
    fact_refused_403_then_served_reads_its_parent_again: Fact, 403;
    fact_refused_404_then_served_reads_its_parent_again: Fact, 404;
    fact_refused_451_then_served_reads_its_parent_again: Fact, 451;
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn served_fact_retries_restore_every_withdrawn_parent() {
    let Some((tui, answers, capture, server)) = PendingRead::Fact.open().await else {
        return;
    };
    let path = PendingRead::Fact.path();
    for _ in 0..2 {
        let before = FinancialAnswers::requests(&capture, &path);
        answers.script(
            &path,
            [
                Step::Broken(StatusCode::FORBIDDEN, BrokenBody::LostInTransit),
                Step::Serve,
            ],
        );
        tui.send(b"r");
        tui.wait_for("fresh fact retry", |screen| {
            FinancialAnswers::requests(&capture, &path) == before + 2
                && settled(screen)
                && screen.contains("│amount               -346000")
        });
    }
    for (key, header, text, level) in [
        ("\x1b", "┌ line ·", "-346000", Some(PendingRead::Statement)),
        ("\x1b", "┌ statement ·", "42100000", None),
        (
            "\x1b",
            "┌ financials ·",
            INCOME_STATEMENT_ID,
            Some(PendingRead::List),
        ),
    ] {
        let parent = level.map(|read| {
            let path = read.path();
            let before = FinancialAnswers::requests(&capture, &path);
            (path, before)
        });
        tui.send(key.as_bytes());
        tui.wait_for("the served parent on Back", |screen| {
            screen.contains(header) && screen.contains(text) && settled(screen)
        });
        if let Some((path, before)) = parent {
            assert_eq!(FinancialAnswers::requests(&capture, &path), before + 1);
        }
    }
    finish_financials_review(tui, server);
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn served_caller_retry_returns_to_authentication() {
    let Some((tui, answers, capture, server)) = PendingRead::Caller.open().await else {
        return;
    };
    let path = PendingRead::Caller.path();
    let before = FinancialAnswers::requests(&capture, &path);
    answers.script(
        &path,
        [
            Step::Broken(StatusCode::UNAUTHORIZED, BrokenBody::LostInTransit),
            Step::Serve,
        ],
    );
    tui.send(b"a");
    tui.wait_for("the newly authenticated caller", |screen| {
        FinancialAnswers::requests(&capture, &path) == before + 2
            && settled(screen)
            && screen.contains("┌ authentication")
            && screen.contains("authenticated")
    });
    let screen = back_to_the_search(&tui, "served caller retry");
    assert!(!screen.contains("Example Robotics Oy"));
    finish_financials_review(tui, server);
}

/// A fact refresh refused with 401, 403 or 404 on its first attempt, whose
/// body is lost in transit, and served on the client's retry. That refusal
/// drops the statement and the list above the fact, so both are read again
/// on the way back: Back from the fact reads the statement at its line, and
/// Back from the statement reads the list. The list's screen is not left
/// without a list.
#[cfg(target_os = "linux")]
async fn assert_served_fact_retry_reads_the_list_again(status: u16) {
    let read = PendingRead::Fact;
    let Some((tui, answers, capture, server)) = read.open().await else {
        return;
    };
    let case = format!("a fact refused with {status}, then served on the retry");
    let path = read.path();
    let attempts = FinancialAnswers::requests(&capture, &path);
    answers.script(
        &path,
        [
            Step::Broken(
                StatusCode::from_u16(status).unwrap(),
                BrokenBody::LostInTransit,
            ),
            Step::Serve,
        ],
    );
    tui.send(b"r");
    tui.wait_for(&format!("{case}: the served retry"), |screen| {
        FinancialAnswers::requests(&capture, &path) >= attempts + 2
            && screen.contains("│amount               -346000")
            && settled(screen)
            && !status_line(screen).contains("failed")
    });
    let statement = format!("/v1/financials/{INCOME_STATEMENT_ID}");
    let list = format!("/v1/companies/{COMPANY_ID}/financials");
    let statements = FinancialAnswers::requests(&capture, &statement);
    tui.send(b"\x1b");
    tui.wait_for(
        &format!("{case}: Back reads the statement again, at the line"),
        |screen| {
            FinancialAnswers::requests(&capture, &statement) > statements
                && screen.contains("┌ line · operating_profit")
                && settled(screen)
        },
    );
    tui.send(b"\x1b");
    tui.wait_for(&format!("{case}: Back shows the statement"), |screen| {
        screen.contains("┌ statement · income_statement") && settled(screen)
    });
    let lists = FinancialAnswers::requests(&capture, &list);
    tui.send(b"\x1b");
    tui.wait_for(
        &format!("{case}: Back from the statement reads the list the refusal withdrew"),
        |screen| {
            FinancialAnswers::requests(&capture, &list) > lists
                && screen.contains("┌ financials · Example Robotics Oy · 4 statements")
                && settled(screen)
        },
    );
    finish_financials_review(tui, server);
}

macro_rules! served_fact_retry_cases {
    ($($name:ident: $status:expr;)*) => {$(
        #[cfg(target_os = "linux")]
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn $name() {
            assert_served_fact_retry_reads_the_list_again($status).await;
        }
    )*};
}

served_fact_retry_cases! {
    fact_refused_401_then_served_reads_the_list_again_from_its_statement: 401;
    fact_refused_403_then_served_reads_the_list_again_from_its_statement: 403;
    fact_refused_404_then_served_reads_the_list_again_from_its_statement: 404;
}

/// A caller check opened with `a` whose first answer is a 401 with its body
/// lost in transit, served on the client's retry. The refusal takes the
/// previous caller's results, and the check ends on its own screen with the
/// verified caller, not on a company screen with no company.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn caller_refused_401_then_served_shows_the_verified_caller() {
    let read = PendingRead::Caller;
    let Some((tui, answers, capture, server)) = read.open().await else {
        return;
    };
    let case = "a caller check refused with 401, then served on the retry";
    let path = read.path();
    let attempts = FinancialAnswers::requests(&capture, &path);
    answers.script(
        &path,
        [
            Step::Broken(StatusCode::UNAUTHORIZED, BrokenBody::LostInTransit),
            Step::Serve,
        ],
    );
    tui.send(b"a");
    let shown = tui.wait_for(&format!("{case}: the served retry"), |screen| {
        FinancialAnswers::requests(&capture, &path) >= attempts + 2
            && settled(screen)
            && !status_line(screen).contains("refused with")
    });
    assert!(
        shown.contains("┌ authentication") && shown.contains("authenticated"),
        "{case}: the check did not end on its own screen with the caller\n{shown}"
    );
    let search = back_to_the_search(&tui, case);
    for text in read.withdrawn() {
        assert!(
            !search.contains(text),
            "{case}: {text} is shown after Esc\n{search}"
        );
    }
    finish_financials_review(tui, server);
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_statement_reread_returns_to_an_available_parent() {
    for (status, destination) in [
        (StatusCode::FORBIDDEN, "┌ canonical company"),
        (
            StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS,
            "┌ financials · Example Robotics Oy · 4 statements",
        ),
    ] {
        let Some((tui, answers, capture, server)) = PendingRead::Fact.open().await else {
            return;
        };
        let fact = PendingRead::Fact.path();
        let before = FinancialAnswers::requests(&capture, &fact);
        answers.script(
            &fact,
            [Step::Broken(status, BrokenBody::LostInTransit), Step::Serve],
        );
        tui.send(b"r");
        tui.wait_for("the served fact retry", |screen| {
            FinancialAnswers::requests(&capture, &fact) == before + 2
                && settled(screen)
                && screen.contains("│amount               -346000")
        });

        let statement = PendingRead::Statement.path();
        let reads = FinancialAnswers::requests(&capture, &statement);
        answers.replace(
            &statement,
            StatusCode::SERVICE_UNAVAILABLE,
            financial_refusal(StatusCode::SERVICE_UNAVAILABLE, "service_unavailable"),
        );
        tui.send(b"\x1b");
        let screen = tui.wait_for("the failed statement reread", |screen| {
            FinancialAnswers::requests(&capture, &statement) > reads
                && settled(screen)
                && status_line(screen).contains("failed:")
        });
        assert!(screen.contains(destination), "{status}: {screen}");
        finish_financials_review(tui, server);
    }
}
