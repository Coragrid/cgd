use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use tower_http::compression::CompressionLayer;

const COMPANY_ID: &str = "co_014d2pf2dbsqqg28t5cy4tqkff";
const DOCUMENT_ID: &str = "doc_014d2pf2dbsqqg28t5cy4tqkff";
const API_KEY: &str = "key_014d2pf2dbsqqg28t5cy4tqkff.private-secret";
static TEST_DIRECTORY_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone)]
struct CapturedRequest {
    method: String,
    path: String,
    authorization: Option<String>,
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

#[derive(Clone, Default)]
struct RetryState {
    capture: Capture,
    attempts: Arc<AtomicU64>,
}

#[derive(Clone, Default)]
struct SlowState {
    entered: Arc<tokio::sync::Notify>,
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
    assert_eq!(request.accept_encoding.as_deref(), Some("gzip"));
    assert!(request.body.is_empty());
    assert!(!stderr(&output).contains("private-secret"));
    assert!(!String::from_utf8_lossy(&output.stdout).contains("private_uuid"));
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
                "name": "Anna Virtanen",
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
    assert_eq!(value["data"][0]["name"], "Anna Virtanen");
    assert_eq!(value["data"][0]["future_public_field"], true);
    let request = capture.one();
    assert_eq!(
        request.path,
        format!("/v1/companies/{COMPANY_ID}/officers?limit=25")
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
        headers: HeaderMap,
        body: Bytes,
    ) -> Json<Value> {
        capture.record(
            "POST",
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
            .route("/v1/companies/search", post(handler))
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
            "--country",
            "fi",
            "--status",
            "active",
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
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, "/v1/companies/search");
    let request: Value = serde_json::from_slice(&request.body).unwrap();
    assert_eq!(request["query"], "Nordic robotics");
    assert_eq!(request["filters"]["countries"], json!(["FI"]));
    assert_eq!(request["filters"]["company_status"], json!(["active"]));
    assert_eq!(request["include"], json!(["profile"]));
    assert_eq!(request["limit"], 25);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn read_only_search_retries_a_retryable_problem_and_replays_the_same_body() {
    async fn handler(
        State(state): State<RetryState>,
        headers: HeaderMap,
        body: Bytes,
    ) -> axum::response::Response {
        state.capture.record(
            "POST",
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
            .route("/v1/companies/search", post(handler))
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

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn headless_signals_cancel_the_in_flight_request_with_exit_130() {
    for signal in ["-INT", "-TERM"] {
        assert_headless_signal(signal).await;
    }
}

#[cfg(unix)]
async fn assert_headless_signal(signal: &str) {
    async fn handler(State(state): State<SlowState>) -> Json<Value> {
        state.entered.notify_one();
        std::future::pending::<Json<Value>>().await
    }

    let state = SlowState::default();
    let (base_url, server) = spawn(
        Router::new()
            .route("/v1/me", get(handler))
            .with_state(state.clone()),
    )
    .await;
    let (mut command, config_root) =
        configured_cgd_command(&base_url, ["auth", "status"], &[("CGD_TIMEOUT", "30s")]);
    let child = command
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), state.entered.notified())
        .await
        .expect("cgd did not start the request");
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
        headers: HeaderMap,
        body: Bytes,
    ) -> (StatusCode, HeaderMap, Json<Value>) {
        capture.record(
            "POST",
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
            .route("/v1/companies/resolve", post(handler))
            .with_state(capture.clone()),
    )
    .await;
    let output = run_cgd(&base_url, ["resolve", "Example Robotics Oy"]);
    server.abort();

    assert_eq!(output.status.code(), Some(7));
    assert!(output.stdout.is_empty());
    let diagnostics = stderr(&output);
    assert!(diagnostics.contains("Request rate limited"));
    assert!(diagnostics.contains("req_014d2pf2dbsqqg28t5cy4tqkff"));
    assert!(!diagnostics.contains("private-secret"));
    let expected_authorization = format!("Bearer {API_KEY}");
    assert_eq!(capture.len(), 2);
    assert_eq!(
        capture.first().authorization.as_deref(),
        Some(expected_authorization.as_str())
    );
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
            status: StatusCode::SERVICE_UNAVAILABLE,
            code: "dependency_unavailable",
            exit: 8,
        },
        ProblemCase {
            status: StatusCode::GATEWAY_TIMEOUT,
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
    assert!(Command::new("kill")
        .args(["-TSTP", &pid])
        .status()
        .unwrap()
        .success());

    loop {
        let process_state = Command::new("ps")
            .args(["-o", "stat=", "-p", &pid])
            .output()
            .unwrap();
        if String::from_utf8_lossy(&process_state.stdout)
            .trim_start()
            .starts_with('T')
        {
            break;
        }
        if Instant::now() >= deadline {
            let _ = Command::new("kill").args(["-KILL", &pid]).status();
            let _ = child.kill();
            panic!("cgd TUI did not suspend");
        }
        thread::sleep(Duration::from_millis(25));
    }

    let script_pid = child.id().to_string();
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
