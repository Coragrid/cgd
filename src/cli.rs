use std::path::PathBuf;

use clap::{ArgAction, Args, Parser, Subcommand, ValueEnum};
use clap_complete::Shell;

use crate::config::{ConfigOverrides, ConfigSetKey, OutputFormat};
use crate::error::CgdError;

#[derive(Debug, Parser)]
#[command(
    name = "cgd",
    bin_name = "cgd",
    version,
    about = "Source-linked private-market data from Coragrid. Stdout is data and stderr is diagnostics."
)]
pub struct Cli {
    /// Select a local configuration profile.
    #[arg(long, global = true)]
    pub profile: Option<String>,

    /// Select the output representation.
    #[arg(long, global = true, value_enum)]
    pub output: Option<OutputFormat>,

    /// Convenience alias for --output json.
    #[arg(long, global = true, conflicts_with = "output")]
    pub json: bool,

    /// Disable ANSI color output.
    #[arg(long, global = true)]
    pub no_color: bool,

    /// Print the primary identifier only where supported.
    #[arg(long, global = true)]
    pub quiet: bool,

    /// Increase diagnostic detail without exposing credentials or response bodies.
    #[arg(short, long, global = true, action = ArgAction::Count)]
    pub verbose: u8,

    /// Bound the complete request, such as 500ms, 10s, or 2m.
    #[arg(long, global = true)]
    pub timeout: Option<String>,

    /// Override the API endpoint. Remote endpoints must use HTTPS.
    #[arg(long, global = true, value_name = "URL")]
    pub api_base_url: Option<String>,

    /// Disable paging of human output. Paging is currently off by default.
    #[arg(long, global = true)]
    pub no_pager: bool,

    #[command(subcommand)]
    pub command: Option<Command>,
}

impl Cli {
    pub fn config_overrides(&self) -> Result<ConfigOverrides, CgdError> {
        Ok(ConfigOverrides {
            profile: self.profile.clone(),
            api_base_url: self.api_base_url.clone(),
            output: if self.json {
                Some(OutputFormat::Json)
            } else {
                self.output
            },
            timeout: self.timeout.clone(),
            no_color: self.no_color,
        })
    }
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Inspect private-alpha authentication.
    Auth(AuthCommand),
    /// Inspect effective non-secret configuration.
    Config(ConfigCommand),
    /// Resolve a name, domain, external identifier, or Coragrid company ID.
    Resolve(ResolveArgs),
    /// Search and retrieve canonical companies.
    Companies(CompaniesCommand),
    /// Read a company's financial statements and their lines.
    Financials(FinancialsCommand),
    /// Trace relationship, ownership and financial facts to their evidence.
    Facts(FactsCommand),
    /// Inspect rights-qualified source document metadata.
    Documents(DocumentsCommand),
    /// Launch the interactive Coragrid terminal interface.
    Tui(TuiArgs),
    /// Generate deterministic shell completions.
    Completions(CompletionsArgs),
    /// Print detailed client version information.
    Version,
}

#[derive(Debug, Args)]
pub struct AuthCommand {
    #[command(subcommand)]
    pub command: AuthSubcommand,
}

#[derive(Debug, Subcommand)]
pub enum AuthSubcommand {
    /// Interactively verify and store a private-alpha API key.
    Login,
    /// Remove the selected profile's local credential binding.
    Logout,
    /// Verify the configured credential and show safe caller capabilities.
    Status,
}

#[derive(Debug, Args)]
pub struct ConfigCommand {
    #[command(subcommand)]
    pub command: ConfigSubcommand,
}

#[derive(Debug, Subcommand)]
pub enum ConfigSubcommand {
    /// Print all effective non-secret settings.
    List,
    /// Print one effective non-secret setting.
    Get {
        #[arg(value_enum)]
        key: ConfigKey,
    },
    /// Set one validated value on the selected profile.
    Set {
        #[arg(value_enum)]
        key: ConfigSetKey,
        value: String,
    },
    /// List configured profiles without exposing credentials.
    Profiles,
    /// Select an existing profile as the default.
    Use { profile: String },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ConfigKey {
    Profile,
    ApiBaseUrl,
    Workspace,
    Output,
    Timeout,
    NoColor,
    CredentialSource,
    CredentialRef,
    ConfigPath,
}

/// Fails every `--country` value: the flag was renamed `--address-country`.
fn removed_country(_value: &str) -> Result<(), String> {
    Err(
        "--country was replaced by --address-country (ISO 3166-1 alpha-2 address country)"
            .to_owned(),
    )
}

#[derive(Debug, Args)]
pub struct ResolveArgs {
    /// Company name, domain, or permanent co_ identifier.
    pub query: String,

