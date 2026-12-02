use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{IsTerminal, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde_json::{json, Value};

use crate::cli::{
    AuthSubcommand, Cli, Command, CompaniesSubcommand, ConfigKey, ConfigSubcommand,
    DocumentsSubcommand, FactEvidenceImageArgs, FactsSubcommand, FinancialFieldArg,
    FinancialListArgs, FinancialsSubcommand, HighlightArg, ReportingScopeArg, ResolveArgs,
    SearchModeArg,
};
use crate::client::{
    ByteSink, CompanyFilters, CompanyId, CompanyInclude, CompanyPage, CoragridClient, DocumentId,
    EvidenceId, EvidenceImageQuery, ExternalIdentifierSelector, FactId, FinancialField,
    FinancialRange, FinancialStatementId, FinancialStatementQuery, ReportingScope,
    ResolveCompanyRequest, SearchCompaniesRequest, SearchMode,
};
use crate::config::{
    clear_effective_credential_reference, format_timeout, list_profiles,
    set_profile_credential_reference, set_profile_value, use_profile, Credential, CredentialKind,
    CredentialSource, EffectiveConfig,
};
use crate::credential_store::{CredentialReference, CredentialStore, OsCredentialStore};
use crate::error::{CgdError, ExitStatus};
use crate::output::{escape_terminal_controls, escape_terminal_text, Renderer, SavedImage};

/// The largest `--limit` the company list routes accept.
const MAX_LIST_LIMIT: u16 = 200;

pub async fn execute<W: Write, E: Write>(
    cli: &Cli,
    command: &Command,
    config: &EffectiveConfig,
    stdout: &mut W,
    stderr: &mut E,
) -> Result<ExitStatus, CgdError> {
    for warning in &config.warnings {
        writeln!(stderr, "warning: {}", escape_terminal_controls(warning))?;
    }

    match command {
        Command::Config(command) => {
            let mut renderer = Renderer::new(stdout, config.output, cli.quiet);
            match &command.command {
                ConfigSubcommand::List => renderer.config(config)?,
                ConfigSubcommand::Get { key } => render_config_value(&mut renderer, config, *key)?,
                ConfigSubcommand::Set { key, value } => {
                    let normalized =
                        set_profile_value(&config.config_path, &config.profile, *key, value)?;
                    renderer.config_value(key.as_str(), normalized)?;
                }
                ConfigSubcommand::Profiles => {
                    let profiles = list_profiles(&config.config_path)?;
                    renderer.config_profiles(&profiles)?;
                }
                ConfigSubcommand::Use { profile } => {
                    use_profile(&config.config_path, profile)?;
                    renderer.config_value("current_profile", profile)?;
                }
            }
            Ok(ExitStatus::Success)
        }
        Command::Auth(command) => match &command.command {
            AuthSubcommand::Login => login(config, cli, stdout, stderr).await,
            AuthSubcommand::Logout => logout(config, cli, stdout),
            AuthSubcommand::Status => {
                let client = CoragridClient::new(config)?;
                let response = client.caller().await?;
                let mut renderer = Renderer::new(stdout, config.output, cli.quiet);
                renderer.caller(&response.value.data, &response.raw, config)?;
                write_request_diagnostic(stderr, cli.verbose, response.request_id.as_deref())?;
                Ok(ExitStatus::Success)
            }
        },
        Command::Resolve(arguments) => {
            let client = CoragridClient::new(config)?;
            let request = resolve_request(arguments)?;
            let response = client.resolve(&request).await?;
            let status = response.value.data.status.as_str();
            let mut renderer = Renderer::new(stdout, config.output, cli.quiet);
            renderer.resolution(&response.value.data, &response.raw)?;
            write_request_diagnostic(stderr, cli.verbose, response.request_id.as_deref())?;
            if status == "not_found" {
                return Ok(ExitStatus::NotFound);
            }
            if arguments.require_unique
                && (status != "resolved" || response.value.data.result.is_none())
            {
                return Ok(ExitStatus::NotFound);
            }
            Ok(ExitStatus::Success)
        }
        Command::Companies(command) => {
            let client = CoragridClient::new(config)?;
            match &command.command {
                CompaniesSubcommand::Get(arguments) => {
                    let company_id = CompanyId::from_str(&arguments.company_id)
                        .map_err(|message| CgdError::Usage(message.to_owned()))?;
                    let response = client.get_company(&company_id).await?;
                    let mut renderer = Renderer::new(stdout, config.output, cli.quiet);
                    renderer.company(&response.value.data, &response.raw)?;
                    write_request_diagnostic(stderr, cli.verbose, response.request_id.as_deref())?;
                    Ok(ExitStatus::Success)
                }
                CompaniesSubcommand::Officers(arguments) => {
                    let company_id = CompanyId::from_str(&arguments.company_id)
                        .map_err(|message| CgdError::Usage(message.to_owned()))?;
                    let response = client
                        .get_company_officers(&company_id, arguments.limit)
                        .await?;
                    let mut renderer = Renderer::new(stdout, config.output, cli.quiet);
                    renderer.company_officers(&response.value, &response.raw)?;
                    write_request_diagnostic(stderr, cli.verbose, response.request_id.as_deref())?;
                    Ok(ExitStatus::Success)
                }
                CompaniesSubcommand::Ownership(arguments) => {
                    let company_id = CompanyId::from_str(&arguments.company_id)
                        .map_err(|message| CgdError::Usage(message.to_owned()))?;
                    let response = client
                        .get_company_ownership(&company_id, arguments.limit)
                        .await?;
                    let page = &response.value;
                    let mut renderer = Renderer::new(stdout, config.output, cli.quiet)
                        .on_terminal(std::io::stdout().is_terminal());
                    renderer.company_ownership(page, &response.raw)?;
                    write_more_notice(stderr, page.has_more, "holder rows", arguments.limit)?;
                    if let Some(withheld) = page.withheld_natural_persons {
                        // Exact only while nothing was cut.
                        let count = if page.has_more {
                            format!("at least {withheld}")
                        } else {
                            withheld.to_string()
                        };
                        writeln!(
                            stderr,
                            "notice: natural-person holder rows withheld: {count} (the credential holds ownership:corporate, not ownership:read)"
                        )?;
                    }
                    write_request_diagnostic(stderr, cli.verbose, response.request_id.as_deref())?;
                    Ok(ExitStatus::Success)
                }
                CompaniesSubcommand::BeneficialOwners(arguments) => {
                    let company_id = CompanyId::from_str(&arguments.company_id)
                        .map_err(|message| CgdError::Usage(message.to_owned()))?;
                    let response = client
                        .get_company_beneficial_owners(&company_id, arguments.limit)
                        .await?;
                    let mut renderer = Renderer::new(stdout, config.output, cli.quiet)
                        .on_terminal(std::io::stdout().is_terminal());
                    renderer.company_beneficial_owners(&response.value, &response.raw)?;
                    write_more_notice(
                        stderr,
                        response.value.has_more,
                        "beneficial-owner rows",
                        arguments.limit,
                    )?;
                    write_request_diagnostic(stderr, cli.verbose, response.request_id.as_deref())?;
                    Ok(ExitStatus::Success)
                }
                CompaniesSubcommand::Relationships(arguments) => {
                    let company_id = CompanyId::from_str(&arguments.company_id)
                        .map_err(|message| CgdError::Usage(message.to_owned()))?;
                    let response = client
                        .get_company_relationships(&company_id, arguments.limit)
                        .await?;
                    let mut renderer = Renderer::new(stdout, config.output, cli.quiet)
                        .on_terminal(std::io::stdout().is_terminal());
                    renderer.company_relationships(&response.value, &response.raw)?;
                    write_more_notice(stderr, response.value.has_more, "units", arguments.limit)?;
                    write_request_diagnostic(stderr, cli.verbose, response.request_id.as_deref())?;
                    Ok(ExitStatus::Success)
                }
                CompaniesSubcommand::Search(arguments) => {
                    let (page, raw, request_ids) = search_companies(&client, arguments).await?;
                    let mut renderer = Renderer::new(stdout, config.output, cli.quiet);
                    renderer.company_page(&page, &raw)?;
                    if cli.verbose > 0 {
                        for request_id in request_ids {
                            write_request_diagnostic(stderr, cli.verbose, Some(&request_id))?;
                        }
                    }
                    Ok(ExitStatus::Success)
                }
            }
        }
        Command::Financials(command) => {
            let client = CoragridClient::new(config)?;
            match &command.command {
                FinancialsSubcommand::List(arguments) => {
                    let company_id = CompanyId::from_str(&arguments.company_id)
                        .map_err(|message| CgdError::Usage(message.to_owned()))?;
                    let query = financial_statement_query(arguments)?;
                    let response = client.get_company_financials(&company_id, &query).await?;
                    let page = &response.value;
                    page.validate(&company_id)?;
                    // Before stdout, so a consumer that stops reading early
                    // still learns that the list is incomplete.
                    write_more_notice(stderr, page.has_more, "statements", arguments.limit)?;
                    if let Some(withheld) = page.withheld_statements {
                        // Counted over every matching statement, whatever
                        // --limit cut, so the count is exact.
                        writeln!(
                            stderr,
                            "notice: matching statements withheld: {withheld} (none of their sources is cleared for financial values)"
                        )?;
                    }
                    let mut renderer = Renderer::new(stdout, config.output, cli.quiet)
                        .on_terminal(std::io::stdout().is_terminal());
                    renderer.financial_statements(page, &response.raw)?;
                    write_request_diagnostic(stderr, cli.verbose, response.request_id.as_deref())?;
                    Ok(ExitStatus::Success)
                }
                FinancialsSubcommand::Get(arguments) => {
                    let financial_id = FinancialStatementId::from_str(&arguments.financial_id)
                        .map_err(|message| CgdError::Usage(message.to_owned()))?;
                    let response = client.get_financial_statement(&financial_id).await?;
                    let statement = &response.value.data;
                    statement.validate(&financial_id)?;
                    let status = &statement.lifecycle.status;
                    if status != "active" {
                        // `active` is the only status served; a client does
                        // not rely on the content of another. Before stdout,
                        // so a consumer that stops reading early has it.
                        writeln!(
                            stderr,
                            "notice: statement lifecycle {} is unrecognized; do not rely on this statement's content",
                            escape_terminal_text(status)
                        )?;
                    }
                    let mut renderer = Renderer::new(stdout, config.output, cli.quiet)
                        .on_terminal(std::io::stdout().is_terminal());
                    renderer.financial_statement(statement, &response.raw)?;
                    write_request_diagnostic(stderr, cli.verbose, response.request_id.as_deref())?;
                    Ok(ExitStatus::Success)
                }
            }
        }
        Command::Facts(command) => match &command.command {
            FactsSubcommand::Get(arguments) => {
                let client = CoragridClient::new(config)?;
                let fact_id = FactId::from_str(&arguments.fact_id)
                    .map_err(|message| CgdError::Usage(message.to_owned()))?;
                let response = client.get_fact(&fact_id).await?;
                // Before the notice and the first stdout byte.
                response.value.data.validate(&fact_id, &response.raw)?;
                let mut renderer = Renderer::new(stdout, config.output, cli.quiet)
                    .on_terminal(std::io::stdout().is_terminal());
                if let Some(notice) = renderer.fact_notice(&response.value.data, &response.raw) {
                    writeln!(stderr, "{notice}")?;
                }
                renderer.fact(&response.value.data, &response.raw)?;
                write_request_diagnostic(stderr, cli.verbose, response.request_id.as_deref())?;
                Ok(ExitStatus::Success)
            }
            FactsSubcommand::EvidenceImage(arguments) => {
                save_evidence_image(cli, config, arguments, stdout, stderr).await
            }
        },
        Command::Documents(command) => {
            let client = CoragridClient::new(config)?;
            match &command.command {
                DocumentsSubcommand::Get(arguments) => {
                    if !arguments.metadata {
                        return Err(CgdError::Usage(
                            "document get requires --metadata; document bytes are not available"
                                .to_owned(),
                        ));
                    }
                    let document_id = DocumentId::from_str(&arguments.document_id)
                        .map_err(|message| CgdError::Usage(message.to_owned()))?;
                    let response = client.get_document_metadata(&document_id).await?;
                    let mut renderer = Renderer::new(stdout, config.output, cli.quiet);
                    renderer.document(&response.value.data, &response.raw)?;
                    write_request_diagnostic(stderr, cli.verbose, response.request_id.as_deref())?;
                    Ok(ExitStatus::Success)
                }
            }
        }
        Command::Completions(_) | Command::Version | Command::Tui(_) => Err(CgdError::Internal(
            "local-only command reached the network command dispatcher".to_owned(),
        )),
    }
}

/// `facts evidence-image`: the IDs and the destination are checked before
/// any request, and `<PATH>.partial` is reserved for this invocation alone;
/// the PNG streams into it, and once its SHA-256 equals the `ETag` it is
/// published at `<PATH>` and the saved file's record is printed. With
/// `--out -`, the verified PNG alone goes to stdout.
async fn save_evidence_image<W: Write, E: Write>(
    cli: &Cli,
    config: &EffectiveConfig,
    arguments: &FactEvidenceImageArgs,
    stdout: &mut W,
    stderr: &mut E,
) -> Result<ExitStatus, CgdError> {
    let fact_id = FactId::from_str(&arguments.fact_id)
        .map_err(|message| CgdError::Usage(message.to_owned()))?;
    let evidence_id = EvidenceId::from_str(&arguments.evidence_id)
        .map_err(|message| CgdError::Usage(message.to_owned()))?;
    let query = EvidenceImageQuery {
        highlight: arguments.highlight.map(HighlightArg::as_str),
        dpr: arguments.dpr,
    };
    let destination = image_destination(&arguments.out, arguments.force)?;
    let client = CoragridClient::for_bytes(config)?;
    let request_id = match destination {
        ImageDestination::Stdout => {
            let mut image = MemorySink::default();
            let response = client
                .get_fact_evidence_image(&fact_id, &evidence_id, &query, &mut image)
                .await?;
            write_to_stdout(image.0).await?;
            response.request_id
        }
        ImageDestination::File { path, shown, stage } => {
            let mut stage = Stage::reserve(stage)?;
            let response = client
                .get_fact_evidence_image(&fact_id, &evidence_id, &query, &mut stage)
                .await?;
            if let Some(warning) = stage.publish(&path, &shown, arguments.force)? {
                writeln!(stderr, "warning: {}", escape_terminal_text(&warning))?;
            }
            let record = SavedImage {
                path: shown,
                byte_size: response.byte_size,
                sha256: response.sha256,
                media_type: response.media_type,
                fact_id: fact_id.to_string(),
                evidence_id: evidence_id.to_string(),
            };
            Renderer::new(stdout, config.output, cli.quiet)
                .on_terminal(std::io::stdout().is_terminal())
                .saved_image(&record)?;
            response.request_id
        }
    };
    write_request_diagnostic(stderr, cli.verbose, request_id.as_deref())?;
    Ok(ExitStatus::Success)
}

enum ImageDestination {
    Stdout,
    /// `path` as given, `shown` its exact text for the record, and `stage`
    /// the sibling `<PATH>.partial`.
    File {
        path: PathBuf,
        shown: String,
        stage: PathBuf,
    },
}

/// Refuses, before any request, a terminal for `--out -`, and for a file a
/// path that is not UTF-8 (the record names it as text), a path that names
/// no file, a missing parent directory and an existing path that is not
/// replaceable (see [`check_replaceable`]).
fn image_destination(out: &Path, force: bool) -> Result<ImageDestination, CgdError> {
    if out.as_os_str() == "-" {
        if std::io::stdout().is_terminal() {
            return Err(CgdError::Usage(
                "--out - writes the PNG to stdout, which is a terminal; redirect stdout or name a file"
                    .to_owned(),
            ));
        }
        return Ok(ImageDestination::Stdout);
    }
    let Some(shown) = out.to_str() else {
        return Err(CgdError::Usage(format!(
            "--out {} is not valid UTF-8; the saved file's record names its path as text, so name a UTF-8 path or pass --out -",
            out.display()
        )));
    };
    if shown.ends_with('/') || shown.ends_with(std::path::MAIN_SEPARATOR) {
        return Err(CgdError::Usage(
            "--out must name a file, or - for stdout".to_owned(),
        ));
    }
    match fs::symlink_metadata(out) {
        Ok(metadata) => check_replaceable(&metadata, shown, force)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let parent = out
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if !parent.is_dir() {
        return Err(CgdError::Usage(format!(
            "the directory of --out {shown} does not exist"
        )));
    }
    let mut stage = out.as_os_str().to_owned();
    stage.push(".partial");
    Ok(ImageDestination::File {
        path: out.to_owned(),
        shown: shown.to_owned(),
        stage: PathBuf::from(stage),
    })
}

/// An existing `--out` is replaced only with `--force`, and only when it is
/// a regular file or a symbolic link, whose own entry is replaced and whose
/// target is never followed. A directory, a named pipe, a socket or a device
/// found here is refused. The check runs before the request and, with
/// `--force`, again immediately before the rename; it does not cover a
/// change to the entry between that check and the rename.
fn check_replaceable(metadata: &fs::Metadata, shown: &str, force: bool) -> Result<(), CgdError> {
    let kind = metadata.file_type();
    if kind.is_dir() {
        return Err(CgdError::Usage(format!(
            "--out {shown} is a directory; name a file"
        )));
    }
    if !kind.is_file() && !kind.is_symlink() {
        return Err(CgdError::Usage(format!(
            "--out {shown} is not a regular file or symbolic link. This save refused the entry. To feed a stream, pass --out - and redirect stdout to its consumer"
        )));
    }
    if !force {
        return Err(CgdError::Usage(format!(
            "--out {shown} exists; pass --force to replace it"
        )));
    }
    Ok(())
}

/// Writes the verified PNG to the process's stdout, the `--out -` that
/// [`image_destination`] checked, from a thread of its own through a
/// duplicate of its handle. This task only awaits the result, so a consumer
/// that keeps the pipe open without reading stalls that thread alone: the
/// interruption listener of `run` still ends the command with exit 130, and
/// the thread ends with the process.
async fn write_to_stdout(bytes: Vec<u8>) -> Result<(), CgdError> {
    let mut handle = File::from(duplicate_stdout()?);
    let (done, written) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("cgd-stdout".to_owned())
        .spawn(move || {
            let _ = done.send(handle.write_all(&bytes));
        })
        .map_err(|error| CgdError::Internal(format!("cannot start the stdout writer: {error}")))?;
    written
        .await
        .map_err(|_| CgdError::Internal("the stdout writer ended without a result".to_owned()))??;
    Ok(())
}

#[cfg(unix)]
fn duplicate_stdout() -> std::io::Result<std::os::fd::OwnedFd> {
    use std::os::fd::AsFd as _;
    std::io::stdout().as_fd().try_clone_to_owned()
}

#[cfg(windows)]
fn duplicate_stdout() -> std::io::Result<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::AsHandle as _;
    std::io::stdout().as_handle().try_clone_to_owned()
}

/// The PNG for stdout, held until its SHA-256 has been checked.
#[derive(Default)]
struct MemorySink(Vec<u8>);

impl ByteSink for MemorySink {
    fn restart(&mut self) -> std::io::Result<()> {
        self.0.clear();
        Ok(())
    }

    fn write_chunk(&mut self, chunk: &[u8]) -> std::io::Result<()> {
        self.0.extend_from_slice(chunk);
        Ok(())
    }
}

/// `<PATH>.partial`, reserved by this invocation alone before the request.
/// It is created exclusively (an existing name, a symbolic link included, is
/// never opened, truncated or removed) with mode `0600` on Unix, written
/// only through its own handle (emptied for a retried transfer), and then
/// published or removed. The reservation coordinates cooperating `cgd`
/// saves to the same destination in a directory that stays in place while
/// they run; nothing else is assumed to create, rename or remove the name.
/// This invocation removes the name only after the check of [`names_file`]
/// passes, which on Unix compares it with this invocation's file.
struct Stage {
    path: PathBuf,
    file: File,
    /// This invocation has neither published nor released the name; on drop
    /// it is released through [`Stage::release_name`].
    owned: bool,
}

impl Stage {
    fn reserve(path: PathBuf) -> Result<Self, CgdError> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(file) => Ok(Self {
                path,
                file,
                owned: true,
            }),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                Err(CgdError::Usage(format!(
                    "{} exists: another cgd may be saving this image, or an earlier run was interrupted; it was left alone, also with --force. Once no transfer is running, remove it and retry",
                    path.display()
                )))
            }
            Err(error) => Err(CgdError::Usage(format!(
                "cannot create {}: {error}; --out must name a file in a directory you can write",
                path.display()
            ))),
        }
    }

    /// Publishes the verified bytes at `destination` after flushing them to
    /// disk, once the check of [`names_file`] passes for the stage name.
    /// Without `force`, the destination is created as a hard link to this
    /// file in one step that fails when it exists, so a file that appeared
    /// meanwhile is kept, and the stage name is then released through the
    /// same check as on failure. With `force`, the file is renamed over the
    /// existing entry, which the check immediately before the rename found
    /// to be a regular file or symbolic link; on Unix, when it replaces a
    /// regular file, its mode is first restricted to the owner read and
    /// write bits that file had. The successful link or rename completes the
    /// save: the destination is not looked up again. Returns a warning when
    /// the stage name outlived a successful publication.
    fn publish(
        mut self,
        destination: &Path,
        shown: &str,
        force: bool,
    ) -> Result<Option<String>, CgdError> {
        self.file.sync_all()?;
        if !names_file(&self.path, &self.file)? {
            self.owned = false;
            return Err(CgdError::Internal(format!(
                "{} was replaced while the image was saved; nothing was published",
                self.path.display()
            )));
        }
        let mut warning = None;
        if force {
            match fs::symlink_metadata(destination) {
                Ok(metadata) => {
                    check_replaceable(&metadata, shown, true)?;
                    grant_no_more_than(&self.file, &metadata)?;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
            fs::rename(&self.path, destination)?;
            self.owned = false;
        } else {
            match fs::hard_link(&self.path, destination) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    return Err(CgdError::Usage(format!(
                        "--out {shown} appeared while the image was fetched and was kept; pass --force to replace it"
                    )));
                }
                Err(error) => {
                    return Err(CgdError::Internal(format!(
                        "cannot save --out {shown} without risking the replacement of a file created meanwhile: this filesystem cannot create a hard link ({error}); pass --force to replace by rename, or --out - to write the PNG to stdout"
                    )));
                }
            }
            if let Err(error) = self.release_name() {
                warning = Some(format!(
                    "the image was saved, but {} could not be removed ({error}); remove it before the next save",
                    self.path.display()
                ));
            }
        }
        Ok(warning)
    }

    /// Removes the stage name when the check of [`names_file`] passes for
    /// it, and otherwise leaves it alone; either way this invocation no
    /// longer owns it.
    fn release_name(&mut self) -> std::io::Result<()> {
        self.owned = false;
        if names_file(&self.path, &self.file)? {
            fs::remove_file(&self.path)?;
        }
        Ok(())
    }
}

