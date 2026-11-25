use std::io::Write;

use serde::Serialize;
use serde_json::Value;

use crate::client::{
    CallerResource, CompanyBeneficialOwnerPage, CompanyId, CompanyIdentifier, CompanyOfficerPage,
    CompanyOwnershipInterestPage, CompanyPage, CompanyRelationshipsResource, CompanyResource,
    CompanyStatus, DocumentResource, FactAssertion, FactResource, FactTrace, FactValidTime, Holder,
    LegalPerson, OwnershipHolding, OwnershipListItem, OwnershipThreshold, ResolutionCandidate,
    ResolutionResource, StatedEntity, UnitOf, WrittenKey,
};
use crate::config::{
    display_origin, format_timeout, ConfigProfiles, EffectiveConfig, OutputFormat,
};
use crate::credential_store::CredentialReference;
use crate::error::CgdError;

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
            OutputFormat::Csv => self.fact_csv(fact),
            OutputFormat::Table => self.fact_table(fact),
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
        ]))?;
        match resource.unit_of.as_ref() {
            Some(UnitOf::UnitOf { fact_id, entity }) => {
                self.line(&relationship_line([
                    "unit of",
                    legal_person_state(entity),
                    &clip(entity.name.as_deref().unwrap_or("n/a"), 40),
                    &clip(&legal_person_key(entity), 29),
                    fact_id,
                ]))?;
            }
            Some(UnitOf::UnitOfStatement { reason, stated }) => {
                self.line(&relationship_line([
                    "unit of",
                    "stated",
                    &clip(stated.name.as_deref().unwrap_or("n/a"), 40),
                    &clip(&stated_key(None, stated), 29),
                    reason,
                ]))?;
            }
            None => {}
        }
        for unit in &resource.units {
            self.line(&relationship_line([
                "unit",
                legal_person_state(unit),
                &clip(unit.name.as_deref().unwrap_or("n/a"), 40),
                &clip(&legal_person_key(unit), 29),
                "n/a",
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
        ])?;
        let company_id = resource.company_id.to_string();
        let empty = StatedEntity::default();
        match resource.unit_of.as_ref() {
            Some(UnitOf::UnitOf { fact_id, entity }) => {
                let mut record = vec![company_id.clone(), "unit_of".to_owned(), fact_id.clone()];
                record.push(String::new());
                record.extend(legal_person_csv_fields(entity));
                record.extend(stated_csv_fields(&empty));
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
            record.extend(legal_person_csv_fields(unit));
            record.extend(stated_csv_fields(&empty));
            write_csv_record(&mut csv, terminal, record)?;
        }
        csv.flush()?;
        Ok(())
    }

    /// The identity first; then, while the fact is visible, the assertion,
    /// its value, the binding and the statement as written, the events and
    /// the evidence. A fact served without its assertion says why.
    fn fact_table(&mut self, fact: &FactResource) -> Result<(), CgdError> {
        self.kv("ID", fact.id.as_str())?;
        self.kv("lifecycle", &fact.lifecycle)?;
        if !fact.successor_ids.is_empty() {
            self.kv("successors", &join_ids(&fact.successor_ids, ", "))?;
        }
        let Some(assertion) = fact.assertion.as_ref() else {
            return self.kv("assertion", withheld_assertion(&fact.lifecycle));
        };
        let trace = assertion.trace();
        self.kv("family", fact_family(assertion))?;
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
    /// `fact_id`, `record` and its own columns.
    fn fact_csv(&mut self, fact: &FactResource) -> Result<(), CgdError> {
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
        let trace = fact.assertion.as_ref().map(FactAssertion::trace);
        if let (Some(assertion), Some(trace)) = (fact.assertion.as_ref(), trace) {
            fill_fact_csv(
                &mut record,
                "family",
                [
                    fact_family(assertion).to_owned(),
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
        self.writer
            .write_all(escape_terminal_controls(value).as_bytes())?;
        self.writer.write_all(b"\n")?;
        Ok(())
    }
}

/// Keep untrusted human output inert without changing machine-readable data.
pub(crate) fn escape_terminal_controls(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        if character.is_control() {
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

fn relationship_line(columns: [&str; 5]) -> String {
    let [row, entity, name, key, fact] = columns;
    format!("{row:<7} {entity:<14} {name:<40} {key:<29} {fact}")
}

fn fact_event_line(columns: [&str; 4]) -> String {
    let [event, effective, related, reason] = columns;
    format!("{event:<24} {effective:<27} {related:<31} {reason}")
}

fn fact_evidence_line(columns: [&str; 4]) -> String {
    let [role, source, observed, linked] = columns;
    format!("{role:<13} {source:<32} {observed:<27} {linked}")
}

/// The `fact` CSV columns; an `event` or `evidence` record fills its own.
const FACT_CSV_HEADERS: [&str; 53] = [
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
];

/// Writes `values` into `record` from the named column onwards.
fn fill_fact_csv(record: &mut [String], column: &str, values: impl IntoIterator<Item = String>) {
    let start = FACT_CSV_HEADERS
        .iter()
        .position(|header| *header == column)
        .expect("a fact CSV column");
    for (cell, value) in record[start..].iter_mut().zip(values) {
        *cell = value;
    }
}

fn fact_family(assertion: &FactAssertion) -> &'static str {
    match assertion {
        FactAssertion::Relationship { .. } => "relationship",
        FactAssertion::Ownership { .. } => "ownership",
    }
}

/// Why a fact served no assertion: only an `active` or `redirected` fact
/// carries one.
fn withheld_assertion(lifecycle: &str) -> &'static str {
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
            csv.write_field(escape_terminal_controls(cell.as_ref()))?;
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
}
