use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use http::Method;
use reqwest::header::{
    HeaderValue, ACCEPT, ACCEPT_ENCODING, AUTHORIZATION, CONTENT_DISPOSITION, CONTENT_ENCODING,
    CONTENT_TYPE, ETAG, RETRY_AFTER, USER_AGENT,
};
use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use tokio::time;
use url::Url;
use zeroize::Zeroizing;

use super::{
    CallerResource, CompanyBeneficialOwnerPage, CompanyId, CompanyOfficerPage,
    CompanyOwnershipInterestPage, CompanyPage, CompanyRelationshipsResource, CompanyResource,
    DocumentId, DocumentResource, Envelope, EvidenceId, FactId, FactResource, FinancialStatementId,
    FinancialStatementListPage, FinancialStatementQuery, FinancialStatementResource, Problem,
    ResolutionResource, ResolveCompanyRequest, SearchCompaniesRequest, StatementEnvelope,
};
use crate::config::{format_timeout, is_loopback_url, Credential, EffectiveConfig};
use crate::error::CgdError;

const RESPONSE_LIMIT_BYTES: usize = 16 * 1024 * 1024;
const USER_AGENT_VALUE: &str = concat!("cgd/", env!("CARGO_PKG_VERSION"));
const REQUEST_ID_HEADER: &str = "x-request-id";
const JSON_ACCEPT: &str = "application/json, application/problem+json";
const IMAGE_ACCEPT: &str = "image/png, application/problem+json";
const IMAGE_MEDIA_TYPE: &str = "image/png";
const MAX_SAFE_READ_ATTEMPTS: u8 = 2;
const RETRY_BASE_DELAY: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RetryPolicy {
    max_attempts: u8,
}

impl RetryPolicy {
    const IDEMPOTENT_READ: Self = Self {
        max_attempts: MAX_SAFE_READ_ATTEMPTS,
    };

    const fn max_attempts(self) -> u8 {
        self.max_attempts
    }

    const fn permits_retry(self) -> bool {
        self.max_attempts > 1
    }
}

#[derive(Debug)]
struct BufferedResponse {
    status: StatusCode,
    request_id: Option<String>,
    retry_after: Option<HeaderValue>,
    bytes: Vec<u8>,
}

/// State shared by attempts of one JSON read, including its outer timeout.
struct ReadAttempts {
    deadline: Instant,
    refusal: Option<StatusCode>,
    credential_refused: bool,
}

#[derive(Debug)]
pub struct ApiResponse<T> {
    pub value: T,
    pub raw: Value,
    pub request_id: Option<String>,
    pub(crate) prior_refusal: Option<StatusCode>,
}

impl<T> ApiResponse<T> {
    /// A retry must also pass the route's validation before it supersedes a refusal.
    pub(crate) fn validation_error(&self, error: CgdError) -> CgdError {
        match self.prior_refusal {
            Some(status) => refused_by_status(status, error),
            None => error,
        }
    }
}

/// Told the status of a JSON read's response whose status line is a
/// refusal (401, 403, 404 or 451), when the status line arrives and before
/// the body is read, on every attempt of the read. The terminal view uses it
/// to withdraw what the refusal can have withdrawn at once; the command line
/// sets none, so nothing it prints, retries or exits with changes.
#[derive(Clone)]
pub struct RefusalObserver(Arc<dyn Fn(StatusCode) + Send + Sync>);

impl RefusalObserver {
    pub fn new(observe: impl Fn(StatusCode) + Send + Sync + 'static) -> Self {
        Self(Arc::new(observe))
    }
}

#[derive(Clone)]
pub struct CoragridClient {
    http: reqwest::Client,
    base_url: Url,
    credential: Option<Credential>,
    timeout: Duration,
    refusal_observer: Option<RefusalObserver>,
}

impl std::fmt::Debug for CoragridClient {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CoragridClient")
            .field("base_url", &self.base_url)
            .field("credential", &self.credential)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

impl CoragridClient {
    pub fn new(config: &EffectiveConfig) -> Result<Self, CgdError> {
        Self::build(config, true)
    }

    /// A client for a binary resource: it asks for no content coding and
    /// decodes none, so the bytes it reads are the bytes the response's
    /// `ETag` describes. Every decoder is turned off, also one that another
    /// crate of the same build enables on the shared reqwest.
    pub fn for_bytes(config: &EffectiveConfig) -> Result<Self, CgdError> {
        Self::build(config, false)
    }