impl ByteSink for Stage {
    fn restart(&mut self) -> std::io::Result<()> {
        self.file.set_len(0)?;
        self.file.seek(SeekFrom::Start(0))?;
        Ok(())
    }

    fn write_chunk(&mut self, chunk: &[u8]) -> std::io::Result<()> {
        self.file.write_all(chunk)
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if self.owned {
            let _ = self.release_name();
        }
    }
}

/// Whether `path` names `file` itself: the same device and inode on Unix.
#[cfg(unix)]
fn names_file(path: &Path, file: &File) -> std::io::Result<bool> {
    use std::os::unix::fs::MetadataExt as _;
    let named = match fs::symlink_metadata(path) {
        Ok(named) => named,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let held = file.metadata()?;
    Ok(named.dev() == held.dev() && named.ino() == held.ino())
}

/// Off Unix there is no identity check: this only tells whether `path`
/// names a regular file. There, the exclusive reservation of the stage name
/// among cooperating `cgd` saves is what protects this invocation's file.
#[cfg(not(unix))]
fn names_file(path: &Path, _file: &File) -> std::io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(named) => Ok(named.is_file()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Narrows `file`'s permissions to the mode of the regular file that
/// `replaced` describes, as found by the check immediately before the
/// rename.
#[cfg(unix)]
fn grant_no_more_than(file: &File, replaced: &fs::Metadata) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    if !replaced.is_file() {
        return Ok(());
    }
    let mode = file.metadata()?.permissions().mode() & 0o7777;
    let narrowed = mode & replaced.permissions().mode();
    if narrowed != mode {
        file.set_permissions(fs::Permissions::from_mode(narrowed))?;
    }
    Ok(())
}

/// Off Unix, the saved file takes the permissions its directory gives new
/// files.
#[cfg(not(unix))]
fn grant_no_more_than(_file: &File, _replaced: &fs::Metadata) -> std::io::Result<()> {
    Ok(())
}

async fn login<W: Write, E: Write>(
    config: &EffectiveConfig,
    cli: &Cli,
    stdout: &mut W,
    stderr: &mut E,
) -> Result<ExitStatus, CgdError> {
    if !std::io::stdin().is_terminal() {
        return Err(CgdError::Usage(
            "auth login requires an interactive terminal; automation should set CORAGRID_API_KEY"
                .to_owned(),
        ));
    }
    let secret = rpassword::prompt_password("Coragrid API key: ").map_err(|error| {
        if error.kind() == std::io::ErrorKind::Interrupted {
            CgdError::Interrupted
        } else {
            CgdError::Unavailable(format!("cannot securely read the API key: {error}"))
        }
    })?;
    let credential = Credential::new(
        CredentialKind::ApiKey,
        CredentialSource::OsCredentialStore,
        secret,
        "API key",
    )?;
    let reference = CredentialReference::for_profile(&config.profile)?;
    let store = OsCredentialStore;
    login_with_credential(config, cli, stdout, stderr, &store, reference, credential).await
}

async fn login_with_credential<W: Write, E: Write>(
    config: &EffectiveConfig,
    cli: &Cli,
    stdout: &mut W,
    stderr: &mut E,
    store: &dyn CredentialStore,
    reference: CredentialReference,
    credential: Credential,
) -> Result<ExitStatus, CgdError> {
    let mut verified_config = config.clone();
    verified_config.credential = Some(credential.clone());
    verified_config.credential_ref = Some(reference.clone());
    let response = CoragridClient::new(&verified_config)?.caller().await?;

    let previous = store.get(&reference)?;
    store.put(&reference, &credential)?;
    if let Err(config_error) =
        set_profile_credential_reference(&config.config_path, &config.profile, &reference)
    {
        let rollback = match previous.as_ref() {
            Some(previous) => store.put(&reference, previous),
            None => store.delete(&reference).map(|_| ()),
        };
        return match rollback {
            Ok(()) => Err(config_error),
            Err(rollback_error) => Err(CgdError::Internal(format!(
                "cannot persist the credential reference ({config_error}); credential-store rollback also failed ({rollback_error})"
            ))),
        };
    }

    if config
        .credential
        .as_ref()
        .is_some_and(|credential| credential.source() == CredentialSource::Environment)
    {
        writeln!(
            stderr,
            "warning: an environment credential remains higher precedence than the stored profile credential"
        )?;
    }
    let mut renderer = Renderer::new(stdout, config.output, cli.quiet);
    renderer.auth_login(
        &response.value.data,
        &response.raw,
        &verified_config,
        &reference,
    )?;
    write_request_diagnostic(stderr, cli.verbose, response.request_id.as_deref())?;
    Ok(ExitStatus::Success)
}

fn logout<W: Write>(
    config: &EffectiveConfig,
    cli: &Cli,
    stdout: &mut W,
) -> Result<ExitStatus, CgdError> {
    let environment_credential_active = config
        .credential
        .as_ref()
        .is_some_and(|credential| credential.source() == CredentialSource::Environment);
    let Some(reference) = config.credential_ref.as_ref() else {
        let mut renderer = Renderer::new(stdout, config.output, cli.quiet);
        renderer.auth_logout(&config.profile, None, false, environment_credential_active)?;
        return Ok(ExitStatus::Success);
    };

    let removal =
        clear_effective_credential_reference(&config.config_path, &config.profile, reference)?;
    if !removal.removed {
        return Err(CgdError::Conflict(
            "the selected profile's credential reference changed; retry logout".to_owned(),
        ));
    }
    let deleted = if removal.still_referenced {
        false
    } else {
        let store = OsCredentialStore;
        match store.delete(reference) {
            Ok(deleted) => deleted,
            Err(error) => {
                let restore = set_profile_credential_reference(
                    &config.config_path,
                    &config.profile,
                    reference,
                );
                return match restore {
                    Ok(()) => Err(error),
                    Err(restore_error) => Err(CgdError::Internal(format!(
                        "cannot delete {reference} ({error}); restoring its configuration binding also failed ({restore_error})"
                    ))),
                };
            }
        }
    };
    let mut renderer = Renderer::new(stdout, config.output, cli.quiet);
    renderer.auth_logout(
        &config.profile,
        Some(reference),
        deleted,
        environment_credential_active,
    )?;
    Ok(ExitStatus::Success)
}

fn render_config_value<W: Write>(
    renderer: &mut Renderer<'_, W>,
    config: &EffectiveConfig,
    key: ConfigKey,
) -> Result<(), CgdError> {
    let (name, value) = match key {
        ConfigKey::Profile => ("profile", config.profile.clone()),
        ConfigKey::ApiBaseUrl => ("api_base_url", config.api_base_url.to_string()),
        ConfigKey::Workspace => (
            "workspace",
            config.workspace.clone().unwrap_or_else(|| "n/a".to_owned()),
        ),
        ConfigKey::Output => ("output", config.output.to_string()),
        ConfigKey::Timeout => ("timeout", format_timeout(config.timeout)),
        ConfigKey::NoColor => ("no_color", config.no_color.to_string()),
        ConfigKey::CredentialSource => (
            "credential_source",
            config
                .credential
                .as_ref()
                .map(|credential| credential.source_description())
                .unwrap_or_else(|| "none".to_owned()),
        ),
        ConfigKey::CredentialRef => (
            "credential_ref",
            config
                .credential_ref
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_else(|| "none".to_owned()),
        ),
        ConfigKey::ConfigPath => ("config_path", config.config_path.display().to_string()),
    };
    renderer.config_value(name, value)
}

fn resolve_request(arguments: &ResolveArgs) -> Result<ResolveCompanyRequest, CgdError> {
    let query = arguments.query.trim();
    if query.is_empty() || query.len() > 2048 {
        return Err(CgdError::Usage(
            "resolve query must contain between 1 and 2048 characters".to_owned(),
        ));
    }
    if !(1..=25).contains(&arguments.limit) {
        return Err(CgdError::Usage(
            "resolve limit must be between 1 and 25".to_owned(),
        ));
    }
    let address_country = arguments
        .address_country
        .as_deref()
        .map(normalize_address_country)
        .transpose()?;
    let jurisdiction = arguments
        .jurisdiction
        .as_deref()
        .map(normalize_jurisdiction)
        .transpose()?;
    let domain = arguments
        .domain
        .as_deref()
        .map(normalize_domain)
        .transpose()?;

    if query.starts_with("co_") {
        let company_id =
            CompanyId::from_str(query).map_err(|message| CgdError::Usage(message.to_owned()))?;
        if address_country.is_some()
            || jurisdiction.is_some()
            || domain.is_some()
            || !arguments.identifier.is_empty()
        {
            return Err(CgdError::Usage(
                "a permanent co_ ID cannot be combined with other resolve selectors".to_owned(),
            ));
        }
        return Ok(ResolveCompanyRequest {
            id: Some(company_id.to_string()),
            name: None,
            domain: None,
            address_country: None,
            jurisdiction: None,
            identifiers: Vec::new(),
            limit: arguments.limit,
        });
    }

    if arguments.identifier.len() > 1 {
        return Err(CgdError::Usage(
            "resolve accepts one strong external identifier per request".to_owned(),
        ));
    }
    if let Some(identifier) = arguments.identifier.first() {
        if address_country.is_some() || jurisdiction.is_some() || domain.is_some() {
            return Err(CgdError::Usage(
                "an external identifier cannot be combined with address country, jurisdiction or domain"
                    .to_owned(),
            ));
        }
        let selector = parse_external_identifier(identifier)?;
        if query != selector.value && query != identifier {
            return Err(CgdError::Usage(format!(
                "when --identifier is used, the positional query must be {:?} or {:?}",
                selector.value, identifier
            )));
        }
        return Ok(ResolveCompanyRequest {
            id: None,
            name: None,
            domain: None,
            address_country: None,
            jurisdiction: None,
            identifiers: vec![selector],
            limit: arguments.limit,
        });
    }

    if domain.is_none()
        && address_country.is_none()
        && jurisdiction.is_none()
        && looks_like_domain(query)
    {
        return Ok(ResolveCompanyRequest {
            id: None,
            name: None,
            domain: Some(normalize_domain(query)?),
            address_country: None,
            jurisdiction: None,
            identifiers: Vec::new(),
            limit: arguments.limit,
        });
    }

    Ok(ResolveCompanyRequest {
        id: None,
        name: Some(query.to_owned()),
        domain,
        address_country,
        jurisdiction,
        identifiers: Vec::new(),
        limit: arguments.limit,
    })
}

fn parse_external_identifier(value: &str) -> Result<ExternalIdentifierSelector, CgdError> {
    let (scheme, identifier) = value
        .split_once(':')
        .ok_or_else(|| CgdError::Usage("--identifier must use scheme:value syntax".to_owned()))?;
    if scheme.is_empty()
        || scheme.len() > 64
        || !scheme
            .chars()
            .all(|character| character.is_ascii_lowercase() || character == '_')
        || identifier.trim().is_empty()
        || identifier.len() > 256
    {
        return Err(CgdError::Usage(
            "--identifier contains an invalid scheme or value".to_owned(),
        ));
    }
    Ok(ExternalIdentifierSelector {
        scheme: scheme.to_owned(),
        value: identifier.trim().to_owned(),
    })
}

async fn search_companies(
    client: &CoragridClient,
    arguments: &crate::cli::CompanySearchArgs,
) -> Result<(CompanyPage, Value, Vec<String>), CgdError> {
    let filters = search_filters(arguments)?;
    let query = arguments
        .query
        .as_deref()
        .map(str::trim)
        .filter(|query| !query.is_empty())
        .map(str::to_owned);
    if arguments.query.is_some() && query.is_none() {
        return Err(CgdError::Usage("search query cannot be blank".to_owned()));
    }
    if query.as_ref().is_some_and(|query| query.len() > 4096) {
        return Err(CgdError::Usage(
            "search query cannot exceed 4096 characters".to_owned(),
        ));
    }
    if query.is_none()
        && filters.address_countries.is_empty()
        && filters.company_status.is_empty()
        && filters.company_types.is_empty()
        && filters.financial.is_none()
    {
        return Err(CgdError::Usage(
            "search requires a query or at least one structured filter".to_owned(),
        ));
    }
    if !(1..=200).contains(&arguments.limit) {
        return Err(CgdError::Usage(
            "search limit must be between 1 and 200".to_owned(),
        ));
    }
    if !arguments.all && arguments.max_results.is_some() {
        return Err(CgdError::Usage(
            "--max-results is valid only with --all".to_owned(),
        ));
    }
    let maximum = if arguments.all {
        let value = arguments.max_results.expect("clap requires max-results");
        if !(1..=10_000).contains(&value) {
            return Err(CgdError::Usage(
                "--max-results must be between 1 and 10000".to_owned(),
            ));
        }
        value
    } else {
        arguments.limit as usize
    };

    let mut request = SearchCompaniesRequest {
        query,
        filters,
        include: vec![CompanyInclude::Profile],
        cursor: arguments.cursor.clone(),
        limit: arguments.limit.min(maximum as u16),
        mode: arguments.mode.map(|mode| match mode {
            SearchModeArg::Hybrid => SearchMode::Hybrid,
            SearchModeArg::Semantic => SearchMode::Semantic,
            SearchModeArg::Structured => SearchMode::Structured,
        }),
    };
    let mut data = Vec::new();
    let mut raw_data = Vec::new();
    let mut request_ids = Vec::new();
    let mut seen_cursors = BTreeSet::new();
    let mut first_raw = None;
    let page_limit = maximum.saturating_add(1);
    let mut page_count = 0;

    let next_cursor = loop {
        if arguments.all && page_count >= page_limit {
            return Err(CgdError::Decode(format!(
                "API pagination exceeded the {page_limit}-page safety limit"
            )));
        }
        page_count += 1;
        let response = client.search(&request).await?;
        if let Some(request_id) = response.request_id {
            request_ids.push(request_id);
        }
        if first_raw.is_none() {
            first_raw = Some(response.raw.clone());
        }
        let page_raw = response
            .raw
            .get("data")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                CgdError::Decode("search response is missing its data array".to_owned())
            })?;
        if page_raw.len() != response.value.data.len() {
            return Err(CgdError::Decode(
                "typed and raw search result counts differ".to_owned(),
            ));
        }
        let remaining = maximum.saturating_sub(data.len());
        let take = remaining.min(response.value.data.len());
        let page_was_truncated = take < response.value.data.len();
        data.extend(response.value.data.into_iter().take(take));
        raw_data.extend(page_raw.iter().take(take).cloned());
        let response_next_cursor = response.value.next_cursor;

        if !arguments.all || data.len() >= maximum || response_next_cursor.is_none() {
            break if page_was_truncated {
                None
            } else {
                response_next_cursor
            };
        }
        let cursor = response_next_cursor.expect("checked above");
        if !seen_cursors.insert(cursor.clone()) {
            return Err(CgdError::Decode(
                "API repeated a pagination cursor; refusing an infinite loop".to_owned(),
            ));
        }
        // Search cursors are bound to the initial request limit.
        request.cursor = Some(cursor);
    };

    let page = CompanyPage {
        data,
        next_cursor: next_cursor.clone(),
    };
    let raw = if arguments.all {
        json!({
            "data": raw_data,
            "next_cursor": next_cursor,
        })
    } else {
        first_raw.expect("at least one search request is always executed")
    };
    Ok((page, raw, request_ids))
}

