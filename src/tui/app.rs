use std::cell::Cell;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
use unicode_segmentation::UnicodeSegmentation;

use crate::client::{
    AbsentFinancialLineItem, ApiResponse, BeneficialOwnerResource, CallerResource,
    CompanyBeneficialOwnerPage, CompanyFilters, CompanyId, CompanyInclude, CompanyOfficerPage,
    CompanyOwnershipInterestPage, CompanyResource, CompanyStatus, DocumentId, DocumentResource,
    Envelope, FactAssertion, FactId, FactResource, FinancialEvidenceReference, FinancialLineItem,
    FinancialStatementId, FinancialStatementListPage, FinancialStatementResource,
    FinancialStatementSummary, OwnershipInterest, OwnershipListItem, OwnershipStatement,
    ResolveCompanyRequest, SearchCompaniesRequest,
};
use crate::tui::effect::{Effect, EffectResult, UiFailure};

pub const DOCUMENT_FIELD_COUNT: usize = 16;
/// The public maximum of a holder or beneficial-owner list, which the TUI
/// requests.
pub const OWNERSHIP_LIST_LIMIT: u16 = 200;
/// The public maximum of a statement list, which the TUI requests.
pub const FINANCIALS_LIST_LIMIT: u16 = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Search,
    Detail,
    Officers,
    Identifiers,
    Ownership,
    /// The company's statement list.
    Financials,
    /// One statement and its lines.
    Statement,
    /// One line of the statement and the facts it names.
    Line,
    /// A fact the line names, and its evidence as text.
    Evidence,
    Document,
    Auth,
}

impl Route {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Search => "search",
            Self::Detail => "company",
            Self::Officers => "officers",
            Self::Identifiers => "identifiers",
            Self::Ownership => "ownership",
            Self::Financials => "financials",
            Self::Statement => "statement",
            Self::Line => "line",
            Self::Evidence => "evidence",
            Self::Document => "document",
            Self::Auth => "auth",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overlay {
    Help,
    /// Text of the financials view shown on its own, wrapped and scrolled:
    /// the whole of a failed load (F2), the selected statement (Tab on the
    /// list) or the selected absent key (Enter on the statement).
    Details(Details),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Details {
    Failure,
    Statement,
    AbsentKey,
}

/// What a pending financial read is for, which decides what its failure
/// does: a failed open keeps the screen it was asked from; a refresh
/// refused with 401, 403 or 404 drops every financial screen, and any other
/// failed refresh keeps the screen, labelled as the previous response. A
/// refusal counts by its HTTP status, also when its problem body cannot
/// say so ([`UiFailure`]).
#[derive(Debug, Clone, PartialEq, Eq)]
enum FinancialRead {
    Open,
    Refresh,
    /// `r` on a line: its statement read again, the line kept by its key
    /// and the fact by its ID where both are still served.
    RefreshLine {
        key: String,
        fact_id: Option<FactId>,
    },
}

impl FinancialRead {
    const fn is_refresh(&self) -> bool {
        !matches!(self, Self::Open)
    }
}

/// What a started read is for, so that a refusal reported before the read
/// ends withdraws what the read's final refusal would.
#[derive(Debug, Clone)]
enum ReadKind {
    Search,
    Resolve,
    Company(CompanyId),
    Officers,
    Ownership,
    Document,
    Financials(CompanyId),
    Statement(FinancialStatementId),
    FinancialFact(FactId),
    Caller,
}

impl ReadKind {
    fn of(effect: &Effect) -> Self {
        match effect {
            Effect::Search { .. } => Self::Search,
            Effect::Resolve { .. } => Self::Resolve,
            Effect::Company { company_id, .. } => Self::Company(company_id.clone()),
            Effect::Officers { .. } => Self::Officers,
            Effect::Ownership { .. } => Self::Ownership,
            Effect::Document { .. } => Self::Document,
            Effect::Financials { company_id, .. } => Self::Financials(company_id.clone()),
            Effect::Statement { financial_id, .. } => Self::Statement(financial_id.clone()),
            Effect::FinancialFact { fact_id, .. } => Self::FinancialFact(fact_id.clone()),
            Effect::Caller { .. } => Self::Caller,
        }
    }
}

/// What a refusal withdrew above the resource its read is for: a served
/// retry of that read does not serve it again, so Back reads it again.
#[derive(Debug, Clone)]
enum Parent {
    /// The company's statement list, above a statement.
    List(CompanyId),
    /// The statement, above a fact, and the read that opens it at the line.
    Statement {
        id: FinancialStatementId,
        read: FinancialRead,
        company_id: Option<CompanyId>,
    },
}

/// A read the view started: what a refusal its response reports withdraws,
/// and what that refusal leaves to read again.
#[derive(Debug, Clone)]
struct StartedRead {
    generation: u64,
    kind: ReadKind,
    label: &'static str,
    financial: Option<FinancialRead>,
    /// The refusal statuses already applied for this read.
    refused: Vec<u16>,
    parent: Option<Parent>,
}

/// The started reads kept, each the generation of one start. No rule rests
/// on this number: the view's loop applies what a read reported before it
/// acts on a key or a signal, and a read it cancels or replaces reports
/// nothing more (`tui::Effects`), so a refusal arrives for the live read.
const STARTED_READS_KEPT: usize = 8;

/// The financial read a failure answered, which a failed refresh labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FinancialLevel {
    List,
    Statement,
    Fact,
}

/// The last failed financial load, which F2 shows in full.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadFailure {
    /// As served; escaped where it is shown.
    pub message: String,
    pub request_id: Option<String>,
    /// The refusal of a refresh closed the financials view and dropped what
    /// it had shown.
    pub dropped: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryMode {
    Search,
    Resolve,
    Document,
}

impl QueryMode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Search => "search",
            Self::Resolve => "resolve",
            Self::Document => "document",
        }
    }

    pub const fn placeholder(self) -> &'static str {
        match self {
            Self::Search => "describe a company or private-market thesis",
            Self::Resolve => "enter a company name, domain, or co_ ID",
            Self::Document => "enter a permanent doc_ ID",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Query,
    Results,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallerState {
    Loading,
    Ready(CallerResource),
    Failed(String),
}

/// One list of the ownership view: served, or refused with 403, which does
/// not say which scope, if any, the credential lacks.
#[derive(Debug, Clone)]
pub enum OwnershipList<T> {
    Served(T),
    Locked,
}

impl<T> OwnershipList<T> {
    pub const fn served(&self) -> Option<&T> {
        match self {
            Self::Served(page) => Some(page),
            Self::Locked => None,
        }
    }
}

/// The company's beneficial owners and holders, as one view.
#[derive(Debug, Clone)]
pub struct OwnershipView {
    /// The company the view was opened for; `r` reads it again.
    pub company_id: CompanyId,
    pub owners: OwnershipList<CompanyBeneficialOwnerPage>,
    pub holders: OwnershipList<CompanyOwnershipInterestPage>,
}

/// A row of the ownership view.
#[derive(Debug, Clone, Copy)]
pub enum OwnershipRow<'a> {
    Owner(&'a BeneficialOwnerResource),
    Interest(&'a OwnershipInterest),
    Statement(&'a OwnershipStatement),
}

impl OwnershipView {
    /// The rows in the view's order: the beneficial owners, the interests,
    /// then the holder statements, each group in the API's order.
    pub fn rows(&self) -> Vec<OwnershipRow<'_>> {
        let owners = self
            .owners
            .served()
            .map_or(&[][..], |page| page.data.as_slice());
        let holders = self
            .holders
            .served()
            .map_or(&[][..], |page| page.data.as_slice());
        let interests = holders.iter().filter_map(|item| match item {
            OwnershipListItem::OwnershipInterest(interest) => {
                Some(OwnershipRow::Interest(interest))
            }
            OwnershipListItem::OwnershipStatement(_) => None,
        });
        let statements = holders.iter().filter_map(|item| match item {
            OwnershipListItem::OwnershipStatement(statement) => {
                Some(OwnershipRow::Statement(statement))
            }
            OwnershipListItem::OwnershipInterest(_) => None,
        });
        owners
            .iter()
            .map(OwnershipRow::Owner)
            .chain(interests)
            .chain(statements)
            .collect()
    }

    fn row_count(&self) -> usize {
        self.owners.served().map_or(0, |page| page.data.len())
            + self.holders.served().map_or(0, |page| page.data.len())
    }

    /// The status line after a load. Both lists count rows: one person can
    /// be a declared and a computed owner, and one holder can hold several
    /// interests.
    fn summary(&self) -> String {
        match (&self.owners, &self.holders) {
            (OwnershipList::Locked, OwnershipList::Locked) => {
                "both ownership requests returned 403".to_owned()
            }
            (owners, holders) => {
                let owners = owners.served().map_or_else(
                    || "beneficial owners locked".to_owned(),
                    |page| row_count(page.data.len(), "beneficial-owner"),
                );
                let holders = holders.served().map_or_else(
                    || "holders locked".to_owned(),
                    |page| row_count(page.data.len(), "holder"),
                );
                format!("{owners} · {holders}")
            }
        }
    }
}

/// A financial read as the view shows it: the answer, or the detail of the
/// 451 (`source_rights_restricted`) that withholds it, which the view shows
/// as its own message. A fact opened from a line can also be `Refused` with
/// 403 or 404, whose generic message the view shows the same way.
#[derive(Debug, Clone)]
pub enum FinancialAnswer<T> {
    Served(T),
    Restricted(String),
    Refused { status: u16, message: String },
}

impl<T> FinancialAnswer<T> {
    pub const fn served(&self) -> Option<&T> {
        match self {
            Self::Served(value) => Some(value),
            Self::Restricted(_) | Self::Refused { .. } => None,
        }
    }

    /// What the view shows for an answer that is not served: the
    /// refusal's label and message.
    pub fn refusal(&self) -> Option<(String, &str)> {
        match self {
            Self::Served(_) => None,
            Self::Restricted(message) => Some(("Withheld (451)".to_owned(), message)),
            Self::Refused { status, message } => Some((format!("Refused ({status})"), message)),
        }
    }

    fn from_response<R>(
        response: Result<ApiResponse<R>, UiFailure>,
        value: impl FnOnce(R) -> T,
    ) -> Result<Self, UiFailure> {
        match response {
            Ok(response) => Ok(Self::Served(value(response.value))),
            Err(error) if error.rights_restricted => Ok(Self::Restricted(error.message)),
            Err(error) => Err(error),
        }
    }
}

/// The company's statement list, opened from the company view with `f`.
#[derive(Debug, Clone)]
pub struct FinancialsView {
    /// The company the view was opened for; `r` reads it again.
    pub company_id: CompanyId,
    pub list: FinancialAnswer<FinancialStatementListPage>,
    /// The request that served it, shown again on return to the list.
    pub request_id: Option<String>,
    /// A refresh failed and the list shown is the previous response.
    pub stale: bool,
}

impl FinancialsView {
    fn row_count(&self) -> usize {
        self.list.served().map_or(0, |page| page.data.len())
    }

    /// The list item at `index`, when the list is served.
    pub fn item(&self, index: usize) -> Option<&FinancialStatementSummary> {
        self.list.served().and_then(|page| page.data.get(index))
    }

    /// The status line after a load.
    fn summary(&self) -> String {
        let Some(page) = self.list.served() else {
            return "statements withheld: source_rights_restricted".to_owned();
        };
        let mut summary = statement_count(page.data.len(), page.has_more);
        if let Some(withheld) = page.withheld_statements {
            summary.push_str(&format!(" · {withheld} withheld"));
        }
        summary
    }
}

/// `1 statement`, `4 statements`, or `more than 200 statements` when the
/// list was cut.
pub fn statement_count(count: usize, has_more: bool) -> String {
    let noun = if count == 1 {
        "statement"
    } else {
        "statements"
    };
    if has_more {
        format!("more than {count} {noun}")
    } else {
        format!("{count} {noun}")
    }
}

/// One statement, opened from the list with Enter.
#[derive(Debug, Clone)]
pub struct StatementView {
    /// The statement the view was opened for; `r` reads it again.
    pub financial_id: FinancialStatementId,
    pub statement: FinancialAnswer<FinancialStatementResource>,
    /// The request that served it, shown again on return to the statement
    /// and on its lines.
    pub request_id: Option<String>,
    /// A refresh failed and the statement shown is the previous response.
    pub stale: bool,
}

impl StatementView {
    fn line_count(&self) -> usize {
        self.statement
            .served()
            .map_or(0, |statement| statement.line_items.len())
    }

    /// The rows the selection moves through: the lines, then the absent
    /// keys.
    pub fn row_count(&self) -> usize {
        self.statement.served().map_or(0, |statement| {
            statement.line_items.len() + statement.absent_line_items.len()
        })
    }

    fn summary(&self) -> String {
        let Some(statement) = self.statement.served() else {
            return "statement withheld: source_rights_restricted".to_owned();
        };
        let lines = statement.line_items.len();
        let absent = statement.absent_line_items.len();
        format!(
            "{lines} {} · {absent} absent {}",
            if lines == 1 { "line" } else { "lines" },
            if absent == 1 { "key" } else { "keys" }
        )
    }
}

/// A fact a line names: its column (`own period`, `comparative` or
/// `conflicting`), its ID and the compact evidence reference the line
/// carries for it.
#[derive(Debug, Clone, Copy)]
pub struct LineFact<'a> {
    pub column: &'static str,
    pub fact_id: &'a FactId,
    pub evidence: Option<&'a FinancialEvidenceReference>,
}

/// The facts of a line in the view's order: the own-period value, the
/// comparison column's value, then each conflicting fact.
pub fn line_facts(line: &FinancialLineItem) -> Vec<LineFact<'_>> {
    let own = line.fact_id.as_ref().map(|fact_id| LineFact {
        column: "own period",
        fact_id,
        evidence: line.evidence.as_ref(),
    });
    let comparative = line.comparative.as_ref().map(|comparative| LineFact {
        column: "comparative",
        fact_id: &comparative.fact_id,
        evidence: Some(&comparative.evidence),
    });
    let conflicting = line.conflicting_fact_ids.iter().map(|fact_id| LineFact {
        column: "conflicting",
        fact_id,
        evidence: None,
    });
    own.into_iter()
        .chain(comparative)
        .chain(conflicting)
        .collect()
}

/// A fact a line names, opened from the line with Enter: its trace and
/// every evidence entry as text.
#[derive(Debug, Clone)]
pub struct FactEvidenceView {
    pub fact_id: FactId,
    /// The column of the line the fact was opened from.
    pub column: &'static str,
    pub fact: FinancialAnswer<FactResource>,
    /// A refresh failed and the fact shown is the previous response.
    pub stale: bool,
}

impl FactEvidenceView {
    fn summary(&self) -> String {
        match self.fact.served().map(|fact| fact.assertion.as_ref()) {
            Some(Some(FactAssertion::Financial(trace))) => {
                let entries = trace.evidence.len();
                format!(
                    "{entries} evidence {}",
                    if entries == 1 { "entry" } else { "entries" }
                )
            }
            Some(_) => "no financial assertion is served for this fact".to_owned(),
            None => match &self.fact {
                FinancialAnswer::Refused { status, .. } => format!("fact refused: {status}"),
                _ => "fact withheld: source_rights_restricted".to_owned(),
            },
        }
    }
}

/// The status line of a line: its state and how many facts it names.
pub fn line_summary(line: &FinancialLineItem) -> String {
    let facts = line_facts(line).len();
    format!(
        "{} line · {facts} {}",
        line.state,
        if facts == 1 { "fact" } else { "facts" }
    )
}

/// `count` rows of a kind, singular for one: `1 holder row`, `2 holder rows`.
pub fn row_count(count: usize, kind: &str) -> String {
    let rows = if count == 1 { "row" } else { "rows" };
    format!("{count} {kind} {rows}")
}

#[derive(Debug, Clone)]
pub struct CompanyListItem {
    pub id: CompanyId,
    pub name: Option<String>,
    pub country: Option<String>,
    pub status: Option<String>,
    /// The `company_status` object's category to show, which colours the
    /// status; absent for the string and for resolution candidates.
    pub category: Option<String>,
    pub relevance: Option<f32>,
    pub match_reasons: Vec<String>,
}

