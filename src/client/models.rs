use std::fmt;
use std::str::FromStr;

use serde::de::{Error as _, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::error::CgdError;

const COMPANY_PREFIX: &str = "co_";
const DOCUMENT_PREFIX: &str = "doc_";
const FACT_PREFIX: &str = "fact_";
const FINANCIAL_PREFIX: &str = "fin_";
const TOKEN_LENGTH: usize = 26;
const EVIDENCE_ID_LENGTH: usize = 16;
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

/// The permanent `fin_` ID of a financial statement.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct FinancialStatementId(String);

impl FinancialStatementId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for FinancialStatementId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl FromStr for FinancialStatementId {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let token = value
            .strip_prefix(FINANCIAL_PREFIX)
            .ok_or("financial statement IDs must begin with fin_")?;
        if token.len() != TOKEN_LENGTH {
            return Err("financial statement IDs must contain a 26-character token");
        }
        if !matches!(token.as_bytes().first(), Some(b'0'..=b'7')) {
            return Err("financial statement ID token must encode exactly 128 bits");
        }
        if !token
            .chars()
            .all(|character| CROCKFORD_LOWER.contains(character))
        {
            return Err("financial statement IDs use canonical lowercase Crockford Base32");
        }
        Ok(Self(value.to_owned()))
    }
}

impl<'de> Deserialize<'de> for FinancialStatementId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::from_str(&value).map_err(D::Error::custom)
    }
}

/// The ID of one evidence entry of a fact: sixteen characters of lowercase
/// Crockford Base32, opaque and unique inside its fact. The commands parse it
/// from an argument; a response's entry keeps its `id` as served.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct EvidenceId(String);

impl fmt::Display for EvidenceId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl FromStr for EvidenceId {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value.len() != EVIDENCE_ID_LENGTH
            || !value
                .chars()
                .all(|character| CROCKFORD_LOWER.contains(character))
        {
            return Err(
                "evidence IDs are 16 characters of canonical lowercase Crockford Base32, as a fact's evidence entry names them",
            );
        }
        Ok(Self(value.to_owned()))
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

/// One entry of `units`: the registered unit and, when it has a record of
/// its own, the kind the API states for it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Unit {
    #[serde(flatten)]
    pub node: LegalPerson,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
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
    pub units: Vec<Unit>,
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

/// A statement that shows a financial fact now and that the caller may
/// read; `column` (`own_period` or `comparative`) is kept as served.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(remote = "Self")]
pub struct FinancialFactStatement {
    pub financial_id: FinancialStatementId,
    pub column: String,
}

/// What a financial fact asserts: an exact decimal amount in units of the
/// currency, its accuracy and its reporting scope. The period is the fact's
/// `valid_time`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(remote = "Self")]
pub struct FinancialFactValue {
    pub amount: String,
    pub currency: String,
    pub accuracy: FinancialAccuracy,
    pub reporting_scope: String,
}

/// One rectangle, in the frame of the member that carries it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(remote = "Self")]
pub struct EvidenceRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// One role of a PDF entry on its 1-based physical page: the union box of
/// its rectangles in fractions of the displayed page, and the rectangles
/// when there are two or more. `role` is kept as served.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(remote = "Self")]
pub struct FinancialEvidenceRegion {
    pub role: String,
    pub page: u32,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    #[serde(default, deserialize_with = "at_least_two_rects")]
    pub rects: Vec<EvidenceRect>,
    #[serde(default, deserialize_with = "nonempty_quads")]
    pub quads: Vec<Vec<f64>>,
}

/// The geometry of a page a region names: width and height after
/// `rotation`, in `unit` (`pt` or `px`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(remote = "Self")]
pub struct EvidencePage {
    pub page: u32,
    pub width: f64,
    pub height: f64,
    pub unit: String,
    pub rotation: u32,
    #[serde(default, deserialize_with = "present")]
    pub reading_rotation: Option<u32>,
}

/// The part of the value's page an evidence image shows.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(remote = "Self")]
pub struct EvidenceImageWindow {
    pub page: u32,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// A role of the regions that meets the image's window, as fractions of
/// the whole image.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(remote = "Self")]
pub struct EvidenceImageHighlight {
    pub role: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    #[serde(default, deserialize_with = "at_least_two_rects")]
    pub rects: Vec<EvidenceRect>,
}

/// The evidence image of a PDF entry: its `status` (`available`,
/// `pending`, `unavailable`, `not_permitted`; kept as served) and, while
/// `available`, the planned default representation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(remote = "Self")]
pub struct FactEvidenceImage {
    pub status: String,
    #[serde(default, deserialize_with = "present")]
    pub media_type: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub width: Option<u32>,
    #[serde(default, deserialize_with = "present")]
    pub height: Option<u32>,
    #[serde(default, deserialize_with = "present")]
    pub footer_height: Option<u32>,
    #[serde(default, deserialize_with = "present")]
    pub dpr: Option<u32>,
    #[serde(default, deserialize_with = "present")]
    pub max_dpr: Option<u32>,
    #[serde(default, deserialize_with = "present")]
    pub window: Option<EvidenceImageWindow>,
    #[serde(default, deserialize_with = "nonempty_highlights")]
    pub highlights: Vec<EvidenceImageHighlight>,
}

/// One occurrence of a financial value in one filed member document, in
/// full. `role`, `kind` and the other vocabularies are kept as served; the
/// members every kind carries are required, and the members a known kind
/// carries are checked by [`FinancialFactTrace::validate`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(remote = "Self")]
pub struct FinancialEvidenceEntry {
    pub id: String,
    pub role: String,
    pub kind: String,
    /// Main's type, read here from an object only.
    #[serde(deserialize_with = "object")]
    pub source: OwnershipSource,
    pub observed_at: String,
    pub linked_at: String,
    pub document_id: DocumentId,
    #[serde(default, deserialize_with = "present")]
    pub content_sha256: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub licence: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub attribution: Option<String>,
    /// The value exactly as printed or serialized.
    #[serde(default, deserialize_with = "present")]
    pub display_value: Option<String>,
    /// The exponent of this occurrence's multiplier `10^scale`.
    pub scale: i32,
    /// True exactly when the served sign is the opposite of the printed one.
    pub negated: bool,
    /// This occurrence's own amount, an exact decimal string.
    pub amount: String,
    #[serde(default, deserialize_with = "present")]
    pub decimals: Option<i32>,
    #[serde(default, deserialize_with = "present")]
    pub unit_text: Option<String>,
    pub local_name: String,
    #[serde(default, deserialize_with = "present")]
    pub local_name_language: Option<String>,
    pub local_name_source: String,
    #[serde(default, deserialize_with = "present")]
    pub section_heading: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub period_heading: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub text_source: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub page_count: Option<u32>,
    #[serde(default)]
    pub regions: Vec<FinancialEvidenceRegion>,
    #[serde(default)]
    pub pages: Vec<EvidencePage>,
    #[serde(default, deserialize_with = "present")]
    pub image: Option<FactEvidenceImage>,
    #[serde(default, deserialize_with = "present")]
    pub element_id: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub xpath: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub hidden: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    pub source_line: Option<u32>,
    #[serde(default, deserialize_with = "present")]
    pub pointer: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub table: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub row: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub column: Option<String>,
}

impl FinancialEvidenceEntry {
    /// The page of the `value` region, where the number is printed.
    pub fn value_page(&self) -> Option<u32> {
        self.regions
            .iter()
            .find(|region| region.role == "value")
            .map(|region| region.page)
    }
}

/// A financial fact's trace: no events and no binding; `status` is derived
/// from the statements the caller can read and kept as served.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(remote = "Self")]
pub struct FinancialFactTrace {
    pub field: String,
    pub field_version: String,
    pub subject_id: CompanyId,
    pub assertion_kind: String,
    /// Main's type, read here from an object without a `null` member.
    #[serde(deserialize_with = "financial_valid_time")]
    pub valid_time: FactValidTime,
    pub asserted_at: String,
    /// `current`, `conflicting` or `superseded` in this version.
    pub status: String,
    /// Omitted when no readable statement shows the fact.
    #[serde(default, deserialize_with = "nonempty_statements")]
    pub statements: Vec<FinancialFactStatement>,
    /// The `primary` entry first. Always at least one.
    #[serde(deserialize_with = "nonempty_evidence")]
    pub evidence: Vec<FinancialEvidenceEntry>,
    pub value: FinancialFactValue,
}

/// A visible fact's trace and value, by `family`. Only an object with a
/// string `family` decodes; see the `Deserialize` impl.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "family", rename_all = "snake_case", remote = "Self")]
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
    /// A `financials.*` fact: the amount, the statements that show it and
    /// each readable evidence entry in full, with its locator.
    Financial(Box<FinancialFactTrace>),
    /// A family this version does not read, such as one the API added after
    /// it; the response keeps the assertion as served. A known family still
    /// decodes strictly.
    #[serde(other)]
    Unknown,
}

/// The derived decoder also reads a sequence: its first element as the
/// `family` and the rest as the members by position. It is given an object
/// alone, and reads the object's `family` as a variant name, which JSON
/// gives only as a string.
impl<'de> Deserialize<'de> for FactAssertion {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        FactAssertion::deserialize(MapOnly(deserializer))
    }
}

