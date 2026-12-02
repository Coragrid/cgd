use std::io::Write;

use serde::Serialize;
use serde_json::Value;
use unicode_width::UnicodeWidthStr;

use crate::client::{
    CallerResource, CompanyBeneficialOwnerPage, CompanyId, CompanyIdentifier, CompanyOfficerPage,
    CompanyOwnershipInterestPage, CompanyPage, CompanyRelationshipsResource, CompanyResource,
    CompanyStatus, DocumentResource, EvidenceRect, FactAssertion, FactEvidenceImage, FactResource,
    FactTrace, FactValidTime, FinancialAccuracy, FinancialEvidenceEntry,
    FinancialEvidenceReference, FinancialFactTrace, FinancialLineItem, FinancialPeriod,
    FinancialSource, FinancialStatementHeader, FinancialStatementListPage,
    FinancialStatementResource, FinancialStatementSummary, Holder, LegalPerson, OwnershipHolding,
    OwnershipListItem, OwnershipThreshold, ResolutionCandidate, ResolutionResource, StatedEntity,
    UnitOf, WrittenKey,
};
use crate::config::{
    display_origin, format_timeout, ConfigProfiles, EffectiveConfig, OutputFormat,
};
use crate::credential_store::CredentialReference;
use crate::error::CgdError;

/// The record of a saved evidence image, its members in the documented
/// order.
#[derive(Debug, Clone, Serialize)]
pub struct SavedImage {
    pub path: String,
    pub byte_size: u64,
    pub sha256: String,
    pub media_type: String,
    pub fact_id: String,
    pub evidence_id: String,
}

/// The CSV header of a saved evidence image's record.
const SAVED_IMAGE_CSV_HEADERS: [&str; 6] = [
    "path",
    "byte_size",
    "sha256",
    "media_type",
    "fact_id",
    "evidence_id",
];

pub struct Renderer<'a, W> {
    writer: &'a mut W,
    format: OutputFormat,
    quiet: bool,
    terminal: bool,
}

impl<'a, W: Write> Renderer<'a, W> {
    pub fn new(writer: &'a mut W, format: OutputFormat, quiet: bool) -> Self {
        Self {
            writer,
            format,
            quiet,
            terminal: false,
        }
    }

    /// Whether the writer is a terminal. The ownership, beneficial-owner and
    /// relationship CSV then escape terminal controls in their cells as the
    /// table does; redirected, they preserve terminal control characters in
    /// cell values.
    pub fn on_terminal(mut self, terminal: bool) -> Self {
        self.terminal = terminal;
        self
    }

    pub fn resolution(
        &mut self,
        resource: &ResolutionResource,
        raw: &Value,
    ) -> Result<(), CgdError> {
        if self.quiet {
            if let Some(result) = resource.result.as_ref() {
                return self.line(result.id.as_str());
            }
            for candidate in &resource.candidates {
                self.line(candidate.id.as_str())?;
            }
            return Ok(());
        }
        match self.format {
            OutputFormat::Json => self.json(envelope_data(raw)?),
            OutputFormat::Jsonl => self.json_line(envelope_data(raw)?),
            OutputFormat::Csv => self.resolution_csv(resource),
            OutputFormat::Table => self.resolution_table(resource),
        }
    }

    pub fn company(&mut self, resource: &CompanyResource, raw: &Value) -> Result<(), CgdError> {
        if self.quiet {
            return self.line(resource.id.as_str());
        }
        match self.format {
            OutputFormat::Json => self.json(envelope_data(raw)?),
            OutputFormat::Jsonl => self.json_line(envelope_data(raw)?),
            OutputFormat::Csv => self.company_csv(resource),
            OutputFormat::Table => self.company_table(resource),
        }
    }

    pub fn company_page(&mut self, page: &CompanyPage, raw: &Value) -> Result<(), CgdError> {
        if self.quiet {
            for item in &page.data {
                self.line(item.company.id.as_str())?;
            }
            return Ok(());
        }
        match self.format {
            OutputFormat::Json => self.json(raw),
            OutputFormat::Jsonl => {
                let items = raw.get("data").and_then(Value::as_array).ok_or_else(|| {
                    CgdError::Decode("search response is missing its data array".to_owned())
                })?;
                for item in items {
                    self.json_line(item)?;
                }
                Ok(())
            }
            OutputFormat::Csv => self.company_page_csv(page),
            OutputFormat::Table => self.company_page_table(page),
        }
    }

    pub fn company_officers(
        &mut self,
        page: &CompanyOfficerPage,
        raw: &Value,
    ) -> Result<(), CgdError> {
        match self.format {
            OutputFormat::Json => self.json(raw),
            OutputFormat::Jsonl => self.json_data_lines(raw, "officer"),
            OutputFormat::Csv => self.company_officers_csv(page),
            OutputFormat::Table => self.company_officers_table(page),
        }
    }

    pub fn company_ownership(
        &mut self,
        page: &CompanyOwnershipInterestPage,
        raw: &Value,
    ) -> Result<(), CgdError> {
        match self.format {
            OutputFormat::Json => self.json(raw),
            OutputFormat::Jsonl => self.json_data_lines(raw, "ownership"),
            OutputFormat::Csv => self.company_ownership_csv(page),
            OutputFormat::Table => self.company_ownership_table(page),
        }
    }

    pub fn company_beneficial_owners(
        &mut self,
        page: &CompanyBeneficialOwnerPage,
        raw: &Value,
    ) -> Result<(), CgdError> {
        match self.format {
            OutputFormat::Json => self.json(raw),
            OutputFormat::Jsonl => self.json_data_lines(raw, "beneficial-owner"),
            OutputFormat::Csv => self.company_beneficial_owners_csv(page),
            OutputFormat::Table => self.company_beneficial_owners_table(page),
        }
    }

    /// One resource, not a list: JSONL is the resource on one line.
    pub fn company_relationships(
        &mut self,
        resource: &CompanyRelationshipsResource,
        raw: &Value,
    ) -> Result<(), CgdError> {
        match self.format {
            OutputFormat::Json => self.json(raw),
            OutputFormat::Jsonl => self.json_line(raw),
            OutputFormat::Csv => self.company_relationships_csv(resource),
            OutputFormat::Table => self.company_relationships_table(resource),
        }
    }

    pub fn fact(&mut self, fact: &FactResource, raw: &Value) -> Result<(), CgdError> {
        if self.quiet {
            return self.line(fact.id.as_str());
        }
        match self.format {
            OutputFormat::Json => self.json(envelope_data(raw)?),
            OutputFormat::Jsonl => self.json_line(envelope_data(raw)?),
            OutputFormat::Csv => self.fact_csv(fact, raw),
            OutputFormat::Table => self.fact_table(fact, raw),
        }
    }

    /// The stderr notice of a table or CSV that printed a fact of a family
    /// this version does not read; JSON and JSONL print its assertion.
    pub fn fact_notice(&self, fact: &FactResource, raw: &Value) -> Option<String> {
        let unread = matches!(fact.assertion, Some(FactAssertion::Unknown));
        let rendered = matches!(self.format, OutputFormat::Csv | OutputFormat::Table);
        (unread && rendered && !self.quiet).then(|| {
            format!(
                "notice: this cgd version does not read the {} fact family; --output json prints its assertion as served",
                escape_terminal_controls(&served_family(raw))
            )
        })
    }

    /// The record of a saved evidence image: key and value lines, one JSON
    /// object (on one line in JSONL), CSV with its header, or the path
    /// alone, exactly as given when redirected and escaped on a terminal.
    pub fn saved_image(&mut self, record: &SavedImage) -> Result<(), CgdError> {
        if self.quiet {
            if self.terminal {
                return self.line(&record.path);
            }
            return self.escaped_line(&record.path);
        }
        match self.format {
            // The file is saved and verified: a closed pipe while its record
            // is written is the CLI's closed-pipe path, as in the other modes.
            OutputFormat::Json => {
                serde_json::to_writer_pretty(&mut *self.writer, record)
                    .map_err(json_write_error)?;
                self.line("")
            }
            OutputFormat::Jsonl => {
                serde_json::to_writer(&mut *self.writer, record).map_err(json_write_error)?;
                self.line("")
            }
            OutputFormat::Csv => {
                let terminal = self.terminal;
                let mut csv = csv::Writer::from_writer(&mut *self.writer);
                csv.write_record(SAVED_IMAGE_CSV_HEADERS)?;
                write_csv_record(
                    &mut csv,
                    terminal,
                    [
                        record.path.clone(),
                        record.byte_size.to_string(),
                        record.sha256.clone(),
                        record.media_type.clone(),
                        record.fact_id.clone(),
                        record.evidence_id.clone(),
                    ],
                )?;
                csv.flush()?;
                Ok(())
            }
            OutputFormat::Table => {
                self.kv("path", &record.path)?;
                self.kv("byte size", &record.byte_size.to_string())?;
                self.kv("SHA-256", &record.sha256)?;
                self.kv("media type", &record.media_type)?;
                self.kv("fact ID", &record.fact_id)?;
                self.kv("evidence ID", &record.evidence_id)
            }
        }
    }

    /// The statement list: the page as served, one item per JSONL line, one
    /// CSV row or table row per statement, or the `fin_` IDs alone.
    pub fn financial_statements(
        &mut self,
        page: &FinancialStatementListPage,
        raw: &Value,
    ) -> Result<(), CgdError> {
        if self.quiet {
            for item in &page.data {
                self.line(item.financial_id.as_str())?;
            }
            return Ok(());
        }
        match self.format {
            OutputFormat::Json => self.json(raw),
            OutputFormat::Jsonl => self.json_data_lines(raw, "financial statement list"),
            OutputFormat::Csv => self.financial_statements_csv(page),
            OutputFormat::Table => self.financial_statements_table(page),
        }
    }

    /// One statement: its `data` as served, on one line in JSONL; one CSV
    /// row per line item and per absent item; the header and the lines in a
    /// table; or the `fin_` ID alone.
    pub fn financial_statement(
        &mut self,
        statement: &FinancialStatementResource,
        raw: &Value,
    ) -> Result<(), CgdError> {
        if self.quiet {
            return self.line(statement.id.as_str());
        }
        match self.format {
            OutputFormat::Json => self.json(envelope_data(raw)?),
            OutputFormat::Jsonl => self.json_line(envelope_data(raw)?),
            OutputFormat::Csv => self.financial_statement_csv(statement),
            OutputFormat::Table => self.financial_statement_table(statement),
        }
    }

    pub fn document(&mut self, document: &DocumentResource, raw: &Value) -> Result<(), CgdError> {
        if self.quiet {
            return self.line(document.id.as_str());
        }
        match self.format {
            OutputFormat::Json => self.json(envelope_data(raw)?),
            OutputFormat::Jsonl => self.json_line(envelope_data(raw)?),
            OutputFormat::Csv => self.document_csv(document),
            OutputFormat::Table => self.document_table(document),
        }
    }

    pub fn caller(
        &mut self,
        caller: &CallerResource,
        raw: &Value,
        config: &EffectiveConfig,
    ) -> Result<(), CgdError> {
        match self.format {
            OutputFormat::Json => self.json(envelope_data(raw)?),
            OutputFormat::Jsonl => self.json_line(envelope_data(raw)?),
            OutputFormat::Csv => Err(CgdError::Usage(
                "CSV output is not supported for auth status".to_owned(),
            )),
            OutputFormat::Table => {
                self.kv("API endpoint", &display_origin(&config.api_base_url))?;
                self.kv("profile", &config.profile)?;
                self.kv(
                    "workspace",
                    config.workspace.as_deref().unwrap_or("server-derived"),
                )?;
                self.kv(
                    "credential source",
                    &config
                        .credential
                        .as_ref()
                        .map(|credential| credential.source_description())
                        .unwrap_or_else(|| "none".to_owned()),
                )?;
                self.kv("authenticated", "yes")?;
                self.kv("principal type", &caller.principal_type)?;
                self.kv("organization", &caller.organization_id)?;
                self.kv("credential", &caller.credential_id)?;
                self.kv("scopes", &display_list(&caller.scopes))?;
                self.kv(
                    "max search results",
                    &caller.limits.max_search_results.to_string(),
                )
            }
        }
    }

    pub fn auth_login(
        &mut self,
        caller: &CallerResource,
        raw: &Value,
        config: &EffectiveConfig,
        reference: &CredentialReference,
    ) -> Result<(), CgdError> {
        let value = serde_json::json!({
            "status": "authenticated",
            "profile": config.profile,
            "credential_ref": reference.to_string(),
            "caller": envelope_data(raw)?,
        });
        match self.format {
            OutputFormat::Json => self.json(&value),
            OutputFormat::Jsonl => self.json_line(&value),
            OutputFormat::Csv => Err(CgdError::Usage(
                "CSV output is not supported for auth login".to_owned(),
            )),
            OutputFormat::Table => {
                self.kv("status", "authenticated")?;
                self.kv("profile", &config.profile)?;
                self.kv("credential reference", &reference.to_string())?;
                self.kv("principal type", &caller.principal_type)?;
                self.kv("organization", &caller.organization_id)?;
                self.kv("credential", &caller.credential_id)?;
                self.kv("scopes", &display_list(&caller.scopes))
            }
        }
    }

