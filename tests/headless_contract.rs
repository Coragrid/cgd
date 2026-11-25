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

const RELATIONSHIPS_CSV: &str = "company_id,relation,fact_id,reason,record_state,id,name,namespace,number,stated_name,stated_country,stated_register_label,stated_number\n\
co_014d2pf2dbsqqg28t5cy4tqkff,unit_of,fact_054d2pf2dbsqqg28t5cy4tqkff,,ingested,co_00041061050r3gg28a1c60t3gf,Example Robotics AB,SE,556000-0000,,,,\n\
co_014d2pf2dbsqqg28t5cy4tqkff,unit,,,statement_only,,\"Example Robotics Oy, filial i Sverige\",SE,516400-0000,,,,\n";
const RELATIONSHIPS_TABLE: &str = "company              co_014d2pf2dbsqqg28t5cy4tqkff\n\
requested ID         co_40000000000000000000000000\n\
\n\
ROW     ENTITY         NAME                                     ID OR KEY                     FACT OR REASON\n\
unit of company        Example Robotics AB                      co_00041061050r3gg28a1c60t3gf fact_054d2pf2dbsqqg28t5cy4tqkff\n\
unit    statement_only Example Robotics Oy, filial i Sverige    SE 516400-0000                n/a\n";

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
            "HRB 12345"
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
/// whole; the message names `source_rights_restricted`, which a caller
/// reports with the request ID.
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
            Some(70),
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

const FACT_CSV_HEADER: &str = "fact_id,record,lifecycle,successor_ids,family,field,field_version,subject_id,assertion_kind,valid_time_kind,valid_from,valid_to,asserted_at,status,unit_record_state,unit_id,unit_name,unit_namespace,unit_number,interest_type,holder_type,holder_record_state,holder_id,holder_name,holder_namespace,holder_number,holder_date_of_birth,holder_nationalities,holder_residence_country,ownership_percent,ownership_percent_min,ownership_percent_max,voting_percent,voting_percent_min,voting_percent_max,is_direct,control_basis,binding_rule,binding_rule_version,binding_namespace,binding_number,stated_name,stated_country,stated_register_label,stated_number,event_type,event_effective_at,event_related_fact_id,event_reason,evidence_role,evidence_source_system,evidence_observed_at,evidence_linked_at\n";
const FACT_CSV: &str = concat!(
    "fact_id,record,lifecycle,successor_ids,family,field,field_version,subject_id,assertion_kind,valid_time_kind,valid_from,valid_to,asserted_at,status,unit_record_state,unit_id,unit_name,unit_namespace,unit_number,interest_type,holder_type,holder_record_state,holder_id,holder_name,holder_namespace,holder_number,holder_date_of_birth,holder_nationalities,holder_residence_country,ownership_percent,ownership_percent_min,ownership_percent_max,voting_percent,voting_percent_min,voting_percent_max,is_direct,control_basis,binding_rule,binding_rule_version,binding_namespace,binding_number,stated_name,stated_country,stated_register_label,stated_number,event_type,event_effective_at,event_related_fact_id,event_reason,evidence_role,evidence_source_system,evidence_observed_at,evidence_linked_at\n",
    "fact_034d2pf2dbsqqg28t5cy4tqkff,fact,active,,ownership,ownership.interest,v1,co_014d2pf2dbsqqg28t5cy4tqkff,observed,interval,2019-06,,2026-07-15T07:00:01.000000Z,current,,,,,,shareholding,legal_person,ingested,co_00041061050r3gg28a1c60t3gf,Example Robotics AB,SE,556000-0000,,,,55,,,55,,,true,,se_org_number,1,SE,556000-0000,Example Robotics AB,SE,Bolagsverket,556000-0000,,,,,,,,\n",
    "fact_034d2pf2dbsqqg28t5cy4tqkff,event,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,accepted,2026-07-15T07:00:01.000000Z,,The register states the holding.,,,,\n",
    "fact_034d2pf2dbsqqg28t5cy4tqkff,evidence,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,,primary,official_company_register,2026-07-15T07:00:00.000000Z,2026-07-15T07:00:01.000000Z\n",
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
            format!("{FACT_CSV_HEADER}{expected_record}{}\n", ",".repeat(49))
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

/// No `facts:read` is 403 and exits with the permission code; an unknown or
/// hidden fact is 404 and exits with the not-found code; a source refusal
/// names `source_rights_restricted` and exits 70. Nothing reaches stdout.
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
            70,
            "error: source_rights_restricted: A source of this fact is not cleared for this use.\n",
        ),
    ];
    for (body, exit, message) in cases {
        let status = StatusCode::from_u16(body["status"].as_u64().unwrap() as u16).unwrap();
        let (base_url, _capture, server) = spawn_fixture(FACT_ROUTE, status, body).await;
        for format in ["table", "json", "csv"] {
            let output = run_fact(&base_url, format, COMPANY_INTEREST_FACT_ID);
            assert_eq!(
                output.status.code(),
                Some(exit),
                "{status} {format}: {}",
                stderr(&output)
            );
            assert!(output.stdout.is_empty(), "{status} {format}");
            let diagnostics = stderr(&output);
            assert!(diagnostics.contains(message), "{diagnostics}");
            assert!(diagnostics.contains(&format!("request: {REQUEST_ID}")));
            assert!(!diagnostics.contains("private-secret"));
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
        assert!(diagnostics.contains("Fixture problem"));
        assert!(diagnostics.contains("req_014d2pf2dbsqqg28t5cy4tqkff"));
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
        use std::io::{Read as _, Write as _};
        use std::process::Stdio;

        let (cgd, config_root) =
            configured_cgd_command(base_url, ["tui", "--no-mouse", "--theme", "mono"], &[]);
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

fn isolated_config_root() -> PathBuf {
    let sequence = TEST_DIRECTORY_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("cgd-contract-{}-{sequence}", std::process::id()))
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