    fn build(config: &EffectiveConfig, decode: bool) -> Result<Self, CgdError> {
        let connect_timeout = config.timeout.min(Duration::from_secs(10));
        let mut builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(connect_timeout)
            .user_agent(USER_AGENT_VALUE);
        builder = if decode {
            builder.gzip(true)
        } else {
            builder.no_gzip().no_brotli().no_deflate().no_zstd()
        };
        if is_loopback_url(&config.api_base_url) {
            builder = builder.no_proxy();
        }
        let http = builder.build().map_err(|error| {
            CgdError::Internal(format!("cannot initialize the HTTPS client: {error}"))
        })?;
        Ok(Self {
            http,
            base_url: config.api_base_url.clone(),
            credential: config.credential.clone(),
            timeout: config.timeout,
            refusal_observer: None,
        })
    }

    /// This client, telling `observer` of every refusal status its JSON
    /// reads receive, as soon as the status line arrives.
    #[must_use]
    pub fn observing_refusals(&self, observer: RefusalObserver) -> Self {
        Self {
            refusal_observer: Some(observer),
            ..self.clone()
        }
    }

    pub async fn caller(&self) -> Result<ApiResponse<Envelope<CallerResource>>, CgdError> {
        self.send(Method::GET, "v1/me", None, RetryPolicy::IDEMPOTENT_READ)
            .await
    }

    pub async fn resolve(
        &self,
        request: &ResolveCompanyRequest,
    ) -> Result<ApiResponse<Envelope<ResolutionResource>>, CgdError> {
        self.send(
            Method::QUERY,
            "v1/companies/resolve",
            Some(serialize_body(request)?),
            RetryPolicy::IDEMPOTENT_READ,
        )
        .await
    }

    pub async fn get_company(
        &self,
        company_id: &CompanyId,
    ) -> Result<ApiResponse<Envelope<CompanyResource>>, CgdError> {
        self.send(
            Method::GET,
            &format!("v1/companies/{company_id}"),
            None,
            RetryPolicy::IDEMPOTENT_READ,
        )
        .await
    }

    pub async fn get_company_officers(
        &self,
        company_id: &CompanyId,
        limit: u16,
    ) -> Result<ApiResponse<CompanyOfficerPage>, CgdError> {
        self.send(
            Method::GET,
            &format!("v1/companies/{company_id}/officers?limit={limit}"),
            None,
            RetryPolicy::IDEMPOTENT_READ,
        )
        .await
    }

    pub async fn get_company_ownership(
        &self,
        company_id: &CompanyId,
        limit: u16,
    ) -> Result<ApiResponse<CompanyOwnershipInterestPage>, CgdError> {
        self.send(
            Method::GET,
            &format!("v1/companies/{company_id}/ownership?limit={limit}"),
            None,
            RetryPolicy::IDEMPOTENT_READ,
        )
        .await
    }

    pub async fn get_company_beneficial_owners(
        &self,
        company_id: &CompanyId,
        limit: u16,
    ) -> Result<ApiResponse<CompanyBeneficialOwnerPage>, CgdError> {
        self.send(
            Method::GET,
            &format!("v1/companies/{company_id}/beneficial-owners?limit={limit}"),
            None,
            RetryPolicy::IDEMPOTENT_READ,
        )
        .await
    }

    pub async fn get_company_relationships(
        &self,
        company_id: &CompanyId,
        limit: u16,
    ) -> Result<ApiResponse<CompanyRelationshipsResource>, CgdError> {
        self.send(
            Method::GET,
            &format!("v1/companies/{company_id}/relationships?limit={limit}"),
            None,
            RetryPolicy::IDEMPOTENT_READ,
        )
        .await
    }

    /// The company's statement list: `limit` always, each filter only when
    /// given, under the API's own parameter names.
    pub async fn get_company_financials(
        &self,
        company_id: &CompanyId,
        query: &FinancialStatementQuery,
    ) -> Result<ApiResponse<FinancialStatementListPage>, CgdError> {
        // Finished before the request: the serializer is not `Send`, and the
        // terminal UI reads the list from a spawned task.
        let parameters = {
            let mut parameters = url::form_urlencoded::Serializer::new(String::new());
            parameters.append_pair("limit", &query.limit.to_string());
            if let Some(kind) = query.kind.as_deref() {
                parameters.append_pair("kind", kind);
            }
            if let Some(scope) = query.reporting_scope.as_ref() {
                parameters.append_pair("reporting_scope", scope.as_str());
            }
            if let Some(year) = query.fiscal_year_from {
                parameters.append_pair("fiscal_year_from", &year.to_string());
            }
            if let Some(year) = query.fiscal_year_to {
                parameters.append_pair("fiscal_year_to", &year.to_string());
            }
            parameters.finish()
        };
        self.send(
            Method::GET,
            &format!("v1/companies/{company_id}/financials?{parameters}"),
            None,
            RetryPolicy::IDEMPOTENT_READ,
        )
        .await
    }