    pub fn auth_logout(
        &mut self,
        profile: &str,
        reference: Option<&CredentialReference>,
        credential_deleted: bool,
        environment_credential_active: bool,
    ) -> Result<(), CgdError> {
        let status = if reference.is_some() {
            "logged_out_local"
        } else {
            "already_logged_out_local"
        };
        let value = serde_json::json!({
            "status": status,
            "profile": profile,
            "credential_ref": reference.map(ToString::to_string),
            "credential_deleted": credential_deleted,
            "environment_credential_active": environment_credential_active,
        });
        match self.format {
            OutputFormat::Json => self.json(&value),
            OutputFormat::Jsonl => self.json_line(&value),
            OutputFormat::Csv => Err(CgdError::Usage(
                "CSV output is not supported for auth logout".to_owned(),
            )),
            OutputFormat::Table => {
                self.kv("status", status)?;
                self.kv("profile", profile)?;
                self.kv(
                    "credential reference",
                    &reference
                        .map(ToString::to_string)
                        .unwrap_or_else(|| "none".to_owned()),
                )?;
                self.kv("credential deleted", yes_no(credential_deleted))?;
                self.kv(
                    "environment credential active",
                    yes_no(environment_credential_active),
                )
            }
        }
    }

    pub fn config(&mut self, config: &EffectiveConfig) -> Result<(), CgdError> {
        let credential_source = config
            .credential
            .as_ref()
            .map(|credential| credential.source_description())
            .unwrap_or_else(|| "none".to_owned());
        let value = serde_json::json!({
            "profile": config.profile,
            "api_base_url": config.api_base_url.as_str(),
            "api_origin": display_origin(&config.api_base_url),
            "workspace": config.workspace,
            "output": config.output.to_string(),
            "timeout": format_timeout(config.timeout),
            "no_color": config.no_color,
            "credential_source": credential_source,
            "credential_ref": config.credential_ref.as_ref().map(ToString::to_string),
            "config_path": config.config_path,
        });
        match self.format {
            OutputFormat::Json => self.json(&value),
            OutputFormat::Jsonl => self.json_line(&value),
            OutputFormat::Csv => Err(CgdError::Usage(
                "CSV output is not supported for config list".to_owned(),
            )),
            OutputFormat::Table => {
                let object = value.as_object().expect("config value is an object");
                for (key, value) in object {
                    self.kv(key, &scalar(value))?;
                }
                Ok(())
            }
        }
    }

    pub fn config_value<T: Serialize + std::fmt::Display>(
        &mut self,
        key: &str,
        value: T,
    ) -> Result<(), CgdError> {
        match self.format {
            OutputFormat::Json | OutputFormat::Jsonl => {
                let value = serde_json::to_value(value).map_err(|error| {
                    CgdError::Internal(format!("cannot encode config output: {error}"))
                })?;
                let object = serde_json::json!({ key: value });
                if self.format == OutputFormat::Json {
                    self.json(&object)
                } else {
                    self.json_line(&object)
                }
            }
            OutputFormat::Csv => Err(CgdError::Usage(
                "CSV output is not supported for config get".to_owned(),
            )),
            OutputFormat::Table => self.line(&value.to_string()),
        }
    }

    pub fn config_profiles(&mut self, profiles: &ConfigProfiles) -> Result<(), CgdError> {
        let value = serde_json::json!({
            "current_profile": profiles.current,
            "profiles": profiles.names,
        });
        match self.format {
            OutputFormat::Json => self.json(&value),
            OutputFormat::Jsonl => {
                for profile in &profiles.names {
                    self.json_line(&serde_json::json!({
                        "profile": profile,
                        "current": profile == &profiles.current,
                    }))?;
                }
                Ok(())
            }
            OutputFormat::Csv => Err(CgdError::Usage(
                "CSV output is not supported for config profiles".to_owned(),
            )),
            OutputFormat::Table => {
                for profile in &profiles.names {
                    self.line(&format!(
                        "{} {profile}",
                        if profile == &profiles.current {
                            "*"
                        } else {
                            " "
                        }
                    ))?;
                }
                Ok(())
            }
        }
    }

    pub fn version(&mut self) -> Result<(), CgdError> {
        let version = env!("CARGO_PKG_VERSION");
        match self.format {
            OutputFormat::Json | OutputFormat::Jsonl => {
                let value = serde_json::json!({
                    "name": "cgd",
                    "version": version,
                    "rust_msrv": "1.89",
                    "api_contract": "v1-alpha"
                });
                if self.format == OutputFormat::Json {
                    self.json(&value)
                } else {
                    self.json_line(&value)
                }
            }
            OutputFormat::Csv => Err(CgdError::Usage(
                "CSV output is not supported for version".to_owned(),
            )),
            OutputFormat::Table => {
                self.line(&format!("cgd {version}"))?;
                self.line("public API contract: v1-alpha")?;
                self.line("minimum Rust for source builds: 1.89")
            }
        }
    }

