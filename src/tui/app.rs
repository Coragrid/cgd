use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
use unicode_segmentation::UnicodeSegmentation;

use crate::client::{
    ApiResponse, BeneficialOwnerResource, CallerResource, CompanyBeneficialOwnerPage,
    CompanyFilters, CompanyId, CompanyInclude, CompanyOfficerPage, CompanyOwnershipInterestPage,
    CompanyResource, CompanyStatus, DocumentId, DocumentResource, OwnershipInterest,
    OwnershipListItem, OwnershipStatement, ResolveCompanyRequest, SearchCompaniesRequest,
};
use crate::tui::effect::{Effect, EffectResult, UiFailure};

pub const DOCUMENT_FIELD_COUNT: usize = 16;
/// The public maximum of a holder or beneficial-owner list, which the TUI
/// requests.
pub const OWNERSHIP_LIST_LIMIT: u16 = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Search,
    Detail,
    Officers,
    Identifiers,
    Ownership,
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
            Self::Document => "document",
            Self::Auth => "auth",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overlay {
    Help,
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
                    self.overlay = None;
                    AppAction::None
                }
                _ => AppAction::None,
            };
        }

        if event.code == KeyCode::F(1) {
            self.overlay = Some(Overlay::Help);
            return AppAction::None;
        }

        if event.code == KeyCode::Esc {
            return self.back();
        }

        if self.route == Route::Search && self.focus == Focus::Query {
            return self.handle_query_key(event);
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
                self.route = Route::Search;
                self.focus = Focus::Query;
                self.query_cursor = self.query.len();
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
            KeyCode::Char('o') if self.route == Route::Detail => self.open_officers(),
            KeyCode::Char('h') if self.route == Route::Detail => self.open_ownership(),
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
        if self.overlay.is_some() {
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
        self.loading = false;
        self.request_id = result.request_id().map(str::to_owned);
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
                self.officers = None;
                self.ownership = None;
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
                    let message = "invalid search limit configuration or capability".to_owned();
                    self.caller = CallerState::Failed(message.clone());
                    self.route = Route::Auth;
                    self.notice = Some(format!("failed: {message}"));
                }
            }
            EffectResult::Search {
                response: Err(error),
                ..
            }
            | EffectResult::Resolve {
                response: Err(error),
                ..
            }
            | EffectResult::Company {
                response: Err(error),
                ..
            }
            | EffectResult::Officers {
                response: Err(error),
                ..
            }
            | EffectResult::Document {
                response: Err(error),
                ..
            } => {
                self.request_id = error.request_id.clone();
                self.notice = Some(format!("failed: {}", error.message));
            }
            EffectResult::Caller {
                response: Err(error),
                ..
            } => {
                self.request_id = error.request_id.clone();
                self.caller = CallerState::Failed(error.message.clone());
                self.route = Route::Auth;
                self.notice = Some(format!("failed: {}", error.message));
            }
        }
    }

    /// A 403 locks its list and the view opens; any other refusal fails the
    /// load as an officers failure does, leaving the current view in place.
    fn apply_ownership(
        &mut self,
        company_id: CompanyId,
        holders: Result<ApiResponse<CompanyOwnershipInterestPage>, UiFailure>,
        owners: Result<ApiResponse<CompanyBeneficialOwnerPage>, UiFailure>,
    ) {
        let (owners, holders) = match (ownership_list(owners), ownership_list(holders)) {
            (Ok(owners), Ok(holders)) => (owners, holders),
            (Err(error), _) | (_, Err(error)) => {
                self.notice = Some(format!("failed: {}", error.message));
                // The refusal shown, not a locked list's 403.
                self.request_id = error.request_id;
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
        match self.route {
            Route::Ownership if self.ownership_fields.is_some() => self.ownership_fields = None,
            Route::Officers | Route::Identifiers | Route::Ownership => self.route = Route::Detail,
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
        self.notice = Some(effect.running_label().to_owned());
        AppAction::Start(Box::new(effect))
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
    /// refusal fails the load as an officers failure does and leaves the
    /// current view as it was.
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
}