#[derive(Debug)]
pub struct App {
    pub route: Route,
    pub overlay: Option<Overlay>,
    pub query_mode: QueryMode,
    pub focus: Focus,
    pub query: String,
    pub query_cursor: usize,
    pub results: Vec<CompanyListItem>,
    pub selection: usize,
    pub detail: Option<CompanyResource>,
    pub officers: Option<CompanyOfficerPage>,
    pub officer_selection: usize,
    pub identifier_selection: usize,
    pub ownership: Option<OwnershipView>,
    pub ownership_selection: usize,
    /// The selected row's fields shown on their own, scrolled by this many
    /// lines; `None` shows the list.
    pub ownership_fields: Option<usize>,
    pub financials: Option<FinancialsView>,
    pub financial_selection: usize,
    pub statement: Option<StatementView>,
    pub statement_selection: usize,
    pub line_fact_selection: usize,
    pub fact_evidence: Option<FactEvidenceView>,
    /// The first line of the evidence shown; the renderer clamps it to the
    /// lines there are.
    pub evidence_scroll: usize,
    /// The first line of the line's fields shown, scrolled apart from the
    /// fact selection; the renderer clamps it.
    pub line_scroll: usize,
    /// The first line of the details overlay shown; the renderer clamps it.
    pub details_scroll: usize,
    /// The details overlay help was opened from, shown again at the same
    /// line when help closes.
    details_under_help: Option<Details>,
    /// The rows a page key moves on the financials screen shown: the rows
    /// or lines its viewport showed in the last frame.
    pub page_rows: Cell<usize>,
    /// The rows a page key scrolls the details overlay by.
    pub details_page_rows: Cell<usize>,
    /// The last failed financial load while its notice is shown.
    pub failure: Option<LoadFailure>,
    /// The financial read in flight, if the active request is one.
    pending_financial: Option<FinancialRead>,
    /// The latest reads started, the newest last.
    started_reads: std::collections::VecDeque<StartedRead>,
    /// The statement whose line opened a fact the API then withheld with
    /// 451, and the read that opens it again at that line. Its cached copy
    /// is dropped, since it shows the fact's value and evidence, and Back
    /// from the fact reads it again before any of its values is shown.
    withheld_from: Option<(FinancialStatementId, FinancialRead)>,
    /// The company whose list a statement's 451 withdrew the statement
    /// from: the list omits a statement with no cleared source, so its
    /// cached copy is dropped, and Back from the statement reads it again
    /// before any of its rows is shown.
    list_withheld: Option<CompanyId>,
    /// The request that served the company shown.
    detail_request_id: Option<String>,
    pub document: Option<DocumentResource>,
    pub document_selection: usize,
    pub caller: CallerState,
    search_page_size: u16,
    pub loading: bool,
    pub generation: u64,
    pub request_id: Option<String>,
    pub notice: Option<String>,
    startup_notice: Option<String>,
    pub animation_frame: usize,
    pub terminal_focused: bool,
    pub should_quit: bool,
}

#[derive(Debug)]
pub enum AppAction {
    None,
    Start(Box<Effect>),
    Cancel,
}

impl App {
    pub fn new(warnings: &[String], search_page_size: u16) -> Self {
        let startup_notice = (!warnings.is_empty()).then(|| warnings.join(" · "));
        Self {
            route: Route::Search,
            overlay: None,
            query_mode: QueryMode::Search,
            focus: Focus::Query,
            query: String::new(),
            query_cursor: 0,
            results: Vec::new(),
            selection: 0,
            detail: None,
            officers: None,
            officer_selection: 0,
            identifier_selection: 0,
            ownership: None,
            ownership_selection: 0,
            ownership_fields: None,
            financials: None,
            financial_selection: 0,
            statement: None,
            statement_selection: 0,
            line_fact_selection: 0,
            fact_evidence: None,
            evidence_scroll: 0,
            line_scroll: 0,
            details_scroll: 0,
            details_under_help: None,
            page_rows: Cell::new(1),
            details_page_rows: Cell::new(1),
            failure: None,
            pending_financial: None,
            started_reads: std::collections::VecDeque::new(),
            withheld_from: None,
            list_withheld: None,
            detail_request_id: None,
            document: None,
            document_selection: 0,
            caller: CallerState::Loading,
            search_page_size,
            loading: false,
            generation: 0,
            request_id: None,
            notice: startup_notice.clone(),
            startup_notice,
            animation_frame: 0,
            terminal_focused: true,
            should_quit: false,
        }
    }

    pub fn start_caller_lookup(&mut self, show_auth: bool) -> AppAction {
        if show_auth {
            self.route = Route::Auth;
        }
        self.caller = CallerState::Loading;
        self.start(Effect::Caller { generation: 0 })
    }

    pub fn selected(&self) -> Option<&CompanyListItem> {
        self.results.get(self.selection)
    }

    #[cfg(test)]
    pub fn set_query(&mut self, value: impl Into<String>) {
        self.query = value.into();
        self.query_cursor = self.query.len();
    }

    pub fn tick(&mut self) {
        if self.loading {
            self.animation_frame = self.animation_frame.wrapping_add(1);
        }
    }

    pub fn set_terminal_focus(&mut self, focused: bool) {
        self.terminal_focused = focused;
    }