    fn resolution_table(&mut self, resource: &ResolutionResource) -> Result<(), CgdError> {
        self.kv("status", &resource.status)?;
        if let Some(requested) = resource.requested_id.as_ref() {
            self.kv("requested ID", requested.as_str())?;
        }
        if let Some(canonical) = resource.canonical_id.as_ref() {
            self.kv("canonical ID", canonical.as_str())?;
        }
        // `statement_only`: a unit known only from another register's
        // statement, served with its number and no ID.
        if let Some(node) = resource.node.as_ref() {
            self.kv("namespace", &node.namespace)?;
            self.kv("number", &node.number)?;
            self.kv("name as written", node.name.as_deref().unwrap_or("n/a"))?;
        }
        if let Some(result) = resource.result.as_ref() {
            self.line("")?;
            self.candidate_table(result)?;
        }
        if !resource.candidates.is_empty() {
            self.line("")?;
            self.line(
                "ID                             COUNTRY  NAME                         MATCH",
            )?;
            for candidate in &resource.candidates {
                self.line(&format!(
                    "{:<30} {:<8} {:<28} {}",
                    candidate.id,
                    clip(candidate.address_country.as_deref().unwrap_or("n/a"), 8),
                    clip(candidate.name.as_deref().unwrap_or("n/a"), 28),
                    display_list(&candidate.match_reasons)
                ))?;
            }
        }
        if !resource.successor_ids.is_empty() {
            self.kv(
                "successors",
                &resource
                    .successor_ids
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", "),
            )?;
        }
        Ok(())
    }

    fn candidate_table(&mut self, candidate: &ResolutionCandidate) -> Result<(), CgdError> {
        self.kv("ID", candidate.id.as_str())?;
        self.kv("name", candidate.name.as_deref().unwrap_or("n/a"))?;
        self.kv(
            "address_country",
            candidate.address_country.as_deref().unwrap_or("n/a"),
        )?;
        self.kv(
            "jurisdiction",
            candidate.jurisdiction.as_deref().unwrap_or("n/a"),
        )?;
        self.kv("match", &display_list(&candidate.match_reasons))
    }

    fn resolution_csv(&mut self, resource: &ResolutionResource) -> Result<(), CgdError> {
        let mut csv = csv::Writer::from_writer(&mut *self.writer);
        csv.write_record([
            "status",
            "id",
            "name",
            "address_country",
            "jurisdiction",
            "match_reasons",
            "namespace",
            "number",
        ])?;
        if let Some(result) = resource.result.as_ref() {
            write_candidate_csv(&mut csv, &resource.status, result)?;
        }
        // A `statement_only` unit has no ID: its row carries the number.
        if let Some(node) = resource.node.as_ref() {
            csv.write_record([
                resource.status.as_str(),
                "",
                node.name.as_deref().unwrap_or_default(),
                "",
                "",
                "",
                &node.namespace,
                &node.number,
            ])?;
        }
        for candidate in &resource.candidates {
            write_candidate_csv(&mut csv, &resource.status, candidate)?;
        }
        csv.flush()?;
        Ok(())
    }

    fn company_table(&mut self, company: &CompanyResource) -> Result<(), CgdError> {
        self.kv("ID", company.id.as_str())?;
        self.kv("lifecycle", &company.lifecycle.status)?;
        if let Some(canonical) = company.lifecycle.canonical_id.as_ref() {
            self.kv("canonical ID", canonical.as_str())?;
        }
        if !company.lifecycle.successor_ids.is_empty() {
            self.kv(
                "successors",
                &company
                    .lifecycle
                    .successor_ids
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", "),
            )?;
        }
        self.kv("name", company.name.as_deref().unwrap_or("n/a"))?;
        self.kv("country", company.country_code.as_deref().unwrap_or("n/a"))?;
        match company.company_status.as_ref() {
            // The object: its category, then its `local_name`.
            Some(CompanyStatus::Object(status)) => {
                self.kv("company status", status.display_category())?;
                self.kv("registry status", or_na(&status.local_name))?;
            }
            status => self.kv(
                "company status",
                status.map_or("n/a", CompanyStatus::summary),
            )?,
        }
        self.kv(
            "company type",
            company.company_type.as_deref().unwrap_or("n/a"),
        )?;
        // Only a register's positive branch classification is worth a row;
        // `false` and an unclassified record read the same here.
        if company.branch == Some(true) {
            self.kv("branch", "yes")?;
        }
        self.kv("industry", company.industry.as_deref().unwrap_or("n/a"))?;
        self.kv("summary", company.summary.as_deref().unwrap_or("n/a"))?;
        self.kv("as of", company.as_of_date.as_deref().unwrap_or("n/a"))?;
        if !company.identifiers.is_empty() {
            self.line("")?;
            self.line(&identifier_line([
                "SCHEME", "SCOPE", "VALUE", "ROLE", "STATUS", "FROM", "TO", "SOURCE",
            ]))?;
            for identifier in current_first(&company.identifiers) {
                self.line(&identifier_line([
                    &identifier.scheme,
                    or_na(&identifier.country_scope),
                    &identifier.value,
                    or_na(&identifier.role),
                    or_na(&identifier.status),
                    or_na(&identifier.valid_from),
                    or_na(&identifier.valid_to),
                    or_na(&identifier.source),
                ]))?;
            }
        }
        Ok(())
    }

    fn company_csv(&mut self, company: &CompanyResource) -> Result<(), CgdError> {
        let mut csv = csv::Writer::from_writer(&mut *self.writer);
        csv.write_record(company_headers())?;
        csv.write_record(company_row(company, None))?;
        csv.flush()?;
        Ok(())
    }

    fn company_page_table(&mut self, page: &CompanyPage) -> Result<(), CgdError> {
        self.line("ID                             COUNTRY  STATUS       SCORE      NAME")?;
        for item in &page.data {
            self.line(&format!(
                "{:<30} {:<8} {:<12} {:<10} {}",
                item.company.id,
                clip(item.company.country_code.as_deref().unwrap_or("n/a"), 8),
                clip(
                    item.company
                        .company_status
                        .as_ref()
                        .map_or("n/a", CompanyStatus::summary),
                    12
                ),
                item.relevance_score
                    .map(|score| format!("{score:.4}"))
                    .unwrap_or_else(|| "n/a".to_owned()),
                clip(item.company.name.as_deref().unwrap_or("n/a"), 48)
            ))?;
        }
        if let Some(cursor) = page.next_cursor.as_ref() {
            self.line("")?;
            self.kv("next cursor", cursor)?;
        }
        Ok(())
    }

    fn company_page_csv(&mut self, page: &CompanyPage) -> Result<(), CgdError> {
        let mut csv = csv::Writer::from_writer(&mut *self.writer);
        csv.write_record(company_headers())?;
        for item in &page.data {
            csv.write_record(company_row(&item.company, item.relevance_score))?;
        }
        csv.flush()?;
        Ok(())
    }

    fn company_subject(
        &mut self,
        company_id: &CompanyId,
        requested_company_id: &CompanyId,
    ) -> Result<(), CgdError> {
        self.kv("company", company_id.as_str())?;
        if requested_company_id != company_id {
            self.kv("requested ID", requested_company_id.as_str())?;
        }
        Ok(())
    }

    fn company_officers_table(&mut self, page: &CompanyOfficerPage) -> Result<(), CgdError> {
        self.company_subject(&page.company_id, &page.requested_company_id)?;
        self.line("")?;
        self.line(
            "NAME                             ROLE                           APPOINTED    SOURCE",
        )?;
        for officer in &page.data {
            self.line(&format!(
                "{:<32} {:<30} {:<12} {}",
                clip(&officer.name, 32),
                clip(&display_list(&officer.roles), 30),
                officer.appointed_on.as_deref().unwrap_or("n/a"),
                clip(&officer.source.system, 24),
            ))?;
        }
        if page.has_more {
            self.line("")?;
            self.line("More current officers are available; rerun with a higher --limit.")?;
        }
        Ok(())
    }

    fn company_officers_csv(&mut self, page: &CompanyOfficerPage) -> Result<(), CgdError> {
        let mut csv = csv::Writer::from_writer(&mut *self.writer);
        csv.write_record([
            "company_id",
            "name",
            "roles",
            "appointed_on",
            "resigned_on",
            "source_system",
            "source_url",
            "observed_at",
        ])?;
        for officer in &page.data {
            csv.write_record([
                page.company_id.as_str(),
                &officer.name,
                &officer.roles.join("|"),
                officer.appointed_on.as_deref().unwrap_or_default(),
                officer.resigned_on.as_deref().unwrap_or_default(),
                &officer.source.system,
                officer.source.url.as_deref().unwrap_or_default(),
                officer.source.observed_at.as_deref().unwrap_or_default(),
            ])?;
        }
        csv.flush()?;
        Ok(())
    }

    /// `ROW` tells an interest, which is a fact, from a statement that attached
    /// to no unit; `HOLDER` tells a unit known only from statements from an
    /// ingested company. A statement shows its reason where an interest shows
    /// its fact.
    fn company_ownership_table(
        &mut self,
        page: &CompanyOwnershipInterestPage,
    ) -> Result<(), CgdError> {
        self.company_subject(&page.company_id, &page.requested_company_id)?;
        if let Some(withheld) = page.withheld_natural_persons {
            // Exact only while no rows are left beyond the page.
            let count = if page.has_more {
                format!("at least {withheld}")
            } else {
                withheld.to_string()
            };
            self.kv("withheld person rows", &count)?;
        }
        self.line("")?;
        self.line(&ownership_line([
            "ROW",
            "HOLDER",
            "NAME",
            "ID OR KEY",
            "SHARE",
            "VOTES",
            "FACT OR REASON",
            "SOURCE",
        ]))?;
        for row in &page.data {
            let line = match row {
                OwnershipListItem::OwnershipInterest(interest) => {
                    let (holder, name, key) = match &interest.holder {
                        Holder::NaturalPerson(person) => {
                            ("person", person.name.as_deref(), person.id.clone())
                        }
                        Holder::LegalPerson(unit) => (
                            legal_person_state(unit),
                            unit.name.as_deref(),
                            legal_person_key(unit),
                        ),
                    };
                    ownership_line([
                        "interest",
                        holder,
                        &clip(name.unwrap_or("n/a"), 28),
                        &clip(&key, 29),
                        &ownership_share(&interest.holding),
                        &voting_share(&interest.holding),
                        &interest.fact_id,
                        &clip(&interest.source.system, 32),
                    ])
                }
                OwnershipListItem::OwnershipStatement(statement) => ownership_line([
                    "statement",
                    "stated",
                    &clip(statement.stated.name.as_deref().unwrap_or("n/a"), 28),
                    &clip(
                        &stated_key(statement.written_key.as_ref(), &statement.stated),
                        29,
                    ),
                    &ownership_share(&statement.holding),
                    &voting_share(&statement.holding),
                    &statement.reason,
                    &clip(&statement.source.system, 32),
                ]),
            };
            self.line(&line)?;
        }
        Ok(())
    }

    fn company_ownership_csv(
        &mut self,
        page: &CompanyOwnershipInterestPage,
    ) -> Result<(), CgdError> {
        let terminal = self.terminal;
        let mut csv = csv::Writer::from_writer(&mut *self.writer);
        csv.write_record([
            "company_id",
            "object",
            "fact_id",
            "interest_type",
            "holder_type",
            "holder_record_state",
            "holder_id",
            "holder_name",
            "holder_namespace",
            "holder_number",
            "holder_date_of_birth",
            "holder_nationalities",
            "holder_residence_country",
            "reason",
            "stated_name",
            "stated_country",
            "stated_register_label",
            "stated_number",
            "written_key_namespace",
            "written_key_number",
            "ownership_percent",
            "ownership_percent_min",
            "ownership_percent_max",
            "voting_percent",
            "voting_percent_min",
            "voting_percent_max",
            "is_direct",
            "control_basis",
            "valid_from",
            "valid_to",
            "role_label",
            "observed_at",
            "source_system",
        ])?;
        for row in &page.data {
            let mut record = vec![page.company_id.to_string()];
            match row {
                OwnershipListItem::OwnershipInterest(interest) => {
                    record.extend([
                        "ownership_interest".to_owned(),
                        interest.fact_id.clone(),
                        interest.interest_type.clone(),
                    ]);
                    record.extend(holder_csv_fields(&interest.holder));
                    record.extend(std::iter::repeat_n(String::new(), 7));
                    record.extend(holding_csv_fields(&interest.holding));
                    record.extend([String::new(), String::new()]);
                    record.push(interest.source.system.clone());
                }
                OwnershipListItem::OwnershipStatement(statement) => {
                    record.extend([
                        "ownership_statement".to_owned(),
                        String::new(),
                        text(&statement.interest_type),
                    ]);
                    record.extend(std::iter::repeat_n(String::new(), 9));
                    record.push(statement.reason.clone());
                    record.extend(stated_csv_fields(&statement.stated));
                    match statement.written_key.as_ref() {
                        Some(key) => record.extend([key.namespace.clone(), key.number.clone()]),
                        None => record.extend([String::new(), String::new()]),
                    }
                    record.extend(holding_csv_fields(&statement.holding));
                    record.extend([text(&statement.role_label), text(&statement.observed_at)]);
                    record.push(statement.source.system.clone());
                }
            }
            write_csv_record(&mut csv, terminal, record)?;
        }
        csv.flush()?;
        Ok(())
    }

    fn company_beneficial_owners_table(
        &mut self,
        page: &CompanyBeneficialOwnerPage,
    ) -> Result<(), CgdError> {
        self.company_subject(&page.company_id, &page.requested_company_id)?;
        match page.computation.as_ref() {
            Some(computation) => {
                self.kv("computation", &computation.state)?;
                self.kv("policy version", &computation.policy_version)?;
                self.kv("computed at", &computation.computed_at)?;
            }
            None => self.kv("computation", "n/a")?,
        }
        self.line("")?;
        self.line(&beneficial_owner_line([
            "KIND",
            "NAME",
            "PERSON ID",
            "SHARE",
            "BASIS",
            "THRESHOLD",
            "FROM",
            "SOURCE",
        ]))?;
        for owner in &page.data {
            self.line(&beneficial_owner_line([
                &owner.kind,
                &clip(owner.person.name.as_deref().unwrap_or("n/a"), 28),
                &owner.person.id,
                &clip(short_percent(or_na(&owner.ownership_percent)), 10),
                &clip(or_na(&owner.control_basis), 26),
                &clip(
                    &owner
                        .threshold
                        .as_ref()
                        .map(threshold_rule)
                        .unwrap_or_else(|| "n/a".to_owned()),
                    12,
                ),
                or_na(&owner.valid_from),
                &clip(&owner.source.system, 32),
            ]))?;
        }
        Ok(())
    }

    fn company_beneficial_owners_csv(
        &mut self,
        page: &CompanyBeneficialOwnerPage,
    ) -> Result<(), CgdError> {
        let terminal = self.terminal;
        let mut csv = csv::Writer::from_writer(&mut *self.writer);
        csv.write_record([
            "company_id",
            "kind",
            "person_id",
            "person_name",
            "person_date_of_birth",
            "person_nationalities",
            "person_residence_country",
            "ownership_percent",
            "control_basis",
            "threshold_jurisdiction",
            "threshold_percent",
            "threshold_inclusive",
            "valid_from",
            "valid_to",
            "source_system",
            "computation_state",
            "computation_policy_version",
            "computation_computed_at",
        ])?;
        let computation = page.computation.as_ref();
        for owner in &page.data {
            let threshold = owner.threshold.as_ref();
            let record = [
                page.company_id.as_str(),
                &owner.kind,
                &owner.person.id,
                owner.person.name.as_deref().unwrap_or_default(),
                owner.person.date_of_birth.as_deref().unwrap_or_default(),
                &owner.person.nationalities.join("|"),
                owner
                    .person
                    .residence_country
                    .as_deref()
                    .unwrap_or_default(),
                owner.ownership_percent.as_deref().unwrap_or_default(),
                owner.control_basis.as_deref().unwrap_or_default(),
                threshold.map_or("", |rule| rule.jurisdiction.as_str()),
                threshold.map_or("", |rule| rule.percent.as_str()),
                threshold.map_or("", |rule| bool_text(rule.inclusive)),
                owner.valid_from.as_deref().unwrap_or_default(),
                owner.valid_to.as_deref().unwrap_or_default(),
                &owner.source.system,
                computation.map_or("", |run| run.state.as_str()),
                computation.map_or("", |run| run.policy_version.as_str()),
                computation.map_or("", |run| run.computed_at.as_str()),
            ];
            write_csv_record(&mut csv, terminal, record)?;
        }
        csv.flush()?;
        Ok(())
    }

    /// The unit the company belongs to, then its units; a statement that
    /// attached to no unit carries its reason where the edge carries its fact.
    fn company_relationships_table(
        &mut self,
        resource: &CompanyRelationshipsResource,
    ) -> Result<(), CgdError> {
        self.company_subject(&resource.company_id, &resource.requested_company_id)?;
        self.line("")?;
        self.line(&relationship_line([
            "ROW",
            "ENTITY",
            "NAME",
            "ID OR KEY",
            "FACT OR REASON",
            "KIND",
        ]))?;
        match resource.unit_of.as_ref() {
            Some(UnitOf::UnitOf { fact_id, entity }) => {
                self.line(&relationship_line([
                    "unit of",
                    legal_person_state(entity),
                    &clip(entity.name.as_deref().unwrap_or("n/a"), 40),
                    &clip(&legal_person_key(entity), 29),
                    fact_id,
                    "",
                ]))?;
            }
            Some(UnitOf::UnitOfStatement { reason, stated }) => {
                self.line(&relationship_line([
                    "unit of",
                    "stated",
                    &clip(stated.name.as_deref().unwrap_or("n/a"), 40),
                    &clip(&stated_key(None, stated), 29),
                    reason,
                    "",
                ]))?;
            }
            None => {}
        }
        for unit in &resource.units {
            let node = &unit.node;
            self.line(&relationship_line([
                "unit",
                legal_person_state(node),
                &clip(node.name.as_deref().unwrap_or("n/a"), 40),
                &clip(&legal_person_key(node), 29),
                "n/a",
                unit_kind(unit.kind.as_deref()),
            ]))?;
        }
        Ok(())
    }

    fn company_relationships_csv(
        &mut self,
        resource: &CompanyRelationshipsResource,
    ) -> Result<(), CgdError> {
        let terminal = self.terminal;
        let mut csv = csv::Writer::from_writer(&mut *self.writer);
        csv.write_record([
            "company_id",
            "relation",
            "fact_id",
            "reason",
            "record_state",
            "id",
            "name",
            "namespace",
            "number",
            "stated_name",
            "stated_country",
            "stated_register_label",
            "stated_number",
            "kind",
        ])?;
        let company_id = resource.company_id.to_string();
        let empty = StatedEntity::default();
        match resource.unit_of.as_ref() {
            Some(UnitOf::UnitOf { fact_id, entity }) => {
                let mut record = vec![company_id.clone(), "unit_of".to_owned(), fact_id.clone()];
                record.push(String::new());
                record.extend(legal_person_csv_fields(entity));
                record.extend(stated_csv_fields(&empty));
                record.push(String::new());
                write_csv_record(&mut csv, terminal, record)?;
            }
            Some(UnitOf::UnitOfStatement { reason, stated }) => {
                let mut record = vec![
                    company_id.clone(),
                    "unit_of_statement".to_owned(),
                    String::new(),
                    reason.clone(),
                ];
                record.extend(std::iter::repeat_n(String::new(), 5));
                record.extend(stated_csv_fields(stated));
                record.push(String::new());
                write_csv_record(&mut csv, terminal, record)?;
            }
            None => {}
        }
        for unit in &resource.units {
            let mut record = vec![
                company_id.clone(),
                "unit".to_owned(),
                String::new(),
                String::new(),
            ];
            record.extend(legal_person_csv_fields(&unit.node));
            record.extend(stated_csv_fields(&empty));
            record.push(unit_kind(unit.kind.as_deref()).to_owned());
            write_csv_record(&mut csv, terminal, record)?;
        }
        csv.flush()?;
        Ok(())
    }

    /// The identity first; then, while the fact is visible, the assertion,
    /// its value, the binding and the statement as written, the events and
    /// the evidence. A fact served without its assertion says why; a family
    /// this version does not read prints its name alone.
    fn fact_table(&mut self, fact: &FactResource, raw: &Value) -> Result<(), CgdError> {
        self.kv("ID", fact.id.as_str())?;
        self.kv("lifecycle", &fact.lifecycle)?;
        if !fact.successor_ids.is_empty() {
            self.kv("successors", &join_ids(&fact.successor_ids, ", "))?;
        }
        let Some(assertion) = fact.assertion.as_ref() else {
            return self.kv("assertion", withheld_assertion(&fact.lifecycle));
        };
        self.kv("family", &fact_family(assertion, raw))?;
        if let FactAssertion::Financial(trace) = assertion {
            return self.financial_fact_table(trace);
        }
        let Some(trace) = assertion.trace() else {
            return Ok(());
        };
        self.kv("field", &format!("{} {}", trace.field, trace.field_version))?;
        self.kv("subject", trace.subject_id.as_str())?;
        self.kv("assertion kind", &trace.assertion_kind)?;
        self.kv("valid time", &valid_time(&trace.valid_time))?;
        self.kv("asserted at", &trace.asserted_at)?;
        self.kv("status", &trace.status)?;
        let superseded_by = trace
            .events
            .iter()
            .filter(|event| event.event_type == "superseded")
            .filter_map(|event| event.related_fact_id.clone())
            .collect::<Vec<_>>();
        if !superseded_by.is_empty() {
            self.kv("superseded by", &join_ids(&superseded_by, ", "))?;
        }
        match assertion {
            FactAssertion::Relationship { value, .. } => match value {
                Some(unit) => {
                    self.kv("unit", legal_person_state(unit))?;
                    self.kv("unit name", unit.name.as_deref().unwrap_or("n/a"))?;
                    self.kv("unit ID or key", &legal_person_key(unit))?;
                }
                None => self.kv(
                    "unit",
                    "not served: the unit's identity is split or tombstoned",
                )?,
            },
            FactAssertion::Ownership { value, .. } => {
                self.kv("interest type", &value.interest_type)?;
                match &value.holder {
                    Holder::NaturalPerson(person) => {
                        self.kv("holder", "person")?;
                        self.kv("holder name", or_na(&person.name))?;
                        self.kv("holder ID or key", &person.id)?;
                        self.kv("date of birth", or_na(&person.date_of_birth))?;
                        self.kv("nationalities", &display_list(&person.nationalities))?;
                        self.kv("residence", or_na(&person.residence_country))?;
                    }
                    Holder::LegalPerson(unit) => {
                        self.kv("holder", legal_person_state(unit))?;
                        self.kv("holder name", or_na(&unit.name))?;
                        self.kv("holder ID or key", &legal_person_key(unit))?;
                    }
                }
                let holding = &value.holding;
                self.kv(
                    "share",
                    &percent_or_band(
                        &holding.ownership_percent,
                        &holding.ownership_percent_min,
                        &holding.ownership_percent_max,
                    ),
                )?;
                self.kv(
                    "votes",
                    &percent_or_band(
                        &holding.voting_percent,
                        &holding.voting_percent_min,
                        &holding.voting_percent_max,
                    ),
                )?;
                self.kv("direct", holding.is_direct.map_or("n/a", yes_no))?;
                self.kv("control basis", or_na(&holding.control_basis))?;
            }
            // Neither has the shared trace: the table ended above.
            FactAssertion::Financial(_) | FactAssertion::Unknown => {}
        }
        self.fact_statement(trace)?;
        self.line("")?;
        self.line(&fact_event_line([
            "EVENT",
            "EFFECTIVE AT",
            "RELATED FACT",
            "REASON",
        ]))?;
        for event in &trace.events {
            self.line(&fact_event_line([
                &event.event_type,
                &event.effective_at,
                event
                    .related_fact_id
                    .as_ref()
                    .map_or("n/a", |id| id.as_str()),
                &event.reason,
            ]))?;
        }
        self.line("")?;
        self.line(&fact_evidence_line([
            "EVIDENCE",
            "SOURCE",
            "OBSERVED AT",
            "LINKED AT",
        ]))?;
        for evidence in &trace.evidence {
            self.line(&fact_evidence_line([
                &evidence.role,
                &clip(&evidence.source.system, 32),
                &evidence.observed_at,
                &evidence.linked_at,
            ]))?;
        }
        Ok(())
    }

    /// The key the statement was attached under, and the statement as the
    /// fact's own primary observation wrote it.
    fn fact_statement(&mut self, trace: &FactTrace) -> Result<(), CgdError> {
        if let Some(binding) = trace.binding.as_ref() {
            self.kv(
                "binding rule",
                &format!("{} (version {})", binding.rule, binding.rule_version),
            )?;
            self.kv(
                "binding key",
                &format!("{} {}", binding.namespace, binding.number),
            )?;
        }
        if let Some(stated) = trace.statement.as_ref() {
            self.kv("stated name", or_na(&stated.name))?;
            self.kv("stated country", or_na(&stated.country))?;
            self.kv("stated register", or_na(&stated.register_label))?;
            self.kv("stated number", or_na(&stated.number))?;
        }
        Ok(())
    }

    /// One `fact` record, then one `event` record per event and one
    /// `evidence` record per evidence entry, in the API's order; each fills
    /// `fact_id`, `record` and its own columns. A family this version does
    /// not read fills `family` alone after the identity.
    fn fact_csv(&mut self, fact: &FactResource, raw: &Value) -> Result<(), CgdError> {
        if let Some(FactAssertion::Financial(trace)) = fact.assertion.as_ref() {
            return self.financial_fact_csv(fact, trace);
        }
        let terminal = self.terminal;
        let mut csv = csv::Writer::from_writer(&mut *self.writer);
        csv.write_record(FACT_CSV_HEADERS)?;
        let new_record = |kind: &str| {
            let mut record = vec![String::new(); FACT_CSV_HEADERS.len()];
            fill_fact_csv(
                &mut record,
                "fact_id",
                [fact.id.to_string(), kind.to_owned()],
            );
            record
        };
        let mut record = new_record("fact");
        fill_fact_csv(
            &mut record,
            "lifecycle",
            [fact.lifecycle.clone(), join_ids(&fact.successor_ids, "|")],
        );
        if let Some(assertion) = fact.assertion.as_ref() {
            fill_fact_csv(&mut record, "family", [fact_family(assertion, raw)]);
        }
        let trace = fact.assertion.as_ref().and_then(FactAssertion::trace);
        if let (Some(assertion), Some(trace)) = (fact.assertion.as_ref(), trace) {
            fill_fact_csv(
                &mut record,
                "field",
                [
                    trace.field.clone(),
                    trace.field_version.clone(),
                    trace.subject_id.to_string(),
                    trace.assertion_kind.clone(),
                    trace.valid_time.kind.clone(),
                    text(&trace.valid_time.from),
                    text(&trace.valid_time.to),
                    trace.asserted_at.clone(),
                    trace.status.clone(),
                ],
            );
            match assertion {
                FactAssertion::Relationship { value, .. } => {
                    if let Some(unit) = value.as_ref() {
                        fill_fact_csv(
                            &mut record,
                            "unit_record_state",
                            legal_person_csv_fields(unit),
                        );
                    }
                }
                FactAssertion::Ownership { value, .. } => {
                    fill_fact_csv(&mut record, "interest_type", [value.interest_type.clone()]);
                    fill_fact_csv(&mut record, "holder_type", holder_csv_fields(&value.holder));
                    // The value's dates are the fact's valid time, so its
                    // holding ends at `control_basis`.
                    fill_fact_csv(
                        &mut record,
                        "ownership_percent",
                        holding_csv_fields(&value.holding).into_iter().take(8),
                    );
                }
                FactAssertion::Financial(_) | FactAssertion::Unknown => {}
            }
            if let Some(binding) = trace.binding.as_ref() {
                fill_fact_csv(
                    &mut record,
                    "binding_rule",
                    [
                        binding.rule.clone(),
                        binding.rule_version.clone(),
                        binding.namespace.clone(),
                        binding.number.clone(),
                    ],
                );
            }
            if let Some(stated) = trace.statement.as_ref() {
                fill_fact_csv(&mut record, "stated_name", stated_csv_fields(stated));
            }
        }
        write_csv_record(&mut csv, terminal, record)?;
        for event in trace.iter().flat_map(|trace| &trace.events) {
            let mut record = new_record("event");
            fill_fact_csv(
                &mut record,
                "event_type",
                [
                    event.event_type.clone(),
                    event.effective_at.clone(),
                    event
                        .related_fact_id
                        .as_ref()
                        .map(ToString::to_string)
                        .unwrap_or_default(),
                    event.reason.clone(),
                ],
            );
            write_csv_record(&mut csv, terminal, record)?;
        }
        for evidence in trace.iter().flat_map(|trace| &trace.evidence) {
            let mut record = new_record("evidence");
            fill_fact_csv(
                &mut record,
                "evidence_role",
                [
                    evidence.role.clone(),
                    evidence.source.system.clone(),
                    evidence.observed_at.clone(),
                    evidence.linked_at.clone(),
                ],
            );
            write_csv_record(&mut csv, terminal, record)?;
        }
        csv.flush()?;
        Ok(())
    }

    /// A financial fact after its identity and family: the trace, the
    /// value and the statements that show it, then one block of key and
    /// value lines per evidence entry, in the API's order. Each block prints
    /// the members every entry has, `n/a` where absent, then the members of
    /// its kind that it carries. There is no event table.
    fn financial_fact_table(&mut self, trace: &FinancialFactTrace) -> Result<(), CgdError> {
        for (key, value) in financial_fact_fields(trace) {
            self.kv(key, &value)?;
        }
        for entry in &trace.evidence {
            self.line("")?;
            for (key, value) in financial_evidence_fields(entry, ImageLines::Plan) {
                self.kv(key, &value)?;
            }
        }
        Ok(())
    }

    /// The 53 columns of every fact and the financial ones appended: one
    /// `fact` record with the value and the statement IDs, then one
    /// `evidence` record per entry, in the API's order. A financial fact has
    /// no `event` record.
    fn financial_fact_csv(
        &mut self,
        fact: &FactResource,
        trace: &FinancialFactTrace,
    ) -> Result<(), CgdError> {
        let terminal = self.terminal;
        let mut csv = csv::Writer::from_writer(&mut *self.writer);
        csv.write_record(FACT_CSV_HEADERS)?;
        let fill = |record: &mut [String], column: &str, values: Vec<String>| {
            fill_csv_columns(&FACT_CSV_HEADERS, record, column, values);
        };
        let new_record = |kind: &str| {
            let mut record = vec![String::new(); FACT_CSV_HEADERS.len()];
            fill(
                &mut record,
                "fact_id",
                vec![fact.id.to_string(), kind.to_owned()],
            );
            record
        };
        let mut record = new_record("fact");
        fill(
            &mut record,
            "lifecycle",
            vec![
                fact.lifecycle.clone(),
                join_ids(&fact.successor_ids, "|"),
                "financial".to_owned(),
                trace.field.clone(),
                trace.field_version.clone(),
                trace.subject_id.to_string(),
                trace.assertion_kind.clone(),
                trace.valid_time.kind.clone(),
                text(&trace.valid_time.from),
                text(&trace.valid_time.to),
                trace.asserted_at.clone(),
                trace.status.clone(),
            ],
        );
        let value = &trace.value;
        fill(
            &mut record,
            "amount",
            vec![
                value.amount.clone(),
                value.currency.clone(),
                value.accuracy.basis.clone(),
                accuracy_decimals(&value.accuracy),
                value.reporting_scope.clone(),
                trace
                    .statements
                    .iter()
                    .map(|statement| statement.financial_id.to_string())
                    .collect::<Vec<_>>()
                    .join("|"),
            ],
        );
        write_csv_record(&mut csv, terminal, record)?;
        for entry in &trace.evidence {
            let mut record = new_record("evidence");
            fill(
                &mut record,
                "evidence_role",
                vec![
                    entry.role.clone(),
                    entry.source.system.clone(),
                    entry.observed_at.clone(),
                    entry.linked_at.clone(),
                ],
            );
            fill(
                &mut record,
                "evidence_id",
                vec![
                    entry.id.clone(),
                    entry.kind.clone(),
                    entry.document_id.to_string(),
                    text(&entry.display_value),
                    entry.scale.to_string(),
                    bool_text(entry.negated).to_owned(),
                    entry.amount.clone(),
                    entry
                        .decimals
                        .map(|decimals| decimals.to_string())
                        .unwrap_or_default(),
                    entry.local_name.clone(),
                    entry.local_name_source.clone(),
                    text(&entry.section_heading),
                    text(&entry.element_id),
                    text(&entry.xpath),
                    text(&entry.pointer),
                    text(&entry.table),
                    text(&entry.row),
                    text(&entry.column),
                    entry
                        .value_page()
                        .map(|page| page.to_string())
                        .unwrap_or_default(),
                    entry
                        .image
                        .as_ref()
                        .map(|image| image.status.clone())
                        .unwrap_or_default(),
                ],
            );
            write_csv_record(&mut csv, terminal, record)?;
        }
        csv.flush()?;
        Ok(())
    }

    fn financial_statements_table(
        &mut self,
        page: &FinancialStatementListPage,
    ) -> Result<(), CgdError> {
        self.company_subject(&page.company_id, &page.requested_company_id)?;
        self.line("")?;
        let mut rows = vec![[
            "FINANCIAL ID",
            "KIND",
            "SCOPE",
            "PERIOD",
            "CURRENCY",
            "COMPARATIVE",
            "SOURCE",
        ]
        .map(str::to_owned)];
        rows.extend(page.data.iter().map(financial_statement_row));
        self.aligned_table(&FINANCIAL_STATEMENT_COLUMNS, &rows)
    }

    fn financial_statements_csv(
        &mut self,
        page: &FinancialStatementListPage,
    ) -> Result<(), CgdError> {
        let terminal = self.terminal;
        let mut csv = csv::Writer::from_writer(&mut *self.writer);
        csv.write_record(FINANCIAL_LIST_CSV_HEADERS)?;
        for item in &page.data {
            let header = &item.header;
            let comparative = header.comparative_period.clone().unwrap_or_default();
            let sources = &item.sources;
            let joined = |cell: fn(&FinancialSource) -> String| {
                sources.iter().map(cell).collect::<Vec<_>>().join("|")
            };
            let mut record = vec![item.financial_id.to_string()];
            record.extend(statement_header_csv_fields(header));
            record.extend([
                text(&header.accounting_standard),
                text(&comparative.period_start),
                text(&comparative.period_end),
                text(&comparative.as_of),
                joined(|source| source.source.system.clone()),
                joined(|source| source.document_id.to_string()),
                joined(|source| source.format.clone()),
                joined(|source| text(&source.filed_on)),
            ]);
            write_csv_record(&mut csv, terminal, record)?;
        }
        csv.flush()?;
        Ok(())
    }

    /// The header as key and value lines, each source with its terms, then
    /// one row per line and the keys the filing provably does not state.
    fn financial_statement_table(
        &mut self,
        statement: &FinancialStatementResource,
    ) -> Result<(), CgdError> {
        let header = &statement.header;
        self.kv("ID", statement.id.as_str())?;
        self.kv("lifecycle", &statement.lifecycle.status)?;
        self.kv("company", statement.company_id.as_str())?;
        self.kv("kind", &header.kind)?;
        self.kv("reporting scope", &header.reporting_scope)?;
        self.kv(
            "fiscal year",
            &header
                .fiscal_year
                .map_or_else(|| "n/a".to_owned(), |year| year.to_string()),
        )?;
        self.kv("fiscal period", &header.fiscal_period)?;
        self.kv("period", &statement_period(&header.period))?;
        self.kv("currency", &header.currency)?;
        self.kv("accounting standard", or_na(&header.accounting_standard))?;
        self.kv(
            "comparative period",
            &header
                .comparative_period
                .as_ref()
                .map_or_else(|| "n/a".to_owned(), statement_period),
        )?;
        for source in &statement.sources {
            self.kv("source", source.document_id.as_str())?;
            self.kv("source system", &source.source.system)?;
            self.kv("format", &source.format)?;
            self.kv("filed on", or_na(&source.filed_on))?;
            self.kv("language", or_na(&source.language))?;
            self.kv("licence", or_na(&source.licence))?;
            self.kv("attribution", or_na(&source.attribution))?;
        }
        self.line("")?;
        let mut rows = vec![[
            "KEY",
            "NAME",
            "LOCAL NAME",
            "VALUE",
            "COMPARATIVE",
            "FACT ID",
            "EVIDENCE",
        ]
        .map(str::to_owned)];
        for line in &statement.line_items {
            rows.push([
                line.key.clone(),
                clip(&line.name, 25),
                clip(&line.local_name, 28),
                financial_line_cell(line),
                financial_line_comparative(line).to_owned(),
                financial_line_facts(line),
                line.evidence
                    .as_ref()
                    .map_or_else(|| "n/a".to_owned(), evidence_locator),
            ]);
        }
        self.aligned_table(&FINANCIAL_LINE_COLUMNS, &rows)?;
        if !statement.absent_line_items.is_empty() {
            self.line("")?;
            let mut rows = vec![["ABSENT KEY", "NAME", "REASON"].map(str::to_owned)];
            for absent in &statement.absent_line_items {
                rows.push([
                    absent.key.clone(),
                    clip(&absent.name, 25),
                    absent.reason.clone(),
                ]);
            }
            self.aligned_table(&[25, 25], &rows)?;
        }
        Ok(())
    }

    /// One `line` record per line item, then one `absent` record per absent
    /// item, each repeating the statement's header columns.
    fn financial_statement_csv(
        &mut self,
        statement: &FinancialStatementResource,
    ) -> Result<(), CgdError> {
        let terminal = self.terminal;
        let mut csv = csv::Writer::from_writer(&mut *self.writer);
        csv.write_record(FINANCIAL_STATEMENT_CSV_HEADERS)?;
        let mut header = vec![statement.id.to_string()];
        header.extend(statement_header_csv_fields(&statement.header));
        for line in &statement.line_items {
            let mut record = header.clone();
            record.extend(financial_line_csv_fields(line));
            write_csv_record(&mut csv, terminal, record)?;
        }
        for absent in &statement.absent_line_items {
            let mut record = header.clone();
            record.extend(["absent".to_owned(), absent.key.clone(), absent.name.clone()]);
            // Every line column from `line_type` to `conflicting_fact_ids`
            // stays empty, and so does any column appended after them.
            record.resize(FINANCIAL_STATEMENT_CSV_HEADERS.len(), String::new());
            record[ABSENT_REASON_COLUMN].clone_from(&absent.reason);
            write_csv_record(&mut csv, terminal, record)?;
        }
        csv.flush()?;
        Ok(())
    }

    fn document_table(&mut self, document: &DocumentResource) -> Result<(), CgdError> {
        self.kv("ID", document.id.as_str())?;
        self.kv("lifecycle", &document.lifecycle.status)?;
        if let Some(canonical) = document.lifecycle.canonical_id.as_ref() {
            self.kv("canonical ID", canonical.as_str())?;
        }
        self.kv("company", document.company_id.as_str())?;
        self.kv("type", &document.document_type)?;
        self.kv(
            "category",
            document.document_category.as_deref().unwrap_or("n/a"),
        )?;
        self.kv("title", document.title.as_deref().unwrap_or("n/a"))?;
        self.kv("source", &document.source.system)?;
        self.kv("source record", &document.source.record_id)?;
        self.kv(
            "content type",
            document.content_type.as_deref().unwrap_or("n/a"),
        )?;
        self.kv(
            "size (bytes)",
            &document
                .byte_size
                .map(|value| value.to_string())
                .unwrap_or_else(|| "n/a".to_owned()),
        )?;
        self.kv("SHA-256", document.sha256.as_deref().unwrap_or("n/a"))?;
        self.kv(
            "published",
            document
                .published_at
                .as_deref()
                .or(document.published_date.as_deref())
                .unwrap_or("n/a"),
        )?;
        self.kv("collected", &document.collected_at)?;
        self.kv("availability", &document.availability)?;
        self.kv(
            "metadata access",
            if document.access.metadata {
                "yes"
            } else {
                "no"
            },
        )?;
        self.kv(
            "byte access",
            if document.access.bytes { "yes" } else { "no" },
        )
    }

    fn document_csv(&mut self, document: &DocumentResource) -> Result<(), CgdError> {
        let mut csv = csv::Writer::from_writer(&mut *self.writer);
        csv.write_record([
            "id",
            "lifecycle",
            "canonical_id",
            "company_id",
            "document_type",
            "document_category",
            "title",
            "source_system",
            "source_record_id",
            "file_name",
            "content_type",
            "file_extension",
            "sha256",
            "byte_size",
            "filed_at",
            "published_date",
            "published_at",
            "collected_at",
            "availability",
            "metadata_access",
            "byte_access",
        ])?;
        csv.write_record([
            document.id.as_str(),
            &document.lifecycle.status,
            document
                .lifecycle
                .canonical_id
                .as_ref()
                .map(|id| id.as_str())
                .unwrap_or_default(),
            document.company_id.as_str(),
            &document.document_type,
            document.document_category.as_deref().unwrap_or_default(),
            document.title.as_deref().unwrap_or_default(),
            &document.source.system,
            &document.source.record_id,
            document.file_name.as_deref().unwrap_or_default(),
            document.content_type.as_deref().unwrap_or_default(),
            document.file_extension.as_deref().unwrap_or_default(),
            document.sha256.as_deref().unwrap_or_default(),
            &document
                .byte_size
                .map(|value| value.to_string())
                .unwrap_or_default(),
            document.filed_at.as_deref().unwrap_or_default(),
            document.published_date.as_deref().unwrap_or_default(),
            document.published_at.as_deref().unwrap_or_default(),
            &document.collected_at,
            &document.availability,
            if document.access.metadata {
                "true"
            } else {
                "false"
            },
            if document.access.bytes {
                "true"
            } else {
                "false"
            },
        ])?;
        csv.flush()?;
        Ok(())
    }

    fn kv(&mut self, key: &str, value: &str) -> Result<(), CgdError> {
        self.line(&format!("{key:<20} {value}"))
    }

    fn json(&mut self, value: &Value) -> Result<(), CgdError> {
        serde_json::to_writer_pretty(&mut *self.writer, value)
            .map_err(|error| CgdError::Internal(format!("cannot encode JSON output: {error}")))?;
        self.line("")
    }

    /// One line per item of a list response's `data`.
    fn json_data_lines(&mut self, raw: &Value, what: &str) -> Result<(), CgdError> {
        let items = raw.get("data").and_then(Value::as_array).ok_or_else(|| {
            CgdError::Decode(format!("{what} response is missing its data array"))
        })?;
        for item in items {
            self.json_line(item)?;
        }
        Ok(())
    }

    fn json_line(&mut self, value: &Value) -> Result<(), CgdError> {
        serde_json::to_writer(&mut *self.writer, value)
            .map_err(|error| CgdError::Internal(format!("cannot encode JSON output: {error}")))?;
        self.line("")
    }

    fn line(&mut self, value: &str) -> Result<(), CgdError> {
        self.escaped_line(&escape_terminal_text(value))
    }

    /// Writes a line whose text is already escaped for the terminal.
    fn escaped_line(&mut self, escaped: &str) -> Result<(), CgdError> {
        self.writer.write_all(escaped.as_bytes())?;
        self.writer.write_all(b"\n")?;
        Ok(())
    }

    /// Writes rows of cells as aligned columns. Each cell is escaped first,
    /// and each column but the last is as wide as its minimum or its widest
    /// cell, in display cells, so a long cell widens its column instead of
    /// moving the cells after it.
    fn aligned_table<const N: usize>(
        &mut self,
        minimums: &[usize],
        rows: &[[String; N]],
    ) -> Result<(), CgdError> {
        let rows = rows
            .iter()
            .map(|row| row.each_ref().map(|cell| escape_terminal_text(cell)))
            .collect::<Vec<_>>();
        let mut widths = minimums.to_vec();
        for row in &rows {
            for (width, cell) in widths.iter_mut().zip(row) {
                *width = (*width).max(UnicodeWidthStr::width(cell.as_str()));
            }
        }
        for row in &rows {
            let mut line = String::new();
            for (index, cell) in row.iter().enumerate() {
                if index > 0 {
                    line.push(' ');
                }
                line.push_str(cell);
                if let Some(width) = widths.get(index) {
                    let padding = width.saturating_sub(UnicodeWidthStr::width(cell.as_str()));
                    line.extend(std::iter::repeat_n(' ', padding));
                }
            }
            self.escaped_line(&line)?;
        }
        Ok(())
    }
}