    pub async fn get_financial_statement(
        &self,
        financial_id: &FinancialStatementId,
    ) -> Result<ApiResponse<Envelope<FinancialStatementResource>>, CgdError> {
        // Its envelope, as every object of the statement, is read from a
        // JSON object only.
        let response: ApiResponse<StatementEnvelope> = self
            .send(
                Method::GET,
                &format!("v1/financials/{financial_id}"),
                None,
                RetryPolicy::IDEMPOTENT_READ,
            )
            .await?;
        Ok(ApiResponse {
            value: Envelope {
                data: response.value.data,
            },
            raw: response.raw,
            request_id: response.request_id,
            prior_refusal: response.prior_refusal,
        })
    }

    pub async fn get_fact(
        &self,
        fact_id: &FactId,
    ) -> Result<ApiResponse<Envelope<FactResource>>, CgdError> {
        self.send(
            Method::GET,
            &format!("v1/facts/{fact_id}"),
            None,
            RetryPolicy::IDEMPOTENT_READ,
        )
        .await
    }

    pub async fn get_document_metadata(
        &self,
        document_id: &DocumentId,
    ) -> Result<ApiResponse<Envelope<DocumentResource>>, CgdError> {
        self.send(
            Method::GET,
            &format!("v1/documents/{document_id}"),
            None,
            RetryPolicy::IDEMPOTENT_READ,
        )
        .await
    }

    /// The evidence image of one entry of one fact, streamed into `sink`:
    /// `highlight` and `dpr` are sent only when given. Only a `200` of
    /// `image/png` with a strong SHA-256 `ETag`, no content coding and at
    /// most the response limit is read, and its bytes must hash to that
    /// `ETag`; a problem answers as on the JSON routes.
    pub async fn get_fact_evidence_image<S: ByteSink>(
        &self,
        fact_id: &FactId,
        evidence_id: &EvidenceId,
        query: &EvidenceImageQuery,
        sink: &mut S,
    ) -> Result<ImageResponse, CgdError> {
        let mut parameters = url::form_urlencoded::Serializer::new(String::new());
        if let Some(highlight) = query.highlight {
            parameters.append_pair("highlight", highlight);
        }
        if let Some(dpr) = query.dpr {
            parameters.append_pair("dpr", &dpr.to_string());
        }
        let parameters = parameters.finish();
        let mut path = format!("v1/facts/{fact_id}/evidence/{evidence_id}/image");
        if !parameters.is_empty() {
            path.push('?');
            path.push_str(&parameters);
        }
        let credential = self.credential()?;
        let url = self.url(&path)?;
        let deadline = Instant::now() + self.timeout;
        let filename = format!("{fact_id}-{evidence_id}.png");
        let operation = self.download(
            url,
            &filename,
            credential,
            RetryPolicy::IDEMPOTENT_READ,
            deadline,
            sink,
        );
        match time::timeout_at(time::Instant::from_std(deadline), operation).await {
            Ok(result) => result,
            Err(_) => Err(self.deadline_error()),
        }
    }

    pub async fn search(
        &self,
        request: &SearchCompaniesRequest,
    ) -> Result<ApiResponse<CompanyPage>, CgdError> {
        self.send(
            Method::QUERY,
            "v1/companies/search",
            Some(serialize_body(request)?),
            RetryPolicy::IDEMPOTENT_READ,
        )
        .await
    }

    async fn send<T>(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
        retry_policy: RetryPolicy,
    ) -> Result<ApiResponse<T>, CgdError>
    where
        T: DeserializeOwned,
    {
        let credential = self.credential()?;
        let url = self.url(path)?;
        let deadline = Instant::now() + self.timeout;
        let mut attempts = ReadAttempts {
            deadline,
            refusal: None,
            credential_refused: false,
        };
        let operation = self.execute(method, url, body, credential, retry_policy, &mut attempts);
        let result = match time::timeout_at(time::Instant::from_std(deadline), operation).await {
            Ok(result) => result,
            Err(_) => Err(self.deadline_error()),
        };
        // An unsuccessful identity check cannot undo a credential rejection.
        // Other resources keep their documented last-refusal ordering.
        let refusal = if path == "v1/me" && attempts.credential_refused {
            Some(StatusCode::UNAUTHORIZED)
        } else {
            attempts.refusal
        };
        match (refusal, result) {
            (Some(status), Err(error)) => Err(refused_by_status(status, error)),
            (Some(status), Ok(mut response)) => {
                response.prior_refusal = Some(status);
                Ok(response)
            }
            (_, result) => result,
        }
    }

    fn credential(&self) -> Result<&Credential, CgdError> {
        self.credential.as_ref().ok_or_else(|| {
            CgdError::Authentication(
                "authentication required; set CORAGRID_API_KEY or CORAGRID_ACCESS_TOKEN, or configure credential_ref"
                    .to_owned(),
            )
        })
    }

    fn url(&self, path: &str) -> Result<Url, CgdError> {
        self.base_url.join(path).map_err(|error| {
            CgdError::Internal(format!("cannot construct the Coragrid API URL: {error}"))
        })
    }

