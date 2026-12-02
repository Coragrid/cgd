use crate::client::{
    ApiResponse, CallerResource, CompanyBeneficialOwnerPage, CompanyId, CompanyOfficerPage,
    CompanyOwnershipInterestPage, CompanyPage, CompanyResource, CoragridClient, DocumentId,
    DocumentResource, Envelope, FactId, FactResource, FinancialStatementId,
    FinancialStatementListPage, FinancialStatementQuery, FinancialStatementResource,
    ResolutionResource, ResolveCompanyRequest, SearchCompaniesRequest,
};
use crate::error::{CgdError, ExitStatus};

#[derive(Debug)]
pub enum Effect {
    Search {
        generation: u64,
        request: SearchCompaniesRequest,
    },
    Resolve {
        generation: u64,
        request: ResolveCompanyRequest,
    },
    Company {
        generation: u64,
        company_id: CompanyId,
    },
    Officers {
        generation: u64,
        company_id: CompanyId,
        limit: u16,
    },
    /// Both lists of the ownership view, read together so one generation
    /// answers for the view.
    Ownership {
        generation: u64,
        company_id: CompanyId,
        limit: u16,
    },
    Document {
        generation: u64,
        document_id: DocumentId,
    },
    /// The company's statement list, read as `financials list` reads it.
    Financials {
        generation: u64,
        company_id: CompanyId,
        limit: u16,
    },
    /// One statement, read as `financials get` reads it.
    Statement {
        generation: u64,
        financial_id: FinancialStatementId,
    },
    /// The fact behind a line's value, read as `facts get` reads it.
    FinancialFact {
        generation: u64,
        fact_id: FactId,
    },
    Caller {
        generation: u64,
    },
}

/// What a running effect tells the view: a refusal status as soon as a
/// response's status line carries it, then the effect's result. Both travel
/// on one channel, in the order they happened.
#[derive(Debug)]
pub enum EffectEvent {
    Refusal { generation: u64, status: u16 },
    Done(Box<EffectResult>),
}

impl Effect {
    pub const fn generation(&self) -> u64 {
        match self {
            Self::Search { generation, .. }
            | Self::Resolve { generation, .. }
            | Self::Company { generation, .. }
            | Self::Officers { generation, .. }
            | Self::Ownership { generation, .. }
            | Self::Document { generation, .. }
            | Self::Financials { generation, .. }
            | Self::Statement { generation, .. }
            | Self::FinancialFact { generation, .. }
            | Self::Caller { generation } => *generation,
        }
    }

    pub fn set_generation(&mut self, value: u64) {
        match self {
            Self::Search { generation, .. }
            | Self::Resolve { generation, .. }
            | Self::Company { generation, .. }
            | Self::Officers { generation, .. }
            | Self::Ownership { generation, .. }
            | Self::Document { generation, .. }
            | Self::Financials { generation, .. }
            | Self::Statement { generation, .. }
            | Self::FinancialFact { generation, .. }
            | Self::Caller { generation } => *generation = value,
        }
    }

    pub const fn running_label(&self) -> &'static str {
        match self {
            Self::Search { .. } => "searching companies…",
            Self::Resolve { .. } => "resolving company…",
            Self::Company { .. } => "loading canonical company…",
            Self::Officers { .. } => "loading current officers…",
            Self::Ownership { .. } => "loading holders and beneficial owners…",
            Self::Document { .. } => "loading document metadata…",
            Self::Financials { .. } => "loading financial statements…",
            Self::Statement { .. } => "loading financial statement…",
            Self::FinancialFact { .. } => "loading the fact and its evidence…",
            Self::Caller { .. } => "verifying authentication…",
        }
    }
}

#[derive(Debug)]
pub struct UiFailure {
    pub message: String,
    pub request_id: Option<String>,
    /// A 403 (`permission_denied`), which the ownership view shows as a
    /// locked list rather than a failure; it does not say which scope, if
    /// any, is missing.
    pub permission_denied: bool,
    /// A 451 (`source_rights_restricted`), which the financials view shows
    /// as its own message rather than a failure.
    pub rights_restricted: bool,
    /// A 401, 403 or 404: the caller may no longer read the resource, so a
    /// financial screen refreshed with it no longer shows what it had read.
    /// Each flag follows the HTTP status, also when the problem body could
    /// not be read or disagrees with the response (`CgdError::Refused`).
    pub access_refused: bool,
    /// A 401: the credential itself is refused, so nothing financial is
    /// served to it.
    pub unauthenticated: bool,
}

impl UiFailure {
    pub fn is_refusal(&self) -> bool {
        self.access_refused || self.rights_restricted
    }