/// Keep untrusted human output inert without changing machine-readable data.
/// The terminal UI's escaper: control characters only.
pub(crate) fn escape_terminal_controls(value: &str) -> String {
    escape_characters(value, false)
}

/// The headless tables', terminal CSV's and notices' escaper: control
/// characters and the bidirectional formatting characters that can reorder
/// how a line reads.
pub(crate) fn escape_terminal_text(value: &str) -> String {
    escape_characters(value, true)
}

fn escape_characters(value: &str, escape_bidi: bool) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        let bidi = matches!(
            character,
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        );
        if character.is_control() || (escape_bidi && bidi) {
            escaped.extend(character.escape_default());
        } else {
            escaped.push(character);
        }
    }
    escaped
}

/// The company's identifiers for display: ended registrations after the
/// others, each group in the API's order.
pub(crate) fn current_first(identifiers: &[CompanyIdentifier]) -> Vec<&CompanyIdentifier> {
    let ended = |identifier: &&CompanyIdentifier| identifier.status.as_deref() == Some("ended");
    let (ended, current): (Vec<_>, Vec<_>) = identifiers.iter().partition(ended);
    current.into_iter().chain(ended).collect()
}

fn or_na(value: &Option<String>) -> &str {
    value.as_deref().unwrap_or("n/a")
}