impl Serialize for FactAssertion {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        FactAssertion::serialize(self, serializer)
    }
}

/// Asks the inner deserializer for a map whatever the visitor asks for, so
/// a value that is not an object fails before the visitor reads it.
struct MapOnly<D>(D);

impl<'de, D> Deserializer<'de> for MapOnly<D>
where
    D: Deserializer<'de>,
{
    type Error = D::Error;

    fn deserialize_any<V>(self, visitor: V) -> Result<V::Value, D::Error>
    where
        V: Visitor<'de>,
    {
        self.0.deserialize_map(visitor)
    }

    fn is_human_readable(&self) -> bool {
        self.0.is_human_readable()
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf option unit unit_struct newtype_struct seq tuple
        tuple_struct map struct enum identifier ignored_any
    }
}

impl FactAssertion {
    /// The shared trace of the relationship and ownership families; the
    /// financial family has its own.
    pub fn trace(&self) -> Option<&FactTrace> {
        match self {
            Self::Relationship { trace, .. } | Self::Ownership { trace, .. } => Some(trace),
            Self::Financial(_) | Self::Unknown => None,
        }
    }
}

/// One fact by its permanent `fact_` ID. `assertion` is present exactly
/// while the fact is `active` or `redirected`; a restricted, split or
/// tombstoned fact is its identity alone.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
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

/// The comparison column's period: `period_start` and `period_end` for a
/// duration, `as_of` for an instant.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(remote = "Self")]
pub struct FinancialPeriod {
    #[serde(default, deserialize_with = "present")]
    pub period_start: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub period_end: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub as_of: Option<String>,
}

/// What a statement list item and a statement share. Every vocabulary is
/// kept as served: `kind`, `fiscal_period` and the rest are open, so a value
/// this version does not know reads as itself and never fails a read.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(remote = "Self")]
pub struct FinancialStatementHeader {
    /// `income_statement` or `balance_sheet` in this version; open.
    pub kind: String,
    /// `company` or `group`.
    pub reporting_scope: String,
    #[serde(default, deserialize_with = "present")]
    pub fiscal_year: Option<i32>,
    /// `FY` in this version; open.
    pub fiscal_period: String,
    /// A duration statement's own period, both days inclusive.
    #[serde(flatten)]
    pub period: FinancialPeriod,
    pub currency: String,
    #[serde(default, deserialize_with = "present")]
    pub accounting_standard: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub comparative_period: Option<FinancialPeriod>,
}

/// A member document that supplies a shown line, newest `filed_on` first.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(remote = "Self")]
pub struct FinancialSource {
    pub document_id: DocumentId,
    /// Main's type, read here from an object only.
    #[serde(deserialize_with = "object")]
    pub source: OwnershipSource,
    /// `inline_xbrl`, `xbrl`, `register_data` or `pdf`; open.
    pub format: String,
    #[serde(default, deserialize_with = "present")]
    pub filed_on: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub language: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub licence: Option<String>,
    /// The line a re-user must print, as the register words it.
    #[serde(default, deserialize_with = "present")]
    pub attribution: Option<String>,
}

/// One item of the statement list: the statement's header and sources, no
/// line and no value.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(remote = "Self")]
pub struct FinancialStatementSummary {
    pub object: String,
    pub financial_id: FinancialStatementId,
    #[serde(flatten)]
    pub header: FinancialStatementHeader,
    /// Always at least one.
    #[serde(deserialize_with = "nonempty_sources")]
    pub sources: Vec<FinancialSource>,
}

/// The statement list: newest first, one page with no cursor.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(remote = "Self")]
pub struct FinancialStatementListPage {
    pub object: String,
    pub requested_company_id: CompanyId,
    pub company_id: CompanyId,
    pub data: Vec<FinancialStatementSummary>,
    pub has_more: bool,
    /// Matching statements left out only because none of their sources is
    /// admitted for values, counted over every match whatever `limit` is;
    /// absent when none is.
    #[serde(default, deserialize_with = "present")]
    pub withheld_statements: Option<u64>,
}

/// How precise a value is: `basis` is `stated`, `inferred` or `unknown`;
/// `exact` replaces `decimals` when the source states an exact value.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(remote = "Self")]
pub struct FinancialAccuracy {
    pub basis: String,
    #[serde(default, deserialize_with = "present")]
    pub decimals: Option<i32>,
    #[serde(default, deserialize_with = "exact_true")]
    pub exact: bool,
}

/// The union box of the value as printed, in fractions of the displayed
/// page.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(remote = "Self")]
pub struct FinancialRegion {
    pub page: u32,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// The status of an evidence image: `available`, `pending`, `unavailable` or
/// `not_permitted`, kept as served.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(remote = "Self")]
pub struct FinancialEvidenceImage {
    pub status: String,
}

/// The compact evidence reference of a line's value: the occurrence's entry
/// ID, its `kind` (open) and member document, and the locator its kind
/// carries when one was recorded.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(remote = "Self")]
pub struct FinancialEvidenceReference {
    pub id: String,
    pub kind: String,
    pub document_id: DocumentId,
    #[serde(default, deserialize_with = "present")]
    pub region: Option<FinancialRegion>,
    #[serde(default, deserialize_with = "present")]
    pub image: Option<FinancialEvidenceImage>,
    #[serde(default, deserialize_with = "present")]
    pub element_id: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub xpath: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub pointer: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub table: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub row: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub column: Option<String>,
}

/// The comparison column's value: a fact of its own with its own evidence.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(remote = "Self")]
pub struct FinancialComparative {
    /// An exact decimal string in units of the statement's currency.
    pub value: String,
    pub accuracy: FinancialAccuracy,
    pub fact_id: FactId,
    pub evidence: FinancialEvidenceReference,
}

/// One line of a statement. `state` (`reported`, `conflicting`,
/// `comparative_only`) and `line_type` are open, so the value members are
/// read whenever served, whatever the state.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(remote = "Self")]
pub struct FinancialLineItem {
    pub key: String,
    pub name: String,
    pub line_type: String,
    pub state: String,
    /// The line's wording as filed, or the key where none is stored.
    pub local_name: String,
    #[serde(default, deserialize_with = "present")]
    pub local_name_language: Option<String>,
    pub local_name_source: String,
    /// An exact decimal string in units of the statement's currency.
    #[serde(default, deserialize_with = "present")]
    pub value: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub accuracy: Option<FinancialAccuracy>,
    #[serde(default, deserialize_with = "present")]
    pub fact_id: Option<FactId>,
    #[serde(default, deserialize_with = "present")]
    pub evidence: Option<FinancialEvidenceReference>,
    #[serde(default, deserialize_with = "conflicting_fact_ids")]
    pub conflicting_fact_ids: Vec<FactId>,
    #[serde(default, deserialize_with = "present")]
    pub comparative: Option<FinancialComparative>,
}

/// A key the own-period filing provably does not state; `reason` is open.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(remote = "Self")]
pub struct AbsentFinancialLineItem {
    pub key: String,
    pub name: String,
    pub reason: String,
}

/// `active` is the only status served; another is reserved.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(remote = "Self")]
pub struct FinancialStatementLifecycle {
    pub status: String,
}

/// One statement by its permanent `fin_` ID: the list item's header and
/// sources, and its lines in the catalog's order.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(remote = "Self")]
pub struct FinancialStatementResource {
    pub id: FinancialStatementId,
    pub object: String,
    pub lifecycle: FinancialStatementLifecycle,
    pub company_id: CompanyId,
    #[serde(flatten)]
    pub header: FinancialStatementHeader,
    /// Always at least one.
    #[serde(deserialize_with = "nonempty_sources")]
    pub sources: Vec<FinancialSource>,
    /// Always at least one.
    #[serde(deserialize_with = "nonempty_line_items")]
    pub line_items: Vec<FinancialLineItem>,
    #[serde(default, deserialize_with = "nonempty_absent_line_items")]
    pub absent_line_items: Vec<AbsentFinancialLineItem>,
}

/// The statement's envelope, read from a JSON object only as every object
/// of a financial response is; the client hands it on as an [`Envelope`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(remote = "Self")]
pub struct StatementEnvelope {
    pub data: FinancialStatementResource,
}

/// Implements `Deserialize` through [`MapOnly`] and `Serialize` as derived
/// for types whose derives carry `#[serde(remote = "Self")]`. The derived
/// struct decoder also reads a JSON array by position, as the members in
/// declaration order, so each of these decodes from a JSON object only.
macro_rules! object_only {
    ($($name:ident),+ $(,)?) => {$(
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: Deserializer<'de>,
            {
                $name::deserialize(MapOnly(deserializer))
            }
        }

        impl Serialize for $name {
            fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
            where
                S: Serializer,
            {
                $name::serialize(self, serializer)
            }
        }
    )+};
}

