use std::fmt;
use std::str::FromStr;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

const COMPANY_PREFIX: &str = "co_";
const DOCUMENT_PREFIX: &str = "doc_";
const FACT_PREFIX: &str = "fact_";
const TOKEN_LENGTH: usize = 26;
const CROCKFORD_LOWER: &str = "0123456789abcdefghjkmnpqrstvwxyz";

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct CompanyId(String);

impl CompanyId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CompanyId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl FromStr for CompanyId {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let token = value
            .strip_prefix(COMPANY_PREFIX)
            .ok_or("company IDs must begin with co_")?;
        if token.len() != TOKEN_LENGTH {
            return Err("company IDs must contain a 26-character token");
        }
        if !matches!(token.as_bytes().first(), Some(b'0'..=b'7')) {
            return Err("company ID token must encode exactly 128 bits");
        }
        if !token
            .chars()
            .all(|character| CROCKFORD_LOWER.contains(character))
        {
            return Err("company IDs use canonical lowercase Crockford Base32");
        }
        Ok(Self(value.to_owned()))
    }
}

impl<'de> Deserialize<'de> for CompanyId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::from_str(&value).map_err(D::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct DocumentId(String);

impl DocumentId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for DocumentId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl FromStr for DocumentId {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let token = value
            .strip_prefix(DOCUMENT_PREFIX)
            .ok_or("document IDs must begin with doc_")?;
        if token.len() != TOKEN_LENGTH {
            return Err("document IDs must contain a 26-character token");
        }
        if !matches!(token.as_bytes().first(), Some(b'0'..=b'7')) {
            return Err("document ID token must encode exactly 128 bits");
        }
        if !token
            .chars()
            .all(|character| CROCKFORD_LOWER.contains(character))
        {
            return Err("document IDs use canonical lowercase Crockford Base32");
        }
        Ok(Self(value.to_owned()))
    }
}

impl<'de> Deserialize<'de> for DocumentId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::from_str(&value).map_err(D::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct FactId(String);

impl FactId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for FactId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl FromStr for FactId {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let token = value
            .strip_prefix(FACT_PREFIX)
            .ok_or("fact IDs must begin with fact_")?;
        if token.len() != TOKEN_LENGTH {
            return Err("fact IDs must contain a 26-character token");
        }
        if !matches!(token.as_bytes().first(), Some(b'0'..=b'7')) {
            return Err("fact ID token must encode exactly 128 bits");
        }
        if !token
            .chars()
            .all(|character| CROCKFORD_LOWER.contains(character))
        {
            return Err("fact IDs use canonical lowercase Crockford Base32");
        }
        Ok(Self(value.to_owned()))
    }
}