fn identifier_line(columns: [&str; 8]) -> String {
    let [scheme, scope, value, role, status, from, to, source] = columns;
    format!(
        "{scheme:<24} {scope:<5} {value:<20} {role:<5} {status:<9} {from:<10} {to:<10} {source}"
    )
}

fn ownership_line(columns: [&str; 8]) -> String {
    let [row, holder, name, key, share, votes, fact, source] = columns;
    format!(
        "{row:<9} {holder:<14} {name:<28} {key:<29} {share:<10} {votes:<10} {fact:<31} {source}"
    )
}

fn beneficial_owner_line(columns: [&str; 8]) -> String {
    let [kind, name, person, share, basis, threshold, from, source] = columns;
    format!(
        "{kind:<8} {name:<28} {person:<29} {share:<10} {basis:<26} {threshold:<12} {from:<10} {source}"
    )
}

/// A row without a kind ends at its fact or reason, as before the column.
fn relationship_line(columns: [&str; 6]) -> String {
    let [row, entity, name, key, fact, kind] = columns;
    if kind.is_empty() {
        format!("{row:<7} {entity:<14} {name:<40} {key:<29} {fact}")
    } else {
        format!("{row:<7} {entity:<14} {name:<40} {key:<29} {fact:<31} {kind}")
    }
}