    /// A refusal known from its status line alone, before its body is read.
    pub fn refused(status: u16) -> Self {
        Self {
            message: format!("Coragrid API answered HTTP {status}"),
            request_id: None,
            permission_denied: status == 403,
            rights_restricted: status == 451,
            access_refused: matches!(status, 401 | 403 | 404),
            unauthenticated: status == 401,
        }
    }
}

impl From<CgdError> for UiFailure {
    fn from(error: CgdError) -> Self {
        let rights_restricted = matches!(
            &error,
            CgdError::Api(problem) if problem.status == 451
        ) || matches!(&error, CgdError::Refused { status: 451, .. });
        // A refusal whose problem could not say so counts by its status. A
        // 451 exits as a 403 does, but it neither locks a list nor withdraws
        // access: it has its own flag.
        let status = match &error {
            CgdError::Refused { status: 401, .. } => Some(ExitStatus::Authentication),
            CgdError::Refused { status: 403, .. } => Some(ExitStatus::Permission),
            CgdError::Refused { status: 404, .. } => Some(ExitStatus::NotFound),
            _ if rights_restricted => None,
            _ => Some(error.exit_status()),
        };
        Self {
            request_id: error.request_id().map(str::to_owned),
            message: error.to_string(),
            permission_denied: status == Some(ExitStatus::Permission),
            rights_restricted,
            access_refused: matches!(
                status,
                Some(ExitStatus::Authentication | ExitStatus::Permission | ExitStatus::NotFound)
            ),
            unauthenticated: status == Some(ExitStatus::Authentication),
        }
    }
}

#[derive(Debug)]
pub enum EffectResult {
    Search {
        generation: u64,
        response: Result<ApiResponse<CompanyPage>, UiFailure>,
    },
    Resolve {
        generation: u64,
        response: Result<ApiResponse<Envelope<ResolutionResource>>, UiFailure>,
    },
    Company {
        generation: u64,
        company_id: CompanyId,
        response: Result<ApiResponse<Envelope<CompanyResource>>, UiFailure>,
    },
    Officers {
        generation: u64,
        response: Result<ApiResponse<CompanyOfficerPage>, UiFailure>,
    },
    Ownership {
        generation: u64,
        company_id: CompanyId,
        holders: Result<ApiResponse<CompanyOwnershipInterestPage>, UiFailure>,
        owners: Result<ApiResponse<CompanyBeneficialOwnerPage>, UiFailure>,
    },
    Document {
        generation: u64,
        response: Result<ApiResponse<Envelope<DocumentResource>>, UiFailure>,
    },
    Financials {
        generation: u64,
        company_id: CompanyId,
        response: Result<ApiResponse<FinancialStatementListPage>, UiFailure>,
    },
    Statement {
        generation: u64,
        financial_id: FinancialStatementId,
        response: Result<ApiResponse<Envelope<FinancialStatementResource>>, UiFailure>,
    },
    /// Boxed: a fact trace is the largest answer an effect carries.
    FinancialFact {
        generation: u64,
        fact_id: FactId,
        response: Result<Box<ApiResponse<Envelope<FactResource>>>, UiFailure>,
    },
    Caller {
        generation: u64,
        response: Result<ApiResponse<Envelope<CallerResource>>, UiFailure>,
    },
}

impl EffectResult {
    pub const fn generation(&self) -> u64 {
        match self {
            Self::Search { generation, .. }
            | Self::Resolve { generation, .. }
            | Self::Company { generation, .. }
            | Self::Officers { generation, .. }
            | Self::Ownership { generation, .. }
            | Self::Document { generation, .. }
            | Self::Financials { generation, .. }
            | Self::Statement { generation, .. }
            | Self::FinancialFact { generation, .. }
            | Self::Caller { generation, .. } => *generation,
        }
    }