fn search_filters(arguments: &crate::cli::CompanySearchArgs) -> Result<CompanyFilters, CgdError> {
    let address_countries = arguments
        .address_country
        .iter()
        .map(|country| normalize_address_country(country))
        .collect::<Result<Vec<_>, _>>()?;
    let jurisdiction = arguments
        .jurisdiction
        .as_deref()
        .map(normalize_jurisdiction)
        .transpose()?;
    if jurisdiction.is_some() && !matches!(arguments.mode, Some(SearchModeArg::Structured)) {
        return Err(CgdError::Usage(
            "jurisdiction requires --mode structured".to_owned(),
        ));
    }
    let financial_requested = arguments.financial_field.is_some()
        || arguments.financial_period.is_some()
        || arguments.financial_currency.is_some()
        || arguments.financial_gte.is_some()
        || arguments.financial_lte.is_some();
    let financial = if financial_requested {
        let field = arguments.financial_field.ok_or_else(|| {
            CgdError::Usage("--financial-field is required for a financial filter".to_owned())
        })?;
        let period = arguments.financial_period.as_deref().ok_or_else(|| {
            CgdError::Usage("--financial-period is required for a financial filter".to_owned())
        })?;
        let currency = arguments.financial_currency.as_deref().ok_or_else(|| {
            CgdError::Usage("--financial-currency is required for a financial filter".to_owned())
        })?;
        if arguments.financial_gte.is_none() && arguments.financial_lte.is_none() {
            return Err(CgdError::Usage(
                "a financial filter requires --financial-gte or --financial-lte".to_owned(),
            ));
        }
        if let (Some(gte), Some(lte)) = (arguments.financial_gte, arguments.financial_lte)
            && gte > lte
        {
            return Err(CgdError::Usage(
                "--financial-gte cannot exceed --financial-lte".to_owned(),
            ));
        }
        Some(FinancialRange {
            field: match field {
                FinancialFieldArg::Revenue => FinancialField::Revenue,
            },
            gte: arguments.financial_gte,
            lte: arguments.financial_lte,
            currency: normalize_currency(currency)?,
            fiscal_year: parse_fiscal_year(period)?,
            reporting_scope: match arguments.financial_scope {
                ReportingScopeArg::Company => ReportingScope::Company,
                ReportingScopeArg::Group => ReportingScope::Group,
            },
        })
    } else {
        None
    };
    Ok(CompanyFilters {
        address_countries,
        jurisdiction,
        company_status: normalize_status_values(&arguments.status)?,
        company_types: normalize_filter_values(&arguments.company_type, "type")?,
        financial,
    })
}