    /// Address country, ISO 3166-1 alpha-2.
    #[arg(long, value_name = "ISO2")]
    pub address_country: Option<String>,

    /// Registration jurisdiction, ISO 3166-1 alpha-2 or ISO 3166-2.
    #[arg(long, value_name = "CODE")]
    pub jurisdiction: Option<String>,

    /// Canonical company domain hint.
    #[arg(long)]
    pub domain: Option<String>,

    /// Strong external selector in scheme:value form. One is supported in alpha.
    #[arg(long, value_name = "SCHEME:VALUE")]
    pub identifier: Vec<String>,

    /// Maximum candidates returned.
    #[arg(long, default_value_t = 5)]
    pub limit: u16,

    /// Exit with code 5 unless exactly one company resolves.
    #[arg(long)]
    pub require_unique: bool,

    // The removed `--country`, recognised only to name its replacement.
    #[arg(long = "country", hide = true, value_name = "ISO2", value_parser = removed_country)]
    pub removed_country: Option<()>,
}

#[derive(Debug, Args)]
pub struct CompaniesCommand {
    #[command(subcommand)]
    pub command: CompaniesSubcommand,
}

#[derive(Debug, Subcommand)]
pub enum CompaniesSubcommand {
    /// Search canonical company profiles.
    Search(Box<CompanySearchArgs>),
    /// Get one canonical company by permanent co_ identifier.
    Get(CompanyGetArgs),
    /// List current source-attributed officers for a canonical company.
    Officers(CompanyOfficersArgs),
    /// List the direct holders of a canonical company.
    ///
    /// One row per register holder row: interests toward a person or a
    /// registered unit, then holder statements that attached to no unit,
    /// served as written. Requires companies:read with ownership:read, or
    /// with ownership:corporate, which withholds the natural-person rows and
    /// counts them.
    Ownership(CompanyOwnershipArgs),
    /// List the declared and computed beneficial owners of a canonical company.
    ///
    /// Requires companies:read and ownership:read.
    BeneficialOwners(CompanyBeneficialOwnersArgs),
    /// Show the unit a canonical company belongs to and its units.
    Relationships(CompanyRelationshipsArgs),
}

#[derive(Debug, Args)]
pub struct CompanyGetArgs {
    /// Permanent Coragrid company ID.
    pub company_id: String,
}

#[derive(Debug, Args)]
pub struct CompanyOfficersArgs {
    /// Permanent Coragrid company ID.
    pub company_id: String,

    /// Maximum current officer records to return.
    #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u16).range(1..=200))]
    pub limit: u16,
}

#[derive(Debug, Args)]
pub struct CompanyOwnershipArgs {
    /// Permanent Coragrid company ID.
    pub company_id: String,

    /// Maximum holder rows to return.
    #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u16).range(1..=200))]
    pub limit: u16,
}

#[derive(Debug, Args)]
pub struct CompanyBeneficialOwnersArgs {
    /// Permanent Coragrid company ID.
    pub company_id: String,

    /// Maximum beneficial-owner rows to return.
    #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u16).range(1..=200))]
    pub limit: u16,
}

#[derive(Debug, Args)]
pub struct CompanyRelationshipsArgs {
    /// Permanent Coragrid company ID.
    pub company_id: String,

    /// Maximum units to return.
    #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u16).range(1..=200))]
    pub limit: u16,
}

#[derive(Debug, Args)]
pub struct FinancialsCommand {
    #[command(subcommand)]
    pub command: FinancialsSubcommand,
}

#[derive(Debug, Subcommand)]
pub enum FinancialsSubcommand {
    /// List a company's financial statements, newest first.
    ///
    /// One brief item per statement: its kind, reporting scope, fiscal year
    /// and period, currency, comparison period and the documents it was read
    /// from; no line and no value. One page with no cursor: the filters reach
    /// every statement. Statements whose sources are not cleared for values
    /// are left out and counted on stderr. Requires companies:read and
    /// financials:read.
    List(FinancialListArgs),
    /// Get one financial statement by permanent fin_ identifier.
    ///
    /// The statement's header and sources, then its lines in Coragrid's
    /// order: each key with its wording as filed, its value as an exact
    /// decimal string in the statement's currency, the comparison column's
    /// value, the fact that asserts it and where it stands in the filed
    /// document; a conflicting line has no value; then the keys the filing
    /// provably does not state. Requires companies:read and financials:read.
    Get(FinancialGetArgs),
}

#[derive(Debug, Args)]
pub struct FinancialListArgs {
    /// Permanent Coragrid company ID.
    pub company_id: String,