    pub fn request_id(&self) -> Option<&str> {
        match self {
            // A locked list's request ID before a served one's. A failed load
            // reports the ID of the refusal it shows (`App::apply_ownership`).
            Self::Ownership {
                holders, owners, ..
            } => match (holders, owners) {
                (Err(error), _) | (_, Err(error)) => error.request_id.as_deref(),
                (Ok(response), Ok(_)) => response.request_id.as_deref(),
            },
            Self::Search {
                response: Ok(response),
                ..
            } => response.request_id.as_deref(),
            Self::Resolve {
                response: Ok(response),
                ..
            } => response.request_id.as_deref(),
            Self::Company {
                response: Ok(response),
                ..
            } => response.request_id.as_deref(),
            Self::Officers {
                response: Ok(response),
                ..
            } => response.request_id.as_deref(),
            Self::Document {
                response: Ok(response),
                ..
            } => response.request_id.as_deref(),
            Self::Financials {
                response: Ok(response),
                ..
            } => response.request_id.as_deref(),
            Self::Statement {
                response: Ok(response),
                ..
            } => response.request_id.as_deref(),
            Self::FinancialFact {
                response: Ok(response),
                ..
            } => response.request_id.as_deref(),
            Self::Caller {
                response: Ok(response),
                ..
            } => response.request_id.as_deref(),
            Self::Search {
                response: Err(error),
                ..
            }
            | Self::Resolve {
                response: Err(error),
                ..
            }
            | Self::Company {
                response: Err(error),
                ..
            }
            | Self::Officers {
                response: Err(error),
                ..
            }
            | Self::Document {
                response: Err(error),
                ..
            }
            | Self::Financials {
                response: Err(error),
                ..
            }
            | Self::Statement {
                response: Err(error),
                ..
            }
            | Self::FinancialFact {
                response: Err(error),
                ..
            }
            | Self::Caller {
                response: Err(error),
                ..
            } => error.request_id.as_deref(),
        }
    }
}

pub async fn execute(client: CoragridClient, effect: Effect) -> EffectResult {
    match effect {
        Effect::Search {
            generation,
            request,
        } => EffectResult::Search {
            generation,
            response: client.search(&request).await.map_err(Into::into),
        },
        Effect::Resolve {
            generation,
            request,
        } => EffectResult::Resolve {
            generation,
            response: client.resolve(&request).await.map_err(Into::into),
        },
        Effect::Company {
            generation,
            company_id,
        } => EffectResult::Company {
            generation,
            response: client.get_company(&company_id).await.map_err(Into::into),
            company_id,
        },
        Effect::Officers {
            generation,
            company_id,
            limit,
        } => EffectResult::Officers {
            generation,
            response: client
                .get_company_officers(&company_id, limit)
                .await
                .map_err(Into::into),
        },
        Effect::Ownership {
            generation,
            company_id,
            limit,
        } => {
            let (holders, owners) = tokio::join!(
                client.get_company_ownership(&company_id, limit),
                client.get_company_beneficial_owners(&company_id, limit),
            );
            EffectResult::Ownership {
                generation,
                company_id,
                holders: holders.map_err(Into::into),
                owners: owners.map_err(Into::into),
            }
        }
        Effect::Document {
            generation,
            document_id,
        } => EffectResult::Document {
            generation,
            response: client
                .get_document_metadata(&document_id)
                .await
                .map_err(Into::into),
        },
        // Each answer is checked as the headless command checks it before
        // anything is shown; a response that fails the check is a failure.
        Effect::Financials {
            generation,
            company_id,
            limit,
        } => {
            let query = FinancialStatementQuery {
                kind: None,
                reporting_scope: None,
                fiscal_year_from: None,
                fiscal_year_to: None,
                limit,
            };
            let response = client.get_company_financials(&company_id, &query).await;
            let response = checked(response, |response| response.value.validate(&company_id));
            EffectResult::Financials {
                generation,
                company_id,
                response,
            }
        }
        Effect::Statement {
            generation,
            financial_id,
        } => {
            let response = client.get_financial_statement(&financial_id).await;
            let response = checked(response, |response| {
                response.value.data.validate(&financial_id)
            });
            EffectResult::Statement {
                generation,
                financial_id,
                response,
            }
        }
        Effect::FinancialFact {
            generation,
            fact_id,
        } => {
            let response = client.get_fact(&fact_id).await;
            let response = checked(response, |response| {
                response.value.data.validate(&fact_id, &response.raw)
            })
            .map(Box::new);
            EffectResult::FinancialFact {
                generation,
                fact_id,
                response,
            }
        }
        Effect::Caller { generation } => EffectResult::Caller {
            generation,
            response: client.caller().await.map_err(Into::into),
        },
    }
}

/// A financial answer checked as its headless command checks it. A failed
/// check is the load's failure and keeps the request ID of the response it
/// refused.
fn checked<T>(
    response: Result<ApiResponse<T>, CgdError>,
    validate: impl FnOnce(&ApiResponse<T>) -> Result<(), CgdError>,
) -> Result<ApiResponse<T>, UiFailure> {
    let response = response?;
    match validate(&response) {
        Ok(()) => Ok(response),
        Err(error) => Err(UiFailure {
            request_id: response.request_id.clone(),
            ..UiFailure::from(response.validation_error(error))
        }),
    }
}
