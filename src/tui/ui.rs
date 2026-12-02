use ratatui::layout::{Alignment, Constraint, Direction, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Clear, List, ListItem, ListState, Paragraph, Row, Table, TableState, Wrap,
};
use ratatui::Frame;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::cli::ThemeArg;
use crate::client::{
    CompanyId, CompanyStatus, FactAssertion, FactResource, FinancialAccuracy, FinancialSource,
    FinancialStatementListPage, Holder, OwnershipComputation,
};
use crate::config::{display_origin, EffectiveConfig};
use crate::output::{
    accuracy_decimals, current_first, escape_terminal_controls, escape_terminal_text,
    evidence_locator, financial_evidence_fields, financial_fact_fields, financial_line_cell,
    financial_line_comparative, financial_line_value, financial_statement_row, legal_person_key,
    legal_person_state, ownership_share, short_percent, stated_key, statement_period,
    threshold_rule, voting_share, withheld_assertion, ImageLines,
};
use crate::tui::app::{
    line_facts, row_count, statement_count, App, CallerState, CompanyListItem, Details,
    FinancialAnswer, Focus, Overlay, OwnershipList, OwnershipRow, OwnershipView, Route,
    DOCUMENT_FIELD_COUNT,
};

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    accent: Color,
    good: Color,
    warn: Color,
    bad: Color,
    muted: Color,
    selected: Style,
}

impl Theme {
    pub fn from_argument(argument: ThemeArg) -> Self {
        match argument {
            ThemeArg::Dark => Self {
                accent: Color::LightBlue,
                good: Color::LightGreen,
                warn: Color::Yellow,
                bad: Color::LightRed,
                muted: Color::DarkGray,
                selected: Style::default()
                    .fg(Color::Black)
                    .bg(Color::LightBlue)
                    .add_modifier(Modifier::BOLD),
            },
            ThemeArg::Light => Self {
                accent: Color::Blue,
                good: Color::Green,
                warn: Color::Rgb(160, 100, 0),
                bad: Color::Red,
                muted: Color::Gray,
                selected: Style::default()
                    .fg(Color::White)
                    .bg(Color::Blue)
                    .add_modifier(Modifier::BOLD),
            },
            ThemeArg::Mono => Self {
                accent: Color::Reset,
                good: Color::Reset,
                warn: Color::Reset,
                bad: Color::Reset,
                muted: Color::Reset,
                selected: Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD),
            },
        }
    }
}

pub fn render(frame: &mut Frame<'_>, app: &mut App, theme: Theme, config: &EffectiveConfig) {
    let area = frame.area();
    if area.width < 60 || area.height < 12 {
        render_too_small(frame, area, theme);
        return;
    }
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(6),
        Constraint::Length(2),
    ])
    .areas(area);
    render_header(frame, header, app, theme, config);
    match app.route {
        Route::Search => render_search(frame, body, app, theme),
        Route::Detail => render_detail(frame, body, app, theme),
        Route::Officers => render_officers(frame, body, app, theme),
        Route::Identifiers => render_identifiers(frame, body, app, theme),
        Route::Ownership => render_ownership(frame, body, app, theme),
        Route::Financials => render_financials(frame, body, app, theme),
        Route::Statement => render_statement(frame, body, app, theme),
        Route::Line => render_line(frame, body, app, theme),
        Route::Evidence => render_evidence(frame, body, app, theme),
        Route::Document => render_document(frame, body, app, theme),
        Route::Auth => render_auth(frame, body, app, theme, config),
    }
    render_footer(frame, footer, app, theme);
    match app.overlay {
        Some(Overlay::Help) => render_help(frame, area, app.route, app.failure.is_some(), theme),
        Some(Overlay::Details(details)) => render_details(frame, area, app, details, theme),
        None => {}
    }
}

fn render_header(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &App,
    theme: Theme,
    config: &EffectiveConfig,
) {
    let (indicator, state, state_color) = if app.loading {
        (app.spinner(), "running", theme.warn)
    } else if app.terminal_focused {
        ("●", "ready", theme.good)
    } else {
        ("○", "unfocused", theme.muted)
    };
    let mut spans = vec![
        Span::styled(
            " CORAGRID ",
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("{}  ", app.route.label()),
            Style::default().fg(theme.muted),
        ),
    ];
    if area.width >= 100 {
        spans.extend([
            Span::raw("private markets made computable"),
            Span::styled(
                format!("  {}  ", display_origin(&config.api_base_url)),
                Style::default().fg(theme.muted),
            ),
        ]);
    }
    spans.extend([
        Span::styled(format!("{indicator} "), Style::default().fg(state_color)),
        Span::styled(state, Style::default().fg(state_color)),
    ]);
    let title = Line::from(spans);
    frame.render_widget(Paragraph::new(title), area);
}

fn render_search(frame: &mut Frame<'_>, area: Rect, app: &mut App, theme: Theme) {
    let [composer, content] =
        Layout::vertical([Constraint::Length(3), Constraint::Min(3)]).areas(area);
    let query_title = format!(
        " {} · Tab switches mode{} ",
        app.query_mode.label(),
        if app.focus == Focus::Query {
            " · editing"
        } else {
            ""
        }
    );
    let content_width = composer.width.saturating_sub(2);
    let (visible_query, cursor_column) =
        query_window(&app.query, app.query_cursor, usize::from(content_width));
    let query_line = if app.query.is_empty() {
        Line::styled(
            app.query_mode.placeholder(),
            Style::default().fg(theme.muted),
        )
    } else {
        Line::raw(visible_query)
    };
    let query = Paragraph::new(query_line)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(query_title)
                .border_style(if app.focus == Focus::Query {
                    Style::default().fg(theme.accent)
                } else {
                    Style::default().fg(theme.muted)
                }),
        )
        .style(Style::default());
    frame.render_widget(query, composer);
    if app.focus == Focus::Query && app.terminal_focused && app.overlay.is_none() {
        frame.set_cursor_position(Position::new(
            composer.x + 1 + cursor_column,
            composer.y + 1,
        ));
    }

    if app.query_mode == crate::tui::app::QueryMode::Document {
        frame.render_widget(
            Paragraph::new(vec![
                Line::styled(
                    "Permanent source document lookup",
                    Style::default()
                        .fg(theme.accent)
                        .add_modifier(Modifier::BOLD),
                ),
                Line::raw(""),
                Line::raw("Paste a doc_ ID and press Enter."),
                Line::raw(""),
                Line::raw("Only rights-qualified metadata is requested."),
                Line::raw("Document bytes, previews, and signed URLs are unavailable."),
            ])
            .block(Block::default().borders(Borders::ALL).title(" evidence "))
            .wrap(Wrap { trim: false }),
            content,
        );
    } else if content.width >= 100 {
        let [results, preview] =
            Layout::horizontal([Constraint::Percentage(46), Constraint::Percentage(54)])
                .areas(content);
        render_results(frame, results, app, theme);
        render_preview(frame, preview, app.selected(), theme);
    } else {
        render_results(frame, content, app, theme);
    }
}

fn render_results(frame: &mut Frame<'_>, area: Rect, app: &mut App, theme: Theme) {
    let items = app
        .results
        .iter()
        .map(|company| {
            let name = company.name.as_deref().unwrap_or("n/a");
            let country = company.country.as_deref().unwrap_or("--");
            let score = company
                .relevance
                .map(|score| format!(" {score:.3}"))
                .unwrap_or_default();
            ListItem::new(Line::from(vec![
                Span::styled(format!("{country:<2} "), Style::default().fg(theme.muted)),
                Span::raw(name),
                Span::styled(score, Style::default().fg(theme.muted)),
                Span::styled(
                    format!("  {}", company.id),
                    Style::default().fg(theme.accent),
                ),
            ]))
        })
        .collect::<Vec<_>>();
    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(" companies · {} ", app.results.len()))
                .border_style(if app.focus == Focus::Results {
                    Style::default().fg(theme.accent)
                } else {
                    Style::default().fg(theme.muted)
                }),
        )
        .highlight_symbol("› ")
        .highlight_style(theme.selected);
    let selected = if app.results.is_empty() {
        None
    } else {
        Some(app.selection.min(app.results.len() - 1))
    };
    let mut state = ListState::default().with_selected(selected);
    frame.render_stateful_widget(list, area, &mut state);
}

fn render_preview(
    frame: &mut Frame<'_>,
    area: Rect,
    company: Option<&CompanyListItem>,
    theme: Theme,
) {
    let Some(company) = company else {
        frame.render_widget(
            Paragraph::new("Submit a query, then select a company.")
                .block(Block::default().borders(Borders::ALL).title(" preview "))
                .style(Style::default().fg(theme.muted)),
            area,
        );
        return;
    };
    let mut lines = vec![
        field_line("ID", company.id.as_str(), theme.accent),
        field_line(
            "name",
            company.name.as_deref().unwrap_or("n/a"),
            Color::Reset,
        ),
        field_line(
            "country",
            company.country.as_deref().unwrap_or("n/a"),
            Color::Reset,
        ),
        field_line(
            "status",
            company.status.as_deref().unwrap_or("n/a"),
            // The object's category in its own colour; the string as before.
            match company.category.as_deref() {
                None | Some("active") => theme.good,
                Some("inactive") => theme.bad,
                Some(_) => Color::Reset,
            },
        ),
    ];
    if let Some(score) = company.relevance {
        lines.push(field_line(
            "relevance",
            &format!("{score:.4}"),
            Color::Reset,
        ));
    }
    if !company.match_reasons.is_empty() {
        lines.push(field_line(
            "matched by",
            &company.match_reasons.join(", "),
            Color::Reset,
        ));
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled(
        "Enter opens the canonical company profile.",
        Style::default().fg(theme.muted),
    ));
    frame.render_widget(
        Paragraph::new(lines)
            .block(Block::default().borders(Borders::ALL).title(" preview "))
            .wrap(Wrap { trim: false }),
        area,
    );
}

fn render_detail(frame: &mut Frame<'_>, area: Rect, app: &App, theme: Theme) {
    let Some(company) = app.detail.as_ref() else {
        frame.render_widget(
            Paragraph::new("No company loaded.")
                .block(Block::default().borders(Borders::ALL).title(" company ")),
            area,
        );
        return;
    };
    // Only a register's positive branch classification is worth a row.
    let branch = (company.branch == Some(true)).then(|| ("branch", "yes".to_owned()));
    // The object: its category, then its `local_name` in a row of its own;
    // the string as before.
    let (company_status, registry_status) = match company.company_status.as_ref() {
        Some(CompanyStatus::Object(status)) => (
            status.display_category().to_owned(),
            Some(("registry status", optional(status.local_name.as_deref()))),
        ),
        status => (optional(status.map(CompanyStatus::summary)), None),
    };
    let rows = [
        ("ID", company.id.to_string()),
        ("lifecycle", company.lifecycle.status.clone()),
        ("name", optional(company.name.as_deref())),
        ("country", optional(company.country_code.as_deref())),
        ("company status", company_status),
    ]
    .into_iter()
    .chain(registry_status)
    .chain([("company type", optional(company.company_type.as_deref()))])
    .chain(branch)
    .chain([
        ("industry", optional(company.industry.as_deref())),
        (
            "business model",
            optional(company.business_model.as_deref()),
        ),
        (
            "product category",
            optional(company.product_category.as_deref()),
        ),
        (
            "operating geography",
            optional(company.operating_geography.as_deref()),
        ),
        ("as of", optional(company.as_of_date.as_deref())),
    ])
    .map(|(label, value)| {
        Row::new([label.to_owned(), value]).style(if label == "ID" {
            Style::default().fg(theme.accent)
        } else {
            Style::default()
        })
    });
    let table = Table::new(rows, [Constraint::Length(22), Constraint::Min(20)])
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" canonical company "),
        )
        .column_spacing(2);
    if area.width >= 100 {
        let [profile, evidence] =
            Layout::horizontal([Constraint::Percentage(68), Constraint::Percentage(32)])
                .areas(area);
        frame.render_widget(table, profile);
        frame.render_widget(
            Paragraph::new(vec![
                Line::styled("Source-linked evidence", Style::default().fg(theme.accent)),
                Line::raw(""),
                Line::raw("Press o to inspect current source-attributed officers."),
                Line::raw("Press h for holders and beneficial owners."),
                Line::raw("Press f for financial statements."),
                Line::raw(""),
                Line::raw("Use Tab to select document mode and inspect a doc_ ID."),
                Line::raw(
                    "Open a statement line to inspect its fact evidence. \
                     Full document bytes remain governance-gated.",
                ),
            ])
            .block(Block::default().borders(Borders::ALL).title(" evidence "))
            .wrap(Wrap { trim: false }),
            evidence,
        );
    } else {
        frame.render_widget(table, area);
    }
}

/// The company's identifiers with their registrations, a view of its own
/// opened from the company view with `i`, so the company view keeps its
/// layout and every row stays reachable by scrolling. Ended registrations
/// follow the current ones and are muted. Below 100 columns the table keeps
/// scheme, scope, value and status and the selected row's registration is
/// shown beneath it.
fn render_identifiers(frame: &mut Frame<'_>, area: Rect, app: &App, theme: Theme) {
    let Some(company) = app.detail.as_ref() else {
        frame.render_widget(
            Paragraph::new("No company loaded.").block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" identifiers "),
            ),
            area,
        );
        return;
    };
    let identifiers = current_first(&company.identifiers);
    let title = format!(
        " identifiers · {} · {} ",
        identifiers.len(),
        company.name.as_deref().unwrap_or(company.id.as_str())
    );
    if identifiers.is_empty() {
        frame.render_widget(
            Paragraph::new("No identifiers are listed for this company.")
                .block(Block::default().borders(Borders::ALL).title(title)),
            area,
        );
        return;
    }
    let selected = app.identifier_selection.min(identifiers.len() - 1);
    let wide = area.width >= 100;
    let header = if wide {
        Row::new([
            "SCHEME", "SCOPE", "VALUE", "ROLE", "STATUS", "FROM", "TO", "SOURCE",
        ])
    } else {
        Row::new(["SCHEME", "SCOPE", "VALUE", "STATUS"])
    }
    .style(
        Style::default()
            .fg(theme.muted)
            .add_modifier(Modifier::BOLD),
    );
    let rows = identifiers.iter().map(|identifier| {
        let cells = if wide {
            vec![
                identifier.scheme.clone(),
                optional(identifier.country_scope.as_deref()),
                identifier.value.clone(),
                optional(identifier.role.as_deref()),
                optional(identifier.status.as_deref()),
                optional(identifier.valid_from.as_deref()),
                optional(identifier.valid_to.as_deref()),
                optional(identifier.source.as_deref()),
            ]
        } else {
            vec![
                identifier.scheme.clone(),
                optional(identifier.country_scope.as_deref()),
                identifier.value.clone(),
                optional(identifier.status.as_deref()),
            ]
        };
        Row::new(cells).style(if identifier.status.as_deref() == Some("ended") {
            Style::default().fg(theme.muted)
        } else {
            Style::default()
        })
    });
    let widths = if wide {
        vec![
            Constraint::Length(24),
            Constraint::Length(5),
            Constraint::Length(20),
            Constraint::Length(5),
            Constraint::Length(9),
            Constraint::Length(10),
            Constraint::Length(10),
            Constraint::Min(10),
        ]
    } else {
        vec![
            Constraint::Min(14),
            Constraint::Length(5),
            Constraint::Length(20),
            Constraint::Length(9),
        ]
    };
    let table = Table::new(rows, widths)
        .header(header)
        .block(Block::default().borders(Borders::ALL).title(title))
        .column_spacing(1)
        .row_highlight_style(theme.selected)
        .highlight_symbol("› ");
    let mut state = TableState::default().with_selected(Some(selected));
    if wide || area.height < 14 {
        frame.render_stateful_widget(table, area, &mut state);
        return;
    }
    let [list, registration] =
        Layout::vertical([Constraint::Min(5), Constraint::Length(7)]).areas(area);
    frame.render_stateful_widget(table, list, &mut state);
    let identifier = identifiers[selected];
    frame.render_widget(
        Paragraph::new(vec![
            field_line("role", &optional(identifier.role.as_deref()), Color::Reset),
            field_line(
                "status",
                &optional(identifier.status.as_deref()),
                Color::Reset,
            ),
            field_line(
                "valid from",
                &optional(identifier.valid_from.as_deref()),
                Color::Reset,
            ),
            field_line(
                "valid to",
                &optional(identifier.valid_to.as_deref()),
                Color::Reset,
            ),
            field_line(
                "source",
                &optional(identifier.source.as_deref()),
                Color::Reset,
            ),
        ])
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" registration "),
        ),
        registration,
    );
}