object_only!(
    FinancialPeriod,
    FinancialStatementHeader,
    FinancialSource,
    FinancialStatementSummary,
    FinancialStatementListPage,
    FinancialAccuracy,
    FinancialRegion,
    FinancialEvidenceImage,
    FinancialEvidenceReference,
    FinancialComparative,
    FinancialLineItem,
    AbsentFinancialLineItem,
    FinancialStatementLifecycle,
    FinancialStatementResource,
    StatementEnvelope,
);

/// A member of a type this module shares with the older responses, read
/// from a JSON object only where a financial response carries it.
fn object<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(MapOnly(deserializer))
}

/// An optional member that the contract types and never serves as `null`:
/// with `#[serde(default)]`, an absent member is `None` and a `null` one a
/// decode error, so `Some` is a member that was sent.
fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    match Option::<T>::deserialize(deserializer)? {
        Some(value) => Ok(Some(value)),
        None => Err(D::Error::custom(
            "invalid type: null, expected a value (the contract serves no member as null)",
        )),
    }
}

/// `exact` is only ever served as `true`; absent reads as `false`.
fn exact_true<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    if bool::deserialize(deserializer)? {
        Ok(true)
    } else {
        Err(D::Error::custom(
            "field `exact` is served only as `true` (absent when the value is not exact)",
        ))
    }
}

/// An array that holds at least `minimum` items when it is served: a
/// shorter one is a decode error naming the field, as a missing required
/// one is.
fn at_least<'de, D, T>(
    deserializer: D,
    field: &'static str,
    minimum: usize,
) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    let items = Vec::<T>::deserialize(deserializer)?;
    if items.is_empty() && minimum == 1 {
        return Err(D::Error::custom(format!(
            "empty field `{field}`, which requires at least one item"
        )));
    }
    if items.len() < minimum {
        return Err(D::Error::custom(format!(
            "field `{field}` holds {} items, which requires at least {minimum}",
            items.len()
        )));
    }
    Ok(items)
}

/// A required array that holds at least one item: an empty one is a decode
/// error naming the field, as a missing one is.
fn nonempty<'de, D, T>(deserializer: D, field: &'static str) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    at_least(deserializer, field, 1)
}

fn nonempty_sources<'de, D>(deserializer: D) -> Result<Vec<FinancialSource>, D::Error>
where
    D: Deserializer<'de>,
{
    nonempty(deserializer, "sources")
}

fn nonempty_line_items<'de, D>(deserializer: D) -> Result<Vec<FinancialLineItem>, D::Error>
where
    D: Deserializer<'de>,
{
    nonempty(deserializer, "line_items")
}

fn nonempty_evidence<'de, D>(deserializer: D) -> Result<Vec<FinancialEvidenceEntry>, D::Error>
where
    D: Deserializer<'de>,
{
    nonempty(deserializer, "evidence")
}

impl FactResource {
    /// Checks that this is the fact `requested` names, since `id` is the ID
    /// asked for whatever the family; then that a financial assertion is
    /// served only while the fact is active or redirected, and the members
    /// its known valid-time kind, status, evidence kinds and image status
    /// require and exclude, before anything is printed. The other families
    /// decode strictly already.
    ///
    /// An unknown or a financial assertion is kept only when `raw`, the
    /// response it was decoded from, names its family as a string member of
    /// an object assertion of an object fact in an object envelope: the
    /// derived decoders also read a sequence by position, so a fact or an
    /// envelope served as a sequence would otherwise decode around such an
    /// assertion. The relationship and ownership families decode as before.
    pub fn validate(&self, requested: &FactId, raw: &Value) -> Result<(), CgdError> {
        let served = raw
            .pointer("/data/assertion/family")
            .is_some_and(Value::is_string);
        if matches!(
            self.assertion,
            Some(FactAssertion::Unknown | FactAssertion::Financial(_))
        ) && !served
        {
            return Err(missing_member(
                "data.assertion.family",
                "an unknown or a financial family is read only as a string member of an object fact",
            ));
        }
        if &self.id != requested {
            return Err(CgdError::Decode(format!(
                "API response does not match the supported public contract: field `data.id` is {}, not the requested {requested}",
                self.id
            )));
        }
        match self.assertion.as_ref() {
            Some(FactAssertion::Financial(trace)) => {
                if matches!(
                    self.lifecycle.as_str(),
                    "restricted" | "split" | "tombstoned"
                ) {
                    return Err(unexpected_member(
                        "data.assertion",
                        &format!("not served on a {} fact", self.lifecycle),
                    ));
                }
                trace.validate(raw.pointer("/data/assertion").unwrap_or(&Value::Null))
            }
            _ => Ok(()),
        }
    }
}

object_only!(
    FinancialFactStatement,
    FinancialFactValue,
    EvidenceRect,
    FinancialEvidenceRegion,
    EvidencePage,
    EvidenceImageWindow,
    EvidenceImageHighlight,
    FactEvidenceImage,
    FinancialEvidenceEntry,
    FinancialFactTrace,
);

/// The valid time of a financial trace as served: an object without a
/// `null` member, read into the type the older families share.
#[derive(Deserialize)]
struct FinancialValidTime {
    kind: String,
    #[serde(default, deserialize_with = "present")]
    from: Option<String>,
    #[serde(default, deserialize_with = "present")]
    to: Option<String>,
}

fn financial_valid_time<'de, D>(deserializer: D) -> Result<FactValidTime, D::Error>
where
    D: Deserializer<'de>,
{
    let FinancialValidTime { kind, from, to } = object(deserializer)?;
    Ok(FactValidTime { kind, from, to })
}

fn nonempty_statements<'de, D>(deserializer: D) -> Result<Vec<FinancialFactStatement>, D::Error>
where
    D: Deserializer<'de>,
{
    nonempty(deserializer, "statements")
}

fn nonempty_highlights<'de, D>(deserializer: D) -> Result<Vec<EvidenceImageHighlight>, D::Error>
where
    D: Deserializer<'de>,
{
    nonempty(deserializer, "highlights")
}

fn nonempty_quads<'de, D>(deserializer: D) -> Result<Vec<Vec<f64>>, D::Error>
where
    D: Deserializer<'de>,
{
    nonempty(deserializer, "quads")
}

/// A single rectangle is its bounds, so a served list holds two or more.
fn at_least_two_rects<'de, D>(deserializer: D) -> Result<Vec<EvidenceRect>, D::Error>
where
    D: Deserializer<'de>,
{
    at_least(deserializer, "rects", 2)
}