fn normalize_address_country(value: &str) -> Result<String, CgdError> {
    let value = value.trim().to_ascii_uppercase();
    if value.len() != 2
        || !value
            .chars()
            .all(|character| character.is_ascii_alphabetic())
    {
        return Err(CgdError::Usage(format!(
            "address country {value:?} must be a two-letter ISO code"
        )));
    }
    Ok(value)
}

fn normalize_jurisdiction(value: &str) -> Result<String, CgdError> {
    let value = value.trim().to_ascii_uppercase();
    let mut parts = value.split('-');
    let country = parts.next().unwrap_or_default();
    let subdivision = parts.next();
    if parts.next().is_some()
        || country.len() != 2
        || !country
            .chars()
            .all(|character| character.is_ascii_alphabetic())
        || subdivision.is_some_and(|code| {
            !(1..=3).contains(&code.len())
                || !code
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric())
        })
    {
        return Err(CgdError::Usage(
            "jurisdiction must be an ISO 3166-1 alpha-2 code with an optional ISO 3166-2 subdivision, such as FI or CA-QC"
                .to_owned(),
        ));
    }
    Ok(value)
}

fn normalize_currency(value: &str) -> Result<String, CgdError> {
    let value = value.trim().to_ascii_uppercase();
    if value.len() != 3
        || !value
            .chars()
            .all(|character| character.is_ascii_alphabetic())
    {
        return Err(CgdError::Usage(
            "financial currency must be a three-letter ISO 4217 code".to_owned(),
        ));
    }
    Ok(value)
}