/// The company's beneficial owners and then its holders, a view of its own
/// opened from the company view with `h`: the declared and computed owners,
/// the interests, then the holder statements as written, which are not facts.
/// The selected row is shown beneath the list, with its `fact_id` when it is
/// an interest; a beneficial-owner row carries none, as the v1 API serves no
/// fact for it. Enter shows its fields on their own, scrolled, which is how a
/// terminal too short for the pane, or a pane too short for the fields,
/// reaches them. A list the credential may not read is shown locked. Below 100
/// columns the table keeps row, kind, name, share and votes, and the pane
/// names the rest.
fn render_ownership(frame: &mut Frame<'_>, area: Rect, app: &mut App, theme: Theme) {
    let Some(view) = app.ownership.as_ref() else {
        frame.render_widget(
            Paragraph::new("No ownership loaded.")
                .block(Block::default().borders(Borders::ALL).title(" ownership ")),
            area,
        );
        return;
    };
    let subject = app
        .detail
        .as_ref()
        .filter(|company| company.id == view.company_id)
        .and_then(|company| company.name.as_deref())
        .map_or_else(|| view.company_id.to_string(), escape_terminal_controls);
    if let (OwnershipList::Locked, OwnershipList::Locked) = (&view.owners, &view.holders) {
        render_ownership_locked(frame, area, &subject, theme);
        return;
    }
    let rows = view.rows();
    let title = format!(
        " ownership · {subject} · {} ",
        match (&view.owners, &view.holders) {
            (OwnershipList::Served(owners), OwnershipList::Served(holders)) => format!(
                "{} · {}",
                row_count(owners.data.len(), "beneficial-owner"),
                row_count(holders.data.len(), "holder")
            ),
            (OwnershipList::Served(owners), OwnershipList::Locked) => {
                row_count(owners.data.len(), "beneficial-owner")
            }
            (OwnershipList::Locked, _) => row_count(rows.len(), "holder"),
        }
    );
    let mut summary = vec![match &view.owners {
        OwnershipList::Served(page) => field_line(
            "computation",
            &computation_text(page.computation.as_ref()),
            Color::Reset,
        ),
        // The holders were served beside it. A withheld-row count, zero
        // included, marks a holder page served without ownership:read;
        // otherwise the screen knows only that the owners request returned
        // 403, which a fully scoped key can also receive.
        OwnershipList::Locked => field_line(
            "beneficial owners",
            if view
                .holders
                .served()
                .is_some_and(|page| page.withheld_natural_persons.is_some())
            {
                "locked: the key lacks ownership:read"
            } else {
                "locked: the request returned 403"
            },
            theme.warn,
        ),
    }];
    // Served beneficial owners establish both required scopes; the holders
    // request can still return 403.
    if let OwnershipList::Locked = view.holders {
        summary.push(field_line(
            "holders",
            "locked: the request returned 403",
            theme.warn,
        ));
    }
    // Each fact has a line of its own and fits the 37-cell value column of a
    // 60-column terminal, so none is cut.
    for (label, fact) in ownership_notes(view) {
        summary.push(field_line(label, &fact, theme.warn));
    }
    // Guidance follows the facts and is the first to give way: what a locked
    // holder list requires, which fits the value column at 80 columns.
    let facts = summary.len();
    if let OwnershipList::Locked = view.holders {
        summary.push(field_line(
            "holders require",
            "companies:read + (ownership:read or ownership:corporate)",
            theme.warn,
        ));
    }

    let selected = (!rows.is_empty()).then(|| app.ownership_selection.min(rows.len() - 1));
    if let (Some(index), Some(scroll)) = (selected, app.ownership_fields) {
        app.ownership_fields = Some(render_ownership_fields(
            frame,
            area,
            rows[index],
            Some(scroll),
            theme,
        ));
        return;
    }
    // One budget for the table wherever it is counted: its header and two
    // rows, or two lines for the message of an empty list; a one-row list
    // keeps the second row's line blank, so it lays out as a two-row list.
    const TABLE: usize = 3;
    // The list keeps its height whichever row is selected; the pane beneath
    // takes the rest, at least eight lines, the fact first. The pane opens
    // only where the list keeps its border, the facts and the table;
    // otherwise Enter shows the fields.
    let pane_fits = area.height >= 14 && area.height - 10 >= (2 + facts + TABLE) as u16;
    let [list_area, detail_area] = if selected.is_some() && pane_fits {
        let list_height = (2 + summary.len() + 1 + rows.len().max(TABLE - 1)) as u16;
        Layout::vertical([
            Constraint::Length(list_height.min(area.height - 10)),
            Constraint::Min(0),
        ])
        .areas(area)
    } else {
        [area, Rect::default()]
    };

    let mut block = Block::default().borders(Borders::ALL).title(title);
    if selected.is_some() && detail_area.height == 0 {
        block = block.title_bottom(Line::from(ALL_FIELDS_HINT).right_aligned());
    }
    let inner = block.inner(list_area);
    frame.render_widget(block, list_area);
    // The summary gives way to the rows on the smallest terminals: the
    // guidance first, then the facts, which show together or not at all.
    let summary_height = [summary.len(), facts]
        .into_iter()
        .find(|lines| inner.height >= (lines + TABLE) as u16)
        .unwrap_or(0) as u16;
    summary.truncate(usize::from(summary_height));
    let [summary_area, table_area] =
        Layout::vertical([Constraint::Length(summary_height), Constraint::Min(0)]).areas(inner);
    frame.render_widget(Paragraph::new(summary), summary_area);
    if rows.is_empty() {
        frame.render_widget(
            Paragraph::new("No beneficial owner or holder rows are served for this company.")
                .style(Style::default().fg(theme.muted))
                .wrap(Wrap { trim: false }),
            table_area,
        );
        return;
    }

    let wide = area.width >= 100;
    let header = if wide {
        Row::new([
            "ROW",
            "KIND",
            "NAME",
            "ID OR KEY",
            "SHARE",
            "VOTES",
            "THRESHOLD",
        ])
    } else {
        Row::new(["ROW", "KIND", "NAME", "SHARE", "VOTES"])
    }
    .style(
        Style::default()
            .fg(theme.muted)
            .add_modifier(Modifier::BOLD),
    );
    let table_rows = rows.iter().map(|row| {
        let [kind, label, name, key, share, votes, threshold] = ownership_cells(*row);
        let cells = if wide {
            vec![kind, label, name, key, share, votes, threshold]
        } else {
            vec![kind, label, name, share, votes]
        };
        Row::new(cells)
    });
    let widths = if wide {
        vec![
            Constraint::Length(9),
            Constraint::Length(14),
            Constraint::Min(16),
            Constraint::Length(29),
            Constraint::Length(7),
            Constraint::Length(7),
            Constraint::Length(9),
        ]
    } else {
        vec![
            Constraint::Length(9),
            Constraint::Length(14),
            Constraint::Min(12),
            Constraint::Length(7),
            Constraint::Length(7),
        ]
    };
    let table = Table::new(table_rows, widths)
        .header(header)
        .column_spacing(1)
        .row_highlight_style(theme.selected)
        .highlight_symbol("› ");
    let mut state = TableState::default().with_selected(selected);
    frame.render_stateful_widget(table, table_area, &mut state);

    if let Some(index) = selected
        && detail_area.height > 0
    {
        render_ownership_fields(frame, detail_area, rows[index], None, theme);
    }
}

/// Where the selected row's fields do not all show, the key that shows them.
const ALL_FIELDS_HINT: &str = " Enter: all fields ";

/// The selected row's fields in a pane. Beneath the list (`scroll` is `None`)
/// a pane that cuts them short names Enter; on their own they are scrolled by
/// `scroll` lines, clamped to the fields there are, and the pane says which
/// lines show. Returns the scroll used.
fn render_ownership_fields(
    frame: &mut Frame<'_>,
    area: Rect,
    row: OwnershipRow<'_>,
    scroll: Option<usize>,
    theme: Theme,
) -> usize {
    let lines = ownership_detail(row, theme);
    let title = match row {
        OwnershipRow::Owner(owner) => format!(
            " selected · {} beneficial owner ",
            escape_terminal_controls(&owner.kind)
        ),
        OwnershipRow::Interest(_) => " selected · interest ".to_owned(),
        OwnershipRow::Statement(_) => " selected · holder statement ".to_owned(),
    };
    let total = lines.len();
    let shown = usize::from(area.height.saturating_sub(2));
    let first = scroll.unwrap_or(0).min(total.saturating_sub(shown));
    let hint = match scroll {
        Some(_) => Some(format!(
            " {}–{} of {total} · Esc list ",
            first + 1,
            (first + shown).min(total)
        )),
        None => (total > shown).then(|| ALL_FIELDS_HINT.to_owned()),
    };
    let mut block = Block::default().borders(Borders::ALL).title(title);
    if let Some(hint) = hint {
        block = block.title_bottom(Line::from(hint).right_aligned());
    }
    frame.render_widget(
        Paragraph::new(lines)
            .block(block)
            .scroll((u16::try_from(first).unwrap_or(u16::MAX), 0)),
        area,
    );
    first
}

/// Both list requests returned 403. The view opens from a successful
/// company read. Each list's requirements come first, so that all three
/// scopes show at the 60 × 12 minimum.
fn render_ownership_locked(frame: &mut Frame<'_>, area: Rect, subject: &str, theme: Theme) {
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(vec![
                Span::styled(
                    "Locked",
                    Style::default().fg(theme.warn).add_modifier(Modifier::BOLD),
                ),
                Span::raw(": both ownership requests returned 403."),
            ]),
            Line::raw(
                "Holders need companies:read and either ownership:read or ownership:corporate.",
            ),
            Line::raw("Beneficial owners need companies:read and ownership:read."),
            Line::raw(
                "Without ownership:read, ownership:corporate serves only the legal-person \
                 interests and the statements.",
            ),
            Line::raw(""),
            Line::styled(
                "ownership:read is granted by contract. r retries · Esc returns to the company.",
                Style::default().fg(theme.muted),
            ),
        ])
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(" ownership · {subject} ")),
        )
        .wrap(Wrap { trim: false }),
        area,
    );
}

/// The last computation run, with the meaning of a state that is easy to
/// misread: `not_found` is no finding that the company has no owner.
fn computation_text(computation: Option<&OwnershipComputation>) -> String {
    let Some(computation) = computation else {
        return "none: no run has processed this company yet".to_owned();
    };
    let state = match computation.state.as_str() {
        "not_found" => "not_found (no computed owner is served; not a finding of no owner)",
        "unavailable" => "unavailable (no single jurisdiction or no threshold rule)",
        state => state,
    };
    escape_terminal_controls(&format!(
        "{state} · {} · {}",
        computation.computed_at, computation.policy_version
    ))
}

/// Rows left beyond each page and the natural-person rows a holder page
/// served without ownership:read leaves out, one labelled line each. The
/// line above them already says when the key lacks ownership:read.
fn ownership_notes(view: &OwnershipView) -> Vec<(&'static str, String)> {
    let holders = view.holders.served();
    let holders_more = holders.is_some_and(|page| page.has_more);
    let mut notes = Vec::new();
    // One request reads each list at the public maximum; no page follows.
    if let Some(page) = holders.filter(|page| page.has_more) {
        notes.push((
            "note",
            format!("more than {}", row_count(page.data.len(), "holder")),
        ));
    }
    if let Some(page) = view.owners.served().filter(|page| page.has_more) {
        notes.push((
            "note",
            format!(
                "more than {}",
                row_count(page.data.len(), "beneficial-owner")
            ),
        ));
    }
    if let Some(withheld) = holders.and_then(|page| page.withheld_natural_persons) {
        // Exact only while nothing was cut.
        let at_least = if holders_more { "at least " } else { "" };
        notes.push((
            "withheld",
            format!(
                "{at_least}{}",
                row_count(
                    usize::try_from(withheld).unwrap_or(usize::MAX),
                    "natural-person"
                )
            ),
        ));
    }
    notes
}

/// Row, kind, name, ID or key, share, votes and threshold, as the
/// `companies ownership` and `companies beneficial-owners` tables print them.
fn ownership_cells(row: OwnershipRow<'_>) -> [String; 7] {
    let cells = match row {
        OwnershipRow::Owner(owner) => [
            "owner".to_owned(),
            owner.kind.clone(),
            optional(owner.person.name.as_deref()),
            owner.person.id.clone(),
            short_percent(owner.ownership_percent.as_deref().unwrap_or("n/a")).to_owned(),
            String::new(),
            owner
                .threshold
                .as_ref()
                .map_or_else(|| "n/a".to_owned(), threshold_rule),
        ],
        OwnershipRow::Interest(interest) => {
            let (kind, name, key) = match &interest.holder {
                Holder::NaturalPerson(person) => {
                    ("person", person.name.as_deref(), person.id.clone())
                }
                Holder::LegalPerson(unit) => (
                    legal_person_state(unit),
                    unit.name.as_deref(),
                    legal_person_key(unit),
                ),
            };
            [
                "interest".to_owned(),
                kind.to_owned(),
                optional(name),
                key,
                ownership_share(&interest.holding),
                voting_share(&interest.holding),
                String::new(),
            ]
        }
        OwnershipRow::Statement(statement) => [
            "statement".to_owned(),
            "stated".to_owned(),
            optional(statement.stated.name.as_deref()),
            stated_key(statement.written_key.as_ref(), &statement.stated),
            ownership_share(&statement.holding),
            voting_share(&statement.holding),
            String::new(),
        ],
    };
    cells.map(|cell| escape_terminal_controls(&cell))
}