/// The kind as the table and the CSV print it: one of the documented
/// values, else nothing. JSON output keeps what the API sent.
fn unit_kind(kind: Option<&str>) -> &str {
    kind.filter(|kind| matches!(*kind, "branch" | "foreign_registration" | "subunit"))
        .unwrap_or_default()
}

fn fact_event_line(columns: [&str; 4]) -> String {
    let [event, effective, related, reason] = columns;
    format!("{event:<24} {effective:<27} {related:<31} {reason}")
}

fn fact_evidence_line(columns: [&str; 4]) -> String {
    let [role, source, observed, linked] = columns;
    format!("{role:<13} {source:<32} {observed:<27} {linked}")
}

/// The statement list table's minimum width of each column but the last.
const FINANCIAL_STATEMENT_COLUMNS: [usize; 6] = [30, 16, 7, 22, 8, 22];

/// The statement table's minimum width of each column but the last. Amounts
/// and fact IDs widen their column, never clipped or regrouped.
const FINANCIAL_LINE_COLUMNS: [usize; 6] = [25, 25, 28, 14, 14, 31];

/// `start..end` for a duration, `at <date>` for an instant.
pub(crate) fn statement_period(period: &FinancialPeriod) -> String {
    match (
        period.period_start.as_deref(),
        period.period_end.as_deref(),
        period.as_of.as_deref(),
    ) {
        (None, None, Some(as_of)) => format!("at {as_of}"),
        (None, None, None) => "n/a".to_owned(),
        (start, end, _) => format!("{}..{}", start.unwrap_or(""), end.unwrap_or("")),
    }
}