/// An RFC 3339 `date-time`: a full date, `T`, `HH:MM:SS` with an optional
/// fraction, and `Z` or a `+HH:MM`/`-HH:MM` offset; `T` and `Z` may be
/// lower case.
fn is_date_time(value: &str) -> bool {
    let Some((date, time)) = value.split_once(['T', 't']) else {
        return false;
    };
    let two = |text: &str, maximum: u32| {
        text.len() == 2
            && text.bytes().all(|byte| byte.is_ascii_digit())
            && text.parse::<u32>().is_ok_and(|number| number <= maximum)
    };
    let (clock, offset) = match time.strip_suffix(['Z', 'z']) {
        Some(clock) => (clock, None),
        None => match time.len().checked_sub(6) {
            Some(at) if time.is_char_boundary(at) => (&time[..at], Some(&time[at..])),
            _ => return false,
        },
    };
    let offset_valid = offset.is_none_or(|offset| {
        matches!(offset.as_bytes()[0], b'+' | b'-')
            && offset.as_bytes()[3] == b':'
            && two(&offset[1..3], 23)
            && two(&offset[4..6], 59)
    });
    let (whole, fraction) = clock
        .split_once('.')
        .map_or((clock, None), |(whole, fraction)| (whole, Some(fraction)));
    let fraction_valid = fraction.is_none_or(|fraction| {
        !fraction.is_empty() && fraction.bytes().all(|byte| byte.is_ascii_digit())
    });
    let mut parts = whole.split(':');
    let clock_valid = matches!(
        (parts.next(), parts.next(), parts.next(), parts.next()),
        (Some(hour), Some(minute), Some(second), None)
            if two(hour, 23) && two(minute, 59) && two(second, 60)
    );
    if !(is_full_date(date) && offset_valid && fraction_valid && clock_valid) {
        return false;
    }
    if !whole.ends_with(":60") {
        return true;
    }
    // An inserted second is in the last minute of a UTC month (RFC 3339 §5.7).
    // The two-digit fields and the full date have already been checked.
    let number = |s: &str| s.parse::<i32>().expect("checked decimal digits");
    let offset_minutes = offset.map_or(0, |s| {
        let minutes = 60 * number(&s[1..3]) + number(&s[4..6]);
        if s.starts_with('-') {
            -minutes
        } else {
            minutes
        }
    });
    let utc_minute = 60 * number(&whole[..2]) + number(&whole[3..5]) - offset_minutes;
    let day = number(&date[8..]);
    match utc_minute {
        -1 => day == 1,
        1439 => !is_full_date(&format!("{}{:02}", &date[..8], day + 1)),
        _ => false,
    }
}

fn date_time(path: &str, value: &str) -> Result<(), CgdError> {
    if is_date_time(value) {
        Ok(())
    } else {
        Err(invalid_member(
            path,
            "is not an RFC 3339 date-time (YYYY-MM-DDTHH:MM:SS, a fraction, Z or an offset)",
        ))
    }
}

/// Whether `member` is a key of the object `raw`, whatever its value: a
/// member that a known kind or status excludes is refused when sent, an
/// empty list or `null` included.
fn sent(raw: &Value, member: &str) -> bool {
    raw.get(member).is_some()
}

impl FinancialFactTrace {
    /// The field's pattern and version and the assertion time; an
    /// `interval` valid time carries both dates and an `instant` its date
    /// alone, each a date; a `current` fact names the statements that show
    /// it, a `conflicting` or `superseded` one none; a financial trace never
    /// serves `events`, `binding` or `statement`; the value's decimal
    /// string, currency and accuracy; each entry carries what its known
    /// kind requires and nothing it excludes. Another kind or status
    /// requires nothing more, so it stays readable. `raw` is the assertion
    /// as served; paths are named from the response's `data`.
    pub fn validate(&self, raw: &Value) -> Result<(), CgdError> {
        let field = self.field.strip_prefix("financials.");
        if !field.is_some_and(is_line_key) {
            return Err(invalid_member(
                "data.assertion.field",
                "is not `financials.` followed by a line key",
            ));
        }
        discriminator("data.assertion.field_version", &self.field_version, "v1")?;
        date_time("data.assertion.asserted_at", &self.asserted_at)?;
        let valid_time = &self.valid_time;
        let required: &[(&str, bool)] = match valid_time.kind.as_str() {
            "interval" => &[
                ("from", valid_time.from.is_some()),
                ("to", valid_time.to.is_some()),
            ],
            "instant" => &[("from", valid_time.from.is_some())],
            "timeless" => {
                return Err(invalid_member(
                    "data.assertion.valid_time.kind",
                    "a financial value has a reporting period",
                ))
            }
            _ => &[],
        };
        for (member, present) in required {
            if !present {
                return Err(missing_member(
                    &format!("data.assertion.valid_time.{member}"),
                    &format!("required for an {} valid time", valid_time.kind),
                ));
            }
        }
        if valid_time.kind == "instant" && valid_time.to.is_some() {
            return Err(unexpected_member(
                "data.assertion.valid_time.to",
                "not served on an instant valid time",
            ));
        }
        for (member, value) in [("from", &valid_time.from), ("to", &valid_time.to)] {
            if let Some(date) = value {
                full_date(&format!("data.assertion.valid_time.{member}"), date)?;
            }
        }
        if self.status == "current" && self.statements.is_empty() {
            return Err(missing_member(
                "data.assertion.statements",
                "required for a current fact",
            ));
        }
        // `statements` are the readable statements that show the fact now,
        // which a conflicting or superseded fact has none of.
        if matches!(self.status.as_str(), "conflicting" | "superseded") && sent(raw, "statements") {
            return Err(unexpected_member(
                "data.assertion.statements",
                &format!("not served on a {} fact", self.status),
            ));
        }
        for member in ["events", "binding", "statement"] {
            if sent(raw, member) {
                return Err(unexpected_member(
                    &format!("data.assertion.{member}"),
                    "never served on a financial fact",
                ));
            }
        }
        decimal("data.assertion.value.amount", &self.value.amount)?;
        currency("data.assertion.value.currency", &self.value.currency)?;
        self.value
            .accuracy
            .validate("data.assertion.value.accuracy")?;
        for (index, entry) in self.evidence.iter().enumerate() {
            let expected_role = if index == 0 {
                "primary"
            } else {
                "corroborating"
            };
            discriminator(
                &format!("data.assertion.evidence[{index}].role"),
                &entry.role,
                expected_role,
            )?;
            entry.validate(
                &format!("data.assertion.evidence[{index}]"),
                &raw["evidence"][index],
            )?;
        }
        Ok(())
    }
}