impl<'de> Deserialize<'de> for FactId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::from_str(&value).map_err(D::Error::custom)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Envelope<T> {
    pub data: T,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CallerResource {
    pub object: String,
    pub credential_id: String,
    pub organization_id: String,
    pub principal_type: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    pub limits: CallerLimits,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CallerLimits {
    pub max_search_results: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompanyLifecycle {
    pub status: String,
    #[serde(default)]
    pub canonical_id: Option<CompanyId>,
    #[serde(default)]
    pub successor_ids: Vec<CompanyId>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompanyIdentifier {
    pub scheme: String,
    pub value: String,
    #[serde(default)]
    pub country_scope: Option<String>,
    /// The registration on the company resource: `root` or `alias`.
    #[serde(default)]
    pub role: Option<String>,
    /// `active`, `ended`, `suspended` or `unknown`.
    #[serde(default)]
    pub status: Option<String>,
    /// As the source states it: `YYYY`, `YYYY-MM` or `YYYY-MM-DD`.
    #[serde(default)]
    pub valid_from: Option<String>,
    #[serde(default)]
    pub valid_to: Option<String>,
    /// The source system that stated the registration.
    #[serde(default)]
    pub source: Option<String>,
}

/// `company_status`. Accepts the current status object and legacy text
/// responses.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum CompanyStatus {
    /// Status text from older API responses.
    Wording(String),
    /// The object: Coragrid's category and, when served, `local_name`.
    Object(CompanyStatusObject),
}

/// The `company_status` object.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompanyStatusObject {
    /// The register's status wording as it publishes it, or a short English
    /// word where it publishes only a code, a flag or a date; absent when it
    /// publishes none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_name: Option<String>,
    /// `active`, `inactive` or `unknown`, kept as served so JSON and JSONL
    /// pass it on; [`Self::display_category`] reads it.
    pub category: String,
}

impl CompanyStatusObject {
    /// The category to show: a value the contract does not list reads as
    /// `unknown`.
    pub fn display_category(&self) -> &str {
        match self.category.as_str() {
            category @ ("active" | "inactive" | "unknown") => category,
            _ => "unknown",
        }
    }
}

impl CompanyStatus {
    /// The status in one cell: the string as served, or the object's
    /// category to show, never its wording.
    pub fn summary(&self) -> &str {
        match self {
            Self::Wording(wording) => wording,
            Self::Object(object) => object.display_category(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompanyResource {
    pub id: CompanyId,
    pub object: String,
    pub lifecycle: CompanyLifecycle,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub country_code: Option<String>,
    #[serde(default)]
    pub company_status: Option<CompanyStatus>,
    #[serde(default)]
    pub company_type: Option<String>,
    /// The register's branch classification; absent when not classified.
    #[serde(default)]
    pub branch: Option<bool>,
    #[serde(default)]
    pub industry: Option<String>,
    #[serde(default)]
    pub business_model: Option<String>,
    #[serde(default)]
    pub product_category: Option<String>,
    #[serde(default)]
    pub operating_geography: Option<String>,
    #[serde(default)]
    pub as_of_date: Option<String>,
    #[serde(default)]
    pub identifiers: Vec<CompanyIdentifier>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OfficerSource {
    pub system: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub observed_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompanyOfficerResource {
    pub object: String,
    pub name: String,
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default)]
    pub appointed_on: Option<String>,
    #[serde(default)]
    pub resigned_on: Option<String>,
    pub source: OfficerSource,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompanyOfficerPage {
    pub object: String,
    pub requested_company_id: CompanyId,
    pub company_id: CompanyId,
    pub data: Vec<CompanyOfficerResource>,
    pub has_more: bool,
}

/// The source system that stated an ownership row or a fact's evidence.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OwnershipSource {
    pub system: String,
}

/// A natural person, with the fields the register's rules allow.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NaturalPersonHolder {
    /// `np_`, unique to the source that names the person.
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    /// As the source states it: `YYYY`, `YYYY-MM` or `YYYY-MM-DD`.
    #[serde(default)]
    pub date_of_birth: Option<String>,
    #[serde(default)]
    pub nationalities: Vec<String>,
    #[serde(default)]
    pub residence_country: Option<String>,
}

/// A registered unit: `id` exactly when `record_state` is `ingested`;
/// `namespace` and `number` are its root key, always present on a
/// `statement_only` unit.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LegalPerson {
    /// Canonical identifier scheme; absent means national_registry_number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheme: Option<String>,
    pub record_state: String,
    #[serde(default)]
    pub id: Option<CompanyId>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub namespace: Option<String>,
    #[serde(default)]
    pub number: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Holder {
    NaturalPerson(NaturalPersonHolder),
    LegalPerson(LegalPerson),
}

/// Another registered unit as a register's statement wrote it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct StatedEntity {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub country: Option<String>,
    #[serde(default)]
    pub register_label: Option<String>,
    #[serde(default)]
    pub number: Option<String>,
}

/// The key a statement was filed under: a key, not an identity.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WrittenKey {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// Canonical identifier scheme; absent means national_registry_number.
    pub scheme: Option<String>,
    pub namespace: String,
    pub number: String,
}

/// The holding as the register states it; percentages are decimal strings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct OwnershipHolding {
    #[serde(default)]
    pub ownership_percent: Option<String>,
    #[serde(default)]
    pub ownership_percent_min: Option<String>,
    #[serde(default)]
    pub ownership_percent_max: Option<String>,
    #[serde(default)]
    pub voting_percent: Option<String>,
    #[serde(default)]
    pub voting_percent_min: Option<String>,
    #[serde(default)]
    pub voting_percent_max: Option<String>,
    #[serde(default)]
    pub is_direct: Option<bool>,
    #[serde(default)]
    pub control_basis: Option<String>,
    #[serde(default)]
    pub valid_from: Option<String>,
    #[serde(default)]
    pub valid_to: Option<String>,
}

/// A live interest: the `ownership.interest` fact toward its holder.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OwnershipInterest {
    pub fact_id: String,
    pub interest_type: String,
    pub holder: Holder,
    pub source: OwnershipSource,
    #[serde(flatten)]
    pub holding: OwnershipHolding,
}

/// A holder statement that attached to no registered unit, served as written
/// beside its reason. It carries no `fact_id` and is not a fact.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OwnershipStatement {
    pub reason: String,
    pub stated: StatedEntity,
    pub source: OwnershipSource,
    #[serde(default)]
    pub written_key: Option<WrittenKey>,
    #[serde(default)]
    pub interest_type: Option<String>,
    #[serde(default)]
    pub role_label: Option<String>,
    #[serde(default)]
    pub observed_at: Option<String>,
    #[serde(flatten)]
    pub holding: OwnershipHolding,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "object", rename_all = "snake_case")]