/// Each source's system and filing date, in the API's order.
fn statement_sources(sources: &[FinancialSource]) -> String {
    if sources.is_empty() {
        return "n/a".to_owned();
    }
    sources
        .iter()
        .map(|source| format!("{} {}", source.source.system, or_na(&source.filed_on)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Where the value stands: `p.4` for a page region, `#ix.1.40` for an
/// element ID; otherwise the recorded locator, or the evidence kind when it
/// carries none this version reads.
pub(crate) fn evidence_locator(evidence: &FinancialEvidenceReference) -> String {
    if let Some(region) = evidence.region.as_ref() {
        return format!("p.{}", region.page);
    }
    if let Some(element_id) = evidence.element_id.as_deref() {
        return format!("#{element_id}");
    }
    if let Some(locator) = evidence.xpath.as_ref().or(evidence.pointer.as_ref()) {
        return locator.clone();
    }
    if let (Some(table), Some(row), Some(column)) = (
        evidence.table.as_deref(),
        evidence.row.as_deref(),
        evidence.column.as_deref(),
    ) {
        return format!("table {table} row {row} column {column}");
    }
    evidence.kind.clone()
}

/// `exact` for an exact value, else the XBRL decimals when known.
pub(crate) fn accuracy_decimals(accuracy: &FinancialAccuracy) -> String {
    if accuracy.exact {
        "exact".to_owned()
    } else {
        accuracy
            .decimals
            .map(|decimals| decimals.to_string())
            .unwrap_or_default()
    }
}

/// A statement list row: ID, kind, scope, period, currency, the comparison
/// period and the sources, as the list table prints them.
pub(crate) fn financial_statement_row(item: &FinancialStatementSummary) -> [String; 7] {
    let header = &item.header;
    [
        item.financial_id.to_string(),
        header.kind.clone(),
        header.reporting_scope.clone(),
        statement_period(&header.period),
        header.currency.clone(),
        header
            .comparative_period
            .as_ref()
            .map_or_else(|| "n/a".to_owned(), statement_period),
        statement_sources(&item.sources),
    ]
}

/// A line's own-period value as the exact decimal string served; a
/// `conflicting` line without one prints `conflicting`, any other `n/a`.
pub(crate) fn financial_line_value(line: &FinancialLineItem) -> &str {
    match line.value.as_deref() {
        Some(value) => value,
        None if line.state == "conflicting" => "conflicting",
        None => "n/a",
    }
}

/// The value cell of a statement table, which has no state column: the
/// line's value, then a state this version does not know in parentheses,
/// as in `18420000 (restated)`.
pub(crate) fn financial_line_cell(line: &FinancialLineItem) -> String {
    let value = financial_line_value(line);
    if line.state_is_known() {
        value.to_owned()
    } else {
        format!("{value} ({})", line.state)
    }
}

/// The comparison column's value as served, or `n/a`.
pub(crate) fn financial_line_comparative(line: &FinancialLineItem) -> &str {
    line.comparative
        .as_ref()
        .map_or("n/a", |comparative| comparative.value.as_str())
}

/// The line's fact, else the conflicting facts it names, else `n/a`.
pub(crate) fn financial_line_facts(line: &FinancialLineItem) -> String {
    match line.fact_id.as_ref() {
        Some(fact_id) => fact_id.to_string(),
        None if !line.conflicting_fact_ids.is_empty() => join_ids(&line.conflicting_fact_ids, ", "),
        None => "n/a".to_owned(),
    }
}

/// A financial fact's trace and value as key and value lines, after its
/// identity and family.
pub(crate) fn financial_fact_fields(trace: &FinancialFactTrace) -> Vec<(&'static str, String)> {
    let value = &trace.value;
    let mut fields = vec![
        ("field", format!("{} {}", trace.field, trace.field_version)),
        ("subject", trace.subject_id.to_string()),
        ("assertion kind", trace.assertion_kind.clone()),
        ("valid time", valid_time(&trace.valid_time)),
        ("asserted at", trace.asserted_at.clone()),
        ("status", trace.status.clone()),
        ("amount", value.amount.clone()),
        ("currency", value.currency.clone()),
        ("accuracy basis", value.accuracy.basis.clone()),
        ("decimals", or_na_text(accuracy_decimals(&value.accuracy))),
        ("reporting scope", value.reporting_scope.clone()),
    ];
    if trace.statements.is_empty() {
        fields.push(("statement", "n/a".to_owned()));
    }
    fields.extend(trace.statements.iter().map(|statement| {
        (
            "statement",
            format!("{} {}", statement.financial_id, statement.column),
        )
    }));
    fields
}

/// What an evidence entry's block says of its image: the planned
/// representation (`facts get`), or the status alone (the terminal UI,
/// which draws no image).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ImageLines {
    Plan,
    Status,
}

/// One evidence entry as key and value lines: the members every entry has,
/// `n/a` where absent, then the members of its kind that it carries.
pub(crate) fn financial_evidence_fields(
    entry: &FinancialEvidenceEntry,
    image_lines: ImageLines,
) -> Vec<(&'static str, String)> {
    let mut fields = vec![
        ("evidence", entry.id.clone()),
        ("role", entry.role.clone()),
        ("kind", entry.kind.clone()),
        ("source", entry.source.system.clone()),
        ("observed at", entry.observed_at.clone()),
        ("linked at", entry.linked_at.clone()),
        ("document", entry.document_id.to_string()),
        ("content SHA-256", text_or_na(&entry.content_sha256)),
        ("licence", text_or_na(&entry.licence)),
        ("attribution", text_or_na(&entry.attribution)),
        ("display value", text_or_na(&entry.display_value)),
        ("scale", entry.scale.to_string()),
        ("negated", yes_no(entry.negated).to_owned()),
        ("amount", entry.amount.clone()),
        (
            "decimals",
            entry
                .decimals
                .map_or_else(|| "n/a".to_owned(), |decimals| decimals.to_string()),
        ),
        ("local name", entry.local_name.clone()),
        (
            "local name language",
            text_or_na(&entry.local_name_language),
        ),
        ("local name source", entry.local_name_source.clone()),
    ];
    let present = [
        ("section heading", &entry.section_heading),
        ("period heading", &entry.period_heading),
        ("unit text", &entry.unit_text),
        ("text source", &entry.text_source),
    ];
    fields.extend(
        present
            .into_iter()
            .filter_map(|(key, value)| value.clone().map(|value| (key, value))),
    );
    if let Some(count) = entry.page_count {
        fields.push(("page count", count.to_string()));
    }
    fields.extend(entry.regions.iter().map(|region| {
        (
            "region",
            format!(
                "{} p.{} {}{}",
                region.role,
                region.page,
                fraction_box(region.x, region.y, region.w, region.h),
                rectangle_count(&region.rects)
            ),
        )
    }));
    fields.extend(entry.pages.iter().map(|page| {
        let reading = page
            .reading_rotation
            .map(|rotation| format!(", reading rotation {rotation}"))
            .unwrap_or_default();
        (
            "page size",
            format!(
                "p.{} {} x {} {}, rotation {}{reading}",
                page.page, page.width, page.height, page.unit, page.rotation
            ),
        )
    }));
    if let Some(image) = entry.image.as_ref() {
        fields.push(("image", image.status.clone()));
        if image_lines == ImageLines::Plan {
            fields.extend(evidence_image_plan(image));
        }
    }
    let locators = [("element ID", &entry.element_id), ("XPath", &entry.xpath)];
    fields.extend(
        locators
            .into_iter()
            .filter_map(|(key, value)| value.clone().map(|value| (key, value))),
    );
    if let Some(hidden) = entry.hidden {
        fields.push(("hidden", yes_no(hidden).to_owned()));
    }
    if let Some(line) = entry.source_line {
        fields.push(("source line", line.to_string()));
    }
    let pointers = [
        ("pointer", &entry.pointer),
        ("table", &entry.table),
        ("row", &entry.row),
        ("column", &entry.column),
    ];
    fields.extend(
        pointers
            .into_iter()
            .filter_map(|(key, value)| value.clone().map(|value| (key, value))),
    );
    fields
}

/// While the image is `available`: its planned representation, window and
/// highlights.
fn evidence_image_plan(image: &FactEvidenceImage) -> Vec<(&'static str, String)> {
    let mut fields = Vec::new();
    if let Some(media_type) = image.media_type.as_ref() {
        fields.push(("image media type", media_type.clone()));
    }
    if let (Some(width), Some(height)) = (image.width, image.height) {
        let ratio = image
            .dpr
            .map(|dpr| format!(" at dpr {dpr}"))
            .unwrap_or_default();
        let footer = image
            .footer_height
            .map(|footer| format!(", footer {footer} px"))
            .unwrap_or_default();
        fields.push((
            "image size",
            format!("{width} x {height} px{ratio}{footer}"),
        ));
    }
    if let Some(max_dpr) = image.max_dpr {
        fields.push(("image max dpr", max_dpr.to_string()));
    }
    if let Some(window) = image.window.as_ref() {
        fields.push((
            "image window",
            format!(
                "p.{} {}",
                window.page,
                fraction_box(window.x, window.y, window.w, window.h)
            ),
        ));
    }
    fields.extend(image.highlights.iter().map(|highlight| {
        (
            "image highlight",
            format!(
                "{} {}{}",
                highlight.role,
                fraction_box(highlight.x, highlight.y, highlight.w, highlight.h),
                rectangle_count(&highlight.rects)
            ),
        )
    }));
    fields
}

fn text_or_na(value: &Option<String>) -> String {
    or_na(value).to_owned()
}

/// The statement list's CSV columns; multi-value cells hold one entry per
/// source, in the API's order, joined with `|`.
const FINANCIAL_LIST_CSV_HEADERS: [&str; 17] = [
    "financial_id",
    "kind",
    "reporting_scope",
    "fiscal_year",
    "fiscal_period",
    "period_start",
    "period_end",
    "as_of",
    "currency",
    "accounting_standard",
    "comparative_period_start",
    "comparative_period_end",
    "comparative_as_of",
    "source_systems",
    "document_ids",
    "formats",
    "filed_on",
];

/// `absent_reason`'s place in the statement's CSV columns, fixed because a
/// column is only ever appended.
const ABSENT_REASON_COLUMN: usize = 40;

/// The statement's CSV columns: the header, then a `line` or `absent`
/// record's own.
const FINANCIAL_STATEMENT_CSV_HEADERS: [&str; 41] = [
    "financial_id",
    "kind",
    "reporting_scope",
    "fiscal_year",
    "fiscal_period",
    "period_start",
    "period_end",
    "as_of",
    "currency",
    "record",
    "key",
    "name",
    "line_type",
    "state",
    "local_name",
    "local_name_language",
    "local_name_source",
    "value",
    "accuracy_basis",
    "decimals",
    "fact_id",
    "evidence_id",
    "evidence_kind",
    "document_id",
    "page",
    "x",
    "y",
    "w",
    "h",
    "element_id",
    "xpath",
    "pointer",
    "table",
    "row",
    "column",
    "image_status",
    "comparative_value",
    "comparative_fact_id",
    "comparative_evidence_id",
    "conflicting_fact_ids",
    "absent_reason",
];

/// `kind` through `currency`.
fn statement_header_csv_fields(header: &FinancialStatementHeader) -> [String; 8] {
    [
        header.kind.clone(),
        header.reporting_scope.clone(),
        header
            .fiscal_year
            .map(|year| year.to_string())
            .unwrap_or_default(),
        header.fiscal_period.clone(),
        text(&header.period.period_start),
        text(&header.period.period_end),
        text(&header.period.as_of),
        header.currency.clone(),
    ]
}

/// `record` through `conflicting_fact_ids`, and an empty `absent_reason`:
/// the own-period value with its accuracy, fact and evidence locator, then
/// the comparison column's value, fact and entry.
fn financial_line_csv_fields(line: &FinancialLineItem) -> Vec<String> {
    let evidence = line.evidence.as_ref();
    let region = evidence.and_then(|evidence| evidence.region.as_ref());
    let region_cell =
        |cell: fn(&crate::client::FinancialRegion) -> String| region.map(cell).unwrap_or_default();
    let evidence_cell = |cell: fn(&FinancialEvidenceReference) -> Option<String>| {
        evidence.and_then(cell).unwrap_or_default()
    };
    let comparative = line.comparative.as_ref();
    vec![
        "line".to_owned(),
        line.key.clone(),
        line.name.clone(),
        line.line_type.clone(),
        line.state.clone(),
        line.local_name.clone(),
        text(&line.local_name_language),
        line.local_name_source.clone(),
        text(&line.value),
        line.accuracy
            .as_ref()
            .map(|accuracy| accuracy.basis.clone())
            .unwrap_or_default(),
        line.accuracy
            .as_ref()
            .map(accuracy_decimals)
            .unwrap_or_default(),
        line.fact_id
            .as_ref()
            .map(ToString::to_string)
            .unwrap_or_default(),
        evidence_cell(|evidence| Some(evidence.id.clone())),
        evidence_cell(|evidence| Some(evidence.kind.clone())),
        evidence_cell(|evidence| Some(evidence.document_id.to_string())),
        region_cell(|region| region.page.to_string()),
        region_cell(|region| region.x.to_string()),
        region_cell(|region| region.y.to_string()),
        region_cell(|region| region.w.to_string()),
        region_cell(|region| region.h.to_string()),
        evidence_cell(|evidence| evidence.element_id.clone()),
        evidence_cell(|evidence| evidence.xpath.clone()),
        evidence_cell(|evidence| evidence.pointer.clone()),
        evidence_cell(|evidence| evidence.table.clone()),
        evidence_cell(|evidence| evidence.row.clone()),
        evidence_cell(|evidence| evidence.column.clone()),
        evidence_cell(|evidence| evidence.image.as_ref().map(|image| image.status.clone())),
        comparative
            .map(|comparative| comparative.value.clone())
            .unwrap_or_default(),
        comparative
            .map(|comparative| comparative.fact_id.to_string())
            .unwrap_or_default(),
        comparative
            .map(|comparative| comparative.evidence.id.clone())
            .unwrap_or_default(),
        join_ids(&line.conflicting_fact_ids, "|"),
        String::new(),
    ]
}

/// The CSV columns of every `facts get` answer, whatever its family: the
/// first 53 are those of the relationship and ownership families, then the
/// value and statement columns of a financial `fact` record and the entry
/// columns of a financial `evidence` record, empty on every other record. A
/// column is only ever appended.
const FACT_CSV_HEADERS: [&str; 78] = [
    "fact_id",
    "record",
    "lifecycle",
    "successor_ids",
    "family",
    "field",
    "field_version",
    "subject_id",
    "assertion_kind",
    "valid_time_kind",
    "valid_from",
    "valid_to",
    "asserted_at",
    "status",
    "unit_record_state",
    "unit_id",
    "unit_name",
    "unit_namespace",
    "unit_number",
    "interest_type",
    "holder_type",
    "holder_record_state",
    "holder_id",
    "holder_name",
    "holder_namespace",
    "holder_number",
    "holder_date_of_birth",
    "holder_nationalities",
    "holder_residence_country",
    "ownership_percent",
    "ownership_percent_min",
    "ownership_percent_max",
    "voting_percent",
    "voting_percent_min",
    "voting_percent_max",
    "is_direct",
    "control_basis",
    "binding_rule",
    "binding_rule_version",
    "binding_namespace",
    "binding_number",
    "stated_name",
    "stated_country",
    "stated_register_label",
    "stated_number",
    "event_type",
    "event_effective_at",
    "event_related_fact_id",
    "event_reason",
    "evidence_role",
    "evidence_source_system",
    "evidence_observed_at",
    "evidence_linked_at",
    "amount",
    "currency",
    "accuracy_basis",
    "decimals",
    "reporting_scope",
    "statement_ids",
    "evidence_id",
    "evidence_kind",
    "evidence_document_id",
    "evidence_display_value",
    "evidence_scale",
    "evidence_negated",
    "evidence_amount",
    "evidence_decimals",
    "evidence_local_name",
    "evidence_local_name_source",
    "evidence_section_heading",
    "evidence_element_id",
    "evidence_xpath",
    "evidence_pointer",
    "evidence_table",
    "evidence_row",
    "evidence_column",
    "evidence_page",
    "evidence_image_status",
];

/// Writes `values` into `record` from the named column onwards.
fn fill_fact_csv(record: &mut [String], column: &str, values: impl IntoIterator<Item = String>) {
    fill_csv_columns(&FACT_CSV_HEADERS, record, column, values);
}

/// Writes `values` into `record` from the column `headers` names onwards.
fn fill_csv_columns(
    headers: &[&str],
    record: &mut [String],
    column: &str,
    values: impl IntoIterator<Item = String>,
) {
    let start = headers
        .iter()
        .position(|header| *header == column)
        .expect("a fact CSV column");
    for (cell, value) in record[start..].iter_mut().zip(values) {
        *cell = value;
    }
}

fn fact_family(assertion: &FactAssertion, raw: &Value) -> String {
    match assertion {
        FactAssertion::Relationship { .. } => "relationship".to_owned(),
        FactAssertion::Ownership { .. } => "ownership".to_owned(),
        FactAssertion::Financial(_) => "financial".to_owned(),
        FactAssertion::Unknown => served_family(raw),
    }
}

/// `x … y … w … h …` as served.
fn fraction_box(x: f64, y: f64, w: f64, h: f64) -> String {
    format!("x {x} y {y} w {w} h {h}")
}

/// `, N rectangles` for a role printed as two or more rectangles.
fn rectangle_count(rects: &[EvidenceRect]) -> String {
    if rects.is_empty() {
        String::new()
    } else {
        format!(", {} rectangles", rects.len())
    }
}

fn or_na_text(value: String) -> String {
    if value.is_empty() {
        "n/a".to_owned()
    } else {
        value
    }
}

/// The `family` of the fact response as served: its text, or the JSON of a
/// tag that is not a string.
fn served_family(raw: &Value) -> String {
    let family = raw
        .pointer("/data/assertion/family")
        .unwrap_or(&Value::Null);
    family
        .as_str()
        .map_or_else(|| family.to_string(), str::to_owned)
}

/// Why a fact served no assertion: only an `active` or `redirected` fact
/// carries one.
pub(crate) fn withheld_assertion(lifecycle: &str) -> &'static str {
    match lifecycle {
        "restricted" => "not served: the fact is restricted",
        "split" => "not served: the fact was split; read each successor",
        "tombstoned" => "not served: the fact was tombstoned",
        _ => "not served",
    }
}

/// The kind and the dates as stated, open where the source states none.
fn valid_time(valid_time: &FactValidTime) -> String {
    let FactValidTime { kind, from, to } = valid_time;
    match (kind.as_str(), from.as_deref(), to.as_deref()) {
        ("timeless", _, _) => kind.clone(),
        (_, None, None) => format!("{kind}, dates unstated"),
        ("instant", Some(at), _) => format!("{kind} {at}"),
        (_, from, to) => format!("{kind} {}..{}", from.unwrap_or(""), to.unwrap_or("")),
    }
}

fn join_ids<T: std::fmt::Display>(ids: &[T], separator: &str) -> String {
    ids.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(separator)
}

/// `company` for an ingested unit; otherwise its record state, such as
/// `statement_only` for a unit known only from statements.
pub(crate) fn legal_person_state(unit: &LegalPerson) -> &str {
    if unit.record_state == "ingested" {
        "company"
    } else {
        &unit.record_state
    }
}

/// The unit's `co_` ID, or its root key when it has none.
pub(crate) fn legal_person_key(unit: &LegalPerson) -> String {
    match (unit.id.as_ref(), &unit.namespace, &unit.number) {
        (Some(id), _, _) => id.to_string(),
        (None, Some(namespace), Some(number)) => format!("{namespace} {number}"),
        _ => "n/a".to_owned(),
    }
}

/// The key a statement was filed under, or else the number as written.
pub(crate) fn stated_key(written_key: Option<&WrittenKey>, stated: &StatedEntity) -> String {
    match (written_key, &stated.country, &stated.number) {
        (Some(key), _, _) => format!("{} {}", key.namespace, key.number),
        (None, Some(country), Some(number)) => format!("{country} {number}"),
        (None, None, Some(number)) => number.clone(),
        _ => "n/a".to_owned(),
    }
}

pub(crate) fn ownership_share(holding: &OwnershipHolding) -> String {
    clip(
        &percent_or_band(
            &holding.ownership_percent,
            &holding.ownership_percent_min,
            &holding.ownership_percent_max,
        ),
        10,
    )
}

pub(crate) fn voting_share(holding: &OwnershipHolding) -> String {
    clip(
        &percent_or_band(
            &holding.voting_percent,
            &holding.voting_percent_min,
            &holding.voting_percent_max,
        ),
        10,
    )
}

/// The exact percentage, or the band's bounds as written: which bound
/// includes its value is the band's own, so the range claims neither.
fn percent_or_band(percent: &Option<String>, min: &Option<String>, max: &Option<String>) -> String {
    let [percent, min, max] = [percent, min, max].map(|value| value.as_deref().map(short_percent));
    match (percent, min, max) {
        (Some(percent), _, _) => percent.to_owned(),
        (None, Some(min), Some(max)) => format!("{min}..{max}"),
        (None, Some(min), None) => format!("{min}.."),
        (None, None, Some(max)) => format!("..{max}"),
        (None, None, None) => "n/a".to_owned(),
    }
}

/// A served decimal without its insignificant trailing zeros, so `25.000000`
/// fits a table cell as `25`; anything else stays as written.
pub(crate) fn short_percent(value: &str) -> &str {
    match value.split_once('.') {
        Some((whole, fraction))
            if !whole.is_empty()
                && whole.bytes().all(|byte| byte.is_ascii_digit())
                && fraction.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            let fraction = fraction.trim_end_matches('0');
            if fraction.is_empty() {
                whole
            } else {
                &value[..=whole.len() + fraction.len()]
            }
        }
        _ => value,
    }
}

pub(crate) fn threshold_rule(threshold: &OwnershipThreshold) -> String {
    let comparison = if threshold.inclusive { ">=" } else { ">" };
    format!(
        "{} {comparison}{}",
        threshold.jurisdiction,
        short_percent(&threshold.percent)
    )
}

fn text(value: &Option<String>) -> String {
    value.clone().unwrap_or_default()
}

const fn bool_text(value: bool) -> &'static str {
    if value {
        "true"
    } else {
        "false"
    }
}

/// `holder_type` through `holder_residence_country`.
fn holder_csv_fields(holder: &Holder) -> [String; 9] {
    match holder {
        Holder::NaturalPerson(person) => [
            "natural_person".to_owned(),
            String::new(),
            person.id.clone(),
            text(&person.name),
            String::new(),
            String::new(),
            text(&person.date_of_birth),
            person.nationalities.join("|"),
            text(&person.residence_country),
        ],
        Holder::LegalPerson(unit) => {
            let [record_state, id, name, namespace, number] = legal_person_csv_fields(unit);
            [
                "legal_person".to_owned(),
                record_state,
                id,
                name,
                namespace,
                number,
                String::new(),
                String::new(),
                String::new(),
            ]
        }
    }
}

/// `record_state`, `id`, `name`, `namespace` and `number`.
fn legal_person_csv_fields(unit: &LegalPerson) -> [String; 5] {
    [
        unit.record_state.clone(),
        unit.id
            .as_ref()
            .map(ToString::to_string)
            .unwrap_or_default(),
        text(&unit.name),
        text(&unit.namespace),
        text(&unit.number),
    ]
}

fn stated_csv_fields(stated: &StatedEntity) -> [String; 4] {
    [
        text(&stated.name),
        text(&stated.country),
        text(&stated.register_label),
        text(&stated.number),
    ]
}