/// The selected row's fields, its `fact_id` first when it is an interest.
fn ownership_detail(row: OwnershipRow<'_>, theme: Theme) -> Vec<Line<'static>> {
    let line = |label: &str, value: &str| {
        field_line(label, &escape_terminal_controls(value), Color::Reset)
    };
    let text = |value: &Option<String>| value.as_deref().unwrap_or("n/a").to_owned();
    let list = |values: &[String]| {
        if values.is_empty() {
            "n/a".to_owned()
        } else {
            values.join(", ")
        }
    };
    let direct = |value: Option<bool>| match value {
        Some(true) => "yes",
        Some(false) => "no",
        None => "n/a",
    };
    match row {
        OwnershipRow::Owner(owner) => {
            let mut lines = vec![
                line("person", &text(&owner.person.name)),
                line("person ID", &owner.person.id),
                line("date of birth", &text(&owner.person.date_of_birth)),
                line("nationalities", &list(&owner.person.nationalities)),
                line("residence", &text(&owner.person.residence_country)),
                line(
                    "share",
                    short_percent(owner.ownership_percent.as_deref().unwrap_or("n/a")),
                ),
                line("basis", &text(&owner.control_basis)),
            ];
            // A computed owner is dated by its run (`computation.computed_at`),
            // not by valid time.
            match owner.threshold.as_ref() {
                Some(threshold) => lines.push(line("threshold", &threshold_rule(threshold))),
                None => lines.extend([
                    line("valid from", &text(&owner.valid_from)),
                    line("valid to", &text(&owner.valid_to)),
                ]),
            }
            lines.push(line("source", &owner.source.system));
            lines
        }
        OwnershipRow::Interest(interest) => {
            let mut lines = vec![
                field_line(
                    "fact",
                    &escape_terminal_controls(&interest.fact_id),
                    theme.accent,
                ),
                line("interest type", &interest.interest_type),
            ];
            match &interest.holder {
                Holder::NaturalPerson(person) => lines.extend([
                    line("holder", "person"),
                    line("name", &text(&person.name)),
                    line("person ID", &person.id),
                    line("date of birth", &text(&person.date_of_birth)),
                    line("nationalities", &list(&person.nationalities)),
                    line("residence", &text(&person.residence_country)),
                ]),
                Holder::LegalPerson(unit) => lines.extend([
                    line("holder", legal_person_state(unit)),
                    line("name", &text(&unit.name)),
                    line("ID or key", &legal_person_key(unit)),
                ]),
            }
            lines.extend([
                line("share", &ownership_share(&interest.holding)),
                line("votes", &voting_share(&interest.holding)),
                line("direct", direct(interest.holding.is_direct)),
                line("basis", &text(&interest.holding.control_basis)),
                line("valid from", &text(&interest.holding.valid_from)),
                line("valid to", &text(&interest.holding.valid_to)),
                line("source", &interest.source.system),
            ]);
            lines
        }
        OwnershipRow::Statement(statement) => {
            let written_key = statement.written_key.as_ref().map_or_else(
                || "n/a".to_owned(),
                |key| format!("{} {}", key.namespace, key.number),
            );
            vec![
                field_line(
                    "reason",
                    &escape_terminal_controls(&statement.reason),
                    theme.warn,
                ),
                line(
                    "statement",
                    "as written; attached to no registered unit, not a fact",
                ),
                line("stated name", &text(&statement.stated.name)),
                line("stated country", &text(&statement.stated.country)),
                line("register", &text(&statement.stated.register_label)),
                line("stated number", &text(&statement.stated.number)),
                line("written key", &written_key),
                line("interest type", &text(&statement.interest_type)),
                line("role label", &text(&statement.role_label)),
                line("share", &ownership_share(&statement.holding)),
                line("votes", &voting_share(&statement.holding)),
                line("direct", direct(statement.holding.is_direct)),
                line("valid from", &text(&statement.holding.valid_from)),
                line("valid to", &text(&statement.holding.valid_to)),
                line("observed", &text(&statement.observed_at)),
                line("source", &statement.source.system),
            ]
        }
    }
}

/// The company's financial statements, a view of its own opened from the
/// company view with `f`: newest first, with the cells `cgd financials
/// list` prints. The withheld count and a cut list are notes above the
/// table; a 451 is the view's own message. The selected statement's sources
/// are listed beneath the table where there is room, Tab shows the whole of
/// it at every size, and Enter opens it. Below 110 columns the table keeps
/// kind, scope, period and currency, and the lines beneath name the
/// statement and its comparison period.
fn render_financials(frame: &mut Frame<'_>, area: Rect, app: &App, theme: Theme) {
    let Some(view) = app.financials.as_ref() else {
        render_nothing_loaded(
            frame,
            area,
            " financials ",
            "No financial statements loaded.",
        );
        return;
    };
    let subject = company_subject(app, &view.company_id);
    let page = match (&view.list, view.list.refusal()) {
        (FinancialAnswer::Served(page), _) => page,
        (_, refusal) => {
            let (label, message) = refusal.unwrap_or_default();
            render_financial_restricted(
                frame,
                area,
                &format!(" financials · {subject} "),
                &label,
                "no statement of this company is served.",
                message,
                "r retries · Esc returns to the company.",
                view.stale,
                theme,
            );
            return;
        }
    };
    let mut block = Block::default().borders(Borders::ALL).title(format!(
        " financials · {subject} · {} ",
        statement_count(page.data.len(), page.has_more)
    ));
    if !page.data.is_empty() {
        block = block.title_bottom(Line::from(" Tab: details · Enter: statement ").right_aligned());
    }
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let inner = stale_label(frame, inner, view.stale, theme);
    let width = inner.width;
    let notes = financials_notes(page, width, theme);
    // The notes give way to the rows on the smallest terminals; Tab shows
    // them with the selected statement.
    let notes_height = if usize::from(inner.height) >= notes.len() + 3 {
        notes.len()
    } else {
        0
    };
    let [notes_area, table_area] =
        Layout::vertical([Constraint::Length(notes_height as u16), Constraint::Min(0)])
            .areas(inner);
    frame.render_widget(Paragraph::new(notes), notes_area);
    if page.data.is_empty() {
        frame.render_widget(
            Paragraph::new("No financial statements are served for this company.")
                .style(Style::default().fg(theme.muted))
                .wrap(Wrap { trim: false }),
            table_area,
        );
        return;
    }
    let wide = area.width >= 110;
    let rows = page
        .data
        .iter()
        .map(|item| {
            let [id, kind, scope, period, currency, comparative, _] = financial_statement_row(item);
            if wide {
                vec![id, kind, scope, period, currency, comparative]
            } else {
                vec![kind, scope, period, currency]
            }
        })
        .collect::<Vec<_>>();
    let columns: &[(&str, Fit)] = if wide {
        &[
            ("FINANCIAL ID", Fit::Whole),
            ("KIND", Fit::UpTo(16)),
            ("SCOPE", Fit::UpTo(7)),
            ("PERIOD", Fit::Whole),
            ("CURRENCY", Fit::Whole),
            ("COMPARATIVE", Fit::Rest(11)),
        ]
    } else {
        &[
            ("KIND", Fit::Rest(4)),
            ("SCOPE", Fit::UpTo(7)),
            ("PERIOD", Fit::Whole),
            ("CURRENCY", Fit::Whole),
        ]
    };
    let selected = app.financial_selection.min(rows.len() - 1);
    let item = &page.data[selected];
    let mut pane = Vec::new();
    if !wide {
        let [id, _, _, _, _, comparative, _] = financial_statement_row(item);
        pane.extend(field_lines("statement", &id, width, theme.accent));
        pane.extend(field_lines(
            "comparative period",
            &comparative,
            width,
            Color::Reset,
        ));
    }
    for source in &item.sources {
        pane.extend(field_lines(
            "source",
            &source_text(source),
            width,
            Color::Reset,
        ));
    }
    if let Some(standard) = item.header.accounting_standard.as_deref() {
        pane.extend(field_lines(
            "accounting standard",
            standard,
            width,
            Color::Reset,
        ));
    }
    let groups = [fit_rows(columns, rows, width, "STATEMENTS")];
    // The lines beneath show only where the table keeps its header and up
    // to three rows; Tab shows them at every size.
    let table_need = 1 + groups[0].rows.iter().map(Vec::len).sum::<usize>();
    let room = usize::from(table_area.height);
    let pane_fits = room >= 1 + table_need.saturating_sub(1).min(3) + 1 + pane.len();
    let table_height = if pane_fits {
        table_need.min(room - 1 - pane.len())
    } else {
        room
    };
    let [table_area, _, pane_area] = Layout::vertical([
        Constraint::Length(table_height as u16),
        Constraint::Length(u16::from(pane_fits)),
        Constraint::Min(0),
    ])
    .areas(table_area);
    app.page_rows.set(render_groups(
        frame,
        table_area,
        &groups,
        Some(selected),
        theme,
    ));
    if pane_fits {
        frame.render_widget(Paragraph::new(pane), pane_area);
    }
}

/// The list's notes: a redirect's two IDs, the withheld count and a cut
/// list.
fn financials_notes(
    page: &FinancialStatementListPage,
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    let mut notes = Vec::new();
    if page.requested_company_id != page.company_id {
        notes.extend(field_lines(
            "requested ID",
            page.requested_company_id.as_str(),
            width,
            Color::Reset,
        ));
        notes.extend(field_lines(
            "company ID",
            page.company_id.as_str(),
            width,
            theme.accent,
        ));
    }
    if let Some(withheld) = page.withheld_statements {
        let withheld = usize::try_from(withheld).unwrap_or(usize::MAX);
        notes.extend(field_lines(
            "withheld",
            &format!(
                "{}: none of their sources is cleared for financial values",
                statement_count(withheld, false)
            ),
            width,
            theme.warn,
        ));
    }
    if page.has_more {
        notes.extend(field_lines(
            "note",
            &format!(
                "{}; cgd financials list narrows by kind and year",
                statement_count(page.data.len(), true)
            ),
            width,
            theme.warn,
        ));
    }
    notes
}

/// A member document as one line: system, format, filing day, document.
fn source_text(source: &FinancialSource) -> String {
    format!(
        "{} · {} · filed {} · {}",
        source.source.system,
        source.format,
        source.filed_on.as_deref().unwrap_or("n/a"),
        source.document_id
    )
}

/// One statement, opened from the list with Enter: the header as key and
/// value lines, each source on a line, then one row per line with the key,
/// the catalog name, the wording as filed, the value and the comparison
/// column's value, exactly as served, then the keys the filing provably
/// does not state with their reason. The selection moves through the lines
/// and then the absent keys; Enter opens the selected line, or shows the
/// selected absent key whole. On a short terminal the header gives way
/// first; below 100 columns the table keeps key, filed wording and both
/// values, below 80 key and both values. A row whose amounts cannot share a
/// line is shown as its fields, stacked.
fn render_statement(frame: &mut Frame<'_>, area: Rect, app: &App, theme: Theme) {
    let Some(view) = app.statement.as_ref() else {
        render_nothing_loaded(frame, area, " statement ", "No financial statement loaded.");
        return;
    };
    let statement = match (&view.statement, view.statement.refusal()) {
        (FinancialAnswer::Served(statement), _) => statement,
        (_, refusal) => {
            let (label, message) = refusal.unwrap_or_default();
            render_financial_restricted(
                frame,
                area,
                &format!(" statement · {} ", view.financial_id),
                &label,
                "this statement is not served.",
                message,
                "r retries · Esc reads the statements again.",
                view.stale,
                theme,
            );
            return;
        }
    };
    let header = &statement.header;
    let rows = statement.line_items.len();
    let absent = &statement.absent_line_items;
    let selected = app
        .statement_selection
        .min((rows + absent.len()).saturating_sub(1));
    let block = Block::default()
        .borders(Borders::ALL)
        .title(format!(
            " statement · {} · {} · {} ",
            escape_terminal_text(&header.kind),
            escape_terminal_text(&statement_period(&header.period)),
            statement.id
        ))
        .title_bottom(
            Line::from(if selected < rows {
                " Enter: line "
            } else {
                " Enter: absent key "
            })
            .right_aligned(),
        );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let inner = stale_label(frame, inner, view.stale, theme);
    let inner = lifecycle_label(frame, inner, &statement.lifecycle.status, theme);
    let width = inner.width;
    let fiscal_year = header
        .fiscal_year
        .map_or_else(|| "n/a".to_owned(), |year| year.to_string());
    let currency = match header.accounting_standard.as_deref() {
        Some(standard) => format!("{} · {standard}", header.currency),
        None => header.currency.clone(),
    };
    let mut summary = Vec::new();
    let fields = [
        (
            "kind",
            format!(
                "{} · {} · {} {fiscal_year}",
                header.kind, header.reporting_scope, header.fiscal_period
            ),
        ),
        ("period", statement_period(&header.period)),
        (
            "comparative period",
            header
                .comparative_period
                .as_ref()
                .map_or_else(|| "n/a".to_owned(), statement_period),
        ),
        ("currency", currency),
    ];
    for (label, value) in fields {
        summary.extend(field_lines(label, &value, width, Color::Reset));
    }
    for source in &statement.sources {
        summary.extend(field_lines(
            "source",
            &source_text(source),
            width,
            Color::Reset,
        ));
    }

    let columns: &[(&str, Fit)] = if area.width >= 100 {
        &[
            ("KEY", Fit::UpTo(25)),
            ("NAME", Fit::UpTo(22)),
            ("LOCAL NAME", Fit::Rest(8)),
            ("VALUE", Fit::Whole),
            ("COMPARATIVE", Fit::Whole),
            ("EVIDENCE", Fit::UpTo(12)),
        ]
    } else if area.width >= 80 {
        &[
            ("KEY", Fit::UpTo(25)),
            ("LOCAL NAME", Fit::Rest(8)),
            ("VALUE", Fit::Whole),
            ("COMPARATIVE", Fit::Whole),
        ]
    } else {
        &[
            ("KEY", Fit::Rest(8)),
            ("VALUE", Fit::Whole),
            ("COMPARATIVE", Fit::Whole),
        ]
    };
    let cells = statement
        .line_items
        .iter()
        .map(|line| {
            let value = financial_line_cell(line);
            let comparative = financial_line_comparative(line).to_owned();
            let evidence = line
                .evidence
                .as_ref()
                .map_or_else(|| "n/a".to_owned(), evidence_locator);
            match columns.len() {
                6 => vec![
                    line.key.clone(),
                    line.name.clone(),
                    line.local_name.clone(),
                    value,
                    comparative,
                    evidence,
                ],
                4 => vec![
                    line.key.clone(),
                    line.local_name.clone(),
                    value,
                    comparative,
                ],
                _ => vec![line.key.clone(), value, comparative],
            }
        })
        .collect::<Vec<_>>();
    let mut groups = vec![fit_rows(columns, cells, width, "LINES")];
    if !absent.is_empty() {
        groups.push(fit_rows(
            &[
                ("ABSENT KEY", Fit::UpTo(25)),
                ("NAME", Fit::Rest(8)),
                ("REASON", Fit::Whole),
            ],
            absent
                .iter()
                .map(|absent| {
                    vec![
                        absent.key.clone(),
                        absent.name.clone(),
                        absent.reason.clone(),
                    ]
                })
                .collect(),
            width,
            "ABSENT KEYS",
        ));
    }
    // The rows keep their heading and up to three rows, and the absent keys
    // a row after their own heading; the header lines take what is left,
    // first lines first. The rows scroll through both groups.
    let height = usize::from(inner.height);
    let line_rows = groups[0].rows.iter().map(Vec::len).sum::<usize>();
    let absent_rows = groups
        .get(1)
        .map_or(0, |group| group.rows.iter().map(Vec::len).sum::<usize>());
    let rows_need = 1 + line_rows + if absent_rows > 0 { 2 + absent_rows } else { 0 };
    let rows_minimum = rows_need.min(1 + line_rows.min(3) + if absent_rows > 0 { 3 } else { 0 });
    let summary_height = if summary.len() + 1 + rows_need <= height {
        summary.len()
    } else {
        summary.len().min(height.saturating_sub(rows_minimum + 1))
    };
    summary.truncate(summary_height);
    let summary_rows = if summary_height > 0 {
        summary_height + 1
    } else {
        0
    };
    let [summary_area, rows_area] = Layout::vertical([
        Constraint::Length(summary_rows.min(height) as u16),
        Constraint::Min(0),
    ])
    .areas(inner);
    frame.render_widget(Paragraph::new(summary), summary_area);
    app.page_rows.set(render_groups(
        frame,
        rows_area,
        &groups,
        Some(selected),
        theme,
    ));
}

/// One line of the statement, opened with Enter: its wording, state, value
/// and accuracy and the selected fact's evidence reference, which scroll
/// with PgUp/PgDn and Home/End, then the facts it names (the own-period
/// value, the comparison column's value, each conflicting fact), which the
/// arrows select. Enter opens the selected fact's evidence; `r` reads the
/// statement again. Where the viewport is short, the facts keep the
/// selected one and the fields scroll in what is left.
fn render_line(frame: &mut Frame<'_>, area: Rect, app: &mut App, theme: Theme) {
    let (Some(view), Some(line)) = (app.statement.as_ref(), app.selected_line()) else {
        render_nothing_loaded(frame, area, " line ", "No statement line selected.");
        return;
    };
    let stale = view.stale;
    let served = view.statement.served();
    let currency = served.map_or("n/a", |statement| statement.header.currency.as_str());
    let lifecycle = served.map_or("active", |statement| statement.lifecycle.status.as_str());
    let (period, comparative_period) = served.map_or_else(
        || ("n/a".to_owned(), "n/a".to_owned()),
        |statement| {
            (
                statement_period(&statement.header.period),
                statement
                    .header
                    .comparative_period
                    .as_ref()
                    .map_or_else(|| "n/a".to_owned(), statement_period),
            )
        },
    );
    let facts = line_facts(line);
    let title = format!(
        " line · {} · {} ",
        escape_terminal_text(&line.key),
        view.financial_id
    );
    let state_color = if line.state == "conflicting" {
        theme.warn
    } else {
        Color::Reset
    };
    let width = area.width.saturating_sub(2);
    let fields = [
        ("key", line.key.clone(), Color::Reset),
        ("name", line.name.clone(), Color::Reset),
        ("local name", line.local_name.clone(), Color::Reset),
        (
            "local name language",
            line.local_name_language
                .clone()
                .unwrap_or_else(|| "n/a".to_owned()),
            Color::Reset,
        ),
        (
            "local name source",
            line.local_name_source.clone(),
            Color::Reset,
        ),
        ("line type", line.line_type.clone(), Color::Reset),
        ("state", line.state.clone(), state_color),
        ("value", financial_line_value(line).to_owned(), state_color),
        ("period", period, Color::Reset),
        (
            "accuracy",
            line.accuracy
                .as_ref()
                .map_or_else(|| "n/a".to_owned(), accuracy_text),
            Color::Reset,
        ),
        (
            "comparative",
            financial_line_comparative(line).to_owned(),
            Color::Reset,
        ),
        ("comparative period", comparative_period, Color::Reset),
        (
            "comparative accuracy",
            line.comparative.as_ref().map_or_else(
                || "n/a".to_owned(),
                |comparative| accuracy_text(&comparative.accuracy),
            ),
            Color::Reset,
        ),
        ("currency", currency.to_owned(), Color::Reset),
    ];
    let mut text = Vec::new();
    for (label, value, color) in fields {
        text.extend(field_lines(label, &value, width, color));
    }

    let selected = (!facts.is_empty()).then(|| app.line_fact_selection.min(facts.len() - 1));
    if let Some(index) = selected {
        text.push(Line::raw(""));
        match facts[index].evidence {
            Some(evidence) => {
                let image = evidence
                    .image
                    .as_ref()
                    .map_or("n/a", |image| image.status.as_str());
                // The register of the evidence document, from the
                // statement's sources; no fact is read for it.
                let system = served
                    .and_then(|statement| {
                        statement
                            .sources
                            .iter()
                            .find(|source| source.document_id == evidence.document_id)
                    })
                    .map_or("n/a", |source| source.source.system.as_str());
                for (label, value) in [
                    ("evidence", evidence.id.clone()),
                    ("kind", evidence.kind.clone()),
                    ("document", evidence.document_id.to_string()),
                    ("source system", system.to_owned()),
                    ("locator", evidence_locator(evidence)),
                    ("image", image.to_owned()),
                ] {
                    text.extend(field_lines(label, &value, width, Color::Reset));
                }
            }
            None => text.extend(field_lines(
                "evidence",
                "named by the fact; Enter shows it",
                width,
                theme.muted,
            )),
        }
    }
    let values = facts
        .iter()
        .map(|fact| {
            match fact.column {
                "own period" => line.value.clone(),
                "comparative" => line
                    .comparative
                    .as_ref()
                    .map(|comparative| comparative.value.clone()),
                _ => None,
            }
            .unwrap_or_else(|| "n/a".to_owned())
        })
        .collect::<Vec<_>>();
    // Every cell is whole; where column, value and fact ID do not fit side
    // by side, a fact's cells are stacked.
    let groups = (!facts.is_empty()).then(|| {
        [fit_rows(
            &[
                ("COLUMN", Fit::Whole),
                ("VALUE", Fit::Whole),
                ("FACT ID", Fit::Whole),
            ],
            facts
                .iter()
                .zip(values)
                .map(|(fact, value)| vec![fact.column.to_owned(), value, fact.fact_id.to_string()])
                .collect(),
            width,
            "FACTS",
        )]
    });

    let mut block = Block::default().borders(Borders::ALL).title(title);
    if !facts.is_empty() {
        block = block.title_bottom(Line::from(" Enter: evidence ").right_aligned());
    }
    let inner = block.inner(area);
    let inner_after_label = {
        // The label lines are drawn once the block is.
        let mut rest = inner;
        for drawn in [stale, lifecycle != "active"] {
            if drawn && rest.height > 0 {
                rest.y += 1;
                rest.height -= 1;
            }
        }
        rest
    };
    let height = usize::from(inner_after_label.height);
    let (facts_need, selected_lines) = groups.as_ref().map_or((1, 1), |groups| {
        let rows = &groups[0].rows;
        (
            1 + rows.iter().map(Vec::len).sum::<usize>(),
            selected.map_or(1, |index| rows[index].len()),
        )
    });
    let (text_height, gap, facts_height) = if text.len() + 1 + facts_need <= height {
        (text.len(), 1, facts_need)
    } else {
        // The fields keep at least one row of their own, so they can be
        // scrolled however tall the selected fact is.
        let room = if text.is_empty() {
            height
        } else {
            height.saturating_sub(1)
        };
        let facts_height = facts_need
            .min((1 + selected_lines).max(height / 2))
            .min(room);
        // A blank line parts the fields from the facts where three lines
        // of fields are left beside it.
        let gap = usize::from(height - facts_height > 3);
        (height - facts_height - gap, gap, facts_height)
    };
    let total = text.len();
    let first = app.line_scroll.min(total.saturating_sub(text_height));
    app.line_scroll = first;
    app.page_rows.set(text_height.max(1));
    if total > text_height {
        block = block.title_bottom(Line::from(format!(
            " fields {}–{} of {total} · PgUp/PgDn ",
            first + 1,
            (first + text_height).min(total)
        )));
    }
    frame.render_widget(block, area);
    let inner = stale_label(frame, inner, stale, theme);
    let inner = lifecycle_label(frame, inner, lifecycle, theme);
    let [text_area, _, facts_area] = Layout::vertical([
        Constraint::Length(text_height as u16),
        Constraint::Length(gap as u16),
        Constraint::Length(facts_height as u16),
    ])
    .areas(inner);
    frame.render_widget(
        Paragraph::new(text).scroll((u16::try_from(first).unwrap_or(u16::MAX), 0)),
        text_area,
    );
    match groups {
        Some(groups) => {
            render_groups(frame, facts_area, &groups, selected, theme);
        }
        None => frame.render_widget(
            Paragraph::new("No fact is named for this line.")
                .style(Style::default().fg(theme.muted)),
            facts_area,
        ),
    }
}

/// A fact the line names, opened with Enter: its trace and value, then each
/// evidence entry as text, in the API's order, with the lines `cgd facts
/// get` prints: the document, the value as printed with its scale and sign,
/// the wording and headings, the locator (page and regions for a PDF, the
/// element for Inline XBRL) and the image's status as a word. The terminal
/// draws no image. The text scrolls by line and by page; long values
/// continue under their label, so none is cut at any width.
fn render_evidence(frame: &mut Frame<'_>, area: Rect, app: &mut App, theme: Theme) {
    let Some(view) = app.fact_evidence.as_ref() else {
        render_nothing_loaded(frame, area, " evidence ", "No fact loaded.");
        return;
    };
    let fact = match (&view.fact, view.fact.refusal()) {
        (FinancialAnswer::Served(fact), _) => fact,
        (_, refusal) => {
            let (label, message) = refusal.unwrap_or_default();
            render_financial_restricted(
                frame,
                area,
                &format!(" evidence · {} · {} ", view.column, view.fact_id),
                &label,
                "this fact is not served.",
                message,
                "r retries · Esc reads the statement again for the line.",
                view.stale,
                theme,
            );
            return;
        }
    };
    let stale = view.stale;
    let title = format!(" evidence · {} · {} ", view.column, view.fact_id);
    let width = area.width.saturating_sub(2);
    let lines = evidence_lines(fact, width, theme);
    let total = lines.len();
    let shown = usize::from(area.height.saturating_sub(2)).saturating_sub(usize::from(stale));
    let first = app.evidence_scroll.min(total.saturating_sub(shown));
    app.evidence_scroll = first;
    app.page_rows.set(shown.max(1));
    let mut block = Block::default().borders(Borders::ALL).title(title);
    if total > shown {
        block = block.title_bottom(
            Line::from(format!(
                " {}–{} of {total} · ↑/↓ PgUp/PgDn ",
                first + 1,
                (first + shown).min(total)
            ))
            .right_aligned(),
        );
    }
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let inner = stale_label(frame, inner, stale, theme);
    frame.render_widget(
        Paragraph::new(lines).scroll((u16::try_from(first).unwrap_or(u16::MAX), 0)),
        inner,
    );
}

/// The fact's identity, then, for a financial fact, its trace and one block
/// per evidence entry, each block opened by its `evidence` line. An
/// available image is named with the command that saves it.
fn evidence_lines(fact: &FactResource, width: u16, theme: Theme) -> Vec<Line<'static>> {
    let mut lines = field_lines("fact", fact.id.as_str(), width, theme.accent);
    lines.extend(field_lines(
        "lifecycle",
        &fact.lifecycle,
        width,
        Color::Reset,
    ));
    if !fact.successor_ids.is_empty() {
        let successors = fact
            .successor_ids
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        lines.extend(field_lines("successors", &successors, width, Color::Reset));
    }
    let trace = match fact.assertion.as_ref() {
        None => {
            lines.extend(field_lines(
                "assertion",
                withheld_assertion(&fact.lifecycle),
                width,
                theme.warn,
            ));
            return lines;
        }
        Some(FactAssertion::Financial(trace)) => trace,
        Some(other) => {
            let family = match other {
                FactAssertion::Relationship { .. } => "relationship",
                FactAssertion::Ownership { .. } => "ownership",
                _ => "not read by this version",
            };
            lines.extend(field_lines("family", family, width, Color::Reset));
            lines.extend(field_lines(
                "note",
                &format!("not a financial fact; cgd facts get {} prints it", fact.id),
                width,
                theme.warn,
            ));
            return lines;
        }
    };
    lines.extend(field_lines("family", "financial", width, Color::Reset));
    for (label, value) in financial_fact_fields(trace) {
        lines.extend(field_lines(label, &value, width, Color::Reset));
    }
    for entry in &trace.evidence {
        lines.push(Line::raw(""));
        for (label, value) in financial_evidence_fields(entry, ImageLines::Status) {
            let color = if label == "evidence" {
                theme.accent
            } else {
                Color::Reset
            };
            lines.extend(field_lines(label, &value, width, color));
        }
        if entry
            .image
            .as_ref()
            .is_some_and(|image| image.status == "available")
        {
            lines.extend(field_lines(
                "image file",
                &format!(
                    "cgd facts evidence-image {} {} --out <path>",
                    fact.id, entry.id
                ),
                width,
                theme.muted,
            ));
        }
    }
    lines
}