    pub const fn spinner(&self) -> &'static str {
        const FRAMES: [&str; 8] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧"];
        FRAMES[self.animation_frame % FRAMES.len()]
    }

    pub fn handle_key(&mut self, event: KeyEvent) -> AppAction {
        let event = normalize_navigation_key(event);

        if event.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(event.code, KeyCode::Char('c'))
        {
            if self.loading {
                self.cancel_active_request();
                return AppAction::Cancel;
            }
            self.should_quit = true;
            return AppAction::None;
        }

        if event.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(event.code, KeyCode::Char('q'))
        {
            self.should_quit = true;
            return AppAction::None;
        }

        if self.overlay == Some(Overlay::Help) {
            return match event.code {
                KeyCode::Esc | KeyCode::F(1) | KeyCode::Char('q') | KeyCode::Char('?') => {
                    self.overlay = self.details_under_help.take().map(Overlay::Details);
                    AppAction::None
                }
                _ => AppAction::None,
            };
        }

        if let Some(Overlay::Details(_)) = self.overlay {
            return self.handle_details_key(event);
        }

        if event.code == KeyCode::F(1) {
            self.overlay = Some(Overlay::Help);
            return AppAction::None;
        }

        // The whole of the failed financial load the status line names.
        if event.code == KeyCode::F(2) && self.failure.is_some() {
            self.open_details(Details::Failure);
            return AppAction::None;
        }

        if event.code == KeyCode::Esc {
            return self.back();
        }

        if self.route == Route::Search && self.focus == Focus::Query {
            return self.handle_query_key(event);
        }

        // While a financial read is pending only its cancellation, help and
        // quitting act: a key that moved the selection or changed the screen
        // would leave the answer to open beside a screen it was not asked
        // from. `/` cancels the read before the query opens.
        if self.financial_pending() {
            return match event.code {
                KeyCode::Char('/') => {
                    self.cancel_active_request();
                    self.enter_query();
                    AppAction::Cancel
                }
                KeyCode::Char('?') => {
                    self.overlay = Some(Overlay::Help);
                    AppAction::None
                }
                KeyCode::Char('q') => self.back(),
                _ => AppAction::None,
            };
        }

        match event.code {
            KeyCode::Char('?') => {
                self.overlay = Some(Overlay::Help);
                AppAction::None
            }
            KeyCode::Char('q') if self.route == Route::Search => {
                self.should_quit = true;
                AppAction::None
            }
            KeyCode::Char('q') => self.back(),
            KeyCode::Char('a') => self.start_caller_lookup(true),
            KeyCode::Char('/') => {
                self.enter_query();
                AppAction::None
            }
            KeyCode::Enter if self.route == Route::Search && self.focus == Focus::Results => {
                self.open_selected()
            }
            KeyCode::Down | KeyCode::Char('j')
                if self.route == Route::Search && !self.results.is_empty() =>
            {
                self.focus = Focus::Results;
                self.selection = (self.selection + 1).min(self.results.len() - 1);
                AppAction::None
            }
            KeyCode::Up | KeyCode::Char('k')
                if self.route == Route::Search && !self.results.is_empty() =>
            {
                self.focus = Focus::Results;
                self.selection = self.selection.saturating_sub(1);
                AppAction::None
            }
            KeyCode::Home | KeyCode::Char('g')
                if self.route == Route::Search && !self.results.is_empty() =>
            {
                self.focus = Focus::Results;
                self.selection = 0;
                AppAction::None
            }
            KeyCode::End | KeyCode::Char('G')
                if self.route == Route::Search && !self.results.is_empty() =>
            {
                self.focus = Focus::Results;
                self.selection = self.results.len() - 1;
                AppAction::None
            }
            KeyCode::PageDown if self.route == Route::Search && !self.results.is_empty() => {
                self.selection = (self.selection + 10).min(self.results.len() - 1);
                AppAction::None
            }
            KeyCode::PageUp if self.route == Route::Search && !self.results.is_empty() => {
                self.selection = self.selection.saturating_sub(10);
                AppAction::None
            }
            KeyCode::Down | KeyCode::Char('j') if self.has_officers() => {
                self.officer_selection =
                    (self.officer_selection + 1).min(self.officer_count().saturating_sub(1));
                AppAction::None
            }
            KeyCode::Up | KeyCode::Char('k') if self.has_officers() => {
                self.officer_selection = self.officer_selection.saturating_sub(1);
                AppAction::None
            }
            KeyCode::Home | KeyCode::Char('g') if self.has_officers() => {
                self.officer_selection = 0;
                AppAction::None
            }
            KeyCode::End | KeyCode::Char('G') if self.has_officers() => {
                self.officer_selection = self.officer_count().saturating_sub(1);
                AppAction::None
            }
            KeyCode::PageDown if self.has_officers() => {
                self.officer_selection =
                    (self.officer_selection + 10).min(self.officer_count().saturating_sub(1));
                AppAction::None
            }
            KeyCode::PageUp if self.has_officers() => {
                self.officer_selection = self.officer_selection.saturating_sub(10);
                AppAction::None
            }
            KeyCode::Down | KeyCode::Char('j') if self.has_identifiers() => {
                self.identifier_selection =
                    (self.identifier_selection + 1).min(self.identifier_count().saturating_sub(1));
                AppAction::None
            }
            KeyCode::Up | KeyCode::Char('k') if self.has_identifiers() => {
                self.identifier_selection = self.identifier_selection.saturating_sub(1);
                AppAction::None
            }
            KeyCode::Home | KeyCode::Char('g') if self.has_identifiers() => {
                self.identifier_selection = 0;
                AppAction::None
            }
            KeyCode::End | KeyCode::Char('G') if self.has_identifiers() => {
                self.identifier_selection = self.identifier_count().saturating_sub(1);
                AppAction::None
            }
            KeyCode::PageDown if self.has_identifiers() => {
                self.identifier_selection =
                    (self.identifier_selection + 10).min(self.identifier_count().saturating_sub(1));
                AppAction::None
            }
            KeyCode::PageUp if self.has_identifiers() => {
                self.identifier_selection = self.identifier_selection.saturating_sub(10);
                AppAction::None
            }
            KeyCode::Down | KeyCode::Char('j') if self.has_ownership_rows() => {
                self.move_ownership(|current, last| (current + 1).min(last))
            }
            KeyCode::Up | KeyCode::Char('k') if self.has_ownership_rows() => {
                self.move_ownership(|current, _| current.saturating_sub(1))
            }
            KeyCode::Home | KeyCode::Char('g') if self.has_ownership_rows() => {
                self.move_ownership(|_, _| 0)
            }
            KeyCode::End | KeyCode::Char('G') if self.has_ownership_rows() => {
                self.move_ownership(|_, last| last)
            }
            KeyCode::PageDown if self.has_ownership_rows() => {
                self.move_ownership(|current, last| (current + 10).min(last))
            }
            KeyCode::PageUp if self.has_ownership_rows() => {
                self.move_ownership(|current, _| current.saturating_sub(10))
            }
            // The selected row's fields as a screen of their own, which
            // scrolls at every supported size; Enter or Esc returns to the list.
            KeyCode::Enter if self.has_ownership_rows() => {
                self.ownership_fields = if self.ownership_fields.is_some() {
                    None
                } else {
                    Some(0)
                };
                AppAction::None
            }
            // The line's fields scroll on their own; the arrows select its
            // facts.
            KeyCode::PageDown if self.route == Route::Line => {
                self.line_scroll = self.line_scroll.saturating_add(self.page_rows.get().max(1));
                AppAction::None
            }
            KeyCode::PageUp if self.route == Route::Line => {
                self.line_scroll = self.line_scroll.saturating_sub(self.page_rows.get().max(1));
                AppAction::None
            }
            KeyCode::Home if self.route == Route::Line => {
                self.line_scroll = 0;
                AppAction::None
            }
            KeyCode::End if self.route == Route::Line => {
                self.line_scroll = usize::from(u16::MAX);
                AppAction::None
            }
            KeyCode::Down | KeyCode::Char('j') if self.financial_rows() > 0 => {
                self.move_financial(|current, last| (current + 1).min(last))
            }
            KeyCode::Up | KeyCode::Char('k') if self.financial_rows() > 0 => {
                self.move_financial(|current, _| current.saturating_sub(1))
            }
            KeyCode::Home | KeyCode::Char('g') if self.financial_rows() > 0 => {
                self.move_financial(|_, _| 0)
            }
            KeyCode::End | KeyCode::Char('G') if self.financial_rows() > 0 => {
                self.move_financial(|_, last| last)
            }
            // A page is what the screen's viewport showed in the last frame.
            KeyCode::PageDown if self.financial_rows() > 0 => {
                let page = self.page_rows.get().max(1);
                self.move_financial(|current, last| current.saturating_add(page).min(last))
            }
            KeyCode::PageUp if self.financial_rows() > 0 => {
                let page = self.page_rows.get().max(1);
                self.move_financial(|current, _| current.saturating_sub(page))
            }
            KeyCode::Tab if self.route == Route::Financials && self.financial_rows() > 0 => {
                self.open_details(Details::Statement);
                AppAction::None
            }
            KeyCode::Enter if self.route == Route::Financials => self.open_statement(),
            KeyCode::Enter if self.route == Route::Statement && self.financial_rows() > 0 => {
                self.open_statement_row()
            }
            KeyCode::Enter if self.route == Route::Line => self.open_line_fact(),
            KeyCode::Down | KeyCode::Char('j') if self.has_document() => {
                self.document_selection =
                    (self.document_selection + 1).min(DOCUMENT_FIELD_COUNT - 1);
                AppAction::None
            }
            KeyCode::Up | KeyCode::Char('k') if self.has_document() => {
                self.document_selection = self.document_selection.saturating_sub(1);
                AppAction::None
            }
            KeyCode::Home | KeyCode::Char('g') if self.has_document() => {
                self.document_selection = 0;
                AppAction::None
            }
            KeyCode::End | KeyCode::Char('G') if self.has_document() => {
                self.document_selection = DOCUMENT_FIELD_COUNT - 1;
                AppAction::None
            }
            KeyCode::PageDown if self.has_document() => {
                self.document_selection =
                    (self.document_selection + 10).min(DOCUMENT_FIELD_COUNT - 1);
                AppAction::None
            }
            KeyCode::PageUp if self.has_document() => {
                self.document_selection = self.document_selection.saturating_sub(10);
                AppAction::None
            }
            KeyCode::Char('r') if self.route == Route::Detail => self.refresh_detail(),
            KeyCode::Char('r') if self.route == Route::Officers => self.refresh_officers(),
            KeyCode::Char('r') if self.route == Route::Ownership => self.refresh_ownership(),
            KeyCode::Char('r') if self.route == Route::Document => self.refresh_document(),
            KeyCode::Char('r') if self.route == Route::Financials => self.refresh_financials(),
            KeyCode::Char('r') if self.route == Route::Statement => self.refresh_statement(),
            KeyCode::Char('r') if self.route == Route::Line => self.refresh_line(),
            KeyCode::Char('r') if self.route == Route::Evidence => self.refresh_fact_evidence(),
            KeyCode::Char('o') if self.route == Route::Detail => self.open_officers(),
            KeyCode::Char('h') if self.route == Route::Detail => self.open_ownership(),
            KeyCode::Char('f') if self.route == Route::Detail => self.open_financials(),
            // Navigation only: the company already carries its identifiers.
            KeyCode::Char('i') if self.route == Route::Detail && self.detail.is_some() => {
                self.identifier_selection = 0;
                self.route = Route::Identifiers;
                AppAction::None
            }
            KeyCode::Char('r') if self.route == Route::Search => self.submit_query(),
            _ => AppAction::None,
        }
    }

    fn handle_query_key(&mut self, event: KeyEvent) -> AppAction {
        match event.code {
            KeyCode::Tab | KeyCode::BackTab => {
                self.query_mode = match self.query_mode {
                    QueryMode::Search => QueryMode::Resolve,
                    QueryMode::Resolve => QueryMode::Document,
                    QueryMode::Document => QueryMode::Search,
                };
                if self.query_mode == QueryMode::Document {
                    self.focus = Focus::Query;
                }
            }
            KeyCode::Enter => return self.submit_query(),
            KeyCode::Down if self.query_mode != QueryMode::Document && !self.results.is_empty() => {
                self.focus = Focus::Results;
            }
            KeyCode::Left => self.query_cursor = previous_grapheme(&self.query, self.query_cursor),
            KeyCode::Right => self.query_cursor = next_grapheme(&self.query, self.query_cursor),
            KeyCode::Home => self.query_cursor = 0,
            KeyCode::End => self.query_cursor = self.query.len(),
            KeyCode::Backspace => self.delete_previous_grapheme(),
            KeyCode::Delete => self.delete_next_grapheme(),
            KeyCode::Char('u') if event.modifiers.contains(KeyModifiers::CONTROL) => {
                self.query.clear();
                self.query_cursor = 0;
            }
            KeyCode::Char('w') if event.modifiers.contains(KeyModifiers::CONTROL) => {
                self.delete_previous_word();
            }
            KeyCode::Char(character)
                if !event
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    && !character.is_control() =>
            {
                self.insert_character(character);
            }
            _ => {}
        }
        AppAction::None
    }

    pub fn handle_paste(&mut self, value: &str) {
        if self.overlay.is_some() || self.route != Route::Search || self.focus != Focus::Query {
            return;
        }
        let remaining = 4096usize.saturating_sub(self.query.chars().count());
        let inserted = value
            .chars()
            .filter(|character| !character.is_control())
            .take(remaining)
            .collect::<String>();
        self.query.insert_str(self.query_cursor, &inserted);
        self.query_cursor += inserted.len();
    }

    fn delete_previous_grapheme(&mut self) {
        let start = previous_grapheme(&self.query, self.query_cursor);
        if start < self.query_cursor {
            self.query.drain(start..self.query_cursor);
            self.query_cursor = start;
        }
    }

    fn insert_character(&mut self, character: char) {
        if self.query.chars().count() < 4096 {
            self.query.insert(self.query_cursor, character);
            self.query_cursor += character.len_utf8();
        }
    }

    fn delete_next_grapheme(&mut self) {
        let end = next_grapheme(&self.query, self.query_cursor);
        if self.query_cursor < end {
            self.query.drain(self.query_cursor..end);
        }
    }

    fn delete_previous_word(&mut self) {
        let mut start = self.query_cursor;

        while start > 0 {
            let previous = previous_grapheme(&self.query, start);
            if !self.query[previous..start].chars().all(char::is_whitespace) {
                break;
            }
            start = previous;
        }
        while start > 0 {
            let previous = previous_grapheme(&self.query, start);
            if self.query[previous..start].chars().all(char::is_whitespace) {
                break;
            }
            start = previous;
        }

        if start < self.query_cursor {
            self.query.drain(start..self.query_cursor);
            self.query_cursor = start;
        }
    }

    pub fn handle_mouse(&mut self, event: MouseEvent) {
        if self.overlay.is_some() || self.financial_pending() {
            return;
        }
        match (self.route, event.kind) {
            (Route::Search, MouseEventKind::ScrollDown) if !self.results.is_empty() => {
                self.focus = Focus::Results;
                self.selection = (self.selection + 1).min(self.results.len() - 1);
            }
            (Route::Search, MouseEventKind::ScrollUp) if !self.results.is_empty() => {
                self.focus = Focus::Results;
                self.selection = self.selection.saturating_sub(1);
            }
            (Route::Officers, MouseEventKind::ScrollDown) if self.has_officers() => {
                self.officer_selection =
                    (self.officer_selection + 1).min(self.officer_count().saturating_sub(1));
            }
            (Route::Officers, MouseEventKind::ScrollUp) if self.has_officers() => {
                self.officer_selection = self.officer_selection.saturating_sub(1);
            }
            (Route::Identifiers, MouseEventKind::ScrollDown) if self.has_identifiers() => {
                self.identifier_selection =
                    (self.identifier_selection + 1).min(self.identifier_count().saturating_sub(1));
            }
            (Route::Identifiers, MouseEventKind::ScrollUp) if self.has_identifiers() => {
                self.identifier_selection = self.identifier_selection.saturating_sub(1);
            }
            (Route::Ownership, MouseEventKind::ScrollDown) if self.has_ownership_rows() => {
                self.move_ownership(|current, last| (current + 1).min(last));
            }
            (Route::Ownership, MouseEventKind::ScrollUp) if self.has_ownership_rows() => {
                self.move_ownership(|current, _| current.saturating_sub(1));
            }
            (_, MouseEventKind::ScrollDown) if self.financial_rows() > 0 => {
                self.move_financial(|current, last| (current + 1).min(last));
            }
            (_, MouseEventKind::ScrollUp) if self.financial_rows() > 0 => {
                self.move_financial(|current, _| current.saturating_sub(1));
            }
            (Route::Document, MouseEventKind::ScrollDown) if self.has_document() => {
                self.document_selection =
                    (self.document_selection + 1).min(DOCUMENT_FIELD_COUNT - 1);
            }
            (Route::Document, MouseEventKind::ScrollUp) if self.has_document() => {
                self.document_selection = self.document_selection.saturating_sub(1);
            }
            _ => {}
        }
    }

    pub fn apply(&mut self, result: EffectResult) {
        if result.generation() != self.generation {
            return;
        }
        let parent = self
            .started_reads
            .iter()
            .find(|read| read.generation == result.generation())
            .and_then(|read| read.parent.clone());
        self.loading = false;
        self.request_id = result.request_id().map(str::to_owned);
        let read = self.pending_financial.take();
        self.clear_read_details();
        match result {
            EffectResult::Search {
                response: Ok(response),
                ..
            } => {
                self.results = response
                    .value
                    .data
                    .into_iter()
                    .map(|item| CompanyListItem {
                        id: item.company.id,
                        name: item.company.name,
                        country: item.company.country_code,
                        status: item
                            .company
                            .company_status
                            .as_ref()
                            .map(|status| status.summary().to_owned()),
                        category: match item.company.company_status {
                            Some(CompanyStatus::Object(status)) => {
                                Some(status.display_category().to_owned())
                            }
                            _ => None,
                        },
                        relevance: item.relevance_score,
                        match_reasons: Vec::new(),
                    })
                    .collect();
                self.selection = 0;
                self.focus = if self.results.is_empty() {
                    Focus::Query
                } else {
                    Focus::Results
                };
                self.notice = Some(format!("{} companies", self.results.len()));
            }
            EffectResult::Resolve {
                response: Ok(response),
                ..
            } => {
                let resolution = response.value.data;
                let candidates = resolution
                    .result
                    .into_iter()
                    .chain(resolution.candidates)
                    .map(|candidate| CompanyListItem {
                        id: candidate.id,
                        name: candidate.name,
                        country: candidate.address_country,
                        status: Some(resolution.status.clone()),
                        category: None,
                        relevance: None,
                        match_reasons: candidate.match_reasons,
                    })
                    .collect::<Vec<_>>();
                self.results = candidates;
                self.selection = 0;
                self.focus = if self.results.is_empty() {
                    Focus::Query
                } else {
                    Focus::Results
                };
                self.notice = Some(format!(
                    "{} · {} candidate(s)",
                    resolution.status,
                    self.results.len()
                ));
            }
            EffectResult::Company {
                response: Ok(response),
                ..
            } => {
                self.detail = Some(response.value.data);
                self.detail_request_id = self.request_id.clone();
                self.officers = None;
                self.ownership = None;
                self.financials = None;
                self.statement = None;
                self.withheld_from = None;
                self.list_withheld = None;
                self.fact_evidence = None;
                self.route = Route::Detail;
                self.notice = None;
            }
            EffectResult::Officers {
                response: Ok(response),
                ..
            } => {
                let count = response.value.data.len();
                self.officers = Some(response.value);
                self.officer_selection = 0;
                self.route = Route::Officers;
                self.notice = Some(format!("{count} current officer(s)"));
            }
            EffectResult::Ownership {
                company_id,
                holders,
                owners,
                ..
            } => self.apply_ownership(company_id, holders, owners),
            EffectResult::Financials {
                company_id,
                response,
                ..
            } => self.apply_financials(company_id, response, read),
            EffectResult::Statement {
                financial_id,
                response,
                ..
            } => self.apply_statement(financial_id, response, read),
            EffectResult::FinancialFact {
                fact_id, response, ..
            } => self.apply_fact_evidence(fact_id, response.map(|response| *response), read),
            EffectResult::Document {
                response: Ok(response),
                ..
            } => {
                self.document = Some(response.value.data);
                self.document_selection = 0;
                self.route = Route::Document;
                self.notice = Some("rights-qualified metadata only".to_owned());
            }
            EffectResult::Caller {
                response: Ok(response),
                ..
            } => {
                let caller = response.value.data;
                if effective_search_limit(self.search_page_size, caller.limits.max_search_results)
                    .is_some()
                {
                    self.caller = CallerState::Ready(caller);
                    self.notice = self.startup_notice.take();
                } else {
                    if response.prior_refusal == Some(reqwest::StatusCode::UNAUTHORIZED) {
                        self.clear_caller_reads();
                    }
                    let message = "invalid search limit configuration or capability".to_owned();
                    self.caller = CallerState::Failed(message.clone());
                    self.route = Route::Auth;
                    self.notice = Some(format!("failed: {message}"));
                }
            }
            EffectResult::Company {
                company_id,
                response: Err(error),
                ..
            } if error.access_refused || error.rights_restricted => {
                self.withdraw_company(&company_id);
                self.request_id = error.request_id;
                self.notice = Some(format!("failed: {}", error.message));
            }
            EffectResult::Search {
                response: Err(error),
                ..
            }
            | EffectResult::Resolve {
                response: Err(error),
                ..
            } => {
                if error.is_refusal() {
                    self.withdraw_results();
                }
                self.show_read_error(error);
            }
            EffectResult::Officers {
                response: Err(error),
                ..
            } => {
                if error.is_refusal() {
                    self.withdraw_officers();
                }
                self.show_read_error(error);
            }
            EffectResult::Document {
                response: Err(error),
                ..
            } => {
                if error.is_refusal() {
                    self.withdraw_document();
                }
                self.show_read_error(error);
            }
            EffectResult::Company {
                response: Err(error),
                ..
            } => self.show_read_error(error),
            EffectResult::Caller {
                response: Err(error),
                ..
            } => {
                self.request_id = error.request_id.clone();
                if error.unauthenticated {
                    self.clear_caller_reads();
                }
                self.caller = CallerState::Failed(error.message.clone());
                self.route = Route::Auth;
                self.notice = Some(format!("failed: {}", error.message));
            }
        }
        self.restore_parent(parent);
    }

    // A served retry, or another refusal on the same read, can reopen the
    // child after a previous attempt dropped its parent. Keep the route
    // back to that parent even when Esc prevents Done from arriving.
    fn restore_parent(&mut self, parent: Option<Parent>) {
        match parent {
            Some(Parent::List(company_id))
                if matches!(self.route, Route::Statement | Route::Line)
                    && self.financials.is_none()
                    && self.list_withheld.is_none() =>
            {
                self.list_withheld = Some(company_id);
            }
            Some(Parent::Statement {
                id,
                read,
                company_id,
            }) if self.route == Route::Evidence && self.statement.is_none() => {
                // The column the fact is in, from its freshly served trace:
                // the line that opened it is gone with its statement.
                if let Some(view) = &mut self.fact_evidence
                    && let Some(fact) = view.fact.served()
                {
                    let column = match fact.assertion.as_ref() {
                        Some(FactAssertion::Financial(trace)) => trace
                            .statements
                            .iter()
                            .find(|statement| statement.financial_id == id)
                            .map(|statement| statement.column.as_str()),
                        _ => None,
                    };
                    view.column = match column {
                        Some("own_period") => "own period",
                        Some("comparative") => "comparative",
                        _ => "fact",
                    };
                }
                self.withheld_from.get_or_insert((id, read));
                if self.financials.is_none() && self.list_withheld.is_none() {
                    self.list_withheld = company_id;
                }
            }
            _ => {}
        }
    }

    /// A caller check refused with 401: the credential supplying the cached
    /// search is refused, so its results and everything read for it go. The
    /// view shows the check's own screen, where its final answer appears
    /// (a retry after a refusal whose body was lost can still serve it).
    fn clear_caller_reads(&mut self) {
        self.results.clear();
        self.selection = 0;
        self.focus = Focus::Query;
        self.document = None;
        self.officers = None;
        self.ownership = None;
        self.ownership_fields = None;
        self.detail = None;
        self.detail_request_id = None;
        self.drop_financials();
        self.route = Route::Auth;
    }

    fn clear_read_details(&mut self) {
        self.failure = None;
        self.details_under_help = None;
        if matches!(self.overlay, Some(Overlay::Details(_))) {
            self.overlay = None;
        }
    }

    fn show_read_error(&mut self, error: UiFailure) {
        self.notice = Some(format!("failed: {}", error.message));
        self.request_id = error.request_id;
    }

    /// A refused read of the company: it leaves the results, and when it is
    /// the company shown, its detail and every screen read for it go and the
    /// view returns to the search.
    fn withdraw_company(&mut self, company_id: &CompanyId) {
        self.results.retain(|row| row.id != *company_id);
        self.selection = self.selection.min(self.results.len().saturating_sub(1));
        if self
            .detail
            .as_ref()
            .is_some_and(|company| company.id == *company_id)
        {
            self.detail = None;
            self.detail_request_id = None;
            self.officers = None;
            self.ownership = None;
            self.drop_financials();
            self.overlay = None;
            self.details_under_help = None;
            self.enter_query();
        }
    }

    /// A refused search or resolve: its candidates and their preview go.
    fn withdraw_results(&mut self) {
        self.results.clear();
        self.selection = 0;
        if self.route == Route::Search {
            self.enter_query();
        }
    }

    /// A refused officers read: its rows go, back to the company.
    fn withdraw_officers(&mut self) {
        self.officers = None;
        if self.route == Route::Officers {
            self.route = Route::Detail;
        }
    }

    /// A refused document read: its metadata goes, back to the query.
    fn withdraw_document(&mut self) {
        self.document = None;
        if self.route == Route::Document {
            self.enter_query();
        }
    }

    /// A refused ownership list: a previously served pair goes, back to the
    /// company. A pair of locked notices holds no served list and stays.
    fn withdraw_ownership(&mut self) {
        let old_list_served = self
            .ownership
            .as_ref()
            .is_some_and(|view| view.owners.served().is_some() || view.holders.served().is_some());
        if old_list_served {
            self.ownership = None;
            self.ownership_fields = None;
            if self.route == Route::Ownership {
                self.route = Route::Detail;
            }
        }
    }

    /// A refusal status (401, 403, 404 or 451) reported when a response's
    /// status line arrived, before its body is read and before its read
    /// ends: what the read's refusal can have withdrawn goes at once, as its
    /// final failure would take it, so that a read cancelled with Esc,
    /// replaced by another, or answered by a served retry shows none of it
    /// again. The read stays pending, and its final result is applied as
    /// any other. The loop applies a refusal before the key or signal that
    /// follows it (`tui::Effects`); a status already applied for a read is
    /// not applied again.
    pub fn apply_refusal(&mut self, generation: u64, status: u16) {
        let Some(index) = self
            .started_reads
            .iter()
            .position(|read| read.generation == generation)
        else {
            return;
        };
        if self.started_reads[index].refused.contains(&status) {
            return;
        }
        self.started_reads[index].refused.push(status);
        let read = self.started_reads[index].clone();
        let pending = self.loading && generation == self.generation;
        let notice = self.notice.clone();
        if read.parent.is_none() {
            self.started_reads[index].parent = match &read.kind {
                ReadKind::Statement(_) => self
                    .financials
                    .as_ref()
                    .map(|view| view.company_id.clone())
                    .or_else(|| self.list_withheld.clone())
                    .or_else(|| self.detail.as_ref().map(|company| company.id.clone()))
                    .map(Parent::List),
                ReadKind::FinancialFact(fact_id) => {
                    let statement = self
                        .statement
                        .as_ref()
                        .map(|view| {
                            let read = match self.selected_line() {
                                Some(line) => FinancialRead::RefreshLine {
                                    key: line.key.clone(),
                                    fact_id: Some(fact_id.clone()),
                                },
                                None => FinancialRead::Refresh,
                            };
                            (view.financial_id.clone(), read)
                        })
                        .or_else(|| self.withheld_from.clone());
                    let company_id = self
                        .financials
                        .as_ref()
                        .map(|view| view.company_id.clone())
                        .or_else(|| self.list_withheld.clone());
                    statement.map(|(id, read)| Parent::Statement {
                        id,
                        read,
                        company_id,
                    })
                }
                _ => None,
            };
        }
        // The previous response's ID cannot identify this refusal.
        self.request_id = None;
        self.clear_read_details();
        let failure = UiFailure::refused(status);
        match read.kind {
            ReadKind::Search | ReadKind::Resolve => self.withdraw_results(),
            ReadKind::Company(company_id) => self.withdraw_company(&company_id),
            ReadKind::Officers => self.withdraw_officers(),
            ReadKind::Document => self.withdraw_document(),
            ReadKind::Ownership => self.withdraw_ownership(),
            ReadKind::Caller if status == 401 => self.clear_caller_reads(),
            ReadKind::Caller => {}
            ReadKind::Financials(company_id) => {
                self.apply_financials(company_id, Err(failure), read.financial);
            }
            ReadKind::Statement(financial_id) => {
                self.apply_statement(financial_id, Err(failure), read.financial);
            }
            ReadKind::FinancialFact(fact_id) => {
                self.apply_fact_evidence(fact_id, Err(failure), read.financial);
            }
        }
        self.restore_parent(self.started_reads[index].parent.clone());
        self.notice = if pending {
            Some(format!("refused with HTTP {status}; {}", read.label))
        } else if self.loading {
            // Another read replaced it and is running.
            notice
        } else {
            Some(format!("request cancelled · refused with HTTP {status}"))
        };
    }

    /// A 403 locks its list when the other list can also be rendered. If
    /// either list was refused and the pair cannot be shown, drop the old pair.
    fn apply_ownership(
        &mut self,
        company_id: CompanyId,
        holders: Result<ApiResponse<CompanyOwnershipInterestPage>, UiFailure>,
        owners: Result<ApiResponse<CompanyBeneficialOwnerPage>, UiFailure>,
    ) {
        let refused = holders.as_ref().is_err_and(UiFailure::is_refusal)
            || owners.as_ref().is_err_and(UiFailure::is_refusal);
        let pair = match (ownership_list(owners), ownership_list(holders)) {
            (Ok(owners), Ok(holders)) => Ok((owners, holders)),
            (Err(owner), Err(holder)) if owner.is_refusal() && !holder.is_refusal() => Err(holder),
            (Err(error), _) | (_, Err(error)) => Err(error),
        };
        let (owners, holders) = match pair {
            Ok(pair) => pair,
            Err(error) => {
                if refused {
                    self.withdraw_ownership();
                }
                self.show_read_error(error);
                return;
            }
        };
        let view = OwnershipView {
            company_id,
            owners,
            holders,
        };
        self.ownership_selection = self
            .ownership_selection
            .min(view.row_count().saturating_sub(1));
        // A fresh answer shows the list.
        self.ownership_fields = None;
        self.notice = Some(view.summary());
        self.ownership = Some(view);
        self.route = Route::Ownership;
    }

    /// A 451 opens the view with its own message; another refusal fails the
    /// load as [`App::fail_financial`] says.
    fn apply_financials(
        &mut self,
        company_id: CompanyId,
        response: Result<ApiResponse<FinancialStatementListPage>, UiFailure>,
        read: Option<FinancialRead>,
    ) {
        let list = match FinancialAnswer::from_response(response, |page| page) {
            Ok(list) => list,
            Err(error) => return self.fail_financial(error, read, FinancialLevel::List),
        };
        self.list_withheld = None;
        let view = FinancialsView {
            company_id,
            list,
            request_id: self.request_id.clone(),
            stale: false,
        };
        self.financial_selection = self
            .financial_selection
            .min(view.row_count().saturating_sub(1));
        self.notice = Some(view.summary());
        self.financials = Some(view);
        self.route = Route::Financials;
    }

    /// The statement, opened or read again. `r` on a line keeps that line by
    /// its key and its fact by its ID; a line no longer served returns to
    /// the statement, as a withheld statement does.
    fn apply_statement(
        &mut self,
        financial_id: FinancialStatementId,
        response: Result<ApiResponse<Envelope<FinancialStatementResource>>, UiFailure>,
        read: Option<FinancialRead>,
    ) {
        let statement =
            match FinancialAnswer::from_response(response, |envelope: Envelope<_>| envelope.data) {
                Ok(statement) => statement,
                Err(error) => return self.fail_financial(error, read, FinancialLevel::Statement),
            };
        self.withheld_from = None;
        if matches!(statement, FinancialAnswer::Restricted(_)) {
            self.withhold_list();
        }
        let view = StatementView {
            financial_id,
            statement,
            request_id: self.request_id.clone(),
            stale: false,
        };
        if let Some(FinancialRead::RefreshLine { key, fact_id }) = read {
            let line = view.statement.served().and_then(|statement| {
                statement
                    .line_items
                    .iter()
                    .position(|line| line.key == key)
                    .map(|index| (index, &statement.line_items[index]))
            });
            if let Some((index, line)) = line {
                let facts = line_facts(line);
                self.statement_selection = index;
                self.line_fact_selection = fact_id
                    .and_then(|fact_id| facts.iter().position(|fact| *fact.fact_id == fact_id))
                    .unwrap_or(0);
                self.notice = Some(line_summary(line));
                self.statement = Some(view);
                self.route = Route::Line;
                return;
            }
            self.notice = Some(if view.statement.served().is_some() {
                format!("line {key} is no longer served · {}", view.summary())
            } else {
                view.summary()
            });
        } else {
            self.notice = Some(view.summary());
        }
        self.statement_selection = self
            .statement_selection
            .min(view.row_count().saturating_sub(1));
        self.statement = Some(view);
        self.route = Route::Statement;
    }

    fn apply_fact_evidence(
        &mut self,
        fact_id: FactId,
        response: Result<ApiResponse<Envelope<FactResource>>, UiFailure>,
        read: Option<FinancialRead>,
    ) {
        let refused_open = matches!(read, Some(FinancialRead::Open));
        let (fact, refusal) =
            match FinancialAnswer::from_response(response, |envelope: Envelope<_>| envelope.data) {
                Ok(fact) => (fact, None),
                // A line's fact refused with 403 or 404, which document
                // rights give a hidden value: the refusal has a screen of its
                // own, as a 451 does.
                Err(error) if refused_open && error.access_refused && !error.unauthenticated => (
                    FinancialAnswer::Refused {
                        status: if error.permission_denied { 403 } else { 404 },
                        message: error.message.clone(),
                    },
                    Some(error),
                ),
                Err(error) => return self.fail_financial(error, read, FinancialLevel::Fact),
            };
        let column = self
            .selected_line()
            .and_then(|line| {
                line_facts(line)
                    .into_iter()
                    .find(|fact| *fact.fact_id == fact_id)
            })
            .map(|fact| fact.column)
            .or_else(|| {
                // A fact read again after its statement was withheld.
                self.fact_evidence
                    .as_ref()
                    .filter(|view| view.fact_id == fact_id)
                    .map(|view| view.column)
            })
            .unwrap_or("fact");
        if fact.served().is_none() {
            self.withhold_statement(&fact_id);
        }
        let view = FactEvidenceView {
            fact_id,
            column,
            fact,
            stale: false,
        };
        self.evidence_scroll = 0;
        self.notice = Some(view.summary());
        self.fact_evidence = Some(view);
        self.route = Route::Evidence;
        if let Some(error) = refusal {
            // The generic refusal stays on the status line and behind F2.
            self.notice = Some(format!("failed: {}", error.message));
            self.request_id.clone_from(&error.request_id);
            self.failure = Some(LoadFailure {
                message: error.message,
                request_id: error.request_id,
                dropped: false,
            });
        }
    }

    /// A fact withheld with 451, or refused with 403 or 404 when its line
    /// opened it: the line it was opened from shows its value and evidence,
    /// so the cached statement is dropped, and Back from the fact reads it
    /// again at that line.
    fn withhold_statement(&mut self, fact_id: &FactId) {
        let key = self.selected_line().map(|line| line.key.clone());
        let Some(view) = self.statement.take() else {
            return;
        };
        let read = match key {
            Some(key) => FinancialRead::RefreshLine {
                key,
                fact_id: Some(fact_id.clone()),
            },
            None => FinancialRead::Refresh,
        };
        self.withheld_from = Some((view.financial_id, read));
    }

    /// A statement withheld with 451: the list omits a statement with no
    /// cleared source, so the cached list, which names it and details its
    /// sources, is dropped, and Back from the statement reads it again.
    fn withhold_list(&mut self) {
        if let Some(view) = self.financials.take() {
            self.list_withheld = Some(view.company_id);
        }
    }

    /// A failed financial read: its message on the status line, its request
    /// ID, and the whole of it behind F2. A failed open keeps the screen it
    /// was asked from. A refresh refused with 401, 403 or 404 closes the
    /// view on the company and drops every financial screen, since what they
    /// showed is no longer served to this caller; so does a statement opened
    /// and refused so, since the list names it and is served under the same
    /// scopes, and a fact refused with 401. A refusal counts by its HTTP
    /// status, whatever its body. Any other failed refresh keeps its
    /// screen, labelled as the previous response. (A line's fact refused
    /// with 403 or 404 has a screen of its own, see
    /// [`App::apply_fact_evidence`].)
    fn fail_financial(
        &mut self,
        error: UiFailure,
        read: Option<FinancialRead>,
        level: FinancialLevel,
    ) {
        let refresh = read.as_ref().is_some_and(FinancialRead::is_refresh);
        let dropped = error.access_refused
            && match level {
                FinancialLevel::List => refresh,
                FinancialLevel::Statement => true,
                FinancialLevel::Fact => refresh || error.unauthenticated,
            };
        if dropped {
            self.drop_financials();
        } else if level == FinancialLevel::List && self.list_withheld.take().is_some() {
            // The list a withheld statement was dropped from could not be
            // read again: no copy of it is left to show, so the company is.
            self.statement = None;
            self.fact_evidence = None;
            self.route = Route::Detail;
        } else if level == FinancialLevel::Statement && self.withheld_from.take().is_some() {
            // Return to the nearest parent that is still available.
            if self.financials.is_some() {
                self.fact_evidence = None;
                self.route = Route::Financials;
            } else {
                self.drop_financials();
            }
        } else if refresh {
            let stale = match level {
                FinancialLevel::List => self.financials.as_mut().map(|view| &mut view.stale),
                FinancialLevel::Statement => self.statement.as_mut().map(|view| &mut view.stale),
                FinancialLevel::Fact => self.fact_evidence.as_mut().map(|view| &mut view.stale),
            };
            if let Some(stale) = stale {
                *stale = true;
            }
        }
        self.notice = Some(format!("failed: {}", error.message));
        self.request_id.clone_from(&error.request_id);
        self.failure = Some(LoadFailure {
            message: error.message,
            request_id: error.request_id,
            dropped,
        });
    }

    /// Closes the financials view on the company and forgets every list,
    /// statement and fact it read.
    fn drop_financials(&mut self) {
        self.financials = None;
        self.statement = None;
        self.withheld_from = None;
        self.list_withheld = None;
        self.fact_evidence = None;
        self.financial_selection = 0;
        self.statement_selection = 0;
        self.line_fact_selection = 0;
        self.evidence_scroll = 0;
        self.line_scroll = 0;
        self.route = Route::Detail;
    }

    fn submit_query(&mut self) -> AppAction {
        if self.query_mode == QueryMode::Search && self.caller == CallerState::Loading {
            self.notice = Some("verifying authentication…".to_owned());
            return AppAction::None;
        }
        let query = self.query.trim();
        if query.is_empty() {
            self.notice = Some(
                match self.query_mode {
                    QueryMode::Search => "enter a company thesis",
                    QueryMode::Resolve => "enter a company name, domain, or co_ ID",
                    QueryMode::Document => "enter a permanent doc_ ID",
                }
                .to_owned(),
            );
            return AppAction::None;
        }
        match self.query_mode {
            QueryMode::Search => {
                let caller_maximum = match &self.caller {
                    CallerState::Ready(caller) => caller.limits.max_search_results,
                    CallerState::Loading => {
                        self.notice = Some("verifying authentication…".to_owned());
                        return AppAction::None;
                    }
                    CallerState::Failed(_) => {
                        self.route = Route::Auth;
                        self.notice = Some("search unavailable; press a to retry".to_owned());
                        return AppAction::None;
                    }
                };
                let Some(limit) = effective_search_limit(self.search_page_size, caller_maximum)
                else {
                    let message = "invalid search limit configuration or capability".to_owned();
                    self.caller = CallerState::Failed(message.clone());
                    self.route = Route::Auth;
                    self.notice = Some(format!("failed: {message}"));
                    return AppAction::None;
                };
                self.start(Effect::Search {
                    generation: 0,
                    request: SearchCompaniesRequest {
                        query: Some(query.to_owned()),
                        filters: CompanyFilters::default(),
                        include: vec![CompanyInclude::Profile],
                        cursor: None,
                        limit,
                        mode: None,
                    },
                })
            }
            QueryMode::Resolve => {
                let (id, name, domain) = if query.starts_with("co_") {
                    match query.parse::<CompanyId>() {
                        Ok(id) => (Some(id.to_string()), None, None),
                        Err(error) => {
                            self.notice = Some(error.to_owned());
                            return AppAction::None;
                        }
                    }
                } else if query.contains('.') && !query.chars().any(char::is_whitespace) {
                    (None, None, Some(query.to_ascii_lowercase()))
                } else {
                    (None, Some(query.to_owned()), None)
                };
                self.start(Effect::Resolve {
                    generation: 0,
                    request: ResolveCompanyRequest {
                        id,
                        name,
                        domain,
                        address_country: None,
                        jurisdiction: None,
                        identifiers: Vec::new(),
                        limit: 25,
                    },
                })
            }
            QueryMode::Document => match query.parse::<DocumentId>() {
                Ok(document_id) => self.start(Effect::Document {
                    generation: 0,
                    document_id,
                }),
                Err(error) => {
                    self.notice = Some(error.to_owned());
                    AppAction::None
                }
            },
        }
    }

    fn open_selected(&mut self) -> AppAction {
        let Some(company_id) = self.selected().map(|item| item.id.clone()) else {
            return AppAction::None;
        };
        self.start(Effect::Company {
            generation: 0,
            company_id,
        })
    }

    fn refresh_detail(&mut self) -> AppAction {
        let Some(company_id) = self.detail.as_ref().map(|detail| detail.id.clone()) else {
            return AppAction::None;
        };
        self.start(Effect::Company {
            generation: 0,
            company_id,
        })
    }

    fn open_officers(&mut self) -> AppAction {
        let Some(company_id) = self.detail.as_ref().map(|detail| detail.id.clone()) else {
            return AppAction::None;
        };
        self.start(Effect::Officers {
            generation: 0,
            company_id,
            limit: 100,
        })
    }

    fn refresh_officers(&mut self) -> AppAction {
        let Some(company_id) = self
            .officers
            .as_ref()
            .map(|officers| officers.requested_company_id.clone())
        else {
            return AppAction::None;
        };
        self.start(Effect::Officers {
            generation: 0,
            company_id,
            limit: 100,
        })
    }

    fn open_ownership(&mut self) -> AppAction {
        let Some(company_id) = self.detail.as_ref().map(|detail| detail.id.clone()) else {
            return AppAction::None;
        };
        self.ownership_selection = 0;
        self.start(Effect::Ownership {
            generation: 0,
            company_id,
            limit: OWNERSHIP_LIST_LIMIT,
        })
    }

    fn refresh_ownership(&mut self) -> AppAction {
        let Some(company_id) = self.ownership.as_ref().map(|view| view.company_id.clone()) else {
            return AppAction::None;
        };
        self.start(Effect::Ownership {
            generation: 0,
            company_id,
            limit: OWNERSHIP_LIST_LIMIT,
        })
    }

    fn open_financials(&mut self) -> AppAction {
        let Some(company_id) = self.detail.as_ref().map(|detail| detail.id.clone()) else {
            return AppAction::None;
        };
        self.financial_selection = 0;
        self.start_financial(
            Effect::Financials {
                generation: 0,
                company_id,
                limit: FINANCIALS_LIST_LIMIT,
            },
            FinancialRead::Open,
        )
    }

    fn refresh_financials(&mut self) -> AppAction {
        let Some(company_id) = self.financials.as_ref().map(|view| view.company_id.clone()) else {
            return AppAction::None;
        };
        self.start_financial(
            Effect::Financials {
                generation: 0,
                company_id,
                limit: FINANCIALS_LIST_LIMIT,
            },
            FinancialRead::Refresh,
        )
    }

    fn open_statement(&mut self) -> AppAction {
        let Some(financial_id) = self
            .financials
            .as_ref()
            .and_then(|view| view.list.served())
            .and_then(|page| page.data.get(self.financial_selection))
            .map(|item| item.financial_id.clone())
        else {
            return AppAction::None;
        };
        self.statement_selection = 0;
        self.start_financial(
            Effect::Statement {
                generation: 0,
                financial_id,
            },
            FinancialRead::Open,
        )
    }

    fn refresh_statement(&mut self) -> AppAction {
        let Some(financial_id) = self
            .statement
            .as_ref()
            .map(|view| view.financial_id.clone())
        else {
            return AppAction::None;
        };
        self.start_financial(
            Effect::Statement {
                generation: 0,
                financial_id,
            },
            FinancialRead::Refresh,
        )
    }

    /// `r` on a line reads its statement again: the line is a part of it.
    fn refresh_line(&mut self) -> AppAction {
        let Some(financial_id) = self
            .statement
            .as_ref()
            .map(|view| view.financial_id.clone())
        else {
            return AppAction::None;
        };
        let Some(line) = self.selected_line() else {
            return AppAction::None;
        };
        let key = line.key.clone();
        let fact_id = line_facts(line)
            .get(self.line_fact_selection)
            .map(|fact| fact.fact_id.clone());
        self.start_financial(
            Effect::Statement {
                generation: 0,
                financial_id,
            },
            FinancialRead::RefreshLine { key, fact_id },
        )
    }

    /// Enter on the statement: a line opens without a request, as the
    /// statement carries it; an absent key opens its details.
    fn open_statement_row(&mut self) -> AppAction {
        if let Some(line) = self.selected_line() {
            self.notice = Some(line_summary(line));
            // The request that served the line's statement; a failed
            // refresh keeps its own ID in its details.
            self.request_id = self
                .statement
                .as_ref()
                .and_then(|view| view.request_id.clone());
            self.line_fact_selection = 0;
            self.line_scroll = 0;
            self.route = Route::Line;
        } else if self.selected_absent().is_some() {
            self.open_details(Details::AbsentKey);
        }
        AppAction::None
    }

    /// The absent key selected on the statement: absent keys follow the
    /// lines in the selection.
    pub fn selected_absent(&self) -> Option<&AbsentFinancialLineItem> {
        let statement = self.statement.as_ref()?.statement.served()?;
        let index = self
            .statement_selection
            .checked_sub(statement.line_items.len())?;
        statement.absent_line_items.get(index)
    }

    /// The statement selected on the list.
    pub fn selected_statement(&self) -> Option<&FinancialStatementSummary> {
        self.financials.as_ref()?.item(self.financial_selection)
    }

    /// The statement line the line view shows.
    pub fn selected_line(&self) -> Option<&FinancialLineItem> {
        self.statement
            .as_ref()
            .and_then(|view| view.statement.served())
            .and_then(|statement| statement.line_items.get(self.statement_selection))
    }

    fn open_line_fact(&mut self) -> AppAction {
        let Some(fact_id) = self.selected_line().and_then(|line| {
            line_facts(line)
                .get(self.line_fact_selection)
                .map(|fact| fact.fact_id.clone())
        }) else {
            return AppAction::None;
        };
        self.start_financial(
            Effect::FinancialFact {
                generation: 0,
                fact_id,
            },
            FinancialRead::Open,
        )
    }

    fn refresh_fact_evidence(&mut self) -> AppAction {
        let Some(view) = self.fact_evidence.as_ref() else {
            return AppAction::None;
        };
        // A fact refused when its line opened it was never shown: `r` asks
        // for it as that open did.
        let read = if matches!(view.fact, FinancialAnswer::Refused { .. }) {
            FinancialRead::Open
        } else {
            FinancialRead::Refresh
        };
        let fact_id = view.fact_id.clone();
        self.start_financial(
            Effect::FinancialFact {
                generation: 0,
                fact_id,
            },
            read,
        )
    }

    /// Whether the statement list shown has a row to open.
    pub fn financials_have_rows(&self) -> bool {
        self.financials
            .as_ref()
            .is_some_and(|view| view.row_count() > 0)
    }

    /// Whether the statement shown has a line to open.
    pub fn statement_has_lines(&self) -> bool {
        self.statement
            .as_ref()
            .is_some_and(|view| view.line_count() > 0)
    }

    /// Whether the line shown names a fact to open.
    pub fn line_has_facts(&self) -> bool {
        self.selected_line()
            .is_some_and(|line| !line_facts(line).is_empty())
    }

    /// Whether the fact shown was served rather than withheld.
    pub fn evidence_served(&self) -> bool {
        self.fact_evidence
            .as_ref()
            .is_some_and(|view| view.fact.served().is_some())
    }

    /// The rows the arrow keys move through on a financials screen: the
    /// statements, the lines, the line's facts; on the evidence screen they
    /// scroll the text. Zero elsewhere.
    fn financial_rows(&self) -> usize {
        match self.route {
            Route::Financials => self
                .financials
                .as_ref()
                .map_or(0, FinancialsView::row_count),
            Route::Statement => self.statement.as_ref().map_or(0, StatementView::row_count),
            Route::Line => self
                .selected_line()
                .map_or(0, |line| line_facts(line).len()),
            Route::Evidence => usize::from(self.fact_evidence.is_some()),
            _ => 0,
        }
    }

    /// Moves the selection of the financials screen shown to
    /// `target(current, last)`, or scrolls the evidence; the renderer clamps
    /// that scroll to the lines there are.
    fn move_financial(&mut self, target: impl Fn(usize, usize) -> usize) -> AppAction {
        let last = self.financial_rows().saturating_sub(1);
        match self.route {
            Route::Financials => {
                self.financial_selection = target(self.financial_selection, last);
            }
            Route::Statement => {
                self.statement_selection = target(self.statement_selection, last);
            }
            Route::Line => self.line_fact_selection = target(self.line_fact_selection, last),
            Route::Evidence => {
                self.evidence_scroll = target(self.evidence_scroll, usize::from(u16::MAX));
            }
            _ => {}
        }
        AppAction::None
    }

    fn refresh_document(&mut self) -> AppAction {
        let Some(document_id) = self.document.as_ref().map(|document| document.id.clone()) else {
            return AppAction::None;
        };
        self.start(Effect::Document {
            generation: 0,
            document_id,
        })
    }

    fn officer_count(&self) -> usize {
        self.officers
            .as_ref()
            .map_or(0, |officers| officers.data.len())
    }

    fn has_officers(&self) -> bool {
        self.route == Route::Officers && self.officer_count() > 0
    }

    fn identifier_count(&self) -> usize {
        self.detail
            .as_ref()
            .map_or(0, |detail| detail.identifiers.len())
    }

    fn has_identifiers(&self) -> bool {
        self.route == Route::Identifiers && self.identifier_count() > 0
    }

    fn ownership_row_count(&self) -> usize {
        self.ownership.as_ref().map_or(0, OwnershipView::row_count)
    }

    fn has_ownership_rows(&self) -> bool {
        self.route == Route::Ownership && self.ownership_row_count() > 0
    }

    /// Moves the ownership selection to `target(current, last)`, or scrolls
    /// the selected row's fields when they are shown on their own; the
    /// renderer clamps that scroll to the fields there are.
    fn move_ownership(&mut self, target: impl Fn(usize, usize) -> usize) -> AppAction {
        match self.ownership_fields.as_mut() {
            Some(scroll) => *scroll = target(*scroll, usize::from(u16::MAX)),
            None => {
                let last = self.ownership_row_count().saturating_sub(1);
                self.ownership_selection = target(self.ownership_selection, last);
            }
        }
        AppAction::None
    }

    fn has_document(&self) -> bool {
        self.route == Route::Document && self.document.is_some()
    }

    /// Esc, and `q` outside the search screen: cancel the active request, or
    /// return to the previous screen. One path for both, so a late answer
    /// cannot reopen a screen either key left.
    fn back(&mut self) -> AppAction {
        if self.loading {
            self.cancel_active_request();
            return AppAction::Cancel;
        }
        // A financial screen returned to shows its own status and request
        // ID again, not those of the screen left.
        self.failure = None;
        let statement_request = self
            .statement
            .as_ref()
            .and_then(|view| view.request_id.clone());
        match self.route {
            Route::Ownership if self.ownership_fields.is_some() => self.ownership_fields = None,
            Route::Officers | Route::Identifiers | Route::Ownership => {
                self.route = Route::Detail;
            }
            Route::Financials => {
                self.route = Route::Detail;
                self.notice = None;
                self.request_id.clone_from(&self.detail_request_id);
            }
            Route::Statement if self.list_withheld.is_some() => {
                let company_id = self.list_withheld.clone().expect("a withheld list");
                // The withheld statement's screen stays while the list is
                // read again.
                return self.start_financial(
                    Effect::Financials {
                        generation: 0,
                        company_id,
                        limit: FINANCIALS_LIST_LIMIT,
                    },
                    FinancialRead::Refresh,
                );
            }
            Route::Statement => {
                self.route = Route::Financials;
                self.notice = self.financials.as_ref().map(FinancialsView::summary);
                self.request_id = self
                    .financials
                    .as_ref()
                    .and_then(|view| view.request_id.clone());
            }
            Route::Line => {
                self.route = Route::Statement;
                self.notice = self.statement.as_ref().map(StatementView::summary);
                self.request_id = statement_request;
            }
            Route::Evidence => {
                if let Some((financial_id, read)) = self.withheld_from.clone() {
                    // The 451 screen stays while the statement is read again.
                    return self.start_financial(
                        Effect::Statement {
                            generation: 0,
                            financial_id,
                        },
                        read,
                    );
                }
                self.route = Route::Line;
                self.notice = self.selected_line().map(line_summary);
                self.request_id = statement_request;
            }
            Route::Detail | Route::Document | Route::Auth => self.route = Route::Search,
            Route::Search if self.focus == Focus::Results => {
                self.focus = Focus::Query;
                self.query_cursor = self.query.len();
            }
            Route::Search => {
                self.query.clear();
                self.query_cursor = 0;
            }
        }
        AppAction::None
    }

    pub fn cancel_active_request(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.loading = false;
        self.pending_financial = None;
        self.failure = None;
        if self.caller == CallerState::Loading {
            self.caller = CallerState::Failed("authentication verification cancelled".to_owned());
            self.route = Route::Auth;
        }
        self.notice = Some("request cancelled".to_owned());
    }

    fn start(&mut self, mut effect: Effect) -> AppAction {
        if self.caller == CallerState::Loading && !matches!(&effect, Effect::Caller { .. }) {
            self.notice = Some("verifying authentication…".to_owned());
            return AppAction::None;
        }
        self.generation = self.generation.wrapping_add(1);
        effect.set_generation(self.generation);
        self.loading = true;
        self.pending_financial = None;
        self.failure = None;
        self.notice = Some(effect.running_label().to_owned());
        if self.started_reads.len() == STARTED_READS_KEPT {
            self.started_reads.pop_front();
        }
        self.started_reads.push_back(StartedRead {
            generation: self.generation,
            kind: ReadKind::of(&effect),
            label: effect.running_label(),
            financial: None,
            refused: Vec::new(),
            parent: None,
        });
        AppAction::Start(Box::new(effect))
    }

    /// Starts a financial read, recording what it is for.
    fn start_financial(&mut self, effect: Effect, read: FinancialRead) -> AppAction {
        let action = self.start(effect);
        if matches!(action, AppAction::Start(_)) {
            if let Some(started) = self.started_reads.back_mut() {
                started.financial = Some(read.clone());
            }
            self.pending_financial = Some(read);
        }
        action
    }

    /// Whether the active request is a financial read.
    pub fn financial_pending(&self) -> bool {
        self.loading && self.pending_financial.is_some()
    }

    /// `/`: the query, leaving the financials view and the details of its
    /// last failure.
    fn enter_query(&mut self) {
        self.failure = None;
        self.route = Route::Search;
        self.focus = Focus::Query;
        self.query_cursor = self.query.len();
    }

    fn open_details(&mut self, details: Details) {
        self.details_scroll = 0;
        self.overlay = Some(Overlay::Details(details));
    }

    /// The details overlay scrolls by line and by the page it showed. Esc,
    /// `q` or the key that opened it closes it on the same screen; another
    /// opener does nothing. F1 and `?` open help over it, and closing help
    /// shows it again at the same line.
    fn handle_details_key(&mut self, event: KeyEvent) -> AppAction {
        let Some(Overlay::Details(details)) = self.overlay else {
            return AppAction::None;
        };
        let opener = match details {
            Details::Statement => KeyCode::Tab,
            Details::AbsentKey => KeyCode::Enter,
            Details::Failure => KeyCode::F(2),
        };
        let page = self.details_page_rows.get().max(1);
        let scroll = &mut self.details_scroll;
        match event.code {
            KeyCode::Esc | KeyCode::Char('q') => self.overlay = None,
            code if code == opener => self.overlay = None,
            KeyCode::F(1) | KeyCode::Char('?') => {
                self.details_under_help = Some(details);
                self.overlay = Some(Overlay::Help);
            }
            KeyCode::Down | KeyCode::Char('j') => *scroll = scroll.saturating_add(1),
            KeyCode::Up | KeyCode::Char('k') => *scroll = scroll.saturating_sub(1),
            KeyCode::PageDown => *scroll = scroll.saturating_add(page),
            KeyCode::PageUp => *scroll = scroll.saturating_sub(page),
            KeyCode::Home | KeyCode::Char('g') => *scroll = 0,
            KeyCode::End | KeyCode::Char('G') => *scroll = usize::from(u16::MAX),
            _ => {}
        }
        AppAction::None
    }
}