    fn deadline_error(&self) -> CgdError {
        CgdError::Timeout(format!(
            "Coragrid API request exceeded {}",
            format_timeout(self.timeout)
        ))
    }

    /// A request with the credential, the user agent and `accept`.
    fn authorized_request(
        &self,
        method: Method,
        url: Url,
        credential: &Credential,
        accept: &'static str,
    ) -> Result<reqwest::RequestBuilder, CgdError> {
        let bearer = Zeroizing::new(format!("Bearer {}", credential.bearer()));
        let mut authorization = HeaderValue::from_str(&bearer).map_err(|_| {
            CgdError::Authentication("the configured credential is malformed".to_owned())
        })?;
        authorization.set_sensitive(true);
        Ok(self
            .http
            .request(method, url)
            .header(ACCEPT, accept)
            .header(USER_AGENT, USER_AGENT_VALUE)
            .header(AUTHORIZATION, authorization))
    }

    async fn execute<T>(
        &self,
        method: Method,
        url: Url,
        body: Option<Vec<u8>>,
        credential: &Credential,
        retry_policy: RetryPolicy,
        read: &mut ReadAttempts,
    ) -> Result<ApiResponse<T>, CgdError>
    where
        T: DeserializeOwned,
    {
        let deadline = read.deadline;
        let attempts = retry_policy.max_attempts();
        for attempt in 1..=attempts {
            let mut request =
                self.authorized_request(method.clone(), url.clone(), credential, JSON_ACCEPT)?;
            if let Some(body) = body.as_ref() {
                request = request
                    .header(CONTENT_TYPE, "application/json")
                    .body(body.clone());
            }

            let response = match request.send().await {
                Ok(response) => response,
                Err(error)
                    if retry_policy.permits_retry() && attempt < attempts && error.is_connect() =>
                {
                    let delay = jittered_backoff(attempt);
                    if sleep_within_deadline(delay, deadline).await {
                        continue;
                    }
                    return Err(CgdError::Transport(format!(
                        "cannot reach the Coragrid API: {error}"
                    )));
                }
                Err(error) if error.is_timeout() => {
                    return Err(CgdError::Timeout(
                        "Coragrid API request timed out".to_owned(),
                    ));
                }
                Err(error) => {
                    return Err(CgdError::Transport(format!(
                        "cannot reach the Coragrid API: {error}"
                    )));
                }
            };

            if matches!(response.status().as_u16(), 401 | 403 | 404 | 451) {
                read.refusal = Some(response.status());
                read.credential_refused |= response.status() == StatusCode::UNAUTHORIZED;
                if let Some(RefusalObserver(observe)) = &self.refusal_observer {
                    observe(response.status());
                }
            }
            let response = match buffer_response(response).await {
                Ok(response) => response,
                Err(error)
                    if retry_policy.permits_retry()
                        && attempt < attempts
                        && matches!(error, CgdError::Transport(_)) =>
                {
                    let delay = jittered_backoff(attempt);
                    if sleep_within_deadline(delay, deadline).await {
                        continue;
                    }
                    return Err(error);
                }
                Err(error) => return Err(error),
            };

            if retry_policy.permits_retry()
                && attempt < attempts
                && response_is_retryable(&response)
            {
                let delay = response
                    .retry_after
                    .as_ref()
                    .and_then(|value| parse_retry_after(value, SystemTime::now()))
                    .unwrap_or_else(|| jittered_backoff(attempt));
                if sleep_within_deadline(delay, deadline).await {
                    continue;
                }
            }
            return decode_response(response);
        }
        Err(CgdError::Internal(
            "HTTP retry loop ended without a response".to_owned(),
        ))
    }