fn normalize_domain(value: &str) -> Result<String, CgdError> {
    let domain = value.trim().trim_end_matches('.').to_ascii_lowercase();
    if domain.is_empty()
        || domain.len() > 253
        || !domain.contains('.')
        || domain.chars().any(char::is_whitespace)
        || domain.contains('/')
        || domain.contains(':')
    {
        return Err(CgdError::Usage(
            "domain must be a hostname such as example.com".to_owned(),
        ));
    }
    Ok(domain)
}

fn looks_like_domain(value: &str) -> bool {
    value.contains('.') && !value.chars().any(char::is_whitespace)
}

fn normalize_filter_values(values: &[String], label: &str) -> Result<Vec<String>, CgdError> {
    let mut normalized = BTreeSet::new();
    for value in values {
        let value = value.trim();
        if value.is_empty() || value.len() > 128 {
            return Err(CgdError::Usage(format!(
                "{label} filters must contain 1-128 characters"
            )));
        }
        normalized.insert(value.to_owned());
    }
    Ok(normalized.into_iter().collect())
}

/// `--status` values: Coragrid's status categories, trimmed and
/// ASCII-lowercased, in sorted order; anything else is a usage error before
/// any request.
fn normalize_status_values(values: &[String]) -> Result<Vec<String>, CgdError> {
    let mut normalized = BTreeSet::new();
    for value in values {
        let value = value.trim().to_ascii_lowercase();
        if !matches!(value.as_str(), "active" | "inactive" | "unknown") {
            return Err(CgdError::Usage(
                "--status must be active, inactive or unknown".to_owned(),
            ));
        }
        normalized.insert(value);
    }
    Ok(normalized.into_iter().collect())
}