/// `stated, exact`, `inferred, decimals -3`, or the basis alone.
fn accuracy_text(accuracy: &FinancialAccuracy) -> String {
    match accuracy_decimals(accuracy).as_str() {
        "" => accuracy.basis.clone(),
        "exact" => format!("{}, exact", accuracy.basis),
        decimals => format!("{}, decimals {decimals}", accuracy.basis),
    }
}

/// A 451 (`source_rights_restricted`), or a line's fact refused with 403 or
/// 404, as the view's own message: its label, what is not served, the API's
/// code and detail as served, and the keys that apply.
#[allow(clippy::too_many_arguments)]
fn render_financial_restricted(
    frame: &mut Frame<'_>,
    area: Rect,
    title: &str,
    label: &str,
    withheld: &str,
    message: &str,
    keys: &str,
    stale: bool,
    theme: Theme,
) {
    let mut lines = Vec::new();
    if stale {
        lines.push(stale_line(theme));
    }
    lines.extend([
        Line::from(vec![
            Span::styled(
                label.to_owned(),
                Style::default().fg(theme.warn).add_modifier(Modifier::BOLD),
            ),
            Span::raw(format!(": {withheld}")),
        ]),
        Line::raw(escape_terminal_text(message)),
        Line::raw(""),
        Line::styled(keys.to_owned(), Style::default().fg(theme.muted)),
    ]);
    frame.render_widget(
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(title.to_owned()),
            )
            .wrap(Wrap { trim: false }),
        area,
    );
}

/// The label of a screen whose refresh failed.
fn stale_line(theme: Theme) -> Line<'static> {
    Line::styled(
        "previous response; refresh failed",
        Style::default().fg(theme.warn).add_modifier(Modifier::BOLD),
    )
}

/// Draws the label of a screen whose refresh failed on the first line of
/// `area` and returns the rest; `area` itself when the screen is current.
fn stale_label(frame: &mut Frame<'_>, area: Rect, stale: bool, theme: Theme) -> Rect {
    if !stale || area.height == 0 {
        return area;
    }
    let [label, rest] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
    frame.render_widget(Paragraph::new(stale_line(theme)), label);
    rest
}

/// Draws the warning of a statement whose lifecycle is not `active` on the
/// first line of `area`, a row of its own at every size, and returns the
/// rest; `area` itself for an active statement.
fn lifecycle_label(frame: &mut Frame<'_>, area: Rect, status: &str, theme: Theme) -> Rect {
    if status == "active" || area.height == 0 {
        return area;
    }
    let [label, rest] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
    frame.render_widget(
        Paragraph::new(Line::styled(
            format!(
                "unrecognized lifecycle {}: do not rely on it",
                escape_terminal_text(status)
            ),
            Style::default().fg(theme.warn).add_modifier(Modifier::BOLD),
        )),
        label,
    );
    rest
}

fn render_nothing_loaded(frame: &mut Frame<'_>, area: Rect, title: &'static str, text: &str) {
    frame.render_widget(
        Paragraph::new(text.to_owned()).block(Block::default().borders(Borders::ALL).title(title)),
        area,
    );
}

/// The company's name when the view is of the company shown, else its ID;
/// escaped.
fn company_subject(app: &App, company_id: &CompanyId) -> String {
    app.detail
        .as_ref()
        .filter(|company| company.id == *company_id)
        .and_then(|company| company.name.as_deref())
        .map_or_else(|| company_id.to_string(), escape_terminal_text)
}

/// How a column of a fitted table takes its width.
#[derive(Debug, Clone, Copy)]
enum Fit {
    /// As wide as its header or widest cell; never cut. IDs, periods and
    /// amounts, which print exactly as served.
    Whole,
    /// As wide as its header or widest cell, at most this many cells; a
    /// longer cell ends in an ellipsis.
    UpTo(usize),
    /// What the other columns leave, at least this many cells; a longer
    /// cell ends in an ellipsis.
    Rest(usize),
}

/// The fewest cells a cut column of a fitted table keeps beside the whole
/// ones (five and the ellipsis) before its row is stacked instead.
const SHORTEST_CUT: usize = 6;

/// A table's rows fitted to a width: its heading and, per row, the lines it
/// takes, one where its cells share a line.
struct FittedRows {
    heading: Line<'static>,
    rows: Vec<Vec<Line<'static>>>,
}

/// Fits `rows` to `width` display cells, of which the selection mark takes
/// two. Cells are escaped; a cell cut to its column ends in an ellipsis, so
/// truncation is visible, and a `Whole` cell is never cut. A row whose
/// whole cells, separators and the shortest cut of every other column do
/// not share a line is shown as stacked fields instead, each cell under its
/// column's name and wrapped (between words, else between graphemes), never
/// cut; where the rows left still do not fit side by side, the one with
/// the widest whole cells is stacked next. `title` heads a table whose rows
/// are all stacked.
fn fit_rows(
    columns: &[(&str, Fit)],
    rows: Vec<Vec<String>>,
    width: u16,
    title: &str,
) -> FittedRows {
    let rows = rows
        .into_iter()
        .map(|row| {
            row.iter()
                .map(|cell| escape_terminal_text(cell))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let room = usize::from(width).saturating_sub(2);
    let separators = columns.len().saturating_sub(1);
    let cell = |row: usize, index: usize| UnicodeWidthStr::width(rows[row][index].as_str());
    let natural = |table: &[usize], index: usize| {
        table
            .iter()
            .map(|row| cell(*row, index))
            .chain([UnicodeWidthStr::width(columns[index].0)])
            .max()
            .unwrap_or(0)
    };
    let need = |table: &[usize]| {
        separators
            + columns
                .iter()
                .enumerate()
                .map(|(index, (_, fit))| match fit {
                    Fit::Whole => natural(table, index),
                    _ => natural(table, index).min(SHORTEST_CUT),
                })
                .sum::<usize>()
    };
    let whole = |row: usize| {
        columns
            .iter()
            .enumerate()
            .filter(|(_, (_, fit))| matches!(fit, Fit::Whole))
            .map(|(index, _)| cell(row, index))
            .sum::<usize>()
    };
    let mut stacked = (0..rows.len())
        .map(|row| need(&[row]) > room)
        .collect::<Vec<_>>();
    let table = loop {
        let table = (0..rows.len())
            .filter(|row| !stacked[*row])
            .collect::<Vec<_>>();
        if table.is_empty() || need(&table) <= room {
            break table;
        }
        let widest = table
            .iter()
            .copied()
            .rev()
            .max_by_key(|row| whole(*row))
            .unwrap_or(table[0]);
        stacked[widest] = true;
    };

    let mut widths = columns
        .iter()
        .enumerate()
        .map(|(index, (_, fit))| match fit {
            Fit::Whole => natural(&table, index),
            Fit::UpTo(limit) => natural(&table, index).min(*limit),
            Fit::Rest(minimum) => *minimum,
        })
        .collect::<Vec<_>>();
    let available = room.saturating_sub(separators);
    // The capped and the remaining columns give way, the widest first; the
    // rows kept as a table leave each at least its shortest cut.
    while widths.iter().sum::<usize>() > available {
        let Some(index) = columns
            .iter()
            .enumerate()
            .filter(|(index, (_, fit))| !matches!(fit, Fit::Whole) && widths[*index] > 1)
            .max_by_key(|(index, _)| widths[*index])
            .map(|(index, _)| index)
        else {
            break;
        };
        widths[index] -= 1;
    }
    let rest = available.saturating_sub(
        columns
            .iter()
            .zip(&widths)
            .filter(|((_, fit), _)| !matches!(fit, Fit::Rest(_)))
            .map(|(_, width)| width)
            .sum::<usize>(),
    );
    for (index, (_, fit)) in columns.iter().enumerate() {
        if let Fit::Rest(_) = fit {
            widths[index] = widths[index].max(rest.min(natural(&table, index)));
        }
    }
    let pad = |text: String, width: usize| {
        let missing = width.saturating_sub(UnicodeWidthStr::width(text.as_str()));
        text + &" ".repeat(missing)
    };
    let heading = if table.is_empty() {
        Line::raw(title.to_owned())
    } else {
        Line::raw(
            columns
                .iter()
                .zip(&widths)
                .map(|((header, fit), width)| match fit {
                    Fit::Whole => pad((*header).to_owned(), *width),
                    _ => pad(clip_to_width(header, *width), *width),
                })
                .collect::<Vec<_>>()
                .join(" "),
        )
    };
    let label_width = columns
        .iter()
        .map(|(header, _)| UnicodeWidthStr::width(*header))
        .max()
        .unwrap_or(0)
        + 1;
    let value_room = room.saturating_sub(label_width).max(8);
    let lines = rows
        .iter()
        .enumerate()
        .map(|(row, cells)| {
            if !stacked[row] {
                let text = cells
                    .iter()
                    .zip(&widths)
                    .zip(columns)
                    .map(|((cell, width), (_, fit))| match fit {
                        Fit::Whole => pad(cell.clone(), *width),
                        _ => pad(clip_to_width(cell, *width), *width),
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                return vec![Line::raw(text)];
            }
            let mut lines = Vec::new();
            for ((header, _), cell) in columns.iter().zip(cells) {
                for (index, piece) in wrap_words(cell, value_room).into_iter().enumerate() {
                    let label = if index == 0 {
                        header.to_lowercase()
                    } else {
                        String::new()
                    };
                    lines.push(Line::from(vec![
                        Span::styled(
                            pad(label, label_width),
                            Style::default().fg(Color::DarkGray),
                        ),
                        Span::raw(piece),
                    ]));
                }
            }
            lines
        })
        .collect();
    FittedRows {
        heading,
        rows: lines,
    }
}

/// Fitted tables in one viewport, as one sequence of rows: the first
/// table's rows, then each later table after a blank line and its heading.
/// The top line is the heading of the table the first line shown belongs
/// to. The selected row, counted through every table, is marked, drawn in
/// the selection style and kept in view; a row taller than the viewport
/// shows its first lines and says how many follow. Returns how many rows
/// are wholly shown, which a page key moves.
fn render_groups(
    frame: &mut Frame<'_>,
    area: Rect,
    groups: &[FittedRows],
    selected: Option<usize>,
    theme: Theme,
) -> usize {
    struct Shown<'a> {
        line: &'a Line<'static>,
        group: usize,
        row: Option<usize>,
        heading: bool,
    }
    let blank = Line::raw("");
    let mut content = Vec::new();
    let mut row_index = 0;
    for (group_index, group) in groups.iter().enumerate() {
        if group_index > 0 {
            content.push(Shown {
                line: &blank,
                group: group_index - 1,
                row: None,
                heading: false,
            });
            content.push(Shown {
                line: &group.heading,
                group: group_index,
                row: None,
                heading: true,
            });
        }
        for row in &group.rows {
            for line in row {
                content.push(Shown {
                    line,
                    group: group_index,
                    row: Some(row_index),
                    heading: false,
                });
            }
            row_index += 1;
        }
    }
    let height = usize::from(area.height);
    if height == 0 || groups.is_empty() {
        return 0;
    }
    let shown = height - 1;
    let span = selected.and_then(|selected| {
        let first = content.iter().position(|line| line.row == Some(selected))?;
        let last = content
            .iter()
            .rposition(|line| line.row == Some(selected))?;
        Some((first, last + 1))
    });
    let mut offset = match span {
        Some((first, end)) if end > first + shown => first,
        Some((_, end)) if end > shown => end - shown,
        _ => 0,
    };
    let group = content.get(offset).map_or(0, |line| line.group);
    if content.get(offset).is_some_and(|line| line.heading) {
        offset += 1;
    }
    let row_area = |index: usize| Rect {
        x: area.x,
        y: area.y + u16::try_from(index).unwrap_or(u16::MAX),
        width: area.width,
        height: 1,
    };
    let heading_style = Style::default()
        .fg(theme.muted)
        .add_modifier(Modifier::BOLD);
    let mut heading = vec![Span::raw("  ")];
    heading.extend(groups[group].heading.spans.iter().cloned());
    frame.render_widget(
        Paragraph::new(Line::from(heading)).style(heading_style),
        row_area(0),
    );
    let window = &content[offset.min(content.len())..];
    let cut = span.is_some_and(|(first, end)| first >= offset && end > offset + shown);
    for (index, line) in window.iter().take(shown).enumerate() {
        let is_selected = line.row.is_some() && line.row == selected;
        let mark = if is_selected && span.is_some_and(|(first, _)| first == offset + index) {
            "› "
        } else {
            "  "
        };
        let text = if cut && index + 1 == shown {
            let (_, end) = span.unwrap_or_default();
            let more = end - (offset + index);
            Line::styled(
                format!("… {more} more lines"),
                Style::default().fg(theme.muted),
            )
        } else {
            line.line.clone()
        };
        // The selected row is drawn in the selection style alone: a label's
        // own colour would invert into a block of its own.
        let mut spans = vec![Span::raw(mark)];
        if is_selected {
            spans.extend(text.spans.into_iter().map(|span| Span::raw(span.content)));
        } else {
            spans.extend(text.spans);
        }
        let paragraph = Paragraph::new(Line::from(spans).style(text.style));
        frame.render_widget(
            if is_selected {
                paragraph.style(theme.selected)
            } else if line.heading {
                paragraph.style(heading_style)
            } else {
                paragraph
            },
            row_area(index + 1),
        );
    }
    let mut rows = vec![(usize::MAX, 0); row_index];
    for (index, line) in content.iter().enumerate() {
        if let Some(row) = line.row {
            rows[row].0 = rows[row].0.min(index);
            rows[row].1 = index;
        }
    }
    rows.iter()
        .filter(|(first, last)| *first >= offset && *last < offset + shown)
        .count()
        .max(1)
}

/// `value` cut to `width` display cells, ending in an ellipsis when cut.
fn clip_to_width(value: &str, width: usize) -> String {
    if UnicodeWidthStr::width(value) <= width {
        return value.to_owned();
    }
    let mut clipped = String::new();
    let mut used = 0;
    for grapheme in value.graphemes(true) {
        let cells = UnicodeWidthStr::width(grapheme);
        if used + cells + 1 > width {
            break;
        }
        clipped.push_str(grapheme);
        used += cells;
    }
    if width > 0 {
        clipped.push('…');
    }
    clipped
}

/// A labelled value as lines of a pane `width` cells wide, laid out as
/// [`field_line`] lays it out. The value is escaped, and a value longer
/// than the space beside the label continues on the next lines under it,
/// broken between words, or within a word longer than a line.
fn field_lines(label: &str, value: &str, width: u16, color: Color) -> Vec<Line<'static>> {
    let room = usize::from(width).saturating_sub(21).max(8);
    wrap_words(&escape_terminal_text(value), room)
        .into_iter()
        .enumerate()
        .map(|(index, piece)| {
            if index == 0 {
                field_line(label, &piece, color)
            } else {
                Line::from(vec![
                    Span::raw(" ".repeat(21)),
                    Span::styled(piece, Style::default().fg(color)),
                ])
            }
        })
        .collect()
}

/// `text` in lines of at most `room` display cells, broken after a space,
/// or within a word longer than a line; at least one line.
fn wrap_words(text: &str, room: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    let mut used = 0;
    for word in text.split_inclusive(' ') {
        let visible = UnicodeWidthStr::width(word.trim_end_matches(' '));
        if used > 0 && used + visible > room {
            lines.push(String::new());
            used = 0;
        }
        for grapheme in word.graphemes(true) {
            let cells = UnicodeWidthStr::width(grapheme);
            if used > 0 && used + cells > room && grapheme != " " {
                lines.push(String::new());
                used = 0;
            }
            if let Some(line) = lines.last_mut() {
                line.push_str(grapheme);
            }
            used += cells;
        }
    }
    for line in &mut lines {
        let kept = line.trim_end_matches(' ').len();
        line.truncate(kept);
    }
    lines
}

fn render_officers(frame: &mut Frame<'_>, area: Rect, app: &mut App, theme: Theme) {
    let Some(page) = app.officers.as_ref() else {
        frame.render_widget(
            Paragraph::new("No officer resource loaded.")
                .block(Block::default().borders(Borders::ALL).title(" officers ")),
            area,
        );
        return;
    };
    let selected = page.data.get(app.officer_selection);
    let title = format!(" current officers · {} ", page.data.len());
    let header = Row::new(["NAME", "ROLE", "APPOINTED", "SOURCE"]).style(
        Style::default()
            .fg(theme.muted)
            .add_modifier(Modifier::BOLD),
    );
    let rows = page.data.iter().map(|officer| {
        Row::new([
            officer.name.clone(),
            if officer.roles.is_empty() {
                "n/a".to_owned()
            } else {
                officer.roles.join(", ")
            },
            optional(officer.appointed_on.as_deref()),
            officer.source.system.clone(),
        ])
    });
    let table = Table::new(
        rows,
        [
            Constraint::Length(24),
            Constraint::Min(16),
            Constraint::Length(12),
            Constraint::Length(20),
        ],
    )
    .header(header)
    .block(Block::default().borders(Borders::ALL).title(title))
    .column_spacing(1)
    .row_highlight_style(theme.selected)
    .highlight_symbol("› ");
    let selected_index = (!page.data.is_empty())
        .then_some(app.officer_selection.min(page.data.len().saturating_sub(1)));
    let mut state = TableState::default().with_selected(selected_index);

    if area.width >= 110 {
        let [list, provenance] =
            Layout::horizontal([Constraint::Percentage(72), Constraint::Percentage(28)])
                .areas(area);
        frame.render_stateful_widget(table, list, &mut state);
        render_officer_source(frame, provenance, page, selected, theme);
    } else {
        frame.render_stateful_widget(table, area, &mut state);
    }
}

fn render_officer_source(
    frame: &mut Frame<'_>,
    area: Rect,
    page: &crate::client::CompanyOfficerPage,
    officer: Option<&crate::client::CompanyOfficerResource>,
    theme: Theme,
) {
    let mut lines = vec![field_line(
        "company",
        page.company_id.as_str(),
        theme.accent,
    )];
    if page.requested_company_id != page.company_id {
        lines.push(field_line(
            "requested",
            page.requested_company_id.as_str(),
            Color::Reset,
        ));
    }
    lines.push(Line::raw(""));
    if let Some(officer) = officer {
        lines.extend([
            field_line("source", &officer.source.system, theme.accent),
            field_line(
                "observed",
                officer.source.observed_at.as_deref().unwrap_or("n/a"),
                Color::Reset,
            ),
            field_line(
                "published",
                officer.source.published_at.as_deref().unwrap_or("n/a"),
                Color::Reset,
            ),
            field_line(
                "source URL",
                officer.source.url.as_deref().unwrap_or("n/a"),
                Color::Reset,
            ),
        ]);
    } else {
        lines.push(Line::styled(
            "No current officers returned.",
            Style::default().fg(theme.muted),
        ));
    }
    if page.has_more {
        lines.extend([
            Line::raw(""),
            Line::styled(
                "The response is bounded. Use the headless command with a higher --limit.",
                Style::default().fg(theme.warn),
            ),
        ]);
    }
    frame.render_widget(
        Paragraph::new(lines)
            .block(Block::default().borders(Borders::ALL).title(" provenance "))
            .wrap(Wrap { trim: false }),
        area,
    );
}

fn render_document(frame: &mut Frame<'_>, area: Rect, app: &App, theme: Theme) {
    let Some(document) = app.document.as_ref() else {
        frame.render_widget(
            Paragraph::new("No document metadata loaded.")
                .block(Block::default().borders(Borders::ALL).title(" document ")),
            area,
        );
        return;
    };

    let rows = [
        ("ID", document.id.to_string()),
        ("lifecycle", document.lifecycle.status.clone()),
        ("company", document.company_id.to_string()),
        ("type", document.document_type.clone()),
        ("category", optional(document.document_category.as_deref())),
        ("title", optional(document.title.as_deref())),
        ("file name", optional(document.file_name.as_deref())),
        ("content type", optional(document.content_type.as_deref())),
        ("extension", optional(document.file_extension.as_deref())),
        ("SHA-256", optional(document.sha256.as_deref())),
        (
            "byte size",
            document
                .byte_size
                .map_or_else(|| "n/a".to_owned(), |size| size.to_string()),
        ),
        ("filed", optional(document.filed_at.as_deref())),
        (
            "published date",
            optional(document.published_date.as_deref()),
        ),
        ("published", optional(document.published_at.as_deref())),
        ("collected", document.collected_at.clone()),
        ("availability", document.availability.clone()),
    ]
    .into_iter()
    .map(|(label, value)| {
        Row::new([label.to_owned(), value]).style(if label == "ID" || label == "company" {
            Style::default().fg(theme.accent)
        } else {
            Style::default()
        })
    });
    let table = Table::new(rows, [Constraint::Length(20), Constraint::Min(20)])
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" document metadata "),
        )
        .column_spacing(2)
        .row_highlight_style(theme.selected)
        .highlight_symbol("› ");
    let mut state = TableState::default()
        .with_selected(Some(app.document_selection.min(DOCUMENT_FIELD_COUNT - 1)));

    if area.width >= 100 {
        let [metadata, provenance] =
            Layout::horizontal([Constraint::Percentage(68), Constraint::Percentage(32)])
                .areas(area);
        frame.render_stateful_widget(table, metadata, &mut state);
        let metadata_access = if document.access.metadata {
            "allowed"
        } else {
            "denied"
        };
        let byte_access = if document.access.bytes {
            "allowed"
        } else {
            "unavailable"
        };
        frame.render_widget(
            Paragraph::new(vec![
                field_line("source", &document.source.system, theme.accent),
                field_line("source record", &document.source.record_id, Color::Reset),
                Line::raw(""),
                field_line("metadata", metadata_access, theme.good),
                field_line("document bytes", byte_access, theme.warn),
                Line::raw(""),
                Line::styled(
                    "Metadata access is not a content grant. No open or download action is available.",
                    Style::default().fg(theme.muted),
                ),
            ])
            .block(Block::default().borders(Borders::ALL).title(" provenance "))
            .wrap(Wrap { trim: false }),
            provenance,
        );
    } else {
        frame.render_stateful_widget(table, area, &mut state);
    }
}