    /// `execute` for a binary resource, within one deadline: a failed
    /// connection and a `200` body that fails while it is read are retried
    /// once, and so is a complete retryable problem that matches the
    /// response's status and request ID (a `429` only as `rate_limited`,
    /// never `quota_exceeded`); a `200` streams into `sink`, which starts
    /// afresh for each transfer.
    /// `filename` is the name the `200`'s `Content-Disposition` gives the
    /// image asked for.
    async fn download<S: ByteSink>(
        &self,
        url: Url,
        filename: &str,
        credential: &Credential,
        retry_policy: RetryPolicy,
        deadline: Instant,
        sink: &mut S,
    ) -> Result<ImageResponse, CgdError> {
        let attempts = retry_policy.max_attempts();
        for attempt in 1..=attempts {
            let may_retry = retry_policy.permits_retry() && attempt < attempts;
            let request = self
                .authorized_request(Method::GET, url.clone(), credential, IMAGE_ACCEPT)?
                .header(ACCEPT_ENCODING, "identity");
            let response = match request.send().await {
                Ok(response) => response,
                Err(error) if may_retry && error.is_connect() => {
                    if sleep_within_deadline(jittered_backoff(attempt), deadline).await {
                        continue;
                    }
                    return Err(CgdError::Transport(format!(
                        "cannot reach the Coragrid API: {error}"
                    )));
                }
                Err(error) if error.is_timeout() => {
                    return Err(CgdError::Timeout(
                        "Coragrid API request timed out".to_owned(),
                    ));
                }
                Err(error) => {
                    return Err(CgdError::Transport(format!(
                        "cannot reach the Coragrid API: {error}"
                    )));
                }
            };

            if response.status() != StatusCode::OK {
                let status = response.status();
                let request_id = header_text(&response, REQUEST_ID_HEADER);
                // A problem cut off in transit cannot say whether it may be
                // retried, so it is not: its status answers alone.
                let response = match buffer_response(response).await {
                    Ok(response) => response,
                    Err(CgdError::Transport(message)) => {
                        return Err(status_error(
                            status,
                            request_id.as_deref(),
                            &format!("; its problem body was cut off ({message})"),
                        ));
                    }
                    Err(error) => return Err(error),
                };
                let delay = response
                    .retry_after
                    .as_ref()
                    .and_then(|value| parse_retry_after(value, SystemTime::now()));
                let error = response_error(response);
                if may_retry
                    && let CgdError::Api(problem) = &error
                    && matches!(problem.status, 408 | 429 | 502 | 503 | 504)
                    && problem.retryable
                    && problem.code != "quota_exceeded"
                    && (problem.status != 429 || problem.code == "rate_limited")
                    && sleep_within_deadline(
                        delay.unwrap_or_else(|| jittered_backoff(attempt)),
                        deadline,
                    )
                    .await
                {
                    continue;
                }
                return Err(error);
            }

            let headers = image_headers(&response, filename)?;
            sink.restart()?;
            match stream_body(response, sink).await {
                Ok((byte_size, sha256)) => {
                    if sha256 != headers.etag {
                        return Err(CgdError::Decode(format!(
                            "evidence image bytes do not match the response ETag (SHA-256 {sha256}, ETag {}); nothing was saved",
                            headers.etag
                        )));
                    }
                    return Ok(ImageResponse {
                        byte_size,
                        sha256,
                        media_type: IMAGE_MEDIA_TYPE.to_owned(),
                        request_id: headers.request_id,
                    });
                }
                Err(error) if may_retry && matches!(error, CgdError::Transport(_)) => {
                    if sleep_within_deadline(jittered_backoff(attempt), deadline).await {
                        continue;
                    }
                    return Err(error);
                }
                Err(error) => return Err(error),
            }
        }
        Err(CgdError::Internal(
            "HTTP retry loop ended without a response".to_owned(),
        ))
    }
}

/// The parameters of an evidence image request; each is sent only when
/// given, so the API's defaults apply otherwise.
#[derive(Debug, Clone, Copy, Default)]
pub struct EvidenceImageQuery {
    /// `box` or `none`.
    pub highlight: Option<&'static str>,
    /// 1, 2 or 3.
    pub dpr: Option<u8>,
}

/// Where the bytes of a binary response go while they arrive.
pub trait ByteSink {
    /// Starts the body afresh: before the first chunk of a transfer,
    /// including a retried one.
    fn restart(&mut self) -> std::io::Result<()>;

    fn write_chunk(&mut self, chunk: &[u8]) -> std::io::Result<()>;
}

/// A delivered evidence image whose bytes hash to the response's `ETag`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageResponse {
    pub byte_size: u64,
    /// Lowercase hexadecimal, equal to the `ETag`.
    pub sha256: String,
    pub media_type: String,
    pub request_id: Option<String>,
}

/// What a `200` must state before any of its bytes is kept.
struct ImageHeaders {
    /// The SHA-256 the strong `ETag` names, in lowercase hexadecimal.
    etag: String,
    request_id: Option<String>,
}