fn ownership_list<T>(
    response: Result<ApiResponse<T>, UiFailure>,
) -> Result<OwnershipList<T>, UiFailure> {
    match response {
        Ok(response) => Ok(OwnershipList::Served(response.value)),
        Err(error) if error.permission_denied => Ok(OwnershipList::Locked),
        Err(error) => Err(error),
    }
}

fn effective_search_limit(preferred: u16, caller_maximum: u16) -> Option<u16> {
    (preferred > 0 && caller_maximum > 0).then(|| preferred.min(caller_maximum))
}

fn normalize_navigation_key(event: KeyEvent) -> KeyEvent {
    if event.modifiers != KeyModifiers::CONTROL {
        return event;
    }

    let code = match event.code {
        KeyCode::Char('n') => KeyCode::Down,
        KeyCode::Char('p') => KeyCode::Up,
        _ => return event,
    };
    KeyEvent { code, ..event }
}

fn previous_grapheme(value: &str, cursor: usize) -> usize {
    value[..cursor]
        .grapheme_indices(true)
        .next_back()
        .map_or(0, |(index, _)| index)
}

fn next_grapheme(value: &str, cursor: usize) -> usize {
    value[cursor..]
        .graphemes(true)
        .next()
        .map_or(value.len(), |grapheme| cursor + grapheme.len())
}