fn parse_fiscal_year(value: &str) -> Result<i32, CgdError> {
    let year = value
        .strip_prefix("FY")
        .ok_or_else(|| {
            CgdError::Usage("financial period must use FYYYYY, such as FY2025".to_owned())
        })?
        .parse::<i32>()
        .map_err(|_| CgdError::Usage("financial period contains an invalid year".to_owned()))?;
    if !(1800..=3000).contains(&year) {
        return Err(CgdError::Usage(
            "financial fiscal year must be between 1800 and 3000".to_owned(),
        ));
    }
    Ok(year)
}

/// The statement list's query, refused before any request when the
/// fiscal-year bounds are reversed. `--kind` is sent as given: the API
/// decides which kinds it serves and refuses another with a 400.
fn financial_statement_query(
    arguments: &FinancialListArgs,
) -> Result<FinancialStatementQuery, CgdError> {
    if let (Some(from), Some(to)) = (arguments.fiscal_year_from, arguments.fiscal_year_to)
        && from > to
    {
        return Err(CgdError::Usage(
            "--fiscal-year-from cannot exceed --fiscal-year-to".to_owned(),
        ));
    }
    Ok(FinancialStatementQuery {
        kind: arguments.kind.clone(),
        reporting_scope: arguments.reporting_scope.map(|scope| match scope {
            ReportingScopeArg::Company => ReportingScope::Company,
            ReportingScopeArg::Group => ReportingScope::Group,
        }),
        fiscal_year_from: arguments.fiscal_year_from,
        fiscal_year_to: arguments.fiscal_year_to,
        limit: arguments.limit,
    })
}