/// Refuses a `200` that is larger than the response limit by its
/// `Content-Length`, is not `image/png`, names any `Content-Encoding` (the
/// route sends none, whatever its value), carries no strong SHA-256 `ETag`
/// to verify the bytes against, or whose `Content-Disposition` is not
/// `inline` with `filename`, the image asked for. The name only identifies
/// the image; no file is named after it.
fn image_headers(response: &reqwest::Response, filename: &str) -> Result<ImageHeaders, CgdError> {
    if let Some(length) = response.content_length()
        && length > RESPONSE_LIMIT_BYTES as u64
    {
        return Err(response_limit_error());
    }
    let headers = response.headers();
    let text = |name: &str| {
        headers
            .get(name)
            .map(|value| String::from_utf8_lossy(value.as_bytes()).trim().to_owned())
    };
    let content_type = text(CONTENT_TYPE.as_str()).unwrap_or_default();
    let media_type = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if media_type != IMAGE_MEDIA_TYPE {
        return Err(CgdError::Decode(format!(
            "the evidence image response is not {IMAGE_MEDIA_TYPE} but {:?}",
            content_type
        )));
    }
    if headers.contains_key(CONTENT_ENCODING) {
        let codings = headers
            .get_all(CONTENT_ENCODING)
            .iter()
            .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(CgdError::Decode(format!(
            "the evidence image response names a Content-Encoding ({codings:?}), which the route never sends; its bytes were not read"
        )));
    }
    let disposition = text(CONTENT_DISPOSITION.as_str());
    if disposition.as_deref() != Some(format!("inline; filename=\"{filename}\"").as_str()) {
        return Err(CgdError::Decode(format!(
            "the evidence image response does not name the image asked for, {filename} (Content-Disposition {:?}); its bytes were not read",
            disposition.unwrap_or_default()
        )));
    }
    let etag = text(ETAG.as_str())
        .as_deref()
        .and_then(strong_sha256_etag)
        .ok_or_else(|| {
            CgdError::Decode(
                "the evidence image response carries no strong SHA-256 ETag to verify its bytes against"
                    .to_owned(),
            )
        })?;
    Ok(ImageHeaders {
        etag,
        request_id: text(REQUEST_ID_HEADER),
    })
}

/// The SHA-256 a strong `ETag` such as `"7d86…"` names: 64 hexadecimal
/// digits in quotes, read in lowercase. A weak or other tag names none.
fn strong_sha256_etag(value: &str) -> Option<String> {
    let digest = value.strip_prefix('"')?.strip_suffix('"')?;
    (digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| digest.to_ascii_lowercase())
}

/// Streams the body into `sink` and returns its size and SHA-256 in
/// lowercase hexadecimal; a body over the response limit stops the read.
async fn stream_body<S: ByteSink>(
    mut response: reqwest::Response,
    sink: &mut S,
) -> Result<(u64, String), CgdError> {
    let mut digest = ring::digest::Context::new(&ring::digest::SHA256);
    let mut size = 0_usize;
    while let Some(chunk) = response.chunk().await.map_err(|error| {
        CgdError::Transport(format!("cannot read the Coragrid API response: {error}"))
    })? {
        size = size.saturating_add(chunk.len());
        if size > RESPONSE_LIMIT_BYTES {
            return Err(response_limit_error());
        }
        digest.update(&chunk);
        sink.write_chunk(&chunk)?;
    }
    let sha256 = digest
        .finish()
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok((size as u64, sha256))
}

fn response_limit_error() -> CgdError {
    CgdError::Decode(format!(
        "Coragrid API response exceeds the {} MiB safety limit",
        RESPONSE_LIMIT_BYTES / (1024 * 1024)
    ))
}

fn response_is_retryable(response: &BufferedResponse) -> bool {
    if !matches!(
        response.status,
        StatusCode::REQUEST_TIMEOUT
            | StatusCode::TOO_MANY_REQUESTS
            | StatusCode::BAD_GATEWAY
            | StatusCode::SERVICE_UNAVAILABLE
            | StatusCode::GATEWAY_TIMEOUT
    ) {
        return false;
    }

    serde_json::from_slice::<Problem>(&response.bytes)
        .is_ok_and(|problem| problem.retryable && problem.status == response.status.as_u16())
}

fn parse_retry_after(value: &HeaderValue, now: SystemTime) -> Option<Duration> {
    let value = value.to_str().ok()?.trim();
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }
    let retry_at = httpdate::parse_http_date(value).ok()?;
    Some(retry_at.duration_since(now).unwrap_or(Duration::ZERO))
}

fn jittered_backoff(attempt: u8) -> Duration {
    let exponent = u32::from(attempt.saturating_sub(1));
    let base_millis = u64::try_from(RETRY_BASE_DELAY.as_millis())
        .unwrap_or(u64::MAX)
        .saturating_mul(2_u64.saturating_pow(exponent));
    let lower = base_millis / 2;
    let upper = base_millis.saturating_add(base_millis / 2).max(lower);
    Duration::from_millis(rand::random_range(lower..=upper))
}

async fn sleep_within_deadline(delay: Duration, deadline: Instant) -> bool {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining <= delay {
        return false;
    }
    time::sleep(delay).await;
    true
}

fn serialize_body<T: Serialize>(value: &T) -> Result<Vec<u8>, CgdError> {
    serde_json::to_vec(value)
        .map_err(|error| CgdError::Internal(format!("cannot encode API request: {error}")))
}

/// A response header as text, when it is visible ASCII.
fn header_text(response: &reqwest::Response, name: &str) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
}