/// A local synthetic Finnish company for the ownership view's tests: three
/// interests (a person, an ingested company, a unit known only from
/// statements, here with a band), one holder statement, a computed and a
/// declared owner under a verified run.
#[cfg(test)]
pub(crate) mod ownership_fixtures {
    use serde_json::{json, Value};

    use crate::client::{ApiResponse, Problem};
    use crate::error::CgdError;
    use crate::tui::effect::{EffectResult, UiFailure};

    pub const COMPANY_ID: &str = "co_014d2pf2dbsqqg28t5cy4tqkff";
    pub const PERSON_ID: &str = "np_014d2pf2dbsqqg28t5cy4tqkff";

    pub fn holders() -> Value {
        let source = json!({"system": "official_company_register"});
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
                        "type": "natural_person", "id": PERSON_ID, "name": "Example Owner",
                        "date_of_birth": "1980-05", "nationalities": ["FI"],
                        "residence_country": "FI"
                    },
                    "source": source,
                    "ownership_percent": "30.000000",
                    "is_direct": true
                },
                {
                    "object": "ownership_statement",
                    "reason": "not_found",
                    "stated": {"name": "Example Nordic Holding AS", "country": "NO", "number": "999 999 999"},
                    "written_key": {"namespace": "NO", "number": "999999999"},
                    "ownership_percent": "5",
                    "is_direct": true,
                    "source": source
                },
                {
                    "object": "ownership_interest",
                    "fact_id": "fact_034d2pf2dbsqqg28t5cy4tqkff",
                    "interest_type": "shareholding",
                    "holder": {
                        "type": "legal_person", "record_state": "ingested",
                        "id": "co_00041061050r3gg28a1c60t3gf", "name": "Example Robotics AB",
                        "namespace": "SE", "number": "556000-0000"
                    },
                    "source": source,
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
                        "type": "legal_person", "record_state": "statement_only",
                        "name": "Example Parent Oy", "namespace": "FI", "number": "7654321-2"
                    },
                    "source": source,
                    "ownership_percent_min": "10.000000",
                    "ownership_percent_max": "25.000000",
                    "is_direct": true
                }
            ],
            "has_more": false
        })
    }

    pub fn owners() -> Value {
        let person = json!({
            "id": PERSON_ID, "name": "Example Owner", "date_of_birth": "1980-05",
            "nationalities": ["FI"], "residence_country": "FI"
        });
        json!({
            "object": "beneficial_owner_list",
            "requested_company_id": COMPANY_ID,
            "company_id": COMPANY_ID,
            "data": [
                {
                    "object": "beneficial_owner", "kind": "computed", "person": person,
                    "source": {"system": "official_company_register"},
                    "ownership_percent": "30", "control_basis": "ownership",
                    "threshold": {"jurisdiction": "FI", "percent": "25", "inclusive": false}
                },
                {
                    "object": "beneficial_owner", "kind": "declared", "person": person,
                    "source": {"system": "official_company_register"},
                    "ownership_percent": "30", "control_basis": "ownership",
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

    /// The same company read with `ownership:corporate` as the only ownership
    /// scope, alongside `companies:read`: the person row is withheld and
    /// counted.
    pub fn corporate_holders() -> Value {
        let mut page = holders();
        page["data"].as_array_mut().unwrap().remove(0);
        page["withheld_natural_persons"] = json!(1);
        page
    }

    pub fn empty_holders() -> Value {
        let mut page = holders();
        page["data"] = json!([]);
        page
    }

    pub fn served<T: serde::de::DeserializeOwned>(
        value: Value,
    ) -> Result<ApiResponse<T>, UiFailure> {
        Ok(ApiResponse {
            prior_refusal: None,
            value: serde_json::from_value(value).unwrap(),
            raw: json!({}),
            request_id: Some("req_ownership".to_owned()),
        })
    }

    pub fn refused<T>(status: u16, code: &str) -> Result<ApiResponse<T>, UiFailure> {
        Err(CgdError::Api(Box::new(Problem {
            r#type: format!("https://coragrid.com/problems/{code}"),
            title: "Refused".to_owned(),
            status,
            detail: "A source of this list is not cleared for this use.".to_owned(),
            instance: format!("/v1/companies/{COMPANY_ID}/ownership"),
            request_id: format!("req_{status}"),
            code: code.to_owned(),
            retryable: false,
        }))
        .into())
    }

    pub fn result(
        generation: u64,
        holders: Result<ApiResponse<crate::client::CompanyOwnershipInterestPage>, UiFailure>,
        owners: Result<ApiResponse<crate::client::CompanyBeneficialOwnerPage>, UiFailure>,
    ) -> EffectResult {
        EffectResult::Ownership {
            generation,
            company_id: COMPANY_ID.parse().unwrap(),
            holders,
            owners,
        }
    }
}

/// A local synthetic Finnish company for the financials view's tests: a list
/// of two statements with two withheld; an income statement with a reported
/// line and its comparison column (an exact amount longer than any column
/// minimum), a comparative-only line and a conflicting line that names two
/// facts, and an absent key; and Example E's operating loss with its PDF
/// entry.
#[cfg(test)]
pub(crate) mod financial_fixtures {
    use serde_json::{json, Value};

    pub const COMPANY_ID: &str = "co_014d2pf2dbsqqg28t5cy4tqkff";
    pub const INCOME_ID: &str = "fin_1c4f7j0n3r6v9z2b5e8h1m4q7t";
    pub const BALANCE_ID: &str = "fin_1wyzs612stap7h8rxj62kdtn2v";
    pub const REVENUE_FACT_ID: &str = "fact_01d4g7k0p3s6w9z2c5f8j1n4r7";
    pub const COMPARATIVE_FACT_ID: &str = "fact_02e5h8m1q4t7x0a3d6g9k2n5r8";
    pub const CONFLICTING_FACT_IDS: [&str; 2] = [
        "fact_0gk9ajsfh5ax2ad2z913why22y",
        "fact_3arg9ht8xfj6h68m5za5412jeh",
    ];
    pub const LONG_AMOUNT: &str = "-123456789012345678.25";

    fn source() -> Value {
        json!({"document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff",
            "source": {"system": "synthetic_official_register"},
            "format": "pdf", "filed_on": "2026-03-31"})
    }

    fn pdf_reference(id: &str, x: f64) -> Value {
        json!({"id": id, "kind": "pdf_page_region",
            "document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff",
            "region": {"page": 4, "x": x, "y": 0.3612, "w": 0.0831, "h": 0.0119},
            "image": {"status": "available"}})
    }

    pub fn list() -> Value {
        json!({
            "object": "financial_statement_list",
            "requested_company_id": COMPANY_ID,
            "company_id": COMPANY_ID,
            "data": [
                {"object": "financial_statement_summary", "financial_id": INCOME_ID,
                 "kind": "income_statement", "reporting_scope": "company",
                 "fiscal_year": 2025, "fiscal_period": "FY",
                 "period_start": "2025-01-01", "period_end": "2025-12-31", "currency": "EUR",
                 "comparative_period": {"period_start": "2024-01-01", "period_end": "2024-12-31"},
                 "sources": [source()]},
                {"object": "financial_statement_summary", "financial_id": BALANCE_ID,
                 "kind": "balance_sheet", "reporting_scope": "company",
                 "fiscal_year": 2025, "fiscal_period": "FY",
                 "as_of": "2025-12-31", "currency": "EUR",
                 "comparative_period": {"as_of": "2024-12-31"},
                 "sources": [source()]}
            ],
            "has_more": false,
            "withheld_statements": 2
        })
    }

    pub fn statement() -> Value {
        json!({"data": {
            "id": INCOME_ID, "object": "financial_statement",
            "lifecycle": {"status": "active"}, "company_id": COMPANY_ID,
            "kind": "income_statement", "reporting_scope": "company",
            "fiscal_year": 2025, "fiscal_period": "FY",
            "period_start": "2025-01-01", "period_end": "2025-12-31", "currency": "EUR",
            "comparative_period": {"period_start": "2024-01-01", "period_end": "2024-12-31"},
            "sources": [source()],
            "line_items": [
                {"key": "revenue", "name": "Revenue", "line_type": "item", "state": "reported",
                 "local_name": "Liikevaihto", "local_name_language": "fi",
                 "local_name_source": "filing",
                 "value": LONG_AMOUNT, "accuracy": {"basis": "stated", "exact": true},
                 "fact_id": REVENUE_FACT_ID,
                 "evidence": pdf_reference("h3yqt28atbpw02rw", 0.6182),
                 "comparative": {"value": "39870000",
                    "accuracy": {"basis": "inferred", "decimals": -3},
                    "fact_id": COMPARATIVE_FACT_ID,
                    "evidence": pdf_reference("0f4aayehzzt72r5s", 0.763)}},
                {"key": "profit_before_tax", "name": "Profit before tax",
                 "line_type": "subtotal", "state": "comparative_only",
                 "local_name": "Voitto ennen veroja", "local_name_language": "fi",
                 "local_name_source": "filing",
                 "comparative": {"value": "1100000",
                    "accuracy": {"basis": "inferred", "decimals": -3},
                    "fact_id": "fact_05h8m1q4t7x0a3d6g9k2n5r8w1",
                    "evidence": pdf_reference("w9frc4920qg4s289", 0.763)}},
                {"key": "current_assets", "name": "Current assets", "line_type": "subtotal",
                 "state": "conflicting", "local_name": "current_assets",
                 "local_name_source": "key",
                 "conflicting_fact_ids": CONFLICTING_FACT_IDS}
            ],
            "absent_line_items": [
                {"key": "cash_and_cash_equivalents", "name": "Cash and cash equivalents",
                 "reason": "not_found"}
            ]
        }})
    }

    /// Example E: the operating loss, one PDF entry with an available image.
    pub fn fact() -> Value {
        serde_json::from_str(
            r#"{"data": {
  "id": "fact_03f6j9n2r5v8y1b4e7h0m3q6t9", "object": "fact", "lifecycle": "active",
  "assertion": {
    "family": "financial",
    "field": "financials.operating_profit", "field_version": "v1",
    "subject_id": "co_014d2pf2dbsqqg28t5cy4tqkff", "assertion_kind": "normalized",
    "valid_time": {"kind": "interval", "from": "2025-01-01", "to": "2025-12-31"},
    "asserted_at": "2026-04-18T06:02:41Z", "status": "current",
    "statements": [{"financial_id": "fin_1c4f7j0n3r6v9z2b5e8h1m4q7t", "column": "own_period"}],
    "evidence": [{
      "id": "q89sbh5mbvv1c0dy", "role": "primary", "kind": "pdf_page_region",
      "source": {"system": "synthetic_official_register"},
      "observed_at": "2026-04-18T06:01:12Z", "linked_at": "2026-04-18T06:02:41Z",
      "document_id": "doc_014d2pf2dbsqqg28t5cy4tqkff",
      "display_value": "(346)", "scale": 3, "negated": false,
      "amount": "-346000", "decimals": -3, "unit_text": "1 000 EUR",
      "local_name": "Liikevoitto (-tappio)", "local_name_language": "fi",
      "local_name_source": "filing",
      "section_heading": "Tuloslaskelma", "period_heading": "1.1.–31.12.2025",
      "text_source": "text_layer", "page_count": 12,
      "regions": [
        {"role": "value", "page": 4, "x": 0.6182, "y": 0.4127, "w": 0.0831, "h": 0.0119},
        {"role": "row_label", "page": 4, "x": 0.121, "y": 0.4127, "w": 0.235, "h": 0.0119},
        {"role": "period_heading", "page": 4, "x": 0.605, "y": 0.148, "w": 0.0963, "h": 0.0125},
        {"role": "unit_header", "page": 4, "x": 0.74, "y": 0.115, "w": 0.139, "h": 0.011},
        {"role": "section_heading", "page": 4, "x": 0.121, "y": 0.089, "w": 0.22, "h": 0.019}
      ],
      "pages": [{"page": 4, "width": 595.276, "height": 841.89, "unit": "pt",
        "rotation": 0, "reading_rotation": 0}],
      "image": {
        "status": "available", "media_type": "image/png",
        "width": 1588, "height": 1580, "footer_height": 32, "dpr": 2, "max_dpr": 3,
        "window": {"page": 4, "x": 0, "y": 0.073909, "w": 1, "h": 0.689225},
        "highlights": [{"role": "value", "x": 0.6182, "y": 0.4816, "w": 0.0831, "h": 0.0169}]}
    }],
    "value": {"amount": "-346000", "currency": "EUR",
      "accuracy": {"basis": "inferred", "decimals": -3}, "reporting_scope": "company"}
  }
}}"#,
        )
        .unwrap()
    }
}

#[cfg(test)]
mod tests {
    use crossterm::event::KeyEvent;

    use super::*;
    use crate::tui::DEFAULT_TUI_SEARCH_PAGE_SIZE;

    fn test_app() -> App {
        App::new(&[], DEFAULT_TUI_SEARCH_PAGE_SIZE)
    }

    fn apply_caller(app: &mut App, max_search_results: u16) {
        app.apply(EffectResult::Caller {
            generation: app.generation,
            response: Ok(crate::client::ApiResponse {
                prior_refusal: None,
                value: crate::client::Envelope {
                    data: CallerResource {
                        object: "caller".to_owned(),
                        credential_id: "key_test".to_owned(),
                        organization_id: "org_test".to_owned(),
                        principal_type: "human".to_owned(),
                        scopes: vec!["companies:read".to_owned()],
                        limits: crate::client::CallerLimits { max_search_results },
                    },
                },
                raw: serde_json::json!({}),
                request_id: None,
            }),
        });
    }

    fn started_search_limit(action: AppAction) -> u16 {
        let AppAction::Start(effect) = action else {
            panic!("search submission did not start a request");
        };
        let Effect::Search { request, .. } = *effect else {
            panic!("search submission started the wrong request");
        };
        request.limit
    }

    #[test]
    fn effective_search_limit_clamps_to_tui_preference_and_caller_maximum() {
        for (caller_maximum, expected) in [(10, 10), (25, 25), (50, 50), (200, 50), (10_000, 50)] {
            assert_eq!(effective_search_limit(50, caller_maximum), Some(expected));
        }
        assert_eq!(effective_search_limit(0, 50), None);
        assert_eq!(effective_search_limit(50, 0), None);
    }

    #[test]
    fn search_waits_for_caller_capabilities() {
        let mut app = test_app();
        let AppAction::Start(effect) = app.start_caller_lookup(false) else {
            panic!("caller lookup did not start");
        };
        assert!(matches!(*effect, Effect::Caller { .. }));
        assert_eq!(app.route, Route::Search);
        assert_eq!(app.notice.as_deref(), Some("verifying authentication…"));

        app.set_query("Nordic robotics");
        let generation = app.generation;
        assert!(matches!(
            app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            AppAction::None
        ));
        assert_eq!(app.generation, generation);
    }

    #[test]
    fn resolve_and_document_wait_for_caller_capabilities() {
        for (mode, query) in [
            (QueryMode::Resolve, "Example"),
            (QueryMode::Document, "doc_014d2pf2dbsqqg28t5cy4tqkff"),
        ] {
            let mut app = test_app();
            app.start_caller_lookup(false);
            app.query_mode = mode;
            app.set_query(query);
            let generation = app.generation;

            assert!(matches!(
                app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
                AppAction::None
            ));
            assert_eq!(app.caller, CallerState::Loading);
            assert_eq!(app.generation, generation);
        }
    }

    #[test]
    fn caller_refresh_updates_the_clamped_search_limit() {
        let mut app = test_app();
        app.start_caller_lookup(false);
        apply_caller(&mut app, 25);
        assert_eq!(app.route, Route::Search);

        app.set_query("Nordic robotics");
        assert_eq!(
            started_search_limit(app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))),
            25
        );

        app.start_caller_lookup(true);
        apply_caller(&mut app, 200);
        app.route = Route::Search;
        assert_eq!(
            started_search_limit(app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))),
            50
        );
    }

    #[test]
    fn newer_generation_rejects_a_stale_effect_result() {
        let mut app = test_app();
        app.generation = 2;
        app.notice = Some("new request".to_owned());
        app.apply(EffectResult::Search {
            generation: 1,
            response: Err(crate::tui::effect::UiFailure {
                message: "stale".to_owned(),
                request_id: None,
                permission_denied: false,
                rights_restricted: false,
                access_refused: false,
                unauthenticated: false,
            }),
        });
        assert_eq!(app.notice.as_deref(), Some("new request"));
    }

    #[test]
    fn ctrl_c_cancels_once_then_quits() {
        let mut app = test_app();
        app.loading = true;
        let cancelled_generation = app.generation;
        let event = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert!(matches!(app.handle_key(event), AppAction::Cancel));
        assert!(!app.should_quit);
        app.apply(EffectResult::Search {
            generation: cancelled_generation,
            response: Err(crate::tui::effect::UiFailure {
                message: "completed after cancellation".to_owned(),
                request_id: None,
                permission_denied: false,
                rights_restricted: false,
                access_refused: false,
                unauthenticated: false,
            }),
        });
        assert_eq!(app.notice.as_deref(), Some("request cancelled"));
        assert!(matches!(app.handle_key(event), AppAction::None));
        assert!(app.should_quit);
    }

    #[test]
    fn query_editor_preserves_printable_shortcuts_and_graphemes() {
        let mut app = test_app();
        app.set_query("A🙂B");
        app.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));

        assert_eq!(app.query, "q?AB");
        assert!(!app.should_quit);
        assert_eq!(app.overlay, None);
    }

    #[test]
    fn ctrl_n_and_ctrl_p_follow_down_and_up_navigation() {
        let mut app = test_app();
        app.results = [
            "co_014d2pf2dbsqqg28t5cy4tqkff",
            "co_114d2pf2dbsqqg28t5cy4tqkff",
        ]
        .into_iter()
        .map(|id| CompanyListItem {
            id: id.parse().unwrap(),
            name: None,
            country: None,
            status: None,
            category: None,
            relevance: None,
            match_reasons: Vec::new(),
        })
        .collect();

        let down = KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL);
        let up = KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL);

        app.handle_key(down);
        assert_eq!(app.focus, Focus::Results);
        assert_eq!(app.selection, 0);
        app.handle_key(down);
        assert_eq!(app.selection, 1);
        app.handle_key(up);
        assert_eq!(app.selection, 0);
    }

    #[test]
    fn help_overlay_preserves_the_active_route() {
        let mut app = test_app();
        app.route = Route::Detail;
        app.handle_key(KeyEvent::new(KeyCode::F(1), KeyModifiers::NONE));
        assert_eq!(app.overlay, Some(Overlay::Help));
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.overlay, None);
        assert_eq!(app.route, Route::Detail);
    }

    #[test]
    fn officer_result_opens_a_reversible_company_subview() {
        let company_id = "co_014d2pf2dbsqqg28t5cy4tqkff"
            .parse::<CompanyId>()
            .unwrap();
        let mut app = test_app();
        app.apply(EffectResult::Officers {
            generation: 0,
            response: Ok(crate::client::ApiResponse {
                prior_refusal: None,
                value: CompanyOfficerPage {
                    object: "company_officer_list".to_owned(),
                    requested_company_id: company_id.clone(),
                    company_id,
                    data: vec![crate::client::CompanyOfficerResource {
                        object: "company_officer".to_owned(),
                        name: "Example Owner".to_owned(),
                        roles: vec!["Chief executive officer".to_owned()],
                        appointed_on: None,
                        resigned_on: None,
                        source: crate::client::OfficerSource {
                            system: "official_company_register".to_owned(),
                            url: None,
                            title: None,
                            published_at: None,
                            observed_at: None,
                        },
                    }],
                    has_more: false,
                },
                raw: serde_json::json!({}),
                request_id: None,
            }),
        });
        assert_eq!(app.route, Route::Officers);
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.route, Route::Detail);
    }

    #[test]
    fn document_mode_uses_the_public_metadata_resource() {
        let mut app = test_app();
        app.start_caller_lookup(false);
        apply_caller(&mut app, DEFAULT_TUI_SEARCH_PAGE_SIZE);
        app.results.push(CompanyListItem {
            id: "co_014d2pf2dbsqqg28t5cy4tqkff".parse().unwrap(),
            name: Some("Stale company result".to_owned()),
            country: None,
            status: None,
            category: None,
            relevance: None,
            match_reasons: Vec::new(),
        });
        app.query_mode = QueryMode::Document;
        app.set_query("doc_014d2pf2dbsqqg28t5cy4tqkff");
        app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(app.focus, Focus::Query);

        let AppAction::Start(effect) =
            app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        else {
            panic!("document submission did not start a request");
        };
        assert!(matches!(*effect, Effect::Document { .. }));

        let response: crate::client::Envelope<crate::client::DocumentResource> =
            serde_json::from_str(crate::client::TEST_DOCUMENT_METADATA).unwrap();
        app.apply(EffectResult::Document {
            generation: app.generation,
            response: Ok(crate::client::ApiResponse {
                prior_refusal: None,
                value: response,
                raw: serde_json::json!({}),
                request_id: Some("req_document".to_owned()),
            }),
        });

        assert_eq!(app.route, Route::Document);
        assert!(!app.document.as_ref().unwrap().access.bytes);
        app.handle_key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
        assert_eq!(app.document_selection, DOCUMENT_FIELD_COUNT - 1);
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.route, Route::Search);
    }

    /// An app on the Finnish company's view, as `h` on its company opens it.
    fn ownership_app() -> App {
        use super::ownership_fixtures::{holders, owners, result, served};

        let mut app = test_app();
        app.start_caller_lookup(false);
        apply_caller(&mut app, DEFAULT_TUI_SEARCH_PAGE_SIZE);
        app.route = Route::Detail;
        app.detail = Some(
            serde_json::from_value(serde_json::json!({
                "id": super::ownership_fixtures::COMPANY_ID,
                "object": "company",
                "lifecycle": {"status": "active"},
                "name": "Example Robotics Oy"
            }))
            .unwrap(),
        );
        let AppAction::Start(effect) =
            app.handle_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE))
        else {
            panic!("h did not start the ownership load");
        };
        let Effect::Ownership { limit, .. } = *effect else {
            panic!("h started the wrong request");
        };
        assert_eq!(
            limit, OWNERSHIP_LIST_LIMIT,
            "both lists read at the public maximum"
        );
        assert_eq!(
            app.route,
            Route::Detail,
            "the view opens once the lists answer"
        );
        app.apply(result(app.generation, served(holders()), served(owners())));
        app
    }

    #[test]
    fn ownership_rows_list_owners_then_interests_then_statements() {
        let app = ownership_app();
        assert_eq!(app.route, Route::Ownership);
        assert_eq!(
            app.notice.as_deref(),
            Some("2 beneficial-owner rows · 4 holder rows")
        );
        let rows = app.ownership.as_ref().unwrap().rows();
        let order = rows
            .iter()
            .map(|row| match row {
                OwnershipRow::Owner(owner) => owner.kind.as_str(),
                OwnershipRow::Interest(interest) => interest.fact_id.as_str(),
                OwnershipRow::Statement(statement) => statement.reason.as_str(),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            order,
            [
                "computed",
                "declared",
                "fact_024d2pf2dbsqqg28t5cy4tqkff",
                "fact_034d2pf2dbsqqg28t5cy4tqkff",
                "fact_044d2pf2dbsqqg28t5cy4tqkff",
                "not_found"
            ],
            "the fixture puts a statement between interests; the view lists it last"
        );
    }

    /// The selection stops at both ends, and a refresh that serves fewer rows
    /// clamps it to the last one.
    #[test]
    fn ownership_selection_clamps_to_the_rows_served() {
        use super::ownership_fixtures::{empty_holders, owners, result, served};

        let mut app = ownership_app();
        let press = |app: &mut App, code| app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
        press(&mut app, KeyCode::Up);
        assert_eq!(app.ownership_selection, 0);
        press(&mut app, KeyCode::PageDown);
        assert_eq!(app.ownership_selection, 5);
        press(&mut app, KeyCode::Down);
        assert_eq!(
            app.ownership_selection, 5,
            "the selection stops at the last row"
        );
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::ScrollUp,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(
            app.ownership_selection, 4,
            "the wheel scrolls as the identifiers view's"
        );
        press(&mut app, KeyCode::Enter);
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(
            (app.ownership_fields, app.ownership_selection),
            (Some(1), 4),
            "the wheel scrolls the fields shown on their own"
        );
        press(&mut app, KeyCode::Esc);
        assert_eq!((app.ownership_fields, app.route), (None, Route::Ownership));

        let AppAction::Start(effect) = press(&mut app, KeyCode::Char('r')) else {
            panic!("r did not refresh the view");
        };
        assert!(matches!(*effect, Effect::Ownership { .. }));
        app.apply(result(
            app.generation,
            served(empty_holders()),
            served(owners()),
        ));
        assert_eq!(app.ownership_selection, 1, "two owners remain");
        press(&mut app, KeyCode::End);
        assert_eq!(app.ownership_selection, 1);

        let mut no_owners = owners();
        no_owners["data"] = serde_json::json!([]);
        press(&mut app, KeyCode::Char('r'));
        app.apply(result(
            app.generation,
            served(empty_holders()),
            served(no_owners),
        ));
        assert_eq!(app.ownership_selection, 0);
        press(&mut app, KeyCode::Down);
        assert_eq!(
            app.ownership_selection, 0,
            "nothing to select in an empty view"
        );
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.route, Route::Detail);
    }

    /// A 403 locks its list and the view still opens; a 451 or another
    /// refusal fails the load and drops the old ownership view.
    #[test]
    fn ownership_locks_a_list_refused_with_403_and_fails_on_other_refusals() {
        use super::ownership_fixtures::{corporate_holders, owners, refused, result, served};

        let mut app = ownership_app();
        app.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
        app.apply(result(
            app.generation,
            served(corporate_holders()),
            refused(403, "permission_denied"),
        ));
        assert_eq!(app.route, Route::Ownership);
        let view = app.ownership.as_ref().unwrap();
        assert!(matches!(view.owners, OwnershipList::Locked));
        assert_eq!(view.rows().len(), 3);
        assert_eq!(
            app.notice.as_deref(),
            Some("beneficial owners locked · 3 holder rows")
        );
        assert_eq!(app.request_id.as_deref(), Some("req_403"));

        app.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
        app.apply(result(
            app.generation,
            refused(403, "permission_denied"),
            refused(403, "permission_denied"),
        ));
        assert_eq!(
            app.notice.as_deref(),
            Some("both ownership requests returned 403")
        );
        assert!(app.ownership.as_ref().unwrap().rows().is_empty());

        app.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
        app.apply(result(
            app.generation,
            served(corporate_holders()),
            refused(451, "source_rights_restricted"),
        ));
        assert_eq!(
            app.notice.as_deref(),
            Some(
                "failed: source_rights_restricted: A source of this list is not cleared for this use."
            )
        );
        assert_eq!(app.request_id.as_deref(), Some("req_451"));
        assert!(
            matches!(
                app.ownership.as_ref().unwrap().holders,
                OwnershipList::Locked
            ),
            "a failed refresh keeps the view it had"
        );

        let mut app = test_app();
        app.route = Route::Detail;
        app.apply(result(
            app.generation,
            refused(451, "source_rights_restricted"),
            served(owners()),
        ));
        assert_eq!(
            app.route,
            Route::Detail,
            "a failed open stays on the company"
        );
        assert!(app.ownership.is_none());
    }

    #[test]
    fn ownership_discards_refused_rows_even_if_the_other_error_is_reported() {
        use super::ownership_fixtures::{refused, result};

        for status in [401, 403, 404, 451] {
            let mut app = ownership_app();
            assert!(!app.ownership.as_ref().unwrap().rows().is_empty());
            app.apply(result(
                app.generation,
                refused(status, "denied"),
                refused(503, "service_unavailable"),
            ));
            assert!(app.ownership.is_none(), "holder HTTP {status}");
            assert_eq!(app.route, Route::Detail);
            assert_eq!(app.request_id.as_deref(), Some("req_503"));
            let mut app = ownership_app();
            app.apply(result(
                app.generation,
                refused(503, "service_unavailable"),
                refused(status, "denied"),
            ));
            assert!(app.ownership.is_none(), "owner HTTP {status}");
            assert_eq!(app.route, Route::Detail);
            assert_eq!(app.request_id.as_deref(), Some("req_503"));
        }
    }

    /// A load refused with 451 for one list and 403 for the other fails with
    /// the 451, and the status line names that refusal's request ID. Refused
    /// twice otherwise, it shows the owners' refusal and that request's ID.
    #[test]
    fn ownership_failure_reports_the_request_id_of_the_refusal_shown() {
        use super::ownership_fixtures::{refused, result};

        for (holders, owners, shown) in [
            (
                refused(403, "permission_denied"),
                refused(451, "source_rights_restricted"),
                "req_451",
            ),
            (
                refused(451, "source_rights_restricted"),
                refused(403, "permission_denied"),
                "req_451",
            ),
            (
                refused(451, "source_rights_restricted"),
                refused(503, "service_unavailable"),
                "req_503",
            ),
        ] {
            let mut app = ownership_app();
            app.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
            app.apply(result(app.generation, holders, owners));
            let notice = app.notice.clone().unwrap_or_default();
            assert!(notice.starts_with("failed: "), "{notice}");
            assert_eq!(
                notice.starts_with("failed: source_rights_restricted"),
                shown == "req_451",
                "{notice}"
            );
            assert_eq!(app.request_id.as_deref(), Some(shown), "{notice}");
        }
    }

    /// `q` leaves the view as Esc does: a pending load is cancelled first, so
    /// its late answer cannot reopen the view the user went back from.
    #[test]
    fn q_cancels_a_pending_ownership_load_as_esc_does() {
        use super::ownership_fixtures::{holders, owners, result, served};

        for key in [KeyCode::Esc, KeyCode::Char('q')] {
            let mut app = ownership_app();
            app.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
            let refresh = app.generation;
            assert!(
                matches!(
                    app.handle_key(KeyEvent::new(key, KeyModifiers::NONE)),
                    AppAction::Cancel
                ),
                "{key:?} did not cancel the refresh"
            );
            assert_eq!(app.notice.as_deref(), Some("request cancelled"));
            app.handle_key(KeyEvent::new(key, KeyModifiers::NONE));
            assert_eq!(app.route, Route::Detail, "{key:?}");
            app.apply(result(refresh, served(holders()), served(owners())));
            assert_eq!(app.route, Route::Detail, "{key:?}: the late refresh");

            app.handle_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE));
            let open = app.generation;
            app.handle_key(KeyEvent::new(key, KeyModifiers::NONE));
            app.apply(result(open, served(holders()), served(owners())));
            assert_eq!(app.route, Route::Detail, "{key:?}: the late open");
        }
    }

    fn financials_app() -> App {
        use crate::tui::app::financial_fixtures::COMPANY_ID;

        let mut app = test_app();
        apply_caller(&mut app, 50);
        app.route = Route::Detail;
        app.detail = Some(
            serde_json::from_value(serde_json::json!({
                "id": COMPANY_ID,
                "object": "company",
                "lifecycle": {"status": "active"},
                "name": "Example Robotics Oy"
            }))
            .unwrap(),
        );
        app
    }

    fn started(action: AppAction) -> Effect {
        let AppAction::Start(effect) = action else {
            panic!("no request was started");
        };
        *effect
    }

    fn key(app: &mut App, code: KeyCode) -> AppAction {
        app.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    /// `f` on the company view reads the company's statements at the public
    /// maximum; Enter reads the selected statement, opens the selected line
    /// without a request, then reads the selected fact; Esc returns one
    /// screen at a time to the company.
    #[test]
    fn financials_view_opens_from_the_company_and_returns_one_screen_at_a_time() {
        use crate::tui::app::financial_fixtures::{
            fact, list, statement, BALANCE_ID, COMPANY_ID, CONFLICTING_FACT_IDS,
        };
        use crate::tui::app::ownership_fixtures::served;

        let mut app = financials_app();
        let Effect::Financials {
            generation,
            company_id,
            limit,
        } = started(key(&mut app, KeyCode::Char('f')))
        else {
            panic!("f did not read the statement list");
        };
        assert_eq!((company_id.as_str(), limit), (COMPANY_ID, 200));
        assert_eq!(app.notice.as_deref(), Some("loading financial statements…"));
        app.apply(EffectResult::Financials {
            generation,
            company_id,
            response: served(list()),
        });
        assert_eq!(app.route, Route::Financials);
        assert_eq!(app.notice.as_deref(), Some("2 statements · 2 withheld"));
        assert_eq!(app.request_id.as_deref(), Some("req_ownership"));

        key(&mut app, KeyCode::Down);
        let Effect::Statement {
            generation,
            financial_id,
        } = started(key(&mut app, KeyCode::Enter))
        else {
            panic!("Enter did not read the statement");
        };
        assert_eq!(financial_id.as_str(), BALANCE_ID);
        app.apply(EffectResult::Statement {
            generation,
            financial_id,
            response: served(statement()),
        });
        assert_eq!(app.route, Route::Statement);
        assert_eq!(app.notice.as_deref(), Some("3 lines · 1 absent key"));
        // `r` reads the statement the view asked for again.
        let Effect::Statement {
            generation,
            financial_id,
        } = started(key(&mut app, KeyCode::Char('r')))
        else {
            panic!("r did not read the statement again");
        };
        assert_eq!(financial_id.as_str(), BALANCE_ID);
        app.apply(EffectResult::Statement {
            generation,
            financial_id,
            response: served(statement()),
        });
        assert_eq!(app.route, Route::Statement);

        // The absent keys follow the lines: End reaches the last one, and
        // Enter shows it whole without a request.
        key(&mut app, KeyCode::End);
        assert_eq!(
            app.selected_absent().unwrap().key,
            "cash_and_cash_equivalents"
        );
        assert!(matches!(key(&mut app, KeyCode::Enter), AppAction::None));
        assert_eq!(app.overlay, Some(Overlay::Details(Details::AbsentKey)));
        key(&mut app, KeyCode::Esc);
        assert_eq!((app.overlay, app.route), (None, Route::Statement));
        key(&mut app, KeyCode::Up);
        assert!(matches!(key(&mut app, KeyCode::Enter), AppAction::None));
        assert_eq!(app.route, Route::Line);
        assert_eq!(app.selected_line().unwrap().key, "current_assets");
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Down);
        let Effect::FinancialFact {
            generation,
            fact_id,
        } = started(key(&mut app, KeyCode::Enter))
        else {
            panic!("Enter did not read the fact");
        };
        assert_eq!(fact_id.as_str(), CONFLICTING_FACT_IDS[1]);
        app.apply(EffectResult::FinancialFact {
            generation,
            fact_id,
            response: served(fact()).map(Box::new),
        });
        assert_eq!(app.route, Route::Evidence);
        let view = app.fact_evidence.as_ref().unwrap();
        assert_eq!(view.column, "conflicting");
        assert_eq!(app.notice.as_deref(), Some("1 evidence entry"));

        for route in [
            Route::Line,
            Route::Statement,
            Route::Financials,
            Route::Detail,
        ] {
            key(&mut app, KeyCode::Esc);
            assert_eq!(app.route, route);
        }
        // Back on the list, the selection is where it was.
        key(&mut app, KeyCode::Char('f'));
        assert_eq!(app.financial_selection, 0, "a new list starts at the top");
    }

    /// A 451 opens the screen with its own message and the refusal's
    /// request ID; any other refusal fails the load and keeps the screen.
    #[test]
    fn a_451_opens_the_financial_screen_and_other_refusals_fail_the_load() {
        use crate::tui::app::financial_fixtures::{statement, COMPANY_ID, INCOME_ID};
        use crate::tui::app::ownership_fixtures::{refused, served};

        let mut app = financials_app();
        let generation = app.generation;
        app.apply(EffectResult::Financials {
            generation,
            company_id: COMPANY_ID.parse().unwrap(),
            response: refused(403, "permission_denied"),
        });
        assert_eq!(app.route, Route::Detail);
        assert!(app.financials.is_none());
        assert!(app
            .notice
            .as_deref()
            .unwrap()
            .starts_with("failed: Refused: "));
        assert_eq!(app.request_id.as_deref(), Some("req_403"));

        app.apply(EffectResult::Financials {
            generation,
            company_id: COMPANY_ID.parse().unwrap(),
            response: refused(451, "source_rights_restricted"),
        });
        assert_eq!(app.route, Route::Financials);
        let FinancialAnswer::Restricted(message) = &app.financials.as_ref().unwrap().list else {
            panic!("the 451 is not the view's message");
        };
        assert!(
            message.starts_with("source_rights_restricted: "),
            "{message}"
        );
        assert_eq!(
            app.notice.as_deref(),
            Some("statements withheld: source_rights_restricted")
        );
        assert_eq!(app.request_id.as_deref(), Some("req_451"));
        assert!(!app.financials_have_rows());
        assert!(matches!(key(&mut app, KeyCode::Enter), AppAction::None));

        app.apply(EffectResult::Statement {
            generation,
            financial_id: INCOME_ID.parse().unwrap(),
            response: refused(451, "source_rights_restricted"),
        });
        assert_eq!(app.route, Route::Statement);
        assert!(!app.statement_has_lines());
        app.apply(EffectResult::Statement {
            generation,
            financial_id: INCOME_ID.parse().unwrap(),
            response: served(statement()),
        });
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.route, Route::Line);
        app.apply(EffectResult::FinancialFact {
            generation,
            fact_id: "fact_01d4g7k0p3s6w9z2c5f8j1n4r7".parse().unwrap(),
            response: refused(404, "not_found").map(Box::new),
        });
        assert_eq!(app.route, Route::Line, "a failure keeps the line");
        assert!(app.fact_evidence.is_none());
        assert_eq!(app.request_id.as_deref(), Some("req_404"));
    }

    /// An answer for an earlier request changes nothing.
    #[test]
    fn a_stale_financial_answer_is_ignored() {
        use crate::tui::app::financial_fixtures::{list, COMPANY_ID};
        use crate::tui::app::ownership_fixtures::served;

        let mut app = financials_app();
        let effect = started(key(&mut app, KeyCode::Char('f')));
        key(&mut app, KeyCode::Esc);
        assert_eq!(app.notice.as_deref(), Some("request cancelled"));
        app.apply(EffectResult::Financials {
            generation: effect_generation(&effect),
            company_id: COMPANY_ID.parse().unwrap(),
            response: served(list()),
        });
        assert_eq!(app.route, Route::Detail);
        assert!(app.financials.is_none());
    }

    /// While a statement opened from the list is pending, neither a
    /// key nor the mouse wheel moves the list's selection, so Esc returns to
    /// the statement that was opened.
    #[test]
    fn a_pending_financial_open_keeps_the_parent_selection() {
        use crate::tui::app::financial_fixtures::{list, statement, COMPANY_ID, INCOME_ID};
        use crate::tui::app::ownership_fixtures::served;

        let mut app = financials_app();
        let effect = started(key(&mut app, KeyCode::Char('f')));
        app.apply(EffectResult::Financials {
            generation: effect_generation(&effect),
            company_id: COMPANY_ID.parse().unwrap(),
            response: served(list()),
        });
        let effect = started(key(&mut app, KeyCode::Enter));
        assert!(app.financial_pending());
        key(&mut app, KeyCode::Down);
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
        assert!(matches!(key(&mut app, KeyCode::Tab), AppAction::None));
        assert_eq!((app.financial_selection, app.overlay), (0, None));
        app.apply(EffectResult::Statement {
            generation: effect_generation(&effect),
            financial_id: INCOME_ID.parse().unwrap(),
            response: served(statement()),
        });
        assert!(!app.financial_pending());
        key(&mut app, KeyCode::Esc);
        assert_eq!(app.route, Route::Financials);
        assert_eq!(
            app.selected_statement().unwrap().financial_id.as_str(),
            INCOME_ID
        );
    }

    fn effect_generation(effect: &Effect) -> u64 {
        match effect {
            Effect::Financials { generation, .. }
            | Effect::Statement { generation, .. }
            | Effect::FinancialFact { generation, .. } => *generation,
            other => panic!("not a financial read: {other:?}"),
        }
    }

    /// A line's facts: the own-period value, the comparison column's, then
    /// each conflicting fact, each with the evidence reference the line has.
    #[test]
    fn line_facts_follow_the_columns_of_the_line() {
        use crate::tui::app::financial_fixtures::{
            statement, COMPARATIVE_FACT_ID, CONFLICTING_FACT_IDS, REVENUE_FACT_ID,
        };

        let statement: crate::client::Envelope<FinancialStatementResource> =
            serde_json::from_value(statement()).unwrap();
        let columns = |index: usize| {
            line_facts(&statement.data.line_items[index])
                .into_iter()
                .map(|fact| {
                    (
                        fact.column,
                        fact.fact_id.to_string(),
                        fact.evidence.map(|evidence| evidence.id.clone()),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            columns(0),
            [
                (
                    "own period",
                    REVENUE_FACT_ID.to_owned(),
                    Some("h3yqt28atbpw02rw".to_owned())
                ),
                (
                    "comparative",
                    COMPARATIVE_FACT_ID.to_owned(),
                    Some("0f4aayehzzt72r5s".to_owned())
                ),
            ]
        );
        assert_eq!(columns(1).len(), 1);
        assert_eq!(columns(1)[0].0, "comparative");
        assert_eq!(
            columns(2),
            CONFLICTING_FACT_IDS.map(|id| ("conflicting", id.to_owned(), None))
        );
    }

    /// The financials view on a served list and statement, the statement
    /// read last; returns the generation of that read.
    fn statement_shown(app: &mut App) {
        use crate::tui::app::financial_fixtures::{list, statement, INCOME_ID};
        use crate::tui::app::ownership_fixtures::served;

        let Effect::Financials {
            generation,
            company_id,
            ..
        } = started(key(app, KeyCode::Char('f')))
        else {
            panic!("f did not read the list");
        };
        app.apply(EffectResult::Financials {
            generation,
            company_id,
            response: served(list()),
        });
        let Effect::Statement { generation, .. } = started(key(app, KeyCode::Enter)) else {
            panic!("Enter did not read the statement");
        };
        app.apply(EffectResult::Statement {
            generation,
            financial_id: INCOME_ID.parse().unwrap(),
            response: served(statement()),
        });
        assert_eq!(app.route, Route::Statement);
    }

    /// A refusal reported after Esc cancelled its read still withdraws what
    /// the read's refusal would: the order of the report and the key does
    /// not matter.
    #[test]
    fn a_refusal_reported_after_esc_still_withdraws() {
        for status in [401, 403, 404, 451] {
            let mut app = financials_app();
            statement_shown(&mut app);
            let Effect::Statement { generation, .. } = started(key(&mut app, KeyCode::Char('r')))
            else {
                panic!("r did not read the statement again");
            };
            assert!(matches!(key(&mut app, KeyCode::Esc), AppAction::Cancel));
            assert!(app.statement.as_ref().unwrap().statement.served().is_some());
            app.apply_refusal(generation, status);
            let statement_served = app
                .statement
                .as_ref()
                .is_some_and(|view| view.statement.served().is_some());
            assert!(!statement_served, "{status}: the statement is still served");
            assert!(
                app.financials.is_none(),
                "{status}: the list is still cached"
            );
            assert_eq!(
                app.notice.as_deref(),
                Some(format!("request cancelled · refused with HTTP {status}").as_str())
            );
        }
    }

    /// A refusal of a read that was cancelled and replaced by a newer one
    /// withdraws too, and the newer read's status line stays; the same
    /// status reported again changes nothing.
    #[test]
    fn a_refusal_of_a_replaced_read_withdraws_once() {
        let mut app = financials_app();
        statement_shown(&mut app);
        let Effect::Statement { generation, .. } = started(key(&mut app, KeyCode::Char('r')))
        else {
            panic!("r did not read the statement again");
        };
        // A pending read takes no other read: Esc cancels it, `r` starts the
        // newer one.
        assert!(matches!(key(&mut app, KeyCode::Esc), AppAction::Cancel));
        let Effect::Statement {
            generation: newer, ..
        } = started(key(&mut app, KeyCode::Char('r')))
        else {
            panic!("r did not start the newer read");
        };
        assert_ne!(generation, newer);
        let notice = app.notice.clone();
        app.apply_refusal(generation, 403);
        assert!(app.statement.is_none() && app.financials.is_none());
        assert_eq!(app.route, Route::Detail);
        assert_eq!(app.notice, notice, "the newer read's status line");
        assert!(app.loading, "the newer read stays pending");
        app.route = Route::Search;
        app.apply_refusal(generation, 403);
        assert_eq!(app.route, Route::Search, "the same status applied twice");
    }

    /// A statement refresh refused with 403 on its first attempt and served
    /// on the retry: the refusal dropped the list while the read was
    /// pending, the served statement is shown, and Back reads the list
    /// again before any of it is shown.
    #[test]
    fn a_served_retry_after_a_refusal_reads_the_parent_again() {
        use crate::tui::app::financial_fixtures::{statement, COMPANY_ID, INCOME_ID};
        use crate::tui::app::ownership_fixtures::served;

        let mut app = financials_app();
        statement_shown(&mut app);
        let Effect::Statement { generation, .. } = started(key(&mut app, KeyCode::Char('r')))
        else {
            panic!("r did not read the statement again");
        };
        app.apply_refusal(generation, 403);
        assert!(app.loading && app.financials.is_none() && app.statement.is_none());
        assert_eq!(app.route, Route::Detail);
        assert_eq!(
            app.notice.as_deref(),
            Some("refused with HTTP 403; loading financial statement…")
        );
        app.apply(EffectResult::Statement {
            generation,
            financial_id: INCOME_ID.parse().unwrap(),
            response: served(statement()),
        });
        assert_eq!(app.route, Route::Statement);
        assert_eq!(
            app.list_withheld.as_ref().map(CompanyId::as_str),
            Some(COMPANY_ID)
        );
        let Effect::Financials { company_id, .. } = started(key(&mut app, KeyCode::Esc)) else {
            panic!("Back did not read the list again");
        };
        assert_eq!(company_id.as_str(), COMPANY_ID);
    }

    /// A status that is no refusal is never reported; a refusal of a read
    /// the view does not know (older than the reads it keeps) is ignored.
    #[test]
    fn a_refusal_of_an_unknown_read_is_ignored() {
        let mut app = financials_app();
        statement_shown(&mut app);
        app.apply_refusal(u64::MAX, 403);
        assert!(app.statement.is_some() && app.financials.is_some());
        assert_eq!(app.route, Route::Statement);
    }

    /// A caller check refused with 401 shows the authentication screen while
    /// its read runs, where its final answer appears: the one opened with
    /// `a` and the one made at start alike. A served retry then shows the
    /// caller there, not a company screen with no company.
    #[test]
    fn a_caller_check_refused_early_keeps_its_own_screen() {
        for show_auth in [true, false] {
            let mut app = financials_app();
            statement_shown(&mut app);
            let Effect::Caller { generation } = started(app.start_caller_lookup(show_auth)) else {
                panic!("no caller check started");
            };
            app.apply_refusal(generation, 401);
            assert!(app.detail.is_none() && app.financials.is_none() && app.statement.is_none());
            assert_eq!(app.route, Route::Auth, "a check opened with a: {show_auth}");
        }
    }

    /// A fact opened from its line, refreshed, refused with 403 and then
    /// with 451 on the retry, and cancelled with Esc before the read ends:
    /// Back reads the statement the refusal withdrew again.
    #[test]
    fn a_fact_refused_twice_then_cancelled_reads_its_statement_on_back() {
        use crate::tui::app::financial_fixtures::fact;
        use crate::tui::app::ownership_fixtures::served;

        let mut app = financials_app();
        statement_shown(&mut app);
        assert!(matches!(key(&mut app, KeyCode::Enter), AppAction::None));
        let Effect::FinancialFact {
            generation,
            fact_id,
        } = started(key(&mut app, KeyCode::Enter))
        else {
            panic!("Enter did not read the fact");
        };
        app.apply(EffectResult::FinancialFact {
            generation,
            fact_id,
            response: served(fact()).map(Box::new),
        });
        assert_eq!(app.route, Route::Evidence);
        let generation = started(key(&mut app, KeyCode::Char('r'))).generation();
        app.apply_refusal(generation, 403);
        app.apply_refusal(generation, 451);
        assert!(matches!(key(&mut app, KeyCode::Esc), AppAction::Cancel));
        let Effect::Statement { .. } = started(key(&mut app, KeyCode::Esc)) else {
            panic!("Back did not read the statement the refusal withdrew");
        };
    }

    #[test]
    fn a_later_withheld_status_replaces_the_prior_failure_details() {
        for help in [false, true] {
            let mut app = financials_app();
            statement_shown(&mut app);
            let generation = started(key(&mut app, KeyCode::Char('r'))).generation();
            app.apply_refusal(generation, 403);
            key(&mut app, KeyCode::F(2));
            assert_eq!(app.overlay, Some(Overlay::Details(Details::Failure)));
            if help {
                key(&mut app, KeyCode::F(1));
            }
            app.apply_refusal(generation, 451);
            assert!(app.failure.is_none(), "F2 still has the preceding 403");
            if help {
                assert_eq!(app.overlay, Some(Overlay::Help));
                key(&mut app, KeyCode::Esc);
            }
            assert!(app.overlay.is_none());
            key(&mut app, KeyCode::F(2));
            assert!(app.overlay.is_none());
            assert!(app.loading);
            assert_eq!(app.route, Route::Statement);
        }
    }

    /// A refusal pending in the view shows no request ID of an earlier
    /// read; a fact refused and then served on the retry keeps the column
    /// its freshly served trace gives it.
    #[test]
    fn a_pending_refusal_shows_no_earlier_request_id_and_a_served_retry_keeps_its_column() {
        use crate::tui::app::financial_fixtures::fact;
        use crate::tui::app::ownership_fixtures::served;

        let mut app = financials_app();
        statement_shown(&mut app);
        assert!(
            app.request_id.is_some(),
            "the served statement's request ID"
        );
        let generation = started(key(&mut app, KeyCode::Char('r'))).generation();
        app.apply_refusal(generation, 451);
        assert_eq!(
            app.request_id, None,
            "the refusal shows the served statement's request ID"
        );

        let mut app = financials_app();
        statement_shown(&mut app);
        assert!(matches!(key(&mut app, KeyCode::Enter), AppAction::None));
        let Effect::FinancialFact {
            generation,
            fact_id,
        } = started(key(&mut app, KeyCode::Enter))
        else {
            panic!("Enter did not read the fact");
        };
        app.apply(EffectResult::FinancialFact {
            generation,
            fact_id,
            response: served(fact()).map(Box::new),
        });
        assert_eq!(app.fact_evidence.as_ref().unwrap().column, "own period");
        let Effect::FinancialFact {
            generation,
            fact_id,
        } = started(key(&mut app, KeyCode::Char('r')))
        else {
            panic!("r did not read the fact again");
        };
        app.apply_refusal(generation, 403);
        app.apply(EffectResult::FinancialFact {
            generation,
            fact_id,
            response: served(fact()).map(Box::new),
        });
        assert_eq!(app.route, Route::Evidence);
        assert_eq!(
            app.fact_evidence.as_ref().unwrap().column,
            "own period",
            "the served retry's column"
        );
    }

    /// The view's loop over a client it never reaches: these tests put on
    /// the loop's queue what each read's response would have reported.
    fn view_loop() -> crate::tui::Effects {
        let config = crate::config::EffectiveConfig {
            profile: "test".to_owned(),
            api_base_url: url::Url::parse("http://127.0.0.1:9/").unwrap(),
            output: crate::config::OutputFormat::Table,
            timeout: std::time::Duration::from_secs(10),
            no_color: true,
            workspace: None,
            credential_ref: None,
            credential: None,
            config_path: std::path::PathBuf::from("/test/config.toml"),
            warnings: Vec::new(),
        };
        crate::tui::Effects::new(crate::client::CoragridClient::new(&config).unwrap())
    }

    /// Runs a test of the loop where the loop runs its reads, which never
    /// get to run: the test yields nothing to them.
    async fn on_the_view_thread(test: impl FnOnce()) {
        tokio::task::LocalSet::new()
            .run_until(async { test() })
            .await;
    }

    /// A key, as the loop takes it from the terminal.
    fn press(app: &mut App, effects: &mut crate::tui::Effects, code: KeyCode) {
        let key = crossterm::event::Event::Key(KeyEvent::new(code, KeyModifiers::NONE));
        crate::tui::handle_input(app, effects, key);
    }

    /// A read reports a refusal status: its status line has arrived.
    fn report(effects: &crate::tui::Effects, generation: u64, status: u16) {
        let refusal = crate::tui::effect::EffectEvent::Refusal { generation, status };
        effects.sender.send(refusal).unwrap();
    }

    /// The loop takes each event on its queue in turn.
    fn deliver(app: &mut App, effects: &mut crate::tui::Effects) {
        while let Ok(event) = effects.receiver.try_recv() {
            effects.apply(app, event);
        }
    }

    /// A statement refresh has reported its 403 when Esc cancels it, and
    /// eight more reads replace it before the loop takes its queue: the
    /// refusal still withdraws the statement and the list. The loop applies
    /// what a read reported before it acts on a key, so no number of later
    /// reads loses it.
    #[tokio::test]
    async fn a_refusal_reported_before_eight_replacing_reads_withdraws() {
        on_the_view_thread(|| {
            let (mut app, mut effects) = (financials_app(), view_loop());
            statement_shown(&mut app);
            press(&mut app, &mut effects, KeyCode::Char('r'));
            report(&effects, app.generation, 403);
            for _ in 0..STARTED_READS_KEPT {
                press(&mut app, &mut effects, KeyCode::Esc);
                press(&mut app, &mut effects, KeyCode::Char('r'));
            }
            deliver(&mut app, &mut effects);
            assert!(
                app.statement.is_none(),
                "the refused statement is still shown"
            );
            assert!(
                app.financials.is_none(),
                "the list above it is still cached"
            );
        })
        .await;
    }

    /// A list refresh has reported its 451 when `/` leaves the list for the
    /// query: the refusal does not open the list again over the query.
    #[tokio::test]
    async fn a_list_refusal_reported_before_slash_keeps_the_query() {
        on_the_view_thread(|| {
            let (mut app, mut effects) = (financials_app(), view_loop());
            statement_shown(&mut app);
            press(&mut app, &mut effects, KeyCode::Esc);
            assert_eq!(app.route, Route::Financials);
            press(&mut app, &mut effects, KeyCode::Char('r'));
            report(&effects, app.generation, 451);
            press(&mut app, &mut effects, KeyCode::Char('/'));
            deliver(&mut app, &mut effects);
            assert_eq!(
                app.route,
                Route::Search,
                "the refusal opened the list the query had left"
            );
        })
        .await;
    }

    /// A statement refresh has reported its 403 when Esc and `r` replace
    /// it: the list that refusal withdrew is read again before any screen
    /// shows it, also when the replacing read is served.
    #[tokio::test]
    async fn a_statement_refusal_reported_before_its_replacement_still_owes_the_list() {
        use crate::tui::app::financial_fixtures::{statement, INCOME_ID};
        use crate::tui::app::ownership_fixtures::served;

        on_the_view_thread(|| {
            let (mut app, mut effects) = (financials_app(), view_loop());
            statement_shown(&mut app);
            press(&mut app, &mut effects, KeyCode::Char('r'));
            report(&effects, app.generation, 403);
            press(&mut app, &mut effects, KeyCode::Esc);
            press(&mut app, &mut effects, KeyCode::Char('r'));
            let statement_read = app.started_reads.back().is_some_and(|read| {
                read.generation == app.generation && matches!(read.kind, ReadKind::Statement(_))
            });
            if app.loading && statement_read {
                let done = EffectResult::Statement {
                    generation: app.generation,
                    financial_id: INCOME_ID.parse().unwrap(),
                    response: served(statement()),
                };
                effects
                    .sender
                    .send(crate::tui::effect::EffectEvent::Done(Box::new(done)))
                    .unwrap();
            }
            deliver(&mut app, &mut effects);
            for _ in 0..4 {
                let generation = app.generation;
                press(&mut app, &mut effects, KeyCode::Esc);
                if app.route == Route::Financials && app.financials.is_none() {
                    assert!(
                        app.generation > generation && app.loading,
                        "Back showed the withdrawn list without reading it"
                    );
                }
            }
        })
        .await;
    }

    /// An older refresh has reported its 451 when Esc and `r` replace it,
    /// and the newer one then reports a 403: the newer refusal decides the
    /// screen. (One queue on one thread keeps a read's reports ahead of
    /// those of a read started after it.)
    #[tokio::test]
    async fn the_newer_reads_refusal_decides_the_screen() {
        on_the_view_thread(|| {
            let (mut app, mut effects) = (financials_app(), view_loop());
            statement_shown(&mut app);
            press(&mut app, &mut effects, KeyCode::Char('r'));
            let older = app.generation;
            report(&effects, older, 451);
            press(&mut app, &mut effects, KeyCode::Esc);
            press(&mut app, &mut effects, KeyCode::Char('r'));
            assert_ne!(app.generation, older, "r did not read the statement again");
            report(&effects, app.generation, 403);
            deliver(&mut app, &mut effects);
            assert_eq!(app.route, Route::Detail, "the older 451's screen");
            assert!(app.statement.is_none() && app.financials.is_none());
        })
        .await;
    }

    /// A served retry after a 403, and the same 403 reported once more after
    /// it: the served statement stays.
    #[tokio::test]
    async fn a_refusal_repeated_after_its_served_retry_keeps_the_statement() {
        use crate::tui::app::financial_fixtures::{statement, INCOME_ID};
        use crate::tui::app::ownership_fixtures::served;

        on_the_view_thread(|| {
            let (mut app, mut effects) = (financials_app(), view_loop());
            statement_shown(&mut app);
            press(&mut app, &mut effects, KeyCode::Char('r'));
            let generation = app.generation;
            report(&effects, generation, 403);
            let done = EffectResult::Statement {
                generation,
                financial_id: INCOME_ID.parse().unwrap(),
                response: served(statement()),
            };
            effects
                .sender
                .send(crate::tui::effect::EffectEvent::Done(Box::new(done)))
                .unwrap();
            report(&effects, generation, 403);
            deliver(&mut app, &mut effects);
            assert_eq!(app.route, Route::Statement);
            assert!(app.statement.as_ref().unwrap().statement.served().is_some());
        })
        .await;
    }
}