/// The ownership, relationship and statement lists serve one page, so rows
/// left beyond it are named on stderr, in every output format. `has_more`
/// says only that more rows exist than were returned, whatever the page's
/// length, so the notice claims no count.
fn write_more_notice<E: Write>(
    stderr: &mut E,
    has_more: bool,
    rows: &str,
    limit: u16,
) -> Result<(), CgdError> {
    if !has_more {
        return Ok(());
    }
    if limit < MAX_LIST_LIMIT {
        writeln!(
            stderr,
            "notice: more {rows} exist than were returned with --limit {limit}; a higher --limit (at most {MAX_LIST_LIMIT}) may return more"
        )?;
    } else {
        writeln!(
            stderr,
            "notice: more {rows} exist than were returned; --limit {MAX_LIST_LIMIT} is the maximum and no further page is served"
        )?;
    }
    Ok(())
}

fn write_request_diagnostic<E: Write>(
    stderr: &mut E,
    verbosity: u8,
    request_id: Option<&str>,
) -> Result<(), CgdError> {
    if verbosity > 0
        && let Some(request_id) = request_id
    {
        writeln!(stderr, "request: {}", escape_terminal_text(request_id))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use axum::http::{HeaderMap, StatusCode};
    use axum::response::{IntoResponse, Response};
    use axum::routing::get;
    use axum::{Json, Router};
    use clap::Parser;
    use serde_json::json;
    use url::Url;

    use super::*;

    #[derive(Default)]
    struct MemoryCredentialStore {
        credential: RefCell<Option<Credential>>,
    }

    impl CredentialStore for MemoryCredentialStore {
        fn get(&self, _reference: &CredentialReference) -> Result<Option<Credential>, CgdError> {
            Ok(self.credential.borrow().clone())
        }

        fn put(
            &self,
            _reference: &CredentialReference,
            credential: &Credential,
        ) -> Result<(), CgdError> {
            self.credential.replace(Some(credential.clone()));
            Ok(())
        }

        fn delete(&self, _reference: &CredentialReference) -> Result<bool, CgdError> {
            Ok(self.credential.take().is_some())
        }
    }

    #[test]
    fn public_id_resolution_is_never_mixed_with_mutable_selectors() {
        let request = resolve_request(&ResolveArgs {
            query: "co_014d2pf2dbsqqg28t5cy4tqkff".to_owned(),
            address_country: None,
            jurisdiction: None,
            removed_country: None,
            domain: None,
            identifier: Vec::new(),
            limit: 5,
            require_unique: false,
        })
        .unwrap();
        assert_eq!(request.id.as_deref(), Some("co_014d2pf2dbsqqg28t5cy4tqkff"));
        assert!(request.name.is_none());
    }

    #[test]
    fn financial_filter_requires_a_complete_typed_shape() {
        let arguments = crate::cli::CompanySearchArgs {
            query: None,
            mode: None,
            address_country: vec!["fi".to_owned()],
            jurisdiction: None,
            removed_country: None,
            status: Vec::new(),
            company_type: Vec::new(),
            limit: 25,
            cursor: None,
            all: false,
            max_results: None,
            financial_field: Some(FinancialFieldArg::Revenue),
            financial_period: Some("FY2025".to_owned()),
            financial_currency: Some("eur".to_owned()),
            financial_gte: Some(10_000_000),
            financial_lte: Some(100_000_000),
            financial_scope: ReportingScopeArg::Company,
        };
        let filters = search_filters(&arguments).unwrap();
        let financial = filters.financial.unwrap();
        assert_eq!(financial.currency, "EUR");
        assert_eq!(financial.fiscal_year, 2025);
    }

    #[tokio::test]
    async fn login_verifies_before_persisting_the_api_key() {
        async fn caller(headers: HeaderMap) -> Response {
            let mut response_headers = HeaderMap::new();
            response_headers.insert(
                "x-request-id",
                "req_014d2pf2dbsqqg28t5cy4tqkff".parse().unwrap(),
            );
            if headers
                .get("authorization")
                .and_then(|value| value.to_str().ok())
                != Some("Bearer valid-key")
            {
                return (
                    StatusCode::UNAUTHORIZED,
                    response_headers,
                    Json(json!({
                        "type": "https://coragrid.com/problems/invalid-credential",
                        "title": "Invalid credential",
                        "status": 401,
                        "detail": "The bearer credential is invalid.",
                        "instance": "/v1/me",
                        "request_id": "req_014d2pf2dbsqqg28t5cy4tqkff",
                        "code": "invalid_credential",
                        "retryable": false
                    })),
                )
                    .into_response();
            }
            (
                StatusCode::OK,
                response_headers,
                Json(json!({
                    "data": {
                        "object": "principal",
                        "credential_id": "key_014d2pf2dbsqqg28t5cy4tqkff",
                        "organization_id": "org_014d2pf2dbsqqg28t5cy4tqkff",
                        "principal_type": "service",
                        "scopes": ["companies:read"],
                        "limits": {"max_search_results": 100}
                    }
                })),
            )
                .into_response()
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, Router::new().route("/v1/me", get(caller)))
                .await
                .unwrap();
        });
        let directory = std::env::temp_dir().join(format!(
            "cgd-login-test-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        let config = EffectiveConfig {
            profile: "team".to_owned(),
            api_base_url: Url::parse(&format!("http://{address}/")).unwrap(),
            output: crate::config::OutputFormat::Json,
            timeout: std::time::Duration::from_secs(5),
            no_color: true,
            workspace: None,
            credential_ref: None,
            credential: None,
            config_path: directory.join("config.toml"),
            warnings: Vec::new(),
        };
        let cli = Cli::try_parse_from(["cgd", "--output", "json", "auth", "login"]).unwrap();
        let reference = CredentialReference::for_profile("team").unwrap();
        let store = MemoryCredentialStore::default();
        let invalid = Credential::new(
            CredentialKind::ApiKey,
            CredentialSource::OsCredentialStore,
            "invalid-key".to_owned(),
            "test API key",
        )
        .unwrap();
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let error = login_with_credential(
            &config,
            &cli,
            &mut stdout,
            &mut stderr,
            &store,
            reference.clone(),
            invalid,
        )
        .await
        .unwrap_err();
        assert_eq!(error.exit_status(), ExitStatus::Authentication);
        assert!(store.credential.borrow().is_none());
        assert!(!config.config_path.exists());

        let valid = Credential::new(
            CredentialKind::ApiKey,
            CredentialSource::OsCredentialStore,
            "valid-key".to_owned(),
            "test API key",
        )
        .unwrap();
        login_with_credential(
            &config,
            &cli,
            &mut stdout,
            &mut stderr,
            &store,
            reference,
            valid,
        )
        .await
        .unwrap();
        assert_eq!(
            store.credential.borrow().as_ref().unwrap().bearer(),
            "valid-key"
        );
        let written = std::fs::read_to_string(&config.config_path).unwrap();
        assert!(written.contains("credential_ref = \"os-keyring:cgd/team\""));
        assert!(!written.contains("valid-key"));
        let output: Value = serde_json::from_slice(&stdout).unwrap();
        assert_eq!(output["status"], "authenticated");

        server.abort();
        let _ = std::fs::remove_dir_all(directory);
    }

    static STAGE_SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    /// A fresh empty directory for one publication test, created by this
    /// call: a name that already exists, as one an earlier process with the
    /// same PID left, is skipped for the next, so a test's cleanup removes
    /// only what it created.
    fn stage_directory(name: &str) -> PathBuf {
        loop {
            let sequence = STAGE_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let directory = stage_directory_name(name, sequence);
            match fs::create_dir(&directory) {
                Ok(()) => return directory,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("cannot create {}: {error}", directory.display()),
            }
        }
    }

    fn stage_directory_name(name: &str, sequence: u64) -> PathBuf {
        std::env::temp_dir().join(format!(
            "cgd-stage-{name}-{}-{sequence}",
            std::process::id()
        ))
    }

    /// `stage_directory` never returns a directory it did not create: one
    /// already at its next names keeps its file.
    #[test]
    fn stage_directory_never_adopts_an_existing_directory() {
        let next = STAGE_SEQUENCE.load(std::sync::atomic::Ordering::Relaxed);
        let planted = (next..next + 64)
            .map(|sequence| stage_directory_name("adopt", sequence))
            .filter(|directory| fs::create_dir(directory).is_ok())
            .inspect(|directory| fs::write(directory.join("image.png"), b"kept").unwrap())
            .collect::<Vec<_>>();
        let reserved = stage_directory("adopt");
        let adopted = names(&reserved);
        let _ = fs::remove_dir(&reserved);
        for directory in &planted {
            let kept = fs::read(directory.join("image.png"));
            let _ = fs::remove_dir_all(directory);
            assert_eq!(kept.unwrap(), b"kept");
        }
        assert!(adopted.is_empty(), "{reserved:?} holds {adopted:?}");
    }

    fn filled_stage(stage: &Path, bytes: &[u8]) -> Stage {
        let mut stage = Stage::reserve(stage.to_owned()).unwrap();
        stage.restart().unwrap();
        stage.write_chunk(bytes).unwrap();
        stage
    }

    fn names(directory: &Path) -> Vec<String> {
        let mut names = fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        names.sort();
        names
    }

    /// The racing step of a save without `--force`: a destination that
    /// appears after every earlier check, just before publication, is kept
    /// and the stage removed; with `--force` it is replaced.
    #[test]
    fn publication_keeps_a_destination_created_late() {
        let directory = stage_directory("late");
        let destination = directory.join("image.png");
        let stage_path = directory.join("image.png.partial");

        let stage = filled_stage(&stage_path, b"verified");
        fs::write(&destination, b"created meanwhile").unwrap();
        let error = stage.publish(&destination, "image.png", false).unwrap_err();
        assert!(
            matches!(&error, CgdError::Usage(message) if message.contains("appeared while the image was fetched and was kept")),
            "{error:?}"
        );
        assert_eq!(fs::read(&destination).unwrap(), b"created meanwhile");
        assert_eq!(names(&directory), ["image.png"]);

        #[cfg(unix)]
        {
            fs::remove_file(&destination).unwrap();
            std::os::unix::fs::symlink(directory.join("missing"), &destination).unwrap();
            let stage = filled_stage(&stage_path, b"verified");
            let error = stage.publish(&destination, "image.png", false).unwrap_err();
            assert!(matches!(error, CgdError::Usage(_)), "{error:?}");
            assert!(fs::symlink_metadata(&destination)
                .unwrap()
                .file_type()
                .is_symlink());
            assert_eq!(names(&directory), ["image.png"]);
            fs::remove_file(&destination).unwrap();
            fs::write(&destination, b"created meanwhile").unwrap();
        }

        let stage = filled_stage(&stage_path, b"verified");
        assert_eq!(
            stage.publish(&destination, "image.png", true).unwrap(),
            None
        );
        assert_eq!(fs::read(&destination).unwrap(), b"verified");
        assert_eq!(names(&directory), ["image.png"]);

        fs::remove_file(&destination).unwrap();
        let stage = filled_stage(&stage_path, b"verified");
        assert_eq!(
            stage.publish(&destination, "image.png", false).unwrap(),
            None
        );
        assert_eq!(fs::read(&destination).unwrap(), b"verified");
        assert_eq!(names(&directory), ["image.png"]);
        let _ = fs::remove_dir_all(directory);
    }

    /// Reservation leaves an existing stage entry alone. Dropping a failed
    /// save removes its reserved name. The Unix case also checks that a
    /// different inode already present at the ownership check is left alone.
    #[test]
    fn a_stage_is_reserved_and_released_by_its_own_invocation() {
        let directory = stage_directory("reserve");
        let stage_path = directory.join("image.png.partial");
        fs::write(&stage_path, b"another transfer").unwrap();
        let error = Stage::reserve(stage_path.clone()).err().unwrap();
        assert!(matches!(error, CgdError::Usage(_)), "{error:?}");
        assert_eq!(fs::read(&stage_path).unwrap(), b"another transfer");
        fs::remove_file(&stage_path).unwrap();

        #[cfg(unix)]
        {
            let target = directory.join("target");
            std::os::unix::fs::symlink(&target, &stage_path).unwrap();
            assert!(Stage::reserve(stage_path.clone()).is_err());
            assert!(!target.exists());
            fs::remove_file(&stage_path).unwrap();
        }

        drop(filled_stage(&stage_path, b"failed"));
        assert!(names(&directory).is_empty());

        #[cfg(unix)]
        {
            let stage = filled_stage(&stage_path, b"ours");
            fs::remove_file(&stage_path).unwrap();
            fs::write(&stage_path, b"another transfer").unwrap();
            drop(stage);
            assert_eq!(fs::read(&stage_path).unwrap(), b"another transfer");
        }
        let _ = fs::remove_dir_all(directory);
    }
}