async fn buffer_response(mut response: reqwest::Response) -> Result<BufferedResponse, CgdError> {
    let status = response.status();
    let request_id = header_text(&response, REQUEST_ID_HEADER);
    let retry_after = response.headers().get(RETRY_AFTER).cloned();
    if let Some(length) = response.content_length()
        && length > RESPONSE_LIMIT_BYTES as u64
    {
        return Err(response_limit_error());
    }

    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| {
        CgdError::Transport(format!("cannot read the Coragrid API response: {error}"))
    })? {
        if bytes.len().saturating_add(chunk.len()) > RESPONSE_LIMIT_BYTES {
            return Err(response_limit_error());
        }
        bytes.extend_from_slice(&chunk);
    }

    Ok(BufferedResponse {
        status,
        request_id,
        retry_after,
        bytes,
    })
}

/// The error a response other than the expected success answers: its RFC
/// 9457 problem, which must match the HTTP status and request ID, or the
/// documented error of its status.
fn response_error(response: BufferedResponse) -> CgdError {
    let BufferedResponse {
        status,
        request_id,
        bytes,
        ..
    } = response;
    if let Ok(problem) = serde_json::from_slice::<Problem>(&bytes) {
        if problem.status != status.as_u16() {
            return refused_by_status(
                status,
                CgdError::Decode(format!(
                    "RFC 9457 problem status {} does not match HTTP status {}",
                    problem.status,
                    status.as_u16()
                )),
            );
        }
        if request_id
            .as_deref()
            .is_some_and(|request_id| request_id != problem.request_id)
        {
            return refused_by_status(
                status,
                CgdError::Decode(
                    "RFC 9457 problem request ID does not match the response header".to_owned(),
                ),
            );
        }
        return CgdError::Api(Box::new(problem));
    }
    refused_by_status(status, status_error(status, request_id.as_deref(), ""))
}

/// `error` for a response refused with 401, 403, 404 or 451, marked with
/// that status when `error` does not already carry it (a 451 whose body is
/// not a problem, a problem that disagrees with the response, a body lost
/// in transit), so that the terminal view counts the refusal by its status;
/// the CLI reports `error` unchanged.
fn refused_by_status(status: StatusCode, error: CgdError) -> CgdError {
    match (status.as_u16(), &error) {
        (code, CgdError::Api(problem)) if problem.status == code => error,
        (code, CgdError::Refused { status, .. }) if *status == code => error,
        (401, CgdError::Authentication(_))
        | (403, CgdError::Permission(_))
        | (404, CgdError::NotFound(_)) => error,
        (status @ (401 | 403 | 404 | 451), _) => CgdError::Refused {
            status,
            error: Box::new(error),
        },
        _ => error,
    }
}

/// The documented error of an HTTP status whose problem is unreadable, with
/// the header's request ID and `note` after it.
fn status_error(status: StatusCode, request_id: Option<&str>, note: &str) -> CgdError {
    let detail = request_id
        .map(|request_id| format!(" (request {request_id})"))
        .unwrap_or_default();
    let detail = format!("{detail}{note}");
    match status.as_u16() {
        400 | 413 | 422 => CgdError::Usage(format!("Coragrid API rejected the request{detail}")),
        401 => CgdError::Authentication(format!("Coragrid API rejected the credential{detail}")),
        403 => CgdError::Permission(format!("Coragrid API denied access{detail}")),
        404 => CgdError::NotFound(format!("Coragrid resource was not found{detail}")),
        409 => CgdError::Conflict(format!("Coragrid resource conflict{detail}")),
        429 => CgdError::RateLimited(format!("Coragrid API rate limit reached{detail}")),
        408 | 504 => CgdError::Timeout(format!("Coragrid API request timed out{detail}")),
        500..=503 => {
            CgdError::Unavailable(format!("Coragrid API is temporarily unavailable{detail}"))
        }
        _ => CgdError::Internal(format!(
            "Coragrid API returned unexpected HTTP {}{detail}",
            status.as_u16()
        )),
    }
}