fn render_auth(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &App,
    theme: Theme,
    config: &EffectiveConfig,
) {
    let mut lines = vec![
        field_line(
            "endpoint",
            &display_origin(&config.api_base_url),
            Color::Reset,
        ),
        field_line("profile", &config.profile, Color::Reset),
        field_line(
            "credential source",
            &config
                .credential
                .as_ref()
                .map(|credential| credential.kind().to_string())
                .unwrap_or_else(|| "none".to_owned()),
            Color::Reset,
        ),
        Line::raw(""),
    ];
    match &app.caller {
        CallerState::Ready(caller) => lines.extend([
            field_line("authenticated", "yes", theme.good),
            field_line("principal", &caller.principal_type, Color::Reset),
            field_line("organization", &caller.organization_id, Color::Reset),
            field_line("credential", &caller.credential_id, theme.accent),
            field_line("scopes", &caller.scopes.join(", "), Color::Reset),
            field_line(
                "max search",
                &caller.limits.max_search_results.to_string(),
                Color::Reset,
            ),
        ]),
        CallerState::Loading => {
            lines.push(Line::styled("Verifying…", Style::default().fg(theme.warn)));
        }
        CallerState::Failed(message) => lines.push(Line::styled(
            format!("Verification failed: {message}. Press a to retry."),
            Style::default().fg(theme.warn),
        )),
    }
    frame.render_widget(
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" authentication "),
            )
            .wrap(Wrap { trim: false }),
        area,
    );
}

/// The controls. The financials view's own keys are listed on its screens,
/// and F2 on the company while a failed financial load can be shown; every
/// other screen lists the same controls as before the view.
fn render_help(
    frame: &mut Frame<'_>,
    area: Rect,
    route: Route,
    failure_available: bool,
    theme: Theme,
) {
    let popup = centered_fixed(
        area,
        area.width.saturating_sub(4).min(78),
        area.height.saturating_sub(2).min(20),
    );
    frame.render_widget(Clear, popup);
    let heading = Line::styled(
        "Coragrid terminal controls",
        Style::default()
            .fg(theme.accent)
            .add_modifier(Modifier::BOLD),
    );
    let financial_keys = match route {
        Route::Financials | Route::Statement | Route::Line | Route::Evidence => {
            Some("  Tab statement details · PgUp/PgDn line fields · F2 error details")
        }
        Route::Detail if failure_available => Some("  F2 error details"),
        _ => None,
    };
    let help = if popup.height >= 18 {
        let mut help = vec![
            heading,
            Line::raw(""),
            Line::raw("Query"),
            Line::raw("  Tab modes · Enter submit · ←/→ move · Ctrl+W word"),
            Line::raw("  Home/End · Backspace/Delete · Ctrl+U clear · ↓ results"),
            Line::raw(""),
            Line::raw("Results and views"),
            Line::raw("  ↑/↓ or j/k select · PgUp/PgDn · Enter open · / query"),
            Line::raw("  g/G first/last · o officers · i identifiers · h ownership · r refresh"),
            Line::raw("  f financials · a auth · Esc back"),
        ];
        help.extend(financial_keys.map(Line::raw));
        help.extend([
            Line::raw(""),
            Line::raw("Global"),
            Line::raw("  F1 help · Ctrl+C cancel/exit · Ctrl+Q quit · Ctrl+Z suspend (Unix)"),
            Line::raw(""),
            Line::styled(
                "Headless parity includes cgd documents get <doc_id> --metadata",
                Style::default().fg(theme.muted),
            ),
        ]);
        help
    } else {
        vec![
            heading,
            Line::raw("Tab mode · Enter submit/open · ↑/↓ select"),
            Line::raw("←/→ edit · Ctrl+W word · Ctrl+U clear"),
            Line::raw("/ query · a auth · r refresh · Esc back"),
            Line::raw("o officers · i identifiers · h ownership · f financials"),
            Line::raw("F1/Esc close · Ctrl+C cancel · Ctrl+Q quit"),
            Line::styled(
                "Headless commands remain available.",
                Style::default().fg(theme.muted),
            ),
        ]
    };
    frame.render_widget(
        Paragraph::new(help)
            .block(Block::default().borders(Borders::ALL).title(" help "))
            .wrap(Wrap { trim: false }),
        popup,
    );
}

fn render_footer(frame: &mut Frame<'_>, area: Rect, app: &App, theme: Theme) {
    // A notice and a request ID can carry a server's text: escaped here,
    // where they reach the terminal, and kept as served in the state.
    let notice = escape_terminal_text(app.notice.as_deref().unwrap_or("ready"));
    let notice = notice.as_str();
    let notice_color = if notice.starts_with("failed") {
        theme.bad
    } else if app.loading {
        theme.warn
    } else {
        theme.muted
    };
    let [status_area, hints_area] =
        Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(area);
    let status = if app.loading {
        format!(" {} {notice}", app.spinner())
    } else {
        format!(" {notice}")
    };
    if area.width >= 100 {
        let [notice_area, request_area] =
            Layout::horizontal([Constraint::Min(20), Constraint::Percentage(42)])
                .areas(status_area);
        frame.render_widget(
            Paragraph::new(status).style(Style::default().fg(notice_color)),
            notice_area,
        );
        if let Some(request_id) = app.request_id.as_deref() {
            frame.render_widget(
                Paragraph::new(format!("request {} ", escape_terminal_text(request_id)))
                    .alignment(Alignment::Right)
                    .style(Style::default().fg(theme.muted)),
                request_area,
            );
        }
    } else {
        frame.render_widget(
            Paragraph::new(status).style(Style::default().fg(notice_color)),
            status_area,
        );
    }
    frame.render_widget(
        Paragraph::new(contextual_hints(app, area.width))
            .alignment(Alignment::Right)
            .style(Style::default().fg(theme.muted)),
        hints_area,
    );
}

fn render_too_small(frame: &mut Frame<'_>, area: Rect, theme: Theme) {
    frame.render_widget(
        Paragraph::new(vec![
            Line::styled(
                "Terminal too small for Coragrid TUI.",
                Style::default().fg(theme.warn),
            ),
            Line::raw("Resize to at least 60×12, or use headless commands:"),
            Line::raw("cgd resolve --help"),
            Line::raw("cgd companies search --help"),
            Line::raw("cgd documents get --help"),
            Line::raw("Press Ctrl+Q to quit."),
        ])
        .block(Block::default().borders(Borders::ALL).title(" cgd "))
        .wrap(Wrap { trim: false }),
        area,
    );
}

fn field_line(label: &str, value: &str, color: Color) -> Line<'static> {
    Line::from(vec![
        Span::styled(
            format!("{label:<20} "),
            Style::default().fg(Color::DarkGray),
        ),
        Span::styled(value.to_owned(), Style::default().fg(color)),
    ])
}

fn optional(value: Option<&str>) -> String {
    value.unwrap_or("n/a").to_owned()
}

fn centered_fixed(area: Rect, width: u16, height: u16) -> Rect {
    let [vertical] = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(height)])
        .flex(ratatui::layout::Flex::Center)
        .areas(area);
    let [horizontal] = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(width)])
        .flex(ratatui::layout::Flex::Center)
        .areas(vertical);
    horizontal
}

fn query_window(query: &str, cursor: usize, max_width: usize) -> (String, u16) {
    if max_width == 0 {
        return (String::new(), 0);
    }

    let mut start = cursor;
    let mut width_before_cursor = 0;
    let max_width_before_cursor = max_width.saturating_sub(1);
    for (index, grapheme) in query[..cursor].grapheme_indices(true).rev() {
        let width = UnicodeWidthStr::width(grapheme);
        if width_before_cursor + width > max_width_before_cursor {
            break;
        }
        start = index;
        width_before_cursor += width;
    }

    let mut visible = String::new();
    let mut visible_width = 0;
    for grapheme in query[start..].graphemes(true) {
        let width = UnicodeWidthStr::width(grapheme);
        if visible_width + width > max_width {
            break;
        }
        visible.push_str(grapheme);
        visible_width += width;
    }

    (visible, width_before_cursor as u16)
}

/// The keys of the screen shown, the longest wording that fits the width
/// within its layout: below 75 columns every screen has the short one. A
/// failed financial load shown on the status line adds F2 first.
fn contextual_hints(app: &App, width: u16) -> String {
    if app.overlay == Some(Overlay::Help) {
        return "F1/Esc close help · Ctrl+Q quit ".to_owned();
    }
    if let Some(Overlay::Details(_)) = app.overlay {
        return longest_fitting(
            width,
            &[
                "↑/↓ PgUp/PgDn Home/End scroll · Esc close · Ctrl+Q quit ",
                "↑/↓ PgUp/PgDn scroll · Esc close · Ctrl+Q quit ",
                "Esc close · Ctrl+Q quit ",
            ],
        )
        .to_owned();
    }
    let variants: &[&'static str] = if width < 75 {
        &["F1 help · Ctrl+Q quit "]
    } else {
        route_hints(app, width)
    };
    if app.failure.is_some() {
        let variants = variants
            .iter()
            .map(|hint| format!("F2 error details · {hint}"))
            .chain(["F2 error details · F1 help · Ctrl+Q quit ".to_owned()])
            .collect::<Vec<_>>();
        return variants
            .iter()
            .find(|hint| UnicodeWidthStr::width(hint.as_str()) <= usize::from(width))
            .unwrap_or(&variants[variants.len() - 1])
            .clone();
    }
    longest_fitting(width, variants).to_owned()
}

/// The first of `variants`, longest first, whose display width fits.
fn longest_fitting(width: u16, variants: &[&'static str]) -> &'static str {
    variants
        .iter()
        .copied()
        .find(|hint| UnicodeWidthStr::width(*hint) <= usize::from(width))
        .unwrap_or(variants[variants.len() - 1])
}

/// The wordings of the keys of the screen shown, longest first.
fn route_hints(app: &App, width: u16) -> &'static [&'static str] {
    match (app.route, app.focus) {
        (Route::Search, Focus::Query) => {
            &["Enter submit · Tab mode · ↓ results · F1 help · Ctrl+Q quit "]
        }
        (Route::Search, Focus::Results) => {
            &["↑/↓ select · Enter open · / query · F1 help · Ctrl+Q quit "]
        }
        // The company's profile is laid out for 100 columns and more; each
        // layout shows the longest wording that fits it.
        (Route::Detail, _) if width < 100 => &[
            "o officers · i identifiers · h ownership · f financials · Esc back · F1 help ",
            "o officers · i identifiers · h ownership · f financials · Esc back ",
        ],
        (Route::Detail, _) => &[
            "o officers · i identifiers · h ownership · f financials · r refresh · Esc back · F1 help · Ctrl+Q quit ",
            "o officers · i identifiers · h ownership · f financials · r refresh · Esc back · F1 help ",
        ],
        (Route::Identifiers, _) => &["↑/↓ select · Esc company · F1 help · Ctrl+Q quit "],
        (Route::Ownership, _) if app.ownership_fields.is_some() => {
            &["↑/↓ scroll · Esc list · F1 help · Ctrl+Q quit "]
        }
        (Route::Ownership, _) => &["↑/↓ select · r refresh · Esc company · F1 help · Ctrl+Q quit "],
        (Route::Officers, _) => &["↑/↓ select · r refresh · Esc company · F1 help · Ctrl+Q quit "],
        (Route::Financials, _) if !app.financials_have_rows() => {
            &["r refresh · Esc company · F1 help · Ctrl+Q quit "]
        }
        (Route::Financials, _) => &[
            "↑/↓ select · Enter statement · Tab details · r refresh · Esc company · F1 help · Ctrl+Q quit ",
            "↑/↓ select · Enter statement · Tab details · r refresh · Esc company · F1 help ",
            "↑/↓ select · Enter statement · Tab details · Esc company · F1 help ",
            "↑/↓ select · Enter statement · Tab details · Esc company ",
        ],
        (Route::Statement, _) if !app.statement_has_lines() => {
            &["r refresh · Esc statements · F1 help · Ctrl+Q quit "]
        }
        (Route::Statement, _) => &[
            "↑/↓ select · Enter open · r refresh · Esc statements · F1 help · Ctrl+Q quit ",
            "↑/↓ select · Enter open · r refresh · Esc statements · F1 help ",
            "↑/↓ select · Enter open · Esc statements · F1 help ",
        ],
        (Route::Line, _) if !app.line_has_facts() => &[
            "PgUp/PgDn Home/End fields · r refresh · Esc statement · F1 help · Ctrl+Q quit ",
            "PgUp/PgDn fields · r refresh · Esc statement · F1 help · Ctrl+Q quit ",
            "PgUp/PgDn fields · r refresh · Esc statement · F1 help ",
        ],
        (Route::Line, _) => &[
            "↑/↓ fact · Enter evidence · PgUp/PgDn Home/End fields · r refresh · Esc statement · F1 help · Ctrl+Q quit ",
            "↑/↓ fact · Enter evidence · PgUp/PgDn Home/End fields · r refresh · Esc statement · F1 help ",
            "↑/↓ fact · Enter evidence · PgUp/PgDn fields · r refresh · Esc statement · F1 help ",
            "↑/↓ fact · Enter evidence · PgUp/PgDn fields · r refresh · Esc statement ",
        ],
        (Route::Evidence, _) if !app.evidence_served() => {
            &["r refresh · Esc line · F1 help · Ctrl+Q quit "]
        }
        (Route::Evidence, _) => &[
            "↑/↓ PgUp/PgDn scroll · r refresh · Esc line · F1 help · Ctrl+Q quit ",
            "↑/↓ scroll · r refresh · Esc line · F1 help · Ctrl+Q quit ",
            "↑/↓ scroll · r refresh · Esc line · F1 help ",
        ],
        (Route::Document, _) => &["↑/↓ fields · r refresh · Esc back · F1 help · Ctrl+Q quit "],
        (Route::Auth, _) => &["a retry · Esc back · F1 help · Ctrl+Q quit "],
    }
}

/// Text of the financials view on its own, over the screen it was opened
/// from and between the header and the footer, which keeps its keys: the
/// whole of a failed load, the selected statement, or the selected absent
/// key. It wraps, never cuts, and scrolls by line and by page.
fn render_details(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &mut App,
    details: Details,
    theme: Theme,
) {
    let body = Rect {
        y: area.y + 2,
        height: area.height.saturating_sub(4),
        ..area
    };
    let width = area.width.saturating_sub(4).min(100);
    let inner_width = width.saturating_sub(2);
    let (title, lines) = match details {
        Details::Failure => (" error details ", failure_lines(app, inner_width, theme)),
        Details::Statement => (
            " statement details ",
            statement_details(app, inner_width, theme),
        ),
        Details::AbsentKey => (" absent key ", absent_key_lines(app, inner_width, theme)),
    };
    // Details of a screen whose refresh failed carry its label on every page.
    let stale = match details {
        Details::Failure => false,
        Details::Statement => app.financials.as_ref().is_some_and(|view| view.stale),
        Details::AbsentKey => app.statement.as_ref().is_some_and(|view| view.stale),
    };
    let total = lines.len();
    let height = u16::try_from(total + 2)
        .unwrap_or(u16::MAX)
        .min(body.height);
    let popup = centered_fixed(body, width, height);
    let shown = usize::from(popup.height.saturating_sub(2));
    let first = app.details_scroll.min(total.saturating_sub(shown));
    app.details_scroll = first;
    app.details_page_rows.set(shown.max(1));
    let mut block = Block::default().borders(Borders::ALL).title(title);
    if stale {
        block = block.title(
            Line::from(Span::styled(
                " previous response; refresh failed ",
                Style::default().fg(theme.warn).add_modifier(Modifier::BOLD),
            ))
            .right_aligned(),
        );
    }
    block = block.title_bottom(
        Line::from(if total > shown {
            format!(
                " {}–{} of {total} · Esc close ",
                first + 1,
                (first + shown).min(total)
            )
        } else {
            " Esc close ".to_owned()
        })
        .right_aligned(),
    );
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(lines)
            .block(block)
            .scroll((u16::try_from(first).unwrap_or(u16::MAX), 0)),
        popup,
    );
}