    /// Statement kind, such as income_statement or balance_sheet. The API
    /// refuses a kind it does not serve.
    #[arg(long, value_name = "KIND")]
    pub kind: Option<String>,

    /// Reporting scope: company (the legal entity's own statements) or group
    /// (consolidated statements).
    #[arg(long, value_enum)]
    pub reporting_scope: Option<ReportingScopeArg>,

    /// Earliest fiscal year, inclusive, from 1800 to 3000.
    #[arg(long, value_name = "YEAR", value_parser = clap::value_parser!(i32).range(1800..=3000))]
    pub fiscal_year_from: Option<i32>,

    /// Latest fiscal year, inclusive, from 1800 to 3000.
    #[arg(long, value_name = "YEAR", value_parser = clap::value_parser!(i32).range(1800..=3000))]
    pub fiscal_year_to: Option<i32>,

    /// Maximum statements to return.
    #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u16).range(1..=200))]
    pub limit: u16,
}

#[derive(Debug, Args)]
pub struct FinancialGetArgs {
    /// Permanent Coragrid financial statement ID.
    pub financial_id: String,
}

#[derive(Debug, Args)]
pub struct FactsCommand {
    #[command(subcommand)]
    pub command: FactsSubcommand,
}

#[derive(Debug, Subcommand)]
pub enum FactsSubcommand {
    /// Get one fact by permanent fact_ identifier.
    ///
    /// The fact's identity and lifecycle and, while it is visible, its
    /// assertion: status, value, binding and statement as written, events
    /// and evidence. A financial fact has no events: it prints its amount,
    /// the statements that show it, and each evidence entry with the value
    /// as printed and where it stands in the filed document. A restricted,
    /// split or tombstoned fact is its identity alone. Requires facts:read
    /// and companies:read, with ownership:read for an ownership fact and
    /// financials:read for a financial fact; a fact the credential may not
    /// read answers as an unknown ID.
    Get(FactGetArgs),
    /// Save the image of one PDF evidence entry of a financial fact.
    ///
    /// A PNG of about one page of the filed document around the value, the
    /// value outlined, with an attribution footer; never the document. The
    /// bytes are written to <PATH>.partial and published at <PATH> only when
    /// their SHA-256 equals the response's ETag; an existing file is
    /// replaced only with --force. With a file, stdout is the record of the
    /// saved file; with --out -, stdout is the PNG alone and must not be a
    /// terminal. Requires facts:read, companies:read, financials:read and
    /// evidence:images.
    EvidenceImage(FactEvidenceImageArgs),
}

#[derive(Debug, Args)]
pub struct FactGetArgs {
    /// Permanent Coragrid fact ID.
    pub fact_id: String,
}

#[derive(Debug, Args)]
pub struct FactEvidenceImageArgs {
    /// Permanent Coragrid fact ID.
    pub fact_id: String,

    /// The evidence entry's ID, as the fact's evidence or a statement line
    /// names it.
    pub evidence_id: String,

    /// The file to write, or - for stdout. No file name is taken from the
    /// server.
    #[arg(long, value_name = "PATH")]
    pub out: PathBuf,

    /// Replace an existing regular file or symbolic link at --out.
    #[arg(long)]
    pub force: bool,

    /// Outline the value (box) or draw nothing (none). Without it, the API
    /// outlines the value.
    #[arg(long, value_enum)]
    pub highlight: Option<HighlightArg>,

    /// The pixel ratio asked for, an upper bound: 1, 2 or 3. A page stored
    /// at a lower ratio is served at its own.
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=3))]
    pub dpr: Option<u8>,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum HighlightArg {
    Box,
    #[value(name = "none")]
    Off,
}

impl HighlightArg {
    /// The API's value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Box => "box",
            Self::Off => "none",
        }
    }
}

#[derive(Debug, Args)]
pub struct DocumentsCommand {
    #[command(subcommand)]
    pub command: DocumentsSubcommand,
}

#[derive(Debug, Subcommand)]
pub enum DocumentsSubcommand {
    /// Get metadata for one permanent Coragrid document ID.
    Get(DocumentGetArgs),
}

#[derive(Debug, Args)]
pub struct DocumentGetArgs {
    /// Permanent Coragrid document ID.
    pub document_id: String,

    /// Retrieve metadata only. Document bytes are not available in this release.
    #[arg(long, required = true)]
    pub metadata: bool,
}