fn decode_response<T>(response: BufferedResponse) -> Result<ApiResponse<T>, CgdError>
where
    T: DeserializeOwned,
{
    if !response.status.is_success() {
        return Err(response_error(response));
    }
    let BufferedResponse {
        request_id, bytes, ..
    } = response;

    let raw: Value = serde_json::from_slice(&bytes)
        .map_err(|error| CgdError::Decode(format!("API response is not valid JSON: {error}")))?;
    let value: T = serde_json::from_value(raw.clone()).map_err(|error| {
        CgdError::Decode(format!(
            "API response does not match the supported public contract: {error}"
        ))
    })?;
    Ok(ApiResponse {
        value,
        raw,
        request_id,
        prior_refusal: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ExitStatus;

    #[test]
    fn retry_after_accepts_delta_seconds_and_http_dates() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        assert_eq!(
            parse_retry_after(&HeaderValue::from_static("7"), now),
            Some(Duration::from_secs(7))
        );

        let retry_at = now + Duration::from_secs(11);
        let date = HeaderValue::from_str(&httpdate::fmt_http_date(retry_at)).unwrap();
        assert_eq!(parse_retry_after(&date, now), Some(Duration::from_secs(11)));
    }

    #[test]
    fn a_strong_etag_names_the_sha256_of_the_bytes() {
        let digest = "7d860e0693ddd6ba617a8ddee809bd80804097fcf797ff3856f3a9ced23caace";
        assert_eq!(
            strong_sha256_etag(&format!("\"{digest}\"")).as_deref(),
            Some(digest)
        );
        assert_eq!(
            strong_sha256_etag(&format!("\"{}\"", digest.to_ascii_uppercase())).as_deref(),
            Some(digest)
        );
        for refused in [
            format!("W/\"{digest}\""),
            digest.to_owned(),
            format!("\"{}\"", &digest[1..]),
            format!("\"{}g\"", &digest[1..]),
            "\"\"".to_owned(),
        ] {
            assert_eq!(strong_sha256_etag(&refused), None, "{refused}");
        }
    }

    #[test]
    fn response_retry_requires_matching_retryable_problem() {
        let response = |retryable: bool, problem_status: u16| BufferedResponse {
            status: StatusCode::SERVICE_UNAVAILABLE,
            request_id: None,
            retry_after: None,
            bytes: serde_json::to_vec(&Problem {
                r#type: "https://coragrid.com/problems/dependency-unavailable".to_owned(),
                title: "Service temporarily unavailable".to_owned(),
                status: problem_status,
                detail: "temporary".to_owned(),
                instance: "/v1/companies/search".to_owned(),
                request_id: "req_014d2pf2dbsqqg28t5cy4tqkff".to_owned(),
                code: "dependency_unavailable".to_owned(),
                retryable,
            })
            .unwrap(),
        };

        assert!(response_is_retryable(&response(true, 503)));
        assert!(!response_is_retryable(&response(false, 503)));
        assert!(!response_is_retryable(&response(true, 502)));
    }

    #[test]
    fn problem_status_and_request_id_must_match_the_http_envelope() {
        let problem = |status: u16, request_id: &str| Problem {
            r#type: "https://coragrid.com/problems/not-found".to_owned(),
            title: "Resource not found".to_owned(),
            status,
            detail: "not found".to_owned(),
            instance: "/v1/companies/co_example".to_owned(),
            request_id: request_id.to_owned(),
            code: "not_found".to_owned(),
            retryable: false,
        };
        let response = |problem: Problem| BufferedResponse {
            status: StatusCode::NOT_FOUND,
            request_id: Some("req_014d2pf2dbsqqg28t5cy4tqkff".to_owned()),
            retry_after: None,
            bytes: serde_json::to_vec(&problem).unwrap(),
        };

        // A decode error to the CLI (exit 70), marked with the response's
        // 404 so that the terminal view counts the refusal by its status.
        for problem in [
            problem(503, "req_014d2pf2dbsqqg28t5cy4tqkff"),
            problem(404, "req_014d2pf2dbsqqg28t5cy4tqkfg"),
        ] {
            let error = decode_response::<Value>(response(problem)).unwrap_err();
            assert!(
                matches!(&error, CgdError::Refused { status: 404, error } if matches!(**error, CgdError::Decode(_))),
                "{error:?}"
            );
            assert_eq!(error.exit_status(), ExitStatus::Internal);
            assert_eq!(error.request_id(), None);
        }
    }

    #[test]
    fn a_refusal_whose_problem_cannot_say_so_is_marked_with_its_status() {
        let response = |status: u16, bytes: &[u8]| BufferedResponse {
            status: StatusCode::from_u16(status).unwrap(),
            request_id: Some("req_014d2pf2dbsqqg28t5cy4tqkff".to_owned()),
            retry_after: None,
            bytes: bytes.to_vec(),
        };
        // An unreadable 401, 403 or 404 already says so by its error.
        for (status, exit) in [
            (401, ExitStatus::Authentication),
            (403, ExitStatus::Permission),
            (404, ExitStatus::NotFound),
        ] {
            let error = decode_response::<Value>(response(status, b"")).unwrap_err();
            assert!(!matches!(error, CgdError::Refused { .. }), "{error:?}");
            assert_eq!(error.exit_status(), exit);
        }
        // An unreadable 451 is marked; the CLI still reports it as before.
        let error = decode_response::<Value>(response(451, b"[]")).unwrap_err();
        assert!(
            matches!(error, CgdError::Refused { status: 451, .. }),
            "{error:?}"
        );
        assert_eq!(error.exit_status(), ExitStatus::Internal);
        assert_eq!(
            error.to_string(),
            "Coragrid API returned unexpected HTTP 451 (request req_014d2pf2dbsqqg28t5cy4tqkff)"
        );
        // A failure without a refusal status is left as it is.
        let error = decode_response::<Value>(response(503, b"")).unwrap_err();
        assert!(matches!(error, CgdError::Unavailable(_)), "{error:?}");
    }
}