pub enum OwnershipListItem {
    OwnershipInterest(OwnershipInterest),
    OwnershipStatement(OwnershipStatement),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompanyOwnershipInterestPage {
    pub object: String,
    pub requested_company_id: CompanyId,
    pub company_id: CompanyId,
    pub data: Vec<OwnershipListItem>,
    pub has_more: bool,
    /// Present exactly when the credential holds `ownership:corporate`
    /// without `ownership:read`, zero included.
    #[serde(default)]
    pub withheld_natural_persons: Option<u32>,
}

/// The threshold rule a computed owner passed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OwnershipThreshold {
    pub jurisdiction: String,
    pub percent: String,
    pub inclusive: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BeneficialOwnerResource {
    pub object: String,
    /// `declared` or `computed`.
    pub kind: String,
    pub person: NaturalPersonHolder,
    pub source: OwnershipSource,
    #[serde(default)]
    pub ownership_percent: Option<String>,
    #[serde(default)]
    pub control_basis: Option<String>,
    /// On a computed owner only.
    #[serde(default)]
    pub threshold: Option<OwnershipThreshold>,
    /// On a declared owner only.
    #[serde(default)]
    pub valid_from: Option<String>,
    #[serde(default)]
    pub valid_to: Option<String>,
}

/// The last run of the direct beneficial-owner computation; `not_found`
/// never means the company has no beneficial owner.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OwnershipComputation {
    pub state: String,
    pub policy_version: String,
    pub computed_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompanyBeneficialOwnerPage {
    pub object: String,
    pub requested_company_id: CompanyId,
    pub company_id: CompanyId,
    pub data: Vec<BeneficialOwnerResource>,
    pub has_more: bool,
    /// Absent until a run has processed the company.
    #[serde(default)]
    pub computation: Option<OwnershipComputation>,
}

/// The unit a company belongs to: the verified `relationship.unit_of` fact,
/// or a statement that attached to no registered unit, which is not a fact.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "object", rename_all = "snake_case")]
pub enum UnitOf {
    UnitOf {
        fact_id: String,
        entity: LegalPerson,
    },
    UnitOfStatement {
        reason: String,
        stated: StatedEntity,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompanyRelationshipsResource {
    pub object: String,
    pub requested_company_id: CompanyId,
    pub company_id: CompanyId,
    /// Absent when the register states none.
    #[serde(default)]
    pub unit_of: Option<UnitOf>,
    pub units: Vec<LegalPerson>,
    pub has_more: bool,
}

/// When the asserted state holds, as the source states it: `timeless`,
/// `instant` at `from`, or `interval`; each date absent when unstated.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FactValidTime {
    pub kind: String,
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
}

/// One recorded state event of a fact, such as `superseded` with the fact
/// that superseded it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FactEvent {
    #[serde(rename = "type")]
    pub event_type: String,
    #[serde(default)]
    pub related_fact_id: Option<FactId>,
    pub effective_at: String,
    pub reason: String,
}

/// One evidence entry: its role, source and times, never a locator.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FactEvidence {
    pub role: String,
    pub source: OwnershipSource,
    pub observed_at: String,
    pub linked_at: String,
}