impl FinancialEvidenceEntry {
    /// Every entry's `id` follows the fixed evidence ID grammar, whatever
    /// its kind, so `facts evidence-image` accepts it; its times, hash,
    /// amount and counts follow their formats and ranges, every kind but a
    /// hidden Inline XBRL fact prints its value, and a wording language is
    /// the filing's. The members of the four known kinds: a
    /// `pdf_page_region` entry's printed text, page geometry, required
    /// regions (the value's first) and image, and the filing's wording; an
    /// element entry's printed value (none for a hidden Inline XBRL fact);
    /// a `json_pointer` entry's printed value and at most one locator, a
    /// pointer or a table location with all three of its parts; an
    /// XBRL-XML or `json_pointer` entry's scale 0. A known kind's excluded
    /// members are refused when sent (`raw` is the entry as served). An
    /// image, regions and pages present are checked for their own rules.
    fn validate(&self, path: &str, raw: &Value) -> Result<(), CgdError> {
        if let Err(message) = EvidenceId::from_str(&self.id) {
            return Err(CgdError::Decode(format!(
                "API response does not match the supported public contract: field `{path}.id` is malformed ({message})"
            )));
        }
        let kind = self.kind.as_str();
        let visible = self.hidden != Some(true);
        let required: &[(&str, bool)] = match kind {
            "pdf_page_region" => &[
                ("display_value", self.display_value.is_some()),
                ("period_heading", self.period_heading.is_some()),
                ("text_source", self.text_source.is_some()),
                ("page_count", self.page_count.is_some()),
                ("regions", !self.regions.is_empty()),
                ("pages", !self.pages.is_empty()),
                ("image", self.image.is_some()),
            ],
            "inline_xbrl_element" => &[
                ("hidden", self.hidden.is_some()),
                ("display_value", !visible || self.display_value.is_some()),
            ],
            "xbrl_xml_element" | "json_pointer" => {
                &[("display_value", self.display_value.is_some())]
            }
            _ => &[],
        };
        for (member, present) in required {
            if !present {
                return Err(missing_member(
                    &format!("{path}.{member}"),
                    &format!("required for {kind}"),
                ));
            }
        }
        // The display of every kind, a future one included, but a hidden
        // Inline XBRL fact's.
        if self.display_value.is_none() && !(kind == "inline_xbrl_element" && !visible) {
            return Err(missing_member(
                &format!("{path}.display_value"),
                "required for every evidence kind but a hidden Inline XBRL fact",
            ));
        }
        for (index, region) in self.regions.iter().enumerate() {
            region.validate(&format!("{path}.regions[{index}]"))?;
        }
        for (index, page) in self.pages.iter().enumerate() {
            page.validate(&format!("{path}.pages[{index}]"))?;
        }
        if kind == "pdf_page_region" {
            self.validate_regions(path)?;
        }
        let table = [
            ("table", self.table.is_some()),
            ("row", self.row.is_some()),
            ("column", self.column.is_some()),
        ];
        let table_named = table.iter().any(|(_, present)| *present);
        if kind == "json_pointer" && self.pointer.is_some() && table_named {
            return Err(CgdError::Decode(format!(
                "API response does not match the supported public contract: fields `{path}.pointer` and `{path}.table`, `row`, `column` are mutually exclusive locators of json_pointer"
            )));
        }
        if kind == "json_pointer" && table_named {
            for (member, present) in table {
                if !present {
                    return Err(missing_member(
                        &format!("{path}.{member}"),
                        "required with the other parts of a table location",
                    ));
                }
            }
        }
        const PDF_ONLY: [&str; 7] = [
            "regions",
            "pages",
            "image",
            "text_source",
            "page_count",
            "period_heading",
            "unit_text",
        ];
        const ELEMENT: [&str; 2] = ["element_id", "xpath"];
        const JSON: [&str; 4] = ["pointer", "table", "row", "column"];
        let excluded: Vec<&str> = match kind {
            "pdf_page_region" => [&ELEMENT[..], &JSON, &["hidden", "source_line"]].concat(),
            "inline_xbrl_element" => [&PDF_ONLY[..], &JSON, &["source_line"]].concat(),
            "xbrl_xml_element" => [&PDF_ONLY[..], &JSON, &["hidden", "section_heading"]].concat(),
            "json_pointer" => [
                &PDF_ONLY[..],
                &ELEMENT,
                &["hidden", "source_line", "section_heading"],
            ]
            .concat(),
            _ => Vec::new(),
        };
        if let Some(member) = excluded.into_iter().find(|member| sent(raw, member)) {
            return Err(unexpected_member(
                &format!("{path}.{member}"),
                &format!("not served on a {kind} entry"),
            ));
        }
        if matches!(kind, "xbrl_xml_element" | "json_pointer") && self.scale != 0 {
            return Err(invalid_member(
                &format!("{path}.scale"),
                &format!("is not 0, the only scale of a {kind} entry"),
            ));
        }
        let source = self.local_name_source.as_str();
        if source != "filing" && (self.local_name_language.is_some() || kind == "pdf_page_region") {
            return Err(invalid_member(
                &format!("{path}.local_name_source"),
                &format!("is {source} where the wording is the filing's (a PDF entry's, or one with a local_name_language)"),
            ));
        }
        date_time(&format!("{path}.observed_at"), &self.observed_at)?;
        date_time(&format!("{path}.linked_at"), &self.linked_at)?;
        let hash_valid = |hash: &str| {
            hash.len() == 64
                && hash
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        };
        if self
            .content_sha256
            .as_deref()
            .is_some_and(|hash| !hash_valid(hash))
        {
            return Err(invalid_member(
                &format!("{path}.content_sha256"),
                "is not 64 lowercase hexadecimal digits",
            ));
        }
        decimal(&format!("{path}.amount"), &self.amount)?;
        for (member, value) in [
            ("page_count", self.page_count),
            ("source_line", self.source_line),
        ] {
            if let Some(value) = value {
                int32_at_least(&format!("{path}.{member}"), u64::from(value), 1)?;
            }
        }
        if let Some(image) = self.image.as_ref() {
            image.validate(&format!("{path}.image"), &raw["image"])?;
        }
        Ok(())
    }
}

impl FinancialEvidenceEntry {
    /// A published PDF value has a `value`, a `row_label` and a
    /// `period_heading` region, a `unit_header` region when its `scale` is
    /// not 0 and a `section_heading` region when a section heading is
    /// printed; a text-bearing region takes its text from the entry, so a
    /// `unit_header` region requires `unit_text` and a `section_heading`
    /// region `section_heading` (the others' texts are required members);
    /// `pages` gives the geometry of every page a region names; the `value`
    /// region comes first. Other roles and further pages stay readable.
    fn validate_regions(&self, path: &str) -> Result<(), CgdError> {
        let required = [
            ("value", true),
            ("row_label", true),
            ("period_heading", true),
            ("unit_header", self.scale != 0),
            ("section_heading", self.section_heading.is_some()),
        ];
        for (role, needed) in required {
            if needed && !self.regions.iter().any(|region| region.role == role) {
                return Err(CgdError::Decode(format!(
                    "API response does not match the supported public contract: field `{path}.regions` has no `{role}` region (required for pdf_page_region)"
                )));
            }
        }
        for (role, member, present) in [
            ("unit_header", "unit_text", self.unit_text.is_some()),
            (
                "section_heading",
                "section_heading",
                self.section_heading.is_some(),
            ),
        ] {
            if !present && self.regions.iter().any(|region| region.role == role) {
                return Err(missing_member(
                    &format!("{path}.{member}"),
                    &format!("required with a `{role}` region"),
                ));
            }
        }
        for (index, region) in self.regions.iter().enumerate() {
            if !self.pages.iter().any(|page| page.page == region.page) {
                return Err(CgdError::Decode(format!(
                    "API response does not match the supported public contract: field `{path}.pages` has no page {}, which `{path}.regions[{index}]` names (required for pdf_page_region)",
                    region.page
                )));
            }
        }
        if self
            .regions
            .first()
            .is_some_and(|region| region.role != "value")
        {
            return Err(invalid_member(
                &format!("{path}.regions[0].role"),
                "is not value, the region a PDF entry names first",
            ));
        }
        Ok(())
    }
}

impl EvidenceRect {
    /// A rectangle within the frame of the member that carries it; a
    /// region's own rectangles also have an extent.
    fn validate(&self, path: &str, extent: bool) -> Result<(), CgdError> {
        fraction(&format!("{path}.x"), self.x, false)?;
        fraction(&format!("{path}.y"), self.y, false)?;
        fraction(&format!("{path}.w"), self.w, extent)?;
        fraction(&format!("{path}.h"), self.h, extent)
    }
}

impl FinancialEvidenceRegion {
    /// A 1-based page, a box with an extent within the page, its
    /// rectangles and its quadrilaterals of eight fractions.
    fn validate(&self, path: &str) -> Result<(), CgdError> {
        int32_at_least(&format!("{path}.page"), u64::from(self.page), 1)?;
        fraction(&format!("{path}.x"), self.x, false)?;
        fraction(&format!("{path}.y"), self.y, false)?;
        fraction(&format!("{path}.w"), self.w, true)?;
        fraction(&format!("{path}.h"), self.h, true)?;
        for (index, rect) in self.rects.iter().enumerate() {
            rect.validate(&format!("{path}.rects[{index}]"), true)?;
        }
        for (index, quad) in self.quads.iter().enumerate() {
            if quad.len() != 8 || !quad.iter().all(|value| (0.0..=1.0).contains(value)) {
                return Err(invalid_member(
                    &format!("{path}.quads[{index}]"),
                    "is not eight fractions of the page",
                ));
            }
        }
        Ok(())
    }
}

impl EvidencePage {
    /// A 1-based page with a positive size and a right-angle rotation.
    fn validate(&self, path: &str) -> Result<(), CgdError> {
        int32_at_least(&format!("{path}.page"), u64::from(self.page), 1)?;
        for (member, value) in [("width", self.width), ("height", self.height)] {
            if value <= 0.0 {
                return Err(invalid_member(
                    &format!("{path}.{member}"),
                    "is not positive",
                ));
            }
        }
        for (member, value) in [
            ("rotation", Some(self.rotation)),
            ("reading_rotation", self.reading_rotation),
        ] {
            if value.is_some_and(|degrees| ![0, 90, 180, 270].contains(&degrees)) {
                return Err(invalid_member(
                    &format!("{path}.{member}"),
                    "is not 0, 90, 180 or 270",
                ));
            }
        }
        Ok(())
    }
}