#[derive(Debug, Args)]
pub struct CompanySearchArgs {
    /// Company thesis, or a name or registry-number prefix in structured mode.
    /// Omit only for a filter-only search without --mode.
    #[arg(long)]
    pub query: Option<String>,

    /// Search mode: hybrid (the default), semantic or structured. An explicit
    /// --mode requires --query.
    #[arg(long, value_enum)]
    pub mode: Option<SearchModeArg>,

    /// Address country, ISO 3166-1 alpha-2.
    #[arg(long, value_name = "ISO2")]
    pub address_country: Vec<String>,

    /// Registration jurisdiction, ISO 3166-1 alpha-2 or ISO 3166-2. Requires
    /// --mode structured and --query.
    #[arg(long, value_name = "CODE")]
    pub jurisdiction: Option<String>,

    /// Company status category filter: active, inactive or unknown (repeatable).
    #[arg(long)]
    pub status: Vec<String>,

    /// Canonical company type filter.
    #[arg(long = "type")]
    pub company_type: Vec<String>,

    /// Page size, bounded by caller entitlement.
    #[arg(long, default_value_t = 50)]
    pub limit: u16,

    /// Opaque continuation cursor returned by Coragrid.
    #[arg(long)]
    pub cursor: Option<String>,

    /// Follow all pages up to --max-results.
    #[arg(long, requires = "max_results", conflicts_with = "cursor")]
    pub all: bool,

    /// Required safety bound when --all is used.
    #[arg(long, value_name = "N")]
    pub max_results: Option<usize>,

    /// Financial field used for a structured range. Currently revenue.
    #[arg(long, value_enum)]
    pub financial_field: Option<FinancialFieldArg>,

    /// Fiscal period in FYYYYY form, for example FY2025.
    #[arg(long)]
    pub financial_period: Option<String>,

    /// ISO 4217 currency for the financial filter.
    #[arg(long)]
    pub financial_currency: Option<String>,

    /// Inclusive lower financial bound in minor-independent whole units.
    #[arg(long, allow_hyphen_values = true)]
    pub financial_gte: Option<i64>,

    /// Inclusive upper financial bound in minor-independent whole units.
    #[arg(long, allow_hyphen_values = true)]
    pub financial_lte: Option<i64>,

    /// Reporting scope for the financial filter.
    #[arg(long, value_enum, default_value = "company")]
    pub financial_scope: ReportingScopeArg,

    // The removed `--country`, recognised only to name its replacement.
    #[arg(long = "country", hide = true, value_name = "ISO2", value_parser = removed_country)]
    pub removed_country: Option<()>,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum SearchModeArg {
    Hybrid,
    Semantic,
    Structured,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum FinancialFieldArg {
    Revenue,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ReportingScopeArg {
    Company,
    Group,
}

#[derive(Debug, Args)]
pub struct TuiArgs {
    /// Disable mouse capture while the terminal interface is active.
    #[arg(long)]
    pub no_mouse: bool,

    /// Select a terminal theme.
    #[arg(long, value_enum, default_value = "dark")]
    pub theme: ThemeArg,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ThemeArg {
    Dark,
    Light,
    Mono,
}

#[derive(Debug, Args)]
pub struct CompletionsArgs {
    /// Shell whose completion script should be generated.
    #[arg(value_enum)]
    pub shell: Shell,
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[test]
    fn explicit_data_commands_parse_without_tty_assumptions() {
        let cli = Cli::try_parse_from([
            "cgd",
            "--output",
            "jsonl",
            "companies",
            "search",
            "--query",
            "Nordic automation",
            "--address-country",
            "FI",
            "--address-country",
            "SE",
            "--limit",
            "25",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::Companies(CompaniesCommand {
                command: CompaniesSubcommand::Search(_)
            }))
        ));
        assert_eq!(cli.output, Some(OutputFormat::Jsonl));
    }

    #[test]
    fn credentials_are_not_accepted_as_command_line_arguments() {
        let error =
            Cli::try_parse_from(["cgd", "--api-key", "secret", "auth", "status"]).unwrap_err();
        assert_eq!(error.exit_code(), 2);
        assert!(!error.to_string().contains("secret"));
    }

    #[test]
    fn document_get_requires_an_explicit_metadata_mode() {
        assert!(
            Cli::try_parse_from(["cgd", "documents", "get", "doc_014d2pf2dbsqqg28t5cy4tqkff"])
                .is_err()
        );
        assert!(Cli::try_parse_from([
            "cgd",
            "documents",
            "get",
            "doc_014d2pf2dbsqqg28t5cy4tqkff",
            "--metadata"
        ])
        .is_ok());
    }
}