/// `ownership_percent` through `valid_to`.
fn holding_csv_fields(holding: &OwnershipHolding) -> [String; 10] {
    [
        text(&holding.ownership_percent),
        text(&holding.ownership_percent_min),
        text(&holding.ownership_percent_max),
        text(&holding.voting_percent),
        text(&holding.voting_percent_min),
        text(&holding.voting_percent_max),
        holding
            .is_direct
            .map(|direct| bool_text(direct).to_owned())
            .unwrap_or_default(),
        text(&holding.control_basis),
        text(&holding.valid_from),
        text(&holding.valid_to),
    ]
}

/// The error of a JSON write: an I/O failure keeps the mapping of every
/// other write, so a closed pipe exits 0; anything else is an encoding
/// failure.
fn json_write_error(error: serde_json::Error) -> CgdError {
    if error.is_io() {
        CgdError::from(std::io::Error::from(error))
    } else {
        CgdError::Internal(format!("cannot encode JSON output: {error}"))
    }
}

fn envelope_data(raw: &Value) -> Result<&Value, CgdError> {
    raw.get("data")
        .ok_or_else(|| CgdError::Decode("API envelope is missing its data member".to_owned()))
}

fn display_list(values: &[String]) -> String {
    if values.is_empty() {
        "n/a".to_owned()
    } else {
        values.join(", ")
    }
}

const fn yes_no(value: bool) -> &'static str {
    if value {
        "yes"
    } else {
        "no"
    }
}

fn clip(value: &str, max_chars: usize) -> String {
    let count = value.chars().count();
    if count <= max_chars {
        return value.to_owned();
    }
    if max_chars <= 1 {
        return "…".to_owned();
    }
    let mut result = value.chars().take(max_chars - 1).collect::<String>();
    result.push('…');
    result
}

fn scalar(value: &Value) -> String {
    match value {
        Value::Null => "n/a".to_owned(),
        Value::String(value) => value.clone(),
        _ => value.to_string(),
    }
}

/// The CSV columns, the same whatever shape `company_status` is served in,
/// so a positional reader keeps every column. `company_status` holds the
/// string as served or the object's category to show; the object's wording
/// and its category as served are only in JSON and JSONL.
fn company_headers() -> [&'static str; 9] {
    [
        "id",
        "lifecycle",
        "name",
        "country_code",
        "company_status",
        "company_type",
        "industry",
        "as_of_date",
        "relevance_score",
    ]
}

fn company_row(company: &CompanyResource, score: Option<f32>) -> [String; 9] {
    [
        company.id.to_string(),
        company.lifecycle.status.clone(),
        company.name.clone().unwrap_or_default(),
        company.country_code.clone().unwrap_or_default(),
        company
            .company_status
            .as_ref()
            .map(CompanyStatus::summary)
            .unwrap_or_default()
            .to_owned(),
        company.company_type.clone().unwrap_or_default(),
        company.industry.clone().unwrap_or_default(),
        company.as_of_date.clone().unwrap_or_default(),
        score.map(|value| value.to_string()).unwrap_or_default(),
    ]
}

fn write_candidate_csv<W: Write>(
    csv: &mut csv::Writer<W>,
    status: &str,
    candidate: &ResolutionCandidate,
) -> Result<(), CgdError> {
    csv.write_record([
        status,
        candidate.id.as_str(),
        candidate.name.as_deref().unwrap_or_default(),
        candidate.address_country.as_deref().unwrap_or_default(),
        candidate.jurisdiction.as_deref().unwrap_or_default(),
        &candidate.match_reasons.join("|"),
        "",
        "",
    ])?;
    Ok(())
}

/// Writes one CSV record. On a terminal, each cell's control characters are
/// escaped as the table escapes them; when redirected, they are preserved in
/// the cell values.
fn write_csv_record<W: Write, T: AsRef<str>>(
    csv: &mut csv::Writer<W>,
    terminal: bool,
    record: impl IntoIterator<Item = T>,
) -> Result<(), CgdError> {
    for cell in record {
        if terminal {
            csv.write_field(escape_terminal_text(cell.as_ref()))?;
        } else {
            csv.write_field(cell.as_ref())?;
        }
    }
    csv.write_record(None::<&[u8]>)?;
    Ok(())
}

impl From<csv::Error> for CgdError {
    fn from(error: csv::Error) -> Self {
        match error.into_kind() {
            csv::ErrorKind::Io(error) => error.into(),
            other => CgdError::Internal(format!("cannot encode CSV output: {other:?}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::client::{CompanyId, CompanyLifecycle};

    fn company() -> CompanyResource {
        CompanyResource {
            id: "co_014d2pf2dbsqqg28t5cy4tqkff"
                .parse::<CompanyId>()
                .unwrap(),
            object: "company".to_owned(),
            lifecycle: CompanyLifecycle {
                status: "active".to_owned(),
                canonical_id: None,
                successor_ids: Vec::new(),
            },
            name: Some("Example Robotics Oy".to_owned()),
            summary: None,
            country_code: Some("FI".to_owned()),
            company_status: Some(CompanyStatus::Wording("active".to_owned())),
            company_type: None,
            branch: None,
            industry: None,
            business_model: None,
            product_category: None,
            operating_geography: None,
            as_of_date: None,
            identifiers: Vec::new(),
        }
    }

    #[test]
    fn json_output_preserves_unknown_public_api_fields() {
        let raw = json!({
            "data": {
                "id": "co_014d2pf2dbsqqg28t5cy4tqkff",
                "object": "company",
                "lifecycle": {"status": "active"},
                "future_field": {"preserved": true}
            }
        });
        let mut bytes = Vec::new();
        Renderer::new(&mut bytes, OutputFormat::Json, false)
            .company(&company(), &raw)
            .unwrap();
        let output: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(output["future_field"]["preserved"], true);
    }

    #[test]
    fn quiet_company_output_is_exactly_the_public_id() {
        let mut bytes = Vec::new();
        Renderer::new(&mut bytes, OutputFormat::Table, true)
            .company(&company(), &json!({"data": {}}))
            .unwrap();
        assert_eq!(
            String::from_utf8(bytes).unwrap(),
            "co_014d2pf2dbsqqg28t5cy4tqkff\n"
        );
    }

    /// Each identifier's role, status, interval and source, ended
    /// registrations after the current ones whatever the API order.
    #[test]
    fn company_table_lists_identifiers_with_their_registrations() {
        let identifiers: Vec<CompanyIdentifier> = serde_json::from_value(json!([
            {"scheme": "national_registry_number", "value": "1234567-8", "country_scope": "FI",
             "role": "root", "status": "active", "valid_from": "2015-03-02", "source": "synthetic_trade_register"},
            {"scheme": "eu_vat_number", "value": "FI07654321", "country_scope": "FI",
             "role": "alias", "status": "ended", "valid_from": "2010", "valid_to": "2014",
             "source": "synthetic_tax_register"},
            {"scheme": "lei", "value": "529900EXAMPLE0000001"}
        ]))
        .unwrap();
        let mut bytes = Vec::new();
        Renderer::new(&mut bytes, OutputFormat::Table, false)
            .company(
                &CompanyResource {
                    identifiers,
                    ..company()
                },
                &json!({"data": {}}),
            )
            .unwrap();
        let table = String::from_utf8(bytes).unwrap();
        let rows = table
            .split("\n\n")
            .nth(1)
            .unwrap()
            .lines()
            .map(|line| line.split_whitespace().collect::<Vec<_>>())
            .collect::<Vec<_>>();
        assert_eq!(
            rows,
            [
                vec!["SCHEME", "SCOPE", "VALUE", "ROLE", "STATUS", "FROM", "TO", "SOURCE"],
                vec![
                    "national_registry_number",
                    "FI",
                    "1234567-8",
                    "root",
                    "active",
                    "2015-03-02",
                    "n/a",
                    "synthetic_trade_register"
                ],
                vec![
                    "lei",
                    "n/a",
                    "529900EXAMPLE0000001",
                    "n/a",
                    "n/a",
                    "n/a",
                    "n/a",
                    "n/a"
                ],
                vec![
                    "eu_vat_number",
                    "FI",
                    "FI07654321",
                    "alias",
                    "ended",
                    "2010",
                    "2014",
                    "synthetic_tax_register"
                ],
            ]
        );
    }

    /// A `statement_only` resolve prints the unit's namespace, its number as
    /// the namespace normalizes it and its name as written when served, in
    /// the table and in CSV; there is no ID to print.
    #[test]
    fn statement_only_resolution_shows_the_unit_and_no_id() {
        let raw = json!({"data": {
            "object": "company_resolution",
            "status": "statement_only",
            "node": {"namespace": "FI", "number": "7654321-2", "name": "Example Parent Oy"}
        }});
        let resource: ResolutionResource = serde_json::from_value(raw["data"].clone()).unwrap();
        let mut table = Vec::new();
        Renderer::new(&mut table, OutputFormat::Table, false)
            .resolution(&resource, &raw)
            .unwrap();
        assert_eq!(
            String::from_utf8(table).unwrap(),
            "status               statement_only\n\
             namespace            FI\n\
             number               7654321-2\n\
             name as written      Example Parent Oy\n"
        );
        let mut csv = Vec::new();
        Renderer::new(&mut csv, OutputFormat::Csv, false)
            .resolution(&resource, &raw)
            .unwrap();
        assert_eq!(
            String::from_utf8(csv).unwrap(),
            "status,id,name,address_country,jurisdiction,match_reasons,namespace,number\n\
             statement_only,,Example Parent Oy,,,,FI,7654321-2\n"
        );
        let mut quiet = Vec::new();
        Renderer::new(&mut quiet, OutputFormat::Table, true)
            .resolution(&resource, &raw)
            .unwrap();
        assert!(quiet.is_empty());
    }

    /// `absent_reason` keeps its index whatever is appended after it, and an
    /// absent record fills it there and leaves every later column empty.
    /// A financial fact's CSV keeps the 53 columns of every fact in their
    /// positions and only appends.
    #[test]
    fn financial_fact_columns_keep_the_fact_columns_in_their_positions() {
        // The 53 columns every `facts get` CSV had before the financial
        // family, in their order.
        let first = "fact_id,record,lifecycle,successor_ids,family,field,field_version,subject_id,assertion_kind,valid_time_kind,valid_from,valid_to,asserted_at,status,unit_record_state,unit_id,unit_name,unit_namespace,unit_number,interest_type,holder_type,holder_record_state,holder_id,holder_name,holder_namespace,holder_number,holder_date_of_birth,holder_nationalities,holder_residence_country,ownership_percent,ownership_percent_min,ownership_percent_max,voting_percent,voting_percent_min,voting_percent_max,is_direct,control_basis,binding_rule,binding_rule_version,binding_namespace,binding_number,stated_name,stated_country,stated_register_label,stated_number,event_type,event_effective_at,event_related_fact_id,event_reason,evidence_role,evidence_source_system,evidence_observed_at,evidence_linked_at";
        assert_eq!(FACT_CSV_HEADERS[..53], first.split(',').collect::<Vec<_>>());
        assert_eq!(FACT_CSV_HEADERS[53], "amount");
        assert_eq!(FACT_CSV_HEADERS[77], "evidence_image_status");
    }

    #[test]
    fn absent_reason_stands_at_its_fixed_column() {
        assert_eq!(
            FINANCIAL_STATEMENT_CSV_HEADERS[ABSENT_REASON_COLUMN],
            "absent_reason"
        );
        let raw = json!({"data": {
            "id": "fin_1wyzs612stap7h8rxj62kdtn2v", "object": "financial_statement",
            "lifecycle": {"status": "active"},
            "company_id": "co_014d2pf2dbsqqg28t5cy4tqkff",
            "kind": "balance_sheet", "reporting_scope": "company",
            "fiscal_year": 2025, "fiscal_period": "FY", "as_of": "2025-12-31", "currency": "EUR",
            "sources": [{"document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff",
                "source": {"system": "prh"}, "format": "pdf"}],
            "line_items": [{"key": "total_equity", "name": "Total equity", "line_type": "total",
                "state": "conflicting", "local_name": "total_equity", "local_name_source": "key"}],
            "absent_line_items": [{"key": "cash_and_cash_equivalents",
                "name": "Cash and cash equivalents", "reason": "not_found"}]
        }});
        let statement: FinancialStatementResource =
            serde_json::from_value(raw["data"].clone()).unwrap();
        let mut bytes = Vec::new();
        Renderer::new(&mut bytes, OutputFormat::Csv, false)
            .financial_statement(&statement, &raw)
            .unwrap();
        let mut reader = csv::Reader::from_reader(bytes.as_slice());
        let records = reader.records().collect::<Result<Vec<_>, _>>().unwrap();
        let absent = &records[1];
        assert_eq!(&absent[9], "absent");
        assert_eq!(absent.len(), FINANCIAL_STATEMENT_CSV_HEADERS.len());
        assert_eq!(&absent[ABSENT_REASON_COLUMN], "not_found");
        assert!(absent
            .iter()
            .skip(ABSENT_REASON_COLUMN + 1)
            .all(str::is_empty));
    }
}