impl FactEvidenceImage {
    /// An `available` image carries its planned representation, a PNG at 1
    /// or 2 device pixels; another known status carries the status alone,
    /// so a member it excludes is refused when sent (`raw` is the image as
    /// served). A status this version does not know requires and excludes
    /// nothing. The sizes, the window and the highlights follow their
    /// ranges whatever the status.
    fn validate(&self, path: &str, raw: &Value) -> Result<(), CgdError> {
        let members = [
            ("media_type", self.media_type.is_some()),
            ("width", self.width.is_some()),
            ("height", self.height.is_some()),
            ("footer_height", self.footer_height.is_some()),
            ("dpr", self.dpr.is_some()),
            ("max_dpr", self.max_dpr.is_some()),
            ("window", self.window.is_some()),
            ("highlights", !self.highlights.is_empty()),
        ];
        let status = self.status.as_str();
        for (member, present) in members {
            match status {
                "available" if !present => {
                    return Err(missing_member(
                        &format!("{path}.{member}"),
                        "required for an available image",
                    ));
                }
                "pending" | "unavailable" | "not_permitted" if sent(raw, member) => {
                    return Err(unexpected_member(
                        &format!("{path}.{member}"),
                        &format!("not served on a {status} image"),
                    ));
                }
                _ => {}
            }
        }
        if status == "available" {
            if self.media_type.as_deref() != Some("image/png") {
                return Err(invalid_member(
                    &format!("{path}.media_type"),
                    "is not image/png, an available image's type",
                ));
            }
            if !matches!(self.dpr, Some(1 | 2)) {
                return Err(invalid_member(
                    &format!("{path}.dpr"),
                    "is not 1 or 2, an available image's default",
                ));
            }
        }
        for (member, value) in [
            ("width", self.width),
            ("height", self.height),
            ("footer_height", self.footer_height),
        ] {
            if let Some(value) = value {
                int32_at_least(&format!("{path}.{member}"), u64::from(value), 1)?;
            }
        }
        for (member, value) in [("dpr", self.dpr), ("max_dpr", self.max_dpr)] {
            if value.is_some_and(|value| !(1..=3).contains(&value)) {
                return Err(invalid_member(
                    &format!("{path}.{member}"),
                    "is not within 1 to 3",
                ));
            }
        }
        if let Some(window) = self.window.as_ref() {
            let window_path = format!("{path}.window");
            int32_at_least(&format!("{window_path}.page"), u64::from(window.page), 1)?;
            fraction(&format!("{window_path}.x"), window.x, false)?;
            fraction(&format!("{window_path}.y"), window.y, false)?;
            fraction(&format!("{window_path}.w"), window.w, true)?;
            fraction(&format!("{window_path}.h"), window.h, true)?;
        }
        for (index, highlight) in self.highlights.iter().enumerate() {
            let highlight_path = format!("{path}.highlights[{index}]");
            EvidenceRect {
                x: highlight.x,
                y: highlight.y,
                w: highlight.w,
                h: highlight.h,
            }
            .validate(&highlight_path, false)?;
            for (rect_index, rect) in highlight.rects.iter().enumerate() {
                rect.validate(&format!("{highlight_path}.rects[{rect_index}]"), false)?;
            }
        }
        Ok(())
    }
}

/// Omitted when empty, so a served one holds at least one item.
fn nonempty_absent_line_items<'de, D>(
    deserializer: D,
) -> Result<Vec<AbsentFinancialLineItem>, D::Error>
where
    D: Deserializer<'de>,
{
    nonempty(deserializer, "absent_line_items")
}

/// The disagreeing values' facts: two or more when served.
fn conflicting_fact_ids<'de, D>(deserializer: D) -> Result<Vec<FactId>, D::Error>
where
    D: Deserializer<'de>,
{
    at_least(deserializer, "conflicting_fact_ids", 2)
}

/// The decode error of a member that a known kind, period label, state or
/// evidence kind requires, named by its path in the response.
fn missing_member(path: &str, rule: &str) -> CgdError {
    CgdError::Decode(format!(
        "API response does not match the supported public contract: missing field `{path}` ({rule})"
    ))
}

/// The decode error of a member that a known state excludes, named by its
/// path in the response.
fn unexpected_member(path: &str, rule: &str) -> CgdError {
    CgdError::Decode(format!(
        "API response does not match the supported public contract: unexpected field `{path}` ({rule})"
    ))
}

/// The decode error of a member whose value the contract does not allow,
/// named by its path in the response.
fn invalid_member(path: &str, rule: &str) -> CgdError {
    CgdError::Decode(format!(
        "API response does not match the supported public contract: field `{path}` {rule}"
    ))
}

/// An RFC 3339 `full-date`: exactly ten bytes `YYYY-MM-DD` naming a day of
/// the Gregorian calendar.
fn is_full_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let number = |start: usize, end: usize| {
        bytes[start..end]
            .iter()
            .all(u8::is_ascii_digit)
            .then(|| value[start..end].parse::<u32>().ok())
            .flatten()
    };
    let (Some(year), Some(month), Some(day)) = (number(0, 4), number(5, 7), number(8, 10)) else {
        return false;
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&day)
}

fn full_date(path: &str, value: &str) -> Result<(), CgdError> {
    if is_full_date(value) {
        Ok(())
    } else {
        Err(invalid_member(
            path,
            "is not a date (exactly YYYY-MM-DD, a calendar day)",
        ))
    }
}

/// `Money`: an exact decimal string, `^-?[0-9]+(\.[0-9]+)?$`.
fn decimal(path: &str, value: &str) -> Result<(), CgdError> {
    let unsigned = value.strip_prefix('-').unwrap_or(value);
    let (whole, fraction) = unsigned
        .split_once('.')
        .map_or((unsigned, None), |(whole, fraction)| {
            (whole, Some(fraction))
        });
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    if digits(whole) && fraction.is_none_or(digits) {
        Ok(())
    } else {
        Err(invalid_member(
            path,
            "is not an exact decimal string (digits, an optional sign and fraction)",
        ))
    }
}

/// A currency: three capital letters.
fn currency(path: &str, value: &str) -> Result<(), CgdError> {
    if value.len() == 3 && value.bytes().all(|byte| byte.is_ascii_uppercase()) {
        Ok(())
    } else {
        Err(invalid_member(path, "is not three capital letters"))
    }
}

/// A line key, `^[a-z][a-z_]{0,63}$`.
fn is_line_key(value: &str) -> bool {
    let bytes = value.as_bytes();
    (1..=64).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || *byte == b'_')
}

fn line_key(path: &str, value: &str) -> Result<(), CgdError> {
    if is_line_key(value) {
        Ok(())
    } else {
        Err(invalid_member(
            path,
            "is not a line key (a lowercase letter, then up to 63 lowercase letters or underscores)",
        ))
    }
}

/// An evidence entry's ID: sixteen characters of lowercase Crockford
/// Base32.
fn is_evidence_id(value: &str) -> bool {
    value.len() == EVIDENCE_ID_LENGTH
        && value
            .chars()
            .all(|character| CROCKFORD_LOWER.contains(character))
}

fn evidence_id(path: &str, value: &str) -> Result<(), CgdError> {
    if is_evidence_id(value) {
        Ok(())
    } else {
        Err(invalid_member(
            path,
            "is not an evidence ID (16 characters of lowercase Crockford Base32)",
        ))
    }
}

/// An `int32` member with a lower bound.
fn int32_at_least(path: &str, value: u64, minimum: u64) -> Result<(), CgdError> {
    if value < minimum {
        return Err(invalid_member(
            path,
            &format!("is below its minimum {minimum}"),
        ));
    }
    if value > i32::MAX as u64 {
        return Err(invalid_member(path, "is beyond int32"));
    }
    Ok(())
}

/// A fraction of the page: within `[0, 1]`, or `(0, 1]` for an extent.
fn fraction(path: &str, value: f64, extent: bool) -> Result<(), CgdError> {
    let low_ok = if extent { value > 0.0 } else { value >= 0.0 };
    if low_ok && value <= 1.0 {
        Ok(())
    } else if extent {
        Err(invalid_member(path, "is not within (0, 1]"))
    } else {
        Err(invalid_member(path, "is not within [0, 1]"))
    }
}

/// The resource discriminator `object`.
fn discriminator(path: &str, value: &str, expected: &str) -> Result<(), CgdError> {
    if value == expected {
        Ok(())
    } else {
        Err(invalid_member(path, &format!("is not {expected}")))
    }
}