/// The failed load as served, escaped: its message and request ID, and what
/// a refused refresh closed.
fn failure_lines(app: &App, width: u16, theme: Theme) -> Vec<Line<'static>> {
    let Some(failure) = app.failure.as_ref() else {
        return vec![Line::raw("No failed load.")];
    };
    let mut lines = field_lines("failed", &failure.message, width, theme.bad);
    lines.extend(field_lines(
        "request",
        failure.request_id.as_deref().unwrap_or("n/a"),
        width,
        Color::Reset,
    ));
    if failure.dropped {
        lines.extend(field_lines(
            "note",
            "the refresh was refused, so the financials view closed and every statement and fact it had shown was dropped; f reads the statements again",
            width,
            theme.warn,
        ));
    }
    lines
}

/// The selected statement of the list in full: its ID, header, comparison
/// period, accounting standard and every source document, and the list's
/// notes.
fn statement_details(app: &App, width: u16, theme: Theme) -> Vec<Line<'static>> {
    let (Some(view), Some(item)) = (app.financials.as_ref(), app.selected_statement()) else {
        return vec![Line::raw("No statement selected.")];
    };
    let header = &item.header;
    let mut lines = field_lines("statement", item.financial_id.as_str(), width, theme.accent);
    for (label, value) in [
        (
            "kind",
            format!(
                "{} · {} · {} {}",
                header.kind,
                header.reporting_scope,
                header.fiscal_period,
                header
                    .fiscal_year
                    .map_or_else(|| "n/a".to_owned(), |year| year.to_string())
            ),
        ),
        ("period", statement_period(&header.period)),
        (
            "comparative period",
            header
                .comparative_period
                .as_ref()
                .map_or_else(|| "n/a".to_owned(), statement_period),
        ),
        ("currency", header.currency.clone()),
        (
            "accounting standard",
            optional(header.accounting_standard.as_deref()),
        ),
    ] {
        lines.extend(field_lines(label, &value, width, Color::Reset));
    }
    for source in &item.sources {
        lines.extend(field_lines(
            "source",
            &source_text(source),
            width,
            Color::Reset,
        ));
        for (label, value) in [
            ("language", source.language.as_deref()),
            ("licence", source.licence.as_deref()),
            ("attribution", source.attribution.as_deref()),
        ] {
            if let Some(value) = value {
                lines.extend(field_lines(label, value, width, Color::Reset));
            }
        }
    }
    if let Some(page) = view.list.served() {
        let notes = financials_notes(page, width, theme);
        if !notes.is_empty() {
            lines.push(Line::raw(""));
            lines.extend(notes);
        }
    }
    lines
}

/// The selected absent key in full: the key, its catalog name and the
/// reason the statement gives.
fn absent_key_lines(app: &App, width: u16, theme: Theme) -> Vec<Line<'static>> {
    let (Some(view), Some(absent)) = (app.statement.as_ref(), app.selected_absent()) else {
        return vec![Line::raw("No absent key selected.")];
    };
    let mut lines = field_lines("absent key", &absent.key, width, theme.accent);
    lines.extend(field_lines("name", &absent.name, width, Color::Reset));
    lines.extend(field_lines("reason", &absent.reason, width, theme.warn));
    lines.extend(field_lines(
        "statement",
        view.financial_id.as_str(),
        width,
        Color::Reset,
    ));
    lines
}

#[cfg(test)]
mod tests {
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    use std::path::PathBuf;
    use std::time::Duration;
    use url::Url;

    use super::*;
    use crate::config::{EffectiveConfig, OutputFormat};

    #[test]
    fn representative_layouts_render_without_panicking() {
        let config = EffectiveConfig {
            profile: "test".to_owned(),
            api_base_url: Url::parse("https://api.coragrid.com/").unwrap(),
            output: OutputFormat::Table,
            timeout: Duration::from_secs(10),
            no_color: true,
            workspace: None,
            credential_ref: None,
            credential: None,
            config_path: PathBuf::from("/test/config.toml"),
            warnings: Vec::new(),
        };
        for (width, height) in [(60, 20), (100, 30), (160, 45)] {
            let backend = TestBackend::new(width, height);
            let mut terminal = Terminal::new(backend).unwrap();
            let mut app = App::new(&[], crate::tui::DEFAULT_TUI_SEARCH_PAGE_SIZE);
            app.set_query("Nordic robotics");
            terminal
                .draw(|frame| {
                    render(
                        frame,
                        &mut app,
                        Theme::from_argument(ThemeArg::Mono),
                        &config,
                    )
                })
                .unwrap();
            let company_id = "co_014d2pf2dbsqqg28t5cy4tqkff"
                .parse::<crate::client::CompanyId>()
                .unwrap();
            app.route = Route::Officers;
            app.officers = Some(crate::client::CompanyOfficerPage {
                object: "company_officer_list".to_owned(),
                requested_company_id: company_id.clone(),
                company_id,
                data: vec![crate::client::CompanyOfficerResource {
                    object: "company_officer".to_owned(),
                    name: "Example Owner".to_owned(),
                    roles: vec!["Chief executive officer".to_owned()],
                    appointed_on: Some("2024-01-15".to_owned()),
                    resigned_on: None,
                    source: crate::client::OfficerSource {
                        system: "official_company_register".to_owned(),
                        url: Some("https://registry.example/officers/example".to_owned()),
                        title: None,
                        published_at: None,
                        observed_at: Some("2026-07-15T07:00:00Z".to_owned()),
                    },
                }],
                has_more: false,
            });
            terminal
                .draw(|frame| {
                    render(
                        frame,
                        &mut app,
                        Theme::from_argument(ThemeArg::Mono),
                        &config,
                    )
                })
                .unwrap();

            let document: crate::client::Envelope<crate::client::DocumentResource> =
                serde_json::from_str(crate::client::TEST_DOCUMENT_METADATA).unwrap();
            app.route = Route::Document;
            app.document = Some(document.data);
            terminal
                .draw(|frame| {
                    render(
                        frame,
                        &mut app,
                        Theme::from_argument(ThemeArg::Mono),
                        &config,
                    )
                })
                .unwrap();
        }
    }

    fn test_config() -> EffectiveConfig {
        EffectiveConfig {
            profile: "test".to_owned(),
            api_base_url: Url::parse("https://api.coragrid.com/").unwrap(),
            output: OutputFormat::Table,
            timeout: Duration::from_secs(10),
            no_color: true,
            workspace: None,
            credential_ref: None,
            credential: None,
            config_path: PathBuf::from("/test/config.toml"),
            warnings: Vec::new(),
        }
    }

    /// A company with every profile field and twelve identifiers in the
    /// API's order: an ended registration first, which the views show last.
    fn company_with_twelve_identifiers() -> crate::client::CompanyResource {
        let mut identifiers = vec![serde_json::json!({
            "scheme": "eu_vat_number", "value": "FI07654321", "country_scope": "FI",
            "role": "alias", "status": "ended", "valid_from": "2010", "valid_to": "2014",
            "source": "synthetic_tax_register"
        })];
        identifiers.extend((1..=11).map(|n| {
            serde_json::json!({
                "scheme": "national_registry_number", "value": format!("10000{n:02}-0"),
                "country_scope": "FI", "role": if n == 1 { "root" } else { "alias" },
                "status": "active", "source": "synthetic_trade_register"
            })
        }));
        serde_json::from_value(serde_json::json!({
            "id": "co_014d2pf2dbsqqg28t5cy4tqkff",
            "object": "company",
            "lifecycle": {"status": "active"},
            "name": "Example Robotics Oy",
            "summary": "Synthetic summary",
            "country_code": "FI",
            "company_status": "active",
            "company_type": "private_limited_company",
            "industry": "industrial_automation",
            "business_model": "enterprise_equipment_and_software",
            "product_category": "robotics",
            "operating_geography": "Nordics",
            "as_of_date": "2026-07-15",
            "identifiers": identifiers
        }))
        .unwrap()
    }