/// The namespace rule an attached statement was keyed under, and the key.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StatementBinding {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// Canonical identifier scheme; absent means national_registry_number.
    pub scheme: Option<String>,
    pub rule: String,
    pub rule_version: String,
    pub namespace: String,
    pub number: String,
}

/// What every traced fact asserts, whatever its family.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FactTrace {
    pub field: String,
    pub field_version: String,
    pub subject_id: CompanyId,
    pub assertion_kind: String,
    pub valid_time: FactValidTime,
    pub asserted_at: String,
    /// `current`, `superseded`, `retracted` or `conflicting`.
    pub status: String,
    /// Oldest first.
    #[serde(default)]
    pub events: Vec<FactEvent>,
    /// The primary entry first.
    #[serde(default)]
    pub evidence: Vec<FactEvidence>,
    #[serde(default)]
    pub binding: Option<StatementBinding>,
    /// The statement as the fact's own primary observation wrote it.
    #[serde(default)]
    pub statement: Option<StatedEntity>,
}

/// The interest an ownership fact asserts. Its dates are the fact's
/// `valid_time`, so the holding's `valid_from` and `valid_to` stay absent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OwnershipInterestValue {
    pub interest_type: String,
    pub holder: Holder,
    #[serde(flatten)]
    pub holding: OwnershipHolding,
}

/// A visible fact's trace and value, by `family`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "family", rename_all = "snake_case")]
pub enum FactAssertion {
    /// A `relationship.unit_of` fact: the unit the subject belongs to,
    /// absent while that unit's identity is split or tombstoned.
    Relationship {
        #[serde(flatten)]
        trace: FactTrace,
        #[serde(default)]
        value: Option<LegalPerson>,
    },
    /// An `ownership.interest` fact: the holder and the holding.
    Ownership {
        #[serde(flatten)]
        trace: FactTrace,
        value: Box<OwnershipInterestValue>,
    },
}

impl FactAssertion {
    pub fn trace(&self) -> &FactTrace {
        match self {
            Self::Relationship { trace, .. } | Self::Ownership { trace, .. } => trace,
        }
    }
}