impl FinancialPeriod {
    /// `as_of` alone or `period_start` with `period_end`, whatever the kind,
    /// each a date. `path` is the members' prefix, such as `data.` or
    /// `data.comparative_period.`.
    fn validate(&self, path: &str) -> Result<(), CgdError> {
        let shape = "a period is `as_of` alone or `period_start` with `period_end`";
        match (
            self.period_start.is_some(),
            self.period_end.is_some(),
            self.as_of.is_some(),
        ) {
            (true, true, false) | (false, false, true) => {}
            (true, true, true) => return Err(unexpected_member(&format!("{path}as_of"), shape)),
            (true, false, true) => {
                return Err(unexpected_member(&format!("{path}period_start"), shape));
            }
            (false, true, true) => {
                return Err(unexpected_member(&format!("{path}period_end"), shape));
            }
            (true, false, false) => {
                return Err(missing_member(&format!("{path}period_end"), shape));
            }
            (false, true, false) => {
                return Err(missing_member(&format!("{path}period_start"), shape));
            }
            (false, false, false) => {
                return Err(missing_member(
                    &format!("{path}as_of`, or `{path}period_start` and `{path}period_end"),
                    shape,
                ));
            }
        }
        for (member, value) in [
            ("period_start", &self.period_start),
            ("period_end", &self.period_end),
            ("as_of", &self.as_of),
        ] {
            if let Some(date) = value {
                full_date(&format!("{path}{member}"), date)?;
            }
        }
        Ok(())
    }
}

impl FinancialStatementHeader {
    /// The own and the comparison period's shape and dates, whatever the
    /// kind; then the members the known `FY` label and the two known kinds
    /// require. Another kind or label requires nothing more, so it stays
    /// readable. The currency and an accounting standard follow their
    /// patterns.
    fn validate(&self, path: &str) -> Result<(), CgdError> {
        self.period.validate(path)?;
        let comparative = self.comparative_period.as_ref();
        if let Some(period) = comparative {
            period.validate(&format!("{path}comparative_period."))?;
        }
        if self.fiscal_period == "FY" && self.fiscal_year.is_none() {
            return Err(missing_member(
                &format!("{path}fiscal_year"),
                "required for FY",
            ));
        }
        let required: &[(&str, Option<&Option<String>>)] = match self.kind.as_str() {
            "income_statement" => &[
                ("period_start", Some(&self.period.period_start)),
                ("period_end", Some(&self.period.period_end)),
                (
                    "comparative_period.period_start",
                    comparative.map(|period| &period.period_start),
                ),
                (
                    "comparative_period.period_end",
                    comparative.map(|period| &period.period_end),
                ),
            ],
            "balance_sheet" => &[
                ("as_of", Some(&self.period.as_of)),
                (
                    "comparative_period.as_of",
                    comparative.map(|period| &period.as_of),
                ),
            ],
            _ => &[],
        };
        for (member, value) in required {
            if matches!(value, Some(None)) {
                return Err(missing_member(
                    &format!("{path}{member}"),
                    &format!("required for {}", self.kind),
                ));
            }
        }
        currency(&format!("{path}currency"), &self.currency)?;
        if let Some(standard) = self.accounting_standard.as_deref() {
            let bytes = standard.as_bytes();
            let valid = bytes.first().is_some_and(u8::is_ascii_lowercase)
                && bytes.iter().all(|byte| {
                    byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'_'
                });
            if !valid {
                return Err(invalid_member(
                    &format!("{path}accounting_standard"),
                    "is not lowercase letters, digits and underscores after a letter",
                ));
            }
        }
        Ok(())
    }
}

impl FinancialSource {
    /// A filing date is a date.
    fn validate(&self, path: &str) -> Result<(), CgdError> {
        if let Some(filed_on) = self.filed_on.as_deref() {
            full_date(&format!("{path}.filed_on"), filed_on)?;
        }
        Ok(())
    }
}

fn validate_sources(sources: &[FinancialSource], path: &str) -> Result<(), CgdError> {
    for (index, source) in sources.iter().enumerate() {
        source.validate(&format!("{path}sources[{index}]"))?;
    }
    Ok(())
}

impl FinancialAccuracy {
    /// `exact` replaces `decimals`, and an `unknown` basis serves neither.
    /// Another basis stays open.
    fn validate(&self, path: &str) -> Result<(), CgdError> {
        if self.exact && self.decimals.is_some() {
            return Err(unexpected_member(
                &format!("{path}.decimals"),
                "not served with exact",
            ));
        }
        if self.basis == "unknown" {
            for (member, present) in [("decimals", self.decimals.is_some()), ("exact", self.exact)]
            {
                if present {
                    return Err(unexpected_member(
                        &format!("{path}.{member}"),
                        "not served with an unknown basis",
                    ));
                }
            }
        }
        Ok(())
    }
}

impl FinancialRegion {
    /// A 1-based page, an origin on the page and a non-empty extent no
    /// larger than it, in fractions of the displayed page.
    fn validate(&self, path: &str) -> Result<(), CgdError> {
        int32_at_least(&format!("{path}.page"), u64::from(self.page), 1)?;
        fraction(&format!("{path}.x"), self.x, false)?;
        fraction(&format!("{path}.y"), self.y, false)?;
        fraction(&format!("{path}.w"), self.w, true)?;
        fraction(&format!("{path}.h"), self.h, true)?;
        Ok(())
    }
}

impl FinancialEvidenceReference {
    /// The entry ID's grammar, whatever the kind. A `pdf_page_region`
    /// reference carries its region and image status and no other locator;
    /// an element reference one of `element_id` and `xpath` at most and no
    /// region, image, pointer or table location; a `json_pointer` reference
    /// no region, image or element locator, and at most one of its pointer
    /// and a table location with all three parts. Another kind stays open.
    fn validate(&self, path: &str) -> Result<(), CgdError> {
        evidence_id(&format!("{path}.id"), &self.id)?;
        if self.kind == "json_pointer" {
            let table = [
                ("table", self.table.is_some()),
                ("row", self.row.is_some()),
                ("column", self.column.is_some()),
            ];
            let table_named = table.iter().any(|(_, present)| *present);
            if self.pointer.is_some() && table_named {
                return Err(CgdError::Decode(format!(
                    "API response does not match the supported public contract: fields `{path}.pointer` and `{path}.table`, `row`, `column` are mutually exclusive locators of json_pointer"
                )));
            }
            if table_named {
                for (member, present) in table {
                    if !present {
                        return Err(missing_member(
                            &format!("{path}.{member}"),
                            "required with the other parts of a table location",
                        ));
                    }
                }
            }
        }
        if self.kind == "pdf_page_region" {
            for (member, present) in [
                ("region", self.region.is_some()),
                ("image", self.image.is_some()),
            ] {
                if !present {
                    return Err(missing_member(
                        &format!("{path}.{member}"),
                        "required for pdf_page_region",
                    ));
                }
            }
        }
        let excluded: &[&str] = match self.kind.as_str() {
            "pdf_page_region" => &["element_id", "xpath", "pointer", "table", "row", "column"],
            "inline_xbrl_element" | "xbrl_xml_element" => {
                &["region", "image", "pointer", "table", "row", "column"]
            }
            "json_pointer" => &["region", "image", "element_id", "xpath"],
            _ => &[],
        };
        let served = [
            ("region", self.region.is_some()),
            ("image", self.image.is_some()),
            ("element_id", self.element_id.is_some()),
            ("xpath", self.xpath.is_some()),
            ("pointer", self.pointer.is_some()),
            ("table", self.table.is_some()),
            ("row", self.row.is_some()),
            ("column", self.column.is_some()),
        ];
        for (member, present) in served {
            if present && excluded.contains(&member) {
                return Err(unexpected_member(
                    &format!("{path}.{member}"),
                    &format!("not served on a {} reference", self.kind),
                ));
            }
        }
        if matches!(
            self.kind.as_str(),
            "inline_xbrl_element" | "xbrl_xml_element"
        ) && self.element_id.is_some()
            && self.xpath.is_some()
        {
            return Err(CgdError::Decode(format!(
                "API response does not match the supported public contract: fields `{path}.element_id` and `{path}.xpath` are mutually exclusive locators of {}",
                self.kind
            )));
        }
        if let Some(region) = self.region.as_ref() {
            region.validate(&format!("{path}.region"))?;
        }
        Ok(())
    }
}

impl FinancialComparative {
    /// The comparison value's decimal string, accuracy and evidence.
    fn validate(&self, path: &str) -> Result<(), CgdError> {
        decimal(&format!("{path}.value"), &self.value)?;
        self.accuracy.validate(&format!("{path}.accuracy"))?;
        self.evidence.validate(&format!("{path}.evidence"))
    }
}