    fn draw(terminal: &mut Terminal<TestBackend>, app: &mut App) -> Vec<String> {
        terminal
            .draw(|frame| {
                render(
                    frame,
                    app,
                    Theme::from_argument(ThemeArg::Mono),
                    &test_config(),
                )
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect()
    }

    fn press(app: &mut App, code: crossterm::event::KeyCode) {
        app.handle_key(crossterm::event::KeyEvent::new(
            code,
            crossterm::event::KeyModifiers::NONE,
        ));
    }

    /// The company view keeps the base layout: the identifiers do not take
    /// any of its rows, so every profile field the base showed at 80 × 24
    /// and 120 × 32 is still there, and the body equals the rendering of the
    /// same company without identifiers (what the base rendered).
    #[test]
    fn company_view_keeps_every_profile_field_of_the_base_layout() {
        for (width, height) in [(80, 24), (120, 32)] {
            let mut bodies = Vec::new();
            for with_identifiers in [true, false] {
                let mut company = company_with_twelve_identifiers();
                if !with_identifiers {
                    company.identifiers.clear();
                }
                let mut app = App::new(&[], crate::tui::DEFAULT_TUI_SEARCH_PAGE_SIZE);
                app.route = Route::Detail;
                app.detail = Some(company);
                let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
                let lines = draw(&mut terminal, &mut app);
                for label in [
                    "lifecycle",
                    "name",
                    "country",
                    "company status",
                    "company type",
                    "industry",
                    "business model",
                    "product category",
                    "operating geography",
                    "as of",
                ] {
                    assert!(
                        lines
                            .iter()
                            .any(|line| line.contains(&format!("│{label} "))),
                        "{width}x{height}: {label} clipped\n{}",
                        lines.join("\n")
                    );
                }
                bodies.push(lines[2..lines.len() - 2].to_vec());
            }
            assert_eq!(bodies[0], bodies[1], "{width}x{height}");
        }
    }

    /// The `company_status` object: its category is the company status, a
    /// category the contract does not list reads as `unknown`, and its
    /// `local_name` is a row of its own, `n/a` when absent; the string
    /// keeps its one row. Every other field still fits at 80 × 24.
    #[test]
    fn company_view_shows_the_status_category_and_the_registry_status() {
        for (status, company_status, registry_status) in [
            (
                serde_json::json!({"local_name": "Liquidation", "category": "inactive"}),
                "inactive",
                Some("Liquidation"),
            ),
            (
                serde_json::json!({"local_name": "As Written", "category": "dormant"}),
                "unknown",
                Some("As Written"),
            ),
            (
                serde_json::json!({"category": "active"}),
                "active",
                Some("n/a"),
            ),
            (serde_json::json!("Liquidation"), "Liquidation", None),
        ] {
            for (width, height) in [(80, 24), (120, 32)] {
                let mut company = company_with_twelve_identifiers();
                company.company_status = serde_json::from_value(status.clone()).unwrap();
                let mut app = App::new(&[], crate::tui::DEFAULT_TUI_SEARCH_PAGE_SIZE);
                app.route = Route::Detail;
                app.detail = Some(company);
                let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
                let lines = draw(&mut terminal, &mut app);
                let row = |label: &str| {
                    lines
                        .iter()
                        .find(|line| line.contains(&format!("│{label} ")))
                        .cloned()
                };
                let screen = lines.join("\n");
                assert!(
                    row("company status")
                        .is_some_and(|line| line.contains(&format!(" {company_status} "))),
                    "{status}\n{screen}"
                );
                match registry_status {
                    Some(wording) => assert!(
                        row("registry status")
                            .is_some_and(|line| line.contains(&format!(" {wording} "))),
                        "{status}\n{screen}"
                    ),
                    None => assert!(!screen.contains("registry status"), "{screen}"),
                }
                assert!(!screen.contains("dormant"), "{screen}");
                assert!(
                    row("as of").is_some(),
                    "{width}x{height}: as of clipped\n{screen}"
                );
            }
        }
    }

    /// The search preview's status is the object's category; a category
    /// the contract does not list reads as `unknown`, and the register's
    /// wording is not shown.
    #[test]
    fn search_preview_shows_an_unlisted_status_category_as_unknown() {
        use crate::tui::app::ownership_fixtures::served;
        use crate::tui::effect::EffectResult;

        for (status, shown) in [
            (
                serde_json::json!({"local_name": "As Written", "category": "dormant"}),
                "unknown",
            ),
            (
                serde_json::json!({"local_name": "As Written", "category": "inactive"}),
                "inactive",
            ),
        ] {
            let mut app = App::new(&[], crate::tui::DEFAULT_TUI_SEARCH_PAGE_SIZE);
            app.apply(EffectResult::Search {
                generation: app.generation,
                response: served(serde_json::json!({
                    "data": [{
                        "id": "co_014d2pf2dbsqqg28t5cy4tqkff",
                        "object": "company",
                        "lifecycle": {"status": "active"},
                        "name": "Example Robotics Oy",
                        "country_code": "FI",
                        "company_status": status
                    }],
                    "next_cursor": null
                })),
            });
            let mut terminal = Terminal::new(TestBackend::new(120, 32)).unwrap();
            let screen = draw(&mut terminal, &mut app).join("\n");
            assert!(
                screen.contains(&format!("{:<20} {shown} ", "status")),
                "{status}\n{screen}"
            );
            assert!(!screen.contains("dormant"), "{screen}");
            assert!(!screen.contains("As Written"), "{screen}");
        }
    }

    /// Twelve identifiers: all visible at 120 × 32; at 80 × 24 the list
    /// overflows and the last (the ended registration) is reached by
    /// scrolling, with its registration shown beneath the list.
    #[test]
    fn identifiers_view_reaches_every_row_when_it_overflows() {
        let mut app = App::new(&[], crate::tui::DEFAULT_TUI_SEARCH_PAGE_SIZE);
        app.route = Route::Detail;
        app.detail = Some(company_with_twelve_identifiers());
        press(&mut app, crossterm::event::KeyCode::Char('i'));
        assert_eq!(app.route, Route::Identifiers);

        let mut wide = Terminal::new(TestBackend::new(120, 32)).unwrap();
        let lines = draw(&mut wide, &mut app);
        assert!(lines.iter().any(|line| line.contains("identifiers · 12")));
        assert!(lines.iter().any(|line| line.contains("1000011-0")));
        let ended = lines
            .iter()
            .position(|line| line.contains("FI07654321"))
            .unwrap();
        assert!(lines[ended].contains("ended") && lines[ended].contains("2014"));
        assert!(
            ended
                > lines
                    .iter()
                    .position(|line| line.contains("1000011-0"))
                    .unwrap(),
            "ended registrations follow the current ones"
        );

        let mut narrow = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let lines = draw(&mut narrow, &mut app);
        assert!(
            !lines.iter().any(|line| line.contains("FI07654321")),
            "twelve rows overflow at 80 x 24\n{}",
            lines.join("\n")
        );
        for _ in 0..11 {
            press(&mut app, crossterm::event::KeyCode::Down);
        }
        let lines = draw(&mut narrow, &mut app);
        assert!(lines
            .iter()
            .any(|line| line.contains("› ") && line.contains("FI07654321")));
        assert!(lines
            .iter()
            .any(|line| line.contains("valid to") && line.contains("2014")));
        press(&mut app, crossterm::event::KeyCode::Down);
        assert_eq!(
            app.identifier_selection, 11,
            "the selection stops at the last row"
        );
        press(&mut app, crossterm::event::KeyCode::Esc);
        assert_eq!(app.route, Route::Detail);
    }

    /// A resize from 120 × 32 to 80 × 24 keeps the selected last row in view
    /// and switches to the narrow table with its registration pane.
    #[test]
    fn identifiers_view_keeps_the_selection_across_a_resize() {
        let mut app = App::new(&[], crate::tui::DEFAULT_TUI_SEARCH_PAGE_SIZE);
        app.route = Route::Detail;
        app.detail = Some(company_with_twelve_identifiers());
        press(&mut app, crossterm::event::KeyCode::Char('i'));
        press(&mut app, crossterm::event::KeyCode::End);
        let mut terminal = Terminal::new(TestBackend::new(120, 32)).unwrap();
        let lines = draw(&mut terminal, &mut app);
        assert!(lines
            .iter()
            .any(|line| line.contains("› ") && line.contains("FI07654321")));
        terminal.backend_mut().resize(80, 24);
        terminal.resize(Rect::new(0, 0, 80, 24)).unwrap();
        let lines = draw(&mut terminal, &mut app);
        assert_eq!(lines.len(), 24);
        assert!(lines
            .iter()
            .any(|line| line.contains("› ") && line.contains("FI07654321")));
        assert!(lines
            .iter()
            .any(|line| line.contains("source") && line.contains("synthetic_tax")));
        assert!(!lines.iter().any(|line| line.contains("FROM")));
    }

    /// The Finnish company's ownership view, opened from its company view.
    fn ownership_app(
        holders: serde_json::Value,
        owners: Result<
            crate::client::ApiResponse<crate::client::CompanyBeneficialOwnerPage>,
            crate::tui::effect::UiFailure,
        >,
    ) -> App {
        use crate::tui::app::ownership_fixtures::{result, served, COMPANY_ID};

        let mut app = App::new(&[], crate::tui::DEFAULT_TUI_SEARCH_PAGE_SIZE);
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
        app.apply(result(app.generation, served(holders), owners));
        assert_eq!(app.route, Route::Ownership);
        app
    }

    fn finnish_app() -> App {
        use crate::tui::app::ownership_fixtures::{holders, owners, served};
        ownership_app(holders(), served(owners()))
    }

    /// The text of the selected-row pane, beneath the list.
    fn pane(lines: &[String]) -> Vec<String> {
        let top = lines
            .iter()
            .position(|line| line.contains("┌ selected · "))
            .expect("the selected row has a pane");
        lines[top..]
            .iter()
            .take_while(|line| !line.starts_with('└'))
            .cloned()
            .collect()
    }

    /// A computed owner shows its threshold and no dates, a declared owner its
    /// dates; neither shows a fact. An interest shows its fact first; a holder
    /// statement its reason and no fact.
    #[test]
    fn ownership_pane_shows_the_fact_of_an_interest_only() {
        let mut app = finnish_app();
        let mut terminal = Terminal::new(TestBackend::new(120, 32)).unwrap();
        let has = |lines: &[String], label: &str, value: &str| {
            lines
                .iter()
                .any(|line| line.starts_with(&format!("│{label:<20} {value}")))
        };

        let computed = pane(&draw(&mut terminal, &mut app));
        assert!(computed[0].contains("selected · computed beneficial owner"));
        assert!(has(&computed, "threshold", "FI >25"));
        assert!(!computed.iter().any(|line| line.contains("valid from")));
        assert!(!computed.iter().any(|line| line.contains("fact")));

        press(&mut app, crossterm::event::KeyCode::Down);
        let declared = pane(&draw(&mut terminal, &mut app));
        assert!(has(&declared, "valid from", "2024-01"));
        assert!(!declared.iter().any(|line| line.contains("threshold")));
        assert!(!declared.iter().any(|line| line.contains("fact")));

        press(&mut app, crossterm::event::KeyCode::Down);
        let person = pane(&draw(&mut terminal, &mut app));
        assert!(person[0].contains("selected · interest"));
        assert!(
            person[1].starts_with("│fact                 fact_024d2pf2dbsqqg28t5cy4tqkff"),
            "{}",
            person.join("\n")
        );
        assert!(has(&person, "date of birth", "1980-05"));

        press(&mut app, crossterm::event::KeyCode::Down);
        press(&mut app, crossterm::event::KeyCode::Down);
        let banded = pane(&draw(&mut terminal, &mut app));
        assert!(has(&banded, "fact", "fact_044d2pf2dbsqqg28t5cy4tqkff"));
        assert!(has(&banded, "holder", "statement_only"));
        assert!(has(&banded, "share", "10..25"));

        press(&mut app, crossterm::event::KeyCode::Down);
        let statement = pane(&draw(&mut terminal, &mut app));
        assert!(statement[0].contains("selected · holder statement"));
        assert!(has(&statement, "reason", "not_found"));
        assert!(has(
            &statement,
            "statement",
            "as written; attached to no registered unit, not a fact"
        ));
        assert!(!statement.iter().any(|line| line.contains("fact_")));
    }

    /// Every row is reached at every supported size, the last one by
    /// scrolling where the list overflows, and so is every field of the
    /// selected row: the pane beneath the list shows them all or names
    /// Enter, which shows them on their own, scrolled. The selection survives
    /// a resize to the narrow table, which names the key in the pane instead.
    #[test]
    fn ownership_view_reaches_every_row_at_every_supported_size() {
        use crossterm::event::KeyCode;

        let shows = |lines: &[String], text: &str| lines.iter().any(|line| line.contains(text));
        for (width, height) in [(60, 12), (80, 24), (100, 30), (120, 32), (160, 45)] {
            let size = format!("{width}x{height}");
            let mut app = finnish_app();
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            let lines = draw(&mut terminal, &mut app);
            assert!(shows(&lines, "› owner"), "{size}\n{}", lines.join("\n"));
            assert_eq!(shows(&lines, "ID OR KEY"), width >= 100);
            for row in 0..6 {
                app.ownership_selection = row;
                let lines = draw(&mut terminal, &mut app);
                // `source` is every row's last field.
                assert!(
                    shows(&lines, "│source ") != shows(&lines, ALL_FIELDS_HINT),
                    "{size}, row {row}: neither every field nor Enter\n{}",
                    lines.join("\n")
                );
            }
            press(&mut app, KeyCode::End);
            let lines = draw(&mut terminal, &mut app);
            assert!(
                lines
                    .iter()
                    .any(|line| line.contains("› statement") && line.contains("Example Nordic")),
                "{size}\n{}",
                lines.join("\n")
            );

            // The banded interest in a unit known only from statements: its
            // fact and its key come first, the rest by scrolling.
            press(&mut app, KeyCode::Up);
            press(&mut app, KeyCode::Enter);
            let lines = draw(&mut terminal, &mut app);
            assert!(!shows(&lines, "ROW"), "{size}: the list gives way");
            assert!(
                shows(
                    &lines,
                    "│fact                 fact_044d2pf2dbsqqg28t5cy4tqkff"
                ) && shows(&lines, "│ID or key            FI 7654321-2"),
                "{size}\n{}",
                lines.join("\n")
            );
            assert!(shows(&lines, " of 12 · Esc list "), "{}", lines.join("\n"));
            press(&mut app, KeyCode::End);
            let lines = draw(&mut terminal, &mut app);
            assert!(
                shows(&lines, "│source               official_company_register"),
                "{size}\n{}",
                lines.join("\n")
            );
            press(&mut app, KeyCode::Esc);
            let lines = draw(&mut terminal, &mut app);
            assert!(
                shows(&lines, "› interest  statement_only"),
                "{size}: Esc returns to the list and its selection\n{}",
                lines.join("\n")
            );

            // The declared owner: both of its dates, then its source.
            press(&mut app, KeyCode::Home);
            press(&mut app, KeyCode::Down);
            press(&mut app, KeyCode::Enter);
            press(&mut app, KeyCode::End);
            let lines = draw(&mut terminal, &mut app);
            for field in [
                "│valid from           2024-01",
                "│valid to             n/a",
                "│source               official_company_register",
            ] {
                assert!(
                    shows(&lines, field),
                    "{size}: {field}\n{}",
                    lines.join("\n")
                );
            }
            // Ten fields; the body keeps all but the header, footer and borders.
            let last_scroll = 10usize.saturating_sub(usize::from(height) - 6);
            press(&mut app, KeyCode::Up);
            assert_eq!(
                app.ownership_fields,
                Some(last_scroll.saturating_sub(1)),
                "{size}: Up scrolls back from where End stopped"
            );
            press(&mut app, KeyCode::Enter);
            assert_eq!(app.ownership_fields, None, "Enter returns to the list");
            press(&mut app, KeyCode::Esc);
            assert_eq!(app.route, Route::Detail);
        }

        let mut app = finnish_app();
        let mut terminal = Terminal::new(TestBackend::new(120, 32)).unwrap();
        press(&mut app, crossterm::event::KeyCode::End);
        press(&mut app, crossterm::event::KeyCode::Up);
        draw(&mut terminal, &mut app);
        terminal.backend_mut().resize(80, 24);
        terminal.resize(Rect::new(0, 0, 80, 24)).unwrap();
        let lines = draw(&mut terminal, &mut app);
        assert!(lines
            .iter()
            .any(|line| line.contains("› interest") && line.contains("Example Parent Oy")));
        assert!(pane(&lines)
            .iter()
            .any(|line| line.contains("ID or key") && line.contains("FI 7654321-2")));
    }

    /// A holder page served with a withheld-row count, zero included, comes
    /// from a key with `ownership:corporate` as the only ownership scope,
    /// alongside `companies:read`: the locked owners name the missing scope and
    /// the withheld line counts the rows, "at least" once rows are left. Beside a full
    /// holder page, or beside served owners, a 403 says only that the request
    /// was refused; a locked holder list also names what it requires. Both
    /// refused: one locked notice, no table, every scope in view at 60 × 12.
    #[test]
    fn ownership_view_shows_locked_lists_and_the_withheld_note() {
        use crate::tui::app::ownership_fixtures::{corporate_holders, holders, refused, served};

        let mut corporate = corporate_holders();
        corporate["has_more"] = serde_json::json!(true);
        let mut app = ownership_app(corporate, refused(403, "permission_denied"));
        let mut terminal = Terminal::new(TestBackend::new(120, 32)).unwrap();
        let lines = draw(&mut terminal, &mut app);
        let text = lines.join("\n");
        assert!(
            text.contains("ownership · Example Robotics Oy · 3 holder rows"),
            "{text}"
        );
        assert!(text.contains("│beneficial owners    locked: the key lacks ownership:read"));
        assert!(text.contains("│note                 more than 3 holder rows"));
        assert!(text.contains("│withheld             at least 1 natural-person row"));
        assert!(!text.contains("np_") && !text.contains("Example Owner"));
        assert!(!text.contains("› owner"));

        // A count of zero still marks a page served without ownership:read.
        let mut corporate = corporate_holders();
        corporate["withheld_natural_persons"] = serde_json::json!(0);
        app.apply(crate::tui::app::ownership_fixtures::result(
            app.generation,
            served(corporate),
            refused(403, "permission_denied"),
        ));
        let text = draw(&mut terminal, &mut app).join("\n");
        assert!(text.contains("│beneficial owners    locked: the key lacks ownership:read"));
        assert!(text.contains("│withheld             0 natural-person rows"));

        // A full holder page beside an owners 403: no scope is named.
        app.apply(crate::tui::app::ownership_fixtures::result(
            app.generation,
            served(holders()),
            refused(403, "permission_denied"),
        ));
        let text = draw(&mut terminal, &mut app).join("\n");
        assert!(
            text.contains("│beneficial owners    locked: the request returned 403"),
            "{text}"
        );
        assert!(!text.contains("lacks") && !text.contains("withheld"));
        assert!(text.contains("interest  person         Example Owner"));

        // A holders 403 beside served owners, whole at 80 columns.
        let mut narrow = Terminal::new(TestBackend::new(80, 24)).unwrap();
        app.apply(crate::tui::app::ownership_fixtures::result(
            app.generation,
            refused(403, "permission_denied"),
            served(crate::tui::app::ownership_fixtures::owners()),
        ));
        let text = draw(&mut narrow, &mut app).join("\n");
        assert!(
            text.contains("│holders              locked: the request returned 403"),
            "{text}"
        );
        assert!(
            text.contains(
                "│holders require      companies:read + (ownership:read or ownership:corporate) │"
            ),
            "{text}"
        );

        app.apply(crate::tui::app::ownership_fixtures::result(
            app.generation,
            refused(403, "permission_denied"),
            refused(403, "permission_denied"),
        ));
        let text = draw(&mut terminal, &mut app).join("\n");
        assert!(
            text.contains("│Locked: both ownership requests returned 403."),
            "{text}"
        );
        assert!(text.contains(
            "│Holders need companies:read and either ownership:read or ownership:corporate."
        ));
        assert!(text.contains("│Beneficial owners need companies:read and ownership:read."));
        assert!(!text.contains("ROW") && !text.contains("API key"));
        assert_eq!(
            app.notice.as_deref(),
            Some("both ownership requests returned 403")
        );

        // The supported minimum still shows every scope a list needs.
        let mut smallest = Terminal::new(TestBackend::new(60, 12)).unwrap();
        let text = draw(&mut smallest, &mut app).join("\n");
        for scope in ["companies:read", "ownership:read", "ownership:corporate"] {
            assert!(text.contains(scope), "{scope} missing at 60 × 12:\n{text}");
        }

        let mut owners = crate::tui::app::ownership_fixtures::owners();
        owners["data"] = serde_json::json!([]);
        owners.as_object_mut().unwrap().remove("computation");
        let mut app = ownership_app(
            crate::tui::app::ownership_fixtures::empty_holders(),
            served(owners),
        );
        let text = draw(&mut terminal, &mut app).join("\n");
        assert!(text.contains("│computation          none: no run has processed this company yet"));
        assert!(text.contains("No beneficial owner or holder rows are served for this company."));
        assert!(!text.contains("selected · "));
    }

    /// The facts come before the guidance: at the 60 × 12 minimum, a holders
    /// 403 beside a capped owners page still shows the refusal and the
    /// warning that more beneficial-owner rows exist; the `holders require`
    /// line gives way.
    #[test]
    fn ownership_summary_keeps_the_refusal_and_the_cap_at_60_by_12() {
        use crate::tui::app::ownership_fixtures::{holders, owners, refused, served};

        let capped = || {
            let mut page = owners();
            page["has_more"] = serde_json::json!(true);
            served(page)
        };
        let mut app = ownership_app(holders(), capped());
        app.apply(crate::tui::app::ownership_fixtures::result(
            app.generation,
            refused(403, "permission_denied"),
            capped(),
        ));
        let mut smallest = Terminal::new(TestBackend::new(60, 12)).unwrap();
        let text = draw(&mut smallest, &mut app).join("\n");
        assert!(
            text.contains("│holders              locked: the request returned 403"),
            "{text}"
        );
        assert!(
            text.contains("│note                 more than 2 beneficial-owner rows"),
            "{text}"
        );
        assert!(text.contains("› owner"), "{text}");
    }

    fn capped(mut page: serde_json::Value) -> serde_json::Value {
        page["has_more"] = serde_json::json!(true);
        page
    }

    /// At 60 × 20 with a row selected, a holders 403 beside a capped owners
    /// page keeps the refusal and the cap: the detail pane gives way first.
    #[test]
    fn ownership_facts_come_before_the_detail_pane_at_60_by_20() {
        use crate::tui::app::ownership_fixtures::{holders, owners, refused, served};

        let mut app = ownership_app(holders(), served(capped(owners())));
        app.apply(crate::tui::app::ownership_fixtures::result(
            app.generation,
            refused(403, "permission_denied"),
            served(capped(owners())),
        ));
        let mut terminal = Terminal::new(TestBackend::new(60, 20)).unwrap();
        let text = draw(&mut terminal, &mut app).join("\n");
        assert!(text.contains("› owner"), "{text}");
        assert!(
            text.contains("│holders              locked: the request returned 403"),
            "{text}"
        );
        assert!(
            text.contains("│note                 more than 2 beneficial-owner rows"),
            "{text}"
        );
    }

    /// At 60 × 12, two capped lists each keep their own cap line.
    #[test]
    fn ownership_two_caps_each_keep_a_line_at_60_by_12() {
        use crate::tui::app::ownership_fixtures::{holders, owners, served};

        let mut app = ownership_app(capped(holders()), served(capped(owners())));
        let mut terminal = Terminal::new(TestBackend::new(60, 12)).unwrap();
        let text = draw(&mut terminal, &mut app).join("\n");
        assert!(
            text.contains("│note                 more than 4 holder rows"),
            "{text}"
        );
        assert!(
            text.contains("│note                 more than 2 beneficial-owner rows"),
            "{text}"
        );
    }

    /// At 60 × 12, a capped corporate holder page keeps the refusal, the cap
    /// and the withheld count with its qualifier, each whole.
    #[test]
    fn ownership_capped_corporate_page_keeps_every_fact_at_60_by_12() {
        use crate::tui::app::ownership_fixtures::{corporate_holders, refused};

        let mut app = ownership_app(
            capped(corporate_holders()),
            refused(403, "permission_denied"),
        );
        let mut terminal = Terminal::new(TestBackend::new(60, 12)).unwrap();
        let text = draw(&mut terminal, &mut app).join("\n");
        assert!(
            text.contains("│beneficial owners    locked: the key lacks ownership:read"),
            "{text}"
        );
        assert!(
            text.contains("│note                 more than 3 holder rows"),
            "{text}"
        );
        assert!(
            text.contains("│withheld             at least 1 natural-person row"),
            "{text}"
        );
    }

    /// A one-row list keeps its facts when the detail pane opens: an owners
    /// 403 beside a corporate holder page of one legal-person row (uncapped
    /// with one withheld row, or capped with 123), beside a full holder page
    /// of one row, and two served lists with one row between them, at the
    /// sizes where the pane used to squeeze the summary out.
    #[test]
    fn a_one_row_list_keeps_its_facts_beside_the_detail_pane() {
        use crate::tui::app::ownership_fixtures::{
            corporate_holders, holders, owners, refused, result, served,
        };

        let fact = |label: &str, value: &str| format!("│{label:<20} {value}");
        let one_legal_person = |withheld: u32, more: bool| {
            let mut page = corporate_holders();
            page["data"]
                .as_array_mut()
                .unwrap()
                .retain(|row| row["holder"]["record_state"] == "ingested");
            page["withheld_natural_persons"] = serde_json::json!(withheld);
            if more {
                page = capped(page);
            }
            page
        };
        let with_rows = |mut page: serde_json::Value, count: usize| {
            page["data"].as_array_mut().unwrap().truncate(count);
            page
        };
        let lacks = fact("beneficial owners", "locked: the key lacks ownership:read");
        let cases = vec![
            (
                one_legal_person(1, false),
                None,
                vec![(80, 24)],
                vec![lacks.clone(), fact("withheld", "1 natural-person row")],
            ),
            (
                one_legal_person(123, true),
                None,
                vec![(60, 21), (60, 22), (71, 22), (80, 24), (101, 36)],
                vec![
                    lacks.clone(),
                    fact("note", "more than 1 holder row"),
                    fact("withheld", "at least 123 natural-person rows"),
                ],
            ),
            (
                with_rows(holders(), 1),
                None,
                vec![(60, 20), (112, 32)],
                vec![fact(
                    "beneficial owners",
                    "locked: the request returned 403",
                )],
            ),
            (
                capped(with_rows(holders(), 1)),
                Some(capped(with_rows(owners(), 0))),
                vec![(60, 22), (80, 24), (120, 40)],
                vec![
                    fact("note", "more than 1 holder row"),
                    fact("note", "more than 0 beneficial-owner rows"),
                ],
            ),
            (
                capped(with_rows(holders(), 0)),
                Some(capped(with_rows(owners(), 1))),
                vec![(60, 22), (80, 24), (120, 40)],
                vec![
                    fact("note", "more than 0 holder rows"),
                    fact("note", "more than 1 beneficial-owner row"),
                ],
            ),
        ];
        for (holder_page, owner_page, sizes, facts) in cases {
            let mut app = ownership_app(holders(), served(owners()));
            app.apply(result(
                app.generation,
                served(holder_page),
                owner_page.map_or_else(|| refused(403, "permission_denied"), served),
            ));
            for (width, height) in sizes {
                let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
                let text = draw(&mut terminal, &mut app).join("\n");
                assert!(text.contains("› "), "{width} × {height}\n{text}");
                for fact in &facts {
                    assert!(
                        text.contains(fact.as_str()),
                        "{width} × {height}: {fact:?} is not whole\n{text}"
                    );
                }
                if (width, height) == (80, 24) {
                    assert!(text.contains("┌ selected · "), "{text}");
                }
            }
        }
    }

    /// The invariant of the ownership view: every fact line (each refusal,
    /// each capped list's `more than N … rows`, the withheld count with its
    /// qualifier) is whole at every supported size, guidance and the detail
    /// pane giving way first, and a one-row list keeps the guidance wherever
    /// a two-row list does.
    ///
    /// Which summary lines show depends only on the body height, the number
    /// of fact lines, the guidance line and whether the lists hold 0, 1 or
    /// more rows (the pane admission, the list allocation and the summary
    /// check); it does not depend on the width or on which row is selected.
    /// The width only cuts text, tightest in the 37-cell value column at 60
    /// columns, and the longest texts come with 200 rows. So: every height
    /// from 12 to 26 (past the last threshold, 23) and 40 at width 60 with 0,
    /// 1, 2 and 200 rows; 12, 13, 17, 18, 20 to 24 and 40 at width 80, where
    /// the guidance line becomes whole, and 12, 18, 20 to 23 and 40 at 100 and
    /// 120, where only the table gains columns, with 0, 1 and 2 rows; and ten
    /// sizes at which an earlier layout dropped or cut a fact, there also with
    /// the last of two or more rows selected.
    #[test]
    fn ownership_fact_lines_are_whole_at_every_supported_size() {
        use crate::tui::app::ownership_fixtures::{
            corporate_holders, holders, owners, refused, result, served,
        };

        fn rows(mut page: serde_json::Value, count: usize) -> serde_json::Value {
            let data = page["data"].as_array().unwrap().clone();
            page["data"] = data.iter().cycle().take(count).cloned().collect();
            page
        }
        fn refusal<T>() -> Result<crate::client::ApiResponse<T>, crate::tui::effect::UiFailure> {
            refused(403, "permission_denied")
        }
        let fact = |label: &str, value: &str| format!("│{label:<20} {value}");
        let more = |count: usize, kind: &str| format!("more than {}", row_count(count, kind));
        let lacks = || fact("beneficial owners", "locked: the key lacks ownership:read");
        let returned = |label| fact(label, "locked: the request returned 403");
        let mut corporate = corporate_holders();
        corporate["withheld_natural_persons"] = serde_json::json!(2);
        // (outcome, rows, response, fact lines), each built once; two rows come
        // before one, whose guidance is compared with theirs.
        let mut cases = Vec::new();
        for count in [0, 2, 1, 200] {
            let mut add = |name: &'static str, holders, owners, facts: Vec<String>| {
                cases.push((name, count, result(0, holders, owners), facts));
            };
            add(
                "both capped",
                served(capped(rows(holders(), count))),
                served(capped(rows(owners(), count))),
                vec![
                    fact("note", &more(count, "holder")),
                    fact("note", &more(count, "beneficial-owner")),
                ],
            );
            add(
                "owners 403, capped corporate holders",
                served(capped(rows(corporate_holders(), count))),
                refusal(),
                vec![
                    lacks(),
                    fact("note", &more(count, "holder")),
                    fact("withheld", "at least 1 natural-person row"),
                ],
            );
            add(
                "owners 403, capped full holders",
                served(capped(rows(holders(), count))),
                refusal(),
                vec![
                    returned("beneficial owners"),
                    fact("note", &more(count, "holder")),
                ],
            );
            add(
                "holders 403, capped owners",
                refusal(),
                served(capped(rows(owners(), count))),
                vec![
                    returned("holders"),
                    fact("note", &more(count, "beneficial-owner")),
                ],
            );
            if count == 200 {
                continue;
            }
            add(
                "owners 403, corporate holders",
                served(rows(corporate.clone(), count)),
                refusal(),
                vec![lacks(), fact("withheld", "2 natural-person rows")],
            );
            add(
                "holders 403, owners",
                refusal(),
                served(rows(owners(), count)),
                vec![returned("holders")],
            );
            if count == 1 {
                add(
                    "both capped, holder rows only",
                    served(capped(rows(holders(), 1))),
                    served(capped(rows(owners(), 0))),
                    vec![
                        fact("note", &more(1, "holder")),
                        fact("note", &more(0, "beneficial-owner")),
                    ],
                );
                add(
                    "both capped, owner rows only",
                    served(capped(rows(holders(), 0))),
                    served(capped(rows(owners(), 1))),
                    vec![
                        fact("note", &more(0, "holder")),
                        fact("note", &more(1, "beneficial-owner")),
                    ],
                );
            }
            if count == 0 {
                add(
                    "both 403",
                    refusal(),
                    refusal(),
                    vec!["│Locked: both ownership requests returned 403.".to_owned()],
                );
            }
        }
        let mut cases: Vec<_> = cases
            .into_iter()
            .map(|(name, count, outcome, facts)| {
                let crate::tui::effect::EffectResult::Ownership {
                    holders, owners, ..
                } = outcome
                else {
                    unreachable!()
                };
                let mut app = ownership_app(
                    crate::tui::app::ownership_fixtures::holders(),
                    served(crate::tui::app::ownership_fixtures::owners()),
                );
                app.apply(result(app.generation, holders, owners));
                (name, count, app, facts)
            })
            .collect();

        let reviewed = [
            (60, 12),
            (60, 20),
            (60, 21),
            (60, 22),
            (71, 22),
            (80, 24),
            (101, 36),
            (112, 32),
            (120, 40),
            (128, 48),
        ];
        let mut sizes: Vec<(u16, u16)> = (12..=26).chain([40]).map(|height| (60, height)).collect();
        sizes.extend([12, 13, 17, 18, 20, 21, 22, 23, 24, 40].map(|height| (80, height)));
        for width in [100, 120] {
            sizes.extend([12, 18, 20, 21, 22, 23, 40].map(|height| (width, height)));
        }
        sizes.extend(
            reviewed
                .iter()
                .filter(|size| !sizes.contains(size))
                .copied()
                .collect::<Vec<_>>(),
        );
        let mut terminal = Terminal::new(TestBackend::new(60, 12)).unwrap();
        for &(width, height) in &sizes {
            terminal.backend_mut().resize(width, height);
            let selections: &[bool] = if reviewed.contains(&(width, height)) {
                &[false, true]
            } else {
                &[false]
            };
            let mut guidance_with_two_rows = std::collections::HashMap::new();
            for (name, count, app, facts) in &mut cases {
                if *count == 200 && width != 60 {
                    continue;
                }
                let shown = app.ownership.as_ref().unwrap().rows().len();
                for &last in selections.iter().filter(|&&last| !last || shown > 1) {
                    app.ownership_selection = if last { shown.saturating_sub(1) } else { 0 };
                    let text = draw(&mut terminal, app).join("\n");
                    for fact in facts.iter() {
                        assert!(
                            text.contains(fact.as_str()),
                            "{name}, {count} rows, {width} × {height}, last {last}: \
                             {fact:?} is not whole\n{text}"
                        );
                    }
                    let guidance = text.contains("│holders require");
                    match count {
                        2 => {
                            guidance_with_two_rows.insert((*name, last), guidance);
                        }
                        1 if name.starts_with("holders 403") => assert!(
                            guidance || !guidance_with_two_rows[&(*name, last)],
                            "{name} at {width} × {height}: the one-row list lost the guidance \
                             a two-row list shows\n{text}"
                        ),
                        _ => {}
                    }
                }
            }
        }
    }

    /// The computation line gives each state with its run, and spells out
    /// the two that are easy to misread.
    #[test]
    fn ownership_computation_line_explains_not_found_and_unavailable() {
        use crate::tui::app::ownership_fixtures::{holders, owners, served};

        for (state, text) in [
            ("verified", "verified"),
            (
                "not_found",
                "not_found (no computed owner is served; not a finding of no owner)",
            ),
            (
                "unavailable",
                "unavailable (no single jurisdiction or no threshold rule)",
            ),
        ] {
            let mut owners = owners();
            owners["computation"]["state"] = serde_json::json!(state);
            let mut app = ownership_app(holders(), served(owners));
            let mut terminal = Terminal::new(TestBackend::new(160, 45)).unwrap();
            let lines = draw(&mut terminal, &mut app);
            let line = format!(
                "│computation          {text} · 2026-07-15T08:00:00.000000Z · ownership-compute/v1 "
            );
            assert!(
                lines.iter().any(|shown| shown.starts_with(&line)),
                "{state}\n{}",
                lines.join("\n")
            );
        }
    }

    /// Names reach the view inert, escaped as the ownership tables escape
    /// them, rather than silently dropped; so does an owner's kind, in the
    /// row and in the selected row's title.
    #[test]
    fn ownership_view_escapes_terminal_controls_in_names() {
        use crate::tui::app::ownership_fixtures::{holders, owners, served};

        let control = "Example \x1b]52;c;YXVkaXQ=\x07 Oy";
        let mut holders = holders();
        holders["data"][1]["stated"]["name"] = serde_json::json!(control);
        let mut owners = owners();
        owners["data"][0]["person"]["name"] = serde_json::json!(control);
        owners["data"][1]["kind"] = serde_json::json!("declared\x1b[2J");
        let mut app = ownership_app(holders, served(owners));
        press(&mut app, crossterm::event::KeyCode::End);
        let mut terminal = Terminal::new(TestBackend::new(160, 45)).unwrap();
        let lines = draw(&mut terminal, &mut app);
        let escaped = "Example \\u{1b}]52;c;YXVkaXQ=\\u{7} Oy";
        assert_eq!(
            lines.iter().filter(|line| line.contains(escaped)).count(),
            3,
            "the owner row, the statement row and its pane\n{}",
            lines.join("\n")
        );
        assert!(lines.iter().all(|line| !line.chars().any(char::is_control)));

        press(&mut app, crossterm::event::KeyCode::Home);
        press(&mut app, crossterm::event::KeyCode::Down);
        let lines = draw(&mut terminal, &mut app);
        let kind = "declared\\u{1b}[2J";
        // The column cuts the kind short; the escape comes first.
        assert!(
            lines
                .iter()
                .any(|line| line.contains("› owner     declared\\u{1b}")),
            "{}",
            lines.join("\n")
        );
        assert!(
            pane(&lines)[0].contains(&format!("┌ selected · {kind} beneficial owner ")),
            "{}",
            lines.join("\n")
        );
        assert!(lines.iter().all(|line| !line.chars().any(char::is_control)));
    }

    #[test]
    fn query_window_keeps_a_wide_character_cursor_visible() {
        let query = "abcdefghij🙂k";
        let cursor = query.find('🙂').unwrap() + '🙂'.len_utf8();
        let (visible, column) = query_window(query, cursor, 6);

        assert_eq!(visible, "hij🙂k");
        assert_eq!(column, 5);
    }

    /// The company of the financial fixtures with its list, its income
    /// statement (the first line selected) and Example E loaded.
    fn financial_app() -> App {
        use crate::tui::app::financial_fixtures::{fact, list, statement, COMPANY_ID, INCOME_ID};
        use crate::tui::app::{FactEvidenceView, FinancialsView, StatementView};

        let mut app = App::new(&[], crate::tui::DEFAULT_TUI_SEARCH_PAGE_SIZE);
        app.detail = Some(
            serde_json::from_value(serde_json::json!({
                "id": COMPANY_ID,
                "object": "company",
                "lifecycle": {"status": "active"},
                "name": "Example Robotics Oy"
            }))
            .unwrap(),
        );
        app.financials = Some(FinancialsView {
            company_id: COMPANY_ID.parse().unwrap(),
            list: FinancialAnswer::Served(serde_json::from_value(list()).unwrap()),
            request_id: Some("req_list".to_owned()),
            stale: false,
        });
        let statement: crate::client::Envelope<crate::client::FinancialStatementResource> =
            serde_json::from_value(statement()).unwrap();
        app.statement = Some(StatementView {
            financial_id: INCOME_ID.parse().unwrap(),
            statement: FinancialAnswer::Served(statement.data),
            request_id: Some("req_statement".to_owned()),
            stale: false,
        });
        let fact: crate::client::Envelope<FactResource> = serde_json::from_value(fact()).unwrap();
        app.fact_evidence = Some(FactEvidenceView {
            fact_id: fact.data.id.clone(),
            column: "own period",
            fact: FinancialAnswer::Served(fact.data),
            stale: false,
        });
        app
    }

    /// The rendered text of every scroll position of the evidence, one line
    /// per terminal row, with the border and the label column dropped.
    fn evidence_text(terminal: &mut Terminal<TestBackend>, app: &mut App) -> String {
        let mut text = Vec::new();
        for scroll in 0..80 {
            app.evidence_scroll = scroll;
            let lines = draw(terminal, app);
            text.extend(
                lines
                    .iter()
                    .filter(|line| line.starts_with('│'))
                    .map(|line| line.trim_matches('│').to_owned()),
            );
        }
        text.join("\n")
    }

    /// At every supported size each financial screen draws, the selected
    /// row's amounts, periods and IDs print whole (never cut, never
    /// regrouped) and no line of the evidence is lost: a long value
    /// continues under its label.
    #[test]
    fn financial_screens_print_whole_amounts_and_ids_at_every_supported_size() {
        use crate::tui::app::financial_fixtures::{INCOME_ID, LONG_AMOUNT, REVENUE_FACT_ID};

        for (width, height) in [(60, 12), (80, 24), (100, 30), (120, 32), (160, 45)] {
            let mut app = financial_app();
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            let size = format!("{width} × {height}");

            app.route = Route::Financials;
            let lines = draw(&mut terminal, &mut app);
            assert_eq!(lines.len(), usize::from(height));
            let selected = lines
                .iter()
                .find(|line| line.contains("› "))
                .unwrap_or_else(|| panic!("no selected statement at {size}\n{lines:#?}"));
            assert!(
                selected.contains("income_statement")
                    && selected.contains("2025-01-01..2025-12-31"),
                "{size}: {selected}"
            );
            if width >= 110 {
                assert!(selected.contains(INCOME_ID), "{size}: {selected}");
            }

            app.route = Route::Statement;
            let lines = draw(&mut terminal, &mut app);
            let selected = lines
                .iter()
                .find(|line| line.contains("› "))
                .unwrap_or_else(|| panic!("no selected line at {size}\n{lines:#?}"));
            assert!(
                selected.contains(LONG_AMOUNT) && selected.contains("39870000"),
                "{size}: {selected}"
            );

            // Where column, value and fact ID cannot share a line, the
            // fact's cells are stacked, each whole.
            app.route = Route::Line;
            let lines = draw(&mut terminal, &mut app);
            if width >= 80 {
                let selected = lines
                    .iter()
                    .find(|line| line.contains("› own period"))
                    .unwrap_or_else(|| panic!("no selected fact at {size}\n{lines:#?}"));
                assert!(
                    selected.contains(REVENUE_FACT_ID) && selected.contains(LONG_AMOUNT),
                    "{size}: {selected}"
                );
            } else {
                let first = lines
                    .iter()
                    .position(|line| line.contains("› column  own period"))
                    .unwrap_or_else(|| panic!("no selected fact at {size}\n{lines:#?}"));
                assert!(
                    lines[first + 1].contains(&format!("value   {LONG_AMOUNT}"))
                        && lines[first + 2].contains(&format!("fact id {REVENUE_FACT_ID}")),
                    "{size}\n{lines:#?}"
                );
            }

            app.route = Route::Evidence;
            let text = evidence_text(&mut terminal, &mut app);
            for field in [
                "display value        (346)",
                "scale                3",
                "negated              no",
                "local name           Liikevoitto (-tappio)",
                "section heading      Tuloslaskelma",
                "period heading       1.1.–31.12.2025",
                "image                available",
            ] {
                assert!(text.contains(field), "{size}: {field}\n{text}");
            }
            let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
            for whole in [
                "region value p.4 x 0.6182 y 0.4127 w 0.0831 h 0.0119",
                "image file cgd facts evidence-image fact_03f6j9n2r5v8y1b4e7h0m3q6t9 q89sbh5mbvv1c0dy --out <path>",
            ] {
                assert!(words.contains(whole), "{size}: {whole}\n{text}");
            }
            assert!(
                !text.contains("image size") && !text.contains("image highlight"),
                "{size}: the terminal shows no image plan\n{text}"
            );
        }
    }

    /// The absent keys follow the lines with their reason, and the
    /// conflicting line prints `conflicting` with the facts it names.
    #[test]
    fn statement_shows_the_absent_keys_and_the_conflicting_line() {
        use crate::tui::app::financial_fixtures::CONFLICTING_FACT_IDS;

        let mut app = financial_app();
        let mut terminal = Terminal::new(TestBackend::new(120, 32)).unwrap();
        app.route = Route::Statement;
        let lines = draw(&mut terminal, &mut app);
        let words = |prefix: &str| {
            lines
                .iter()
                .map(|line| line.trim_matches('│').trim_start_matches("› ").trim())
                .find(|line| line.starts_with(prefix))
                .unwrap_or_else(|| panic!("no {prefix}\n{lines:#?}"))
                .split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            words("current_assets"),
            [
                "current_assets",
                "Current",
                "assets",
                "current_assets",
                "conflicting",
                "n/a",
                "n/a"
            ]
        );
        assert_eq!(
            words("cash_and_cash_equivalents"),
            [
                "cash_and_cash_equivalents",
                "Cash",
                "and",
                "cash",
                "equivalents",
                "not_found"
            ]
        );
        assert_eq!(words("ABSENT KEY"), ["ABSENT", "KEY", "NAME", "REASON"]);

        app.statement_selection = 2;
        app.route = Route::Line;
        let lines = draw(&mut terminal, &mut app);
        for fact_id in CONFLICTING_FACT_IDS {
            assert!(
                lines
                    .iter()
                    .any(|line| line.contains(&format!("conflicting n/a   {fact_id}"))),
                "{fact_id}\n{lines:#?}"
            );
        }
        assert!(lines
            .iter()
            .any(|line| line.starts_with("│state                conflicting")));
    }

    /// Filed wording reaches the terminal escaped, controls and bidi
    /// formatting characters alike, on the statement and the line; a cell
    /// cut to its column ends in an ellipsis.
    #[test]
    fn financial_wording_is_escaped_and_a_cut_cell_ends_in_an_ellipsis() {
        let mut app = financial_app();
        if let Some(FinancialAnswer::Served(statement)) =
            app.statement.as_mut().map(|view| &mut view.statement)
        {
            statement.line_items[0].local_name =
                "Liikevaihto \u{1b}]52;c;YXVkaXQ=\u{7} \u{202e}yhteensä".to_owned();
        }
        let mut terminal = Terminal::new(TestBackend::new(120, 32)).unwrap();
        for route in [Route::Statement, Route::Line] {
            app.route = route;
            let lines = draw(&mut terminal, &mut app);
            let text = lines.join("\n");
            assert!(
                !text.contains('\u{1b}') && !text.contains('\u{202e}') && !text.contains('\u{7}'),
                "{route:?}\n{text}"
            );
            assert!(
                text.contains("Liikevaihto \\u{1b}]52;c;"),
                "{route:?}\n{text}"
            );
        }
        app.route = Route::Line;
        let lines = draw(&mut terminal, &mut app);
        assert!(
            lines.iter().any(|line| line.starts_with(
                "│local name           Liikevaihto \\u{1b}]52;c;YXVkaXQ=\\u{7} \\u{202e}yhteensä"
            )),
            "{lines:#?}"
        );

        assert_eq!(clip_to_width("Vastaavaa yhteensä", 10), "Vastaavaa…");
        assert_eq!(clip_to_width("現金預金", 5), "現金…");
        assert_eq!(clip_to_width("revenue", 7), "revenue");
    }

    /// A value wraps between words where it can, within a word longer than
    /// a line where it must, and loses nothing.
    #[test]
    fn a_long_value_wraps_between_words() {
        assert_eq!(
            wrap_words("synthetic_regional_register · pdf · filed 2025-04-22", 20),
            [
                "synthetic_regional_r",
                "egister · pdf ·",
                "filed 2025-04-22"
            ]
        );
        assert_eq!(wrap_words("", 8), [""]);
        assert_eq!(wrap_words("1 000 EUR", 20), ["1 000 EUR"]);
    }

    /// A 451 is the screen's own message: what is withheld, the API's code
    /// and detail as served, and the keys that apply.
    #[test]
    fn a_withheld_list_is_the_views_own_message() {
        let mut app = financial_app();
        if let Some(view) = app.financials.as_mut() {
            view.list = FinancialAnswer::Restricted(
                "source_rights_restricted: The company's matching financial statements come \
                 only from sources not cleared for this use, so none is served."
                    .to_owned(),
            );
        }
        app.route = Route::Financials;
        for (width, height) in [(60, 12), (120, 32)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            let lines = draw(&mut terminal, &mut app);
            let text = lines.join("\n");
            assert!(
                text.contains("│Withheld (451): no statement of this company"),
                "{text}"
            );
            assert!(
                text.contains("│source_rights_restricted: The company's"),
                "{text}"
            );
            if width >= 75 {
                assert!(text.contains("r refresh · Esc company"), "{text}");
            }
            assert!(!text.contains("Enter: statement"), "{text}");
        }
    }
}