/// One fact by its permanent `fact_` ID. `assertion` is present exactly
/// while the fact is `active` or `redirected`; a restricted, split or
/// tombstoned fact is its identity alone.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FactResource {
    /// The ID the caller supplied, never a successor's.
    pub id: FactId,
    pub object: String,
    pub lifecycle: String,
    /// The identity a `redirected` fact was merged into, or those a `split`
    /// fact was divided into.
    #[serde(default)]
    pub successor_ids: Vec<FactId>,
    #[serde(default)]
    pub assertion: Option<FactAssertion>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DocumentLifecycle {
    pub status: String,
    #[serde(default)]
    pub canonical_id: Option<DocumentId>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DocumentSource {
    pub system: String,
    pub record_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DocumentAccessCapabilities {
    pub metadata: bool,
    pub bytes: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DocumentResource {
    pub id: DocumentId,
    pub object: String,
    pub lifecycle: DocumentLifecycle,
    pub company_id: CompanyId,
    pub source: DocumentSource,
    pub document_type: String,
    #[serde(default)]
    pub document_category: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub file_name: Option<String>,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub file_extension: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub byte_size: Option<u64>,
    #[serde(default)]
    pub filed_at: Option<String>,
    #[serde(default)]
    pub published_date: Option<String>,
    #[serde(default)]
    pub published_at: Option<String>,
    pub collected_at: String,
    pub availability: String,
    pub access: DocumentAccessCapabilities,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExternalIdentifierSelector {
    pub scheme: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResolveCompanyRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address_country: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jurisdiction: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub identifiers: Vec<ExternalIdentifierSelector>,
    pub limit: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResolutionCandidate {
    pub id: CompanyId,
    #[serde(default)]
    pub match_reasons: Vec<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub address_country: Option<String>,
    #[serde(default)]
    pub jurisdiction: Option<String>,
}

/// The unit of a `statement_only` resolve: known only from another
/// register's statement, so it has no `co_` ID.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StatementOnlyNode {
    pub namespace: String,
    pub number: String,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResolutionResource {
    pub object: String,
    pub status: String,
    #[serde(default)]
    pub result: Option<ResolutionCandidate>,
    #[serde(default)]
    pub node: Option<StatementOnlyNode>,
    #[serde(default)]
    pub candidates: Vec<ResolutionCandidate>,
    #[serde(default)]
    pub requested_id: Option<CompanyId>,
    #[serde(default)]
    pub canonical_id: Option<CompanyId>,
    #[serde(default)]
    pub successor_ids: Vec<CompanyId>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct CompanyFilters {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub address_countries: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jurisdiction: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub company_status: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub company_types: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub financial: Option<FinancialRange>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FinancialField {
    Revenue,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReportingScope {
    Company,
    Group,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FinancialRange {
    pub field: FinancialField,
    pub gte: Option<i64>,
    pub lte: Option<i64>,
    pub currency: String,
    pub fiscal_year: i32,
    pub reporting_scope: ReportingScope,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CompanyInclude {
    Profile,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SearchCompaniesRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    pub filters: CompanyFilters,
    pub include: Vec<CompanyInclude>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    pub limit: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<SearchMode>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SearchMode {
    Hybrid,
    Semantic,
    Structured,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CompanySearchItem {
    #[serde(flatten)]
    pub company: CompanyResource,
    #[serde(default)]
    pub relevance_score: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CompanyPage {
    pub data: Vec<CompanySearchItem>,
    #[serde(default)]
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Problem {
    pub r#type: String,
    pub title: String,
    pub status: u16,
    pub detail: String,
    pub instance: String,
    pub request_id: String,
    pub code: String,
    pub retryable: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn company_id_accepts_only_the_public_canonical_grammar() {
        let valid = "co_014d2pf2dbsqqg28t5cy4tqkff";
        assert_eq!(CompanyId::from_str(valid).unwrap().as_str(), valid);

        for invalid in [
            "018f6d3d-11a3-7c22-9c8f-3e64e1e7fa83",
            "co_814d2pf2dbsqqg28t5cy4tqkff",
            "co_014D2pf2dbsqqg28t5cy4tqkff",
            "co_014d2pf2dbsqqg28t5cy4tqkfi",
            "fact_014d2pf2dbsqqg28t5cy4tqkff",
        ] {
            assert!(CompanyId::from_str(invalid).is_err(), "accepted {invalid}");
        }
    }

    #[test]
    fn fact_id_accepts_only_the_public_canonical_grammar() {
        let valid = "fact_014d2pf2dbsqqg28t5cy4tqkff";
        assert_eq!(FactId::from_str(valid).unwrap().as_str(), valid);

        for invalid in [
            "fact_814d2pf2dbsqqg28t5cy4tqkff",
            "fact_014D2pf2dbsqqg28t5cy4tqkff",
            "fact_014d2pf2dbsqqg28t5cy4tqkfi",
            "fact_014d2pf2dbsqqg28t5cy4tqkf",
            "co_014d2pf2dbsqqg28t5cy4tqkff",
        ] {
            assert!(FactId::from_str(invalid).is_err(), "accepted {invalid}");
        }
    }

    #[test]
    fn additive_fields_and_unknown_lifecycle_values_remain_compatible() {
        let json = r#"{
            "id":"co_014d2pf2dbsqqg28t5cy4tqkff",
            "object":"company",
            "lifecycle":{"status":"future_status","future_link":"co_x"},
            "name":"Example",
            "future_field":{"nested":true}
        }"#;
        let company: CompanyResource = serde_json::from_str(json).unwrap();
        assert_eq!(company.lifecycle.status, "future_status");
        assert_eq!(company.name.as_deref(), Some("Example"));
    }

    #[test]
    fn standalone_document_response_matches_the_owned_client_contract() {
        let envelope: Envelope<DocumentResource> =
            serde_json::from_str(crate::client::TEST_DOCUMENT_METADATA).unwrap();
        assert_eq!(envelope.data.id.as_str(), "doc_014d2pf2dbsqqg28t5cy4tqkff");
        assert!(envelope.data.access.metadata);
        assert!(!envelope.data.access.bytes);
    }
}