impl FinancialLineItem {
    /// Whether this version knows the line's `state`.
    pub fn state_is_known(&self) -> bool {
        matches!(
            self.state.as_str(),
            "reported" | "conflicting" | "comparative_only"
        )
    }

    /// A `reported` line carries its value, accuracy, fact and evidence; a
    /// `comparative_only` line its comparative. A known state also excludes
    /// what it contradicts: a `conflicting` line has no own-period value, no
    /// comparative and no wording language, a `comparative_only` line no
    /// own-period value and no conflicting facts, a `reported` line no
    /// conflicting facts. A known wording source fits the line: a language
    /// is the filing's, and a conflicting line's wording is its key; an
    /// unknown source stays open. The key, the values, the conflicting facts
    /// (each once), the accuracies and each evidence reference are checked
    /// for their own rules.
    fn validate(&self, path: &str) -> Result<(), CgdError> {
        let conflicting_facts = !self.conflicting_fact_ids.is_empty();
        let excluded: &[(&str, bool)] = match self.state.as_str() {
            "reported" => &[("conflicting_fact_ids", conflicting_facts)],
            "conflicting" => &[
                ("value", self.value.is_some()),
                ("accuracy", self.accuracy.is_some()),
                ("fact_id", self.fact_id.is_some()),
                ("evidence", self.evidence.is_some()),
                ("comparative", self.comparative.is_some()),
                ("local_name_language", self.local_name_language.is_some()),
            ],
            "comparative_only" => &[
                ("value", self.value.is_some()),
                ("accuracy", self.accuracy.is_some()),
                ("fact_id", self.fact_id.is_some()),
                ("evidence", self.evidence.is_some()),
                ("conflicting_fact_ids", conflicting_facts),
            ],
            _ => &[],
        };
        for (member, present) in excluded {
            if *present {
                return Err(unexpected_member(
                    &format!("{path}.{member}"),
                    &format!("not served on a {} line", self.state),
                ));
            }
        }
        let required: &[(&str, bool)] = match self.state.as_str() {
            "reported" => &[
                ("value", self.value.is_some()),
                ("accuracy", self.accuracy.is_some()),
                ("fact_id", self.fact_id.is_some()),
                ("evidence", self.evidence.is_some()),
            ],
            "comparative_only" => &[("comparative", self.comparative.is_some())],
            _ => &[],
        };
        for (member, present) in required {
            if !present {
                return Err(missing_member(
                    &format!("{path}.{member}"),
                    &format!("required on a {} line", self.state),
                ));
            }
        }
        let source = self.local_name_source.as_str();
        if self.local_name_language.is_some() && source != "filing" {
            return Err(invalid_member(
                &format!("{path}.local_name_source"),
                &format!(
                    "is {source} beside a local_name_language, which only the filing's wording has"
                ),
            ));
        }
        if self.state == "conflicting" && source != "key" {
            return Err(invalid_member(
                &format!("{path}.local_name_source"),
                &format!("is {source} on a conflicting line, whose wording is its key"),
            ));
        }
        line_key(&format!("{path}.key"), &self.key)?;
        for (index, fact_id) in self.conflicting_fact_ids.iter().enumerate() {
            if self.conflicting_fact_ids[..index].contains(fact_id) {
                return Err(invalid_member(
                    &format!("{path}.conflicting_fact_ids"),
                    &format!("names {fact_id} twice"),
                ));
            }
        }
        if let Some(value) = self.value.as_deref() {
            decimal(&format!("{path}.value"), value)?;
        }
        if let Some(accuracy) = self.accuracy.as_ref() {
            accuracy.validate(&format!("{path}.accuracy"))?;
        }
        if let Some(evidence) = self.evidence.as_ref() {
            evidence.validate(&format!("{path}.evidence"))?;
        }
        if let Some(comparative) = self.comparative.as_ref() {
            comparative.validate(&format!("{path}.comparative"))?;
        }
        Ok(())
    }
}

impl FinancialStatementListPage {
    /// Checks that this is the list of the company `requested` names, since
    /// `requested_company_id` is the ID asked for, kept when it redirects;
    /// then the discriminators, the withheld count and every item for its
    /// header and sources, before anything is printed.
    pub fn validate(&self, requested: &CompanyId) -> Result<(), CgdError> {
        if &self.requested_company_id != requested {
            return Err(CgdError::Decode(format!(
                "API response does not match the supported public contract: field `requested_company_id` is {}, not the requested {requested}",
                self.requested_company_id
            )));
        }
        discriminator("object", &self.object, "financial_statement_list")?;
        if let Some(withheld) = self.withheld_statements {
            int32_at_least("withheld_statements", withheld, 1)?;
        }
        for (index, item) in self.data.iter().enumerate() {
            let path = format!("data[{index}].");
            discriminator(
                &format!("{path}object"),
                &item.object,
                "financial_statement_summary",
            )?;
            item.header.validate(&path)?;
            validate_sources(&item.sources, &path)?;
        }
        Ok(())
    }
}

impl FinancialStatementResource {
    /// Checks that this is the statement `requested` names, since `id` is
    /// the ID asked for and no statement redirects; then the discriminator,
    /// the header, the comparison period that a line's comparative needs,
    /// the sources, each line for the members its known state and evidence
    /// kind require and exclude, and each absent key, before anything is
    /// printed. Paths are named from the response's `data`.
    pub fn validate(&self, requested: &FinancialStatementId) -> Result<(), CgdError> {
        if &self.id != requested {
            return Err(CgdError::Decode(format!(
                "API response does not match the supported public contract: field `data.id` is {}, not the requested {requested}",
                self.id
            )));
        }
        discriminator("data.object", &self.object, "financial_statement")?;
        self.header.validate("data.")?;
        if self.header.comparative_period.is_none()
            && self
                .line_items
                .iter()
                .any(|line| line.comparative.is_some())
        {
            return Err(missing_member(
                "data.comparative_period",
                "required when a line has a comparative",
            ));
        }
        validate_sources(&self.sources, "data.")?;
        for (index, line) in self.line_items.iter().enumerate() {
            line.validate(&format!("data.line_items[{index}]"))?;
        }
        for (index, absent) in self.absent_line_items.iter().enumerate() {
            line_key(&format!("data.absent_line_items[{index}].key"), &absent.key)?;
        }
        Ok(())
    }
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

impl ReportingScope {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Company => "company",
            Self::Group => "group",
        }
    }
}

/// The statement list's query: the API's parameters, validated locally.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinancialStatementQuery {
    pub kind: Option<String>,
    pub reporting_scope: Option<ReportingScope>,
    pub fiscal_year_from: Option<i32>,
    pub fiscal_year_to: Option<i32>,
    pub limit: u16,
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
#[serde(remote = "Self")]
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

object_only!(Problem);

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
    fn financial_statement_id_accepts_only_the_public_canonical_grammar() {
        let valid = "fin_1c4f7j0n3r6v9z2b5e8h1m4q7t";
        assert_eq!(
            FinancialStatementId::from_str(valid).unwrap().as_str(),
            valid
        );

        for invalid in [
            "fin_8c4f7j0n3r6v9z2b5e8h1m4q7t",
            "fin_1C4f7j0n3r6v9z2b5e8h1m4q7t",
            "fin_1c4f7j0n3r6v9z2b5e8h1m4q7u",
            "fin_1c4f7j0n3r6v9z2b5e8h1m4q7",
            "fact_1c4f7j0n3r6v9z2b5e8h1m4q7t",
            "co_014d2pf2dbsqqg28t5cy4tqkff",
        ] {
            assert!(
                FinancialStatementId::from_str(invalid).is_err(),
                "accepted {invalid}"
            );
        }
    }

    #[test]
    fn evidence_id_accepts_only_sixteen_lowercase_crockford_characters() {
        for valid in ["q89sbh5mbvv1c0dy", "0000000000000000", "zzzzzzzzzzzzzzzz"] {
            assert_eq!(EvidenceId::from_str(valid).unwrap().to_string(), valid);
        }
        for invalid in [
            "",
            "q89sbh5mbvv1c0d",
            "q89sbh5mbvv1c0dyy",
            "Q89SBH5MBVV1C0DY",
            "q89sbh5mbvv1c0di",
            "q89sbh5mbvv1c0dl",
            "q89sbh5mbvv1c0do",
            "q89sbh5mbvv1c0du",
            "q89sbh5mbvv1c0d-",
            "fact_q89sbh5mbvv",
        ] {
            assert!(EvidenceId::from_str(invalid).is_err(), "{invalid}");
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
