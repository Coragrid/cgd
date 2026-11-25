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
use crate::client::{CompanyStatus, Holder, OwnershipComputation};
use crate::config::{display_origin, EffectiveConfig};
use crate::output::{
    current_first, escape_terminal_controls, legal_person_key, legal_person_state, ownership_share,
    short_percent, stated_key, threshold_rule, voting_share,
};
use crate::tui::app::{
    row_count, App, CallerState, CompanyListItem, Focus, Overlay, OwnershipList, OwnershipRow,
    OwnershipView, Route, DOCUMENT_FIELD_COUNT,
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
        Route::Document => render_document(frame, body, app, theme),
        Route::Auth => render_auth(frame, body, app, theme, config),
    }
    render_footer(frame, footer, app, theme);
    if app.overlay == Some(Overlay::Help) {
        render_help(frame, area, theme);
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
                Line::raw(""),
                Line::raw("Use Tab to select document mode and inspect a doc_ ID."),
                Line::raw("Fact resources and document bytes remain governance-gated."),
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

fn render_help(frame: &mut Frame<'_>, area: Rect, theme: Theme) {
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
    let help = if popup.height >= 18 {
        vec![
            heading,
            Line::raw(""),
            Line::raw("Query"),
            Line::raw("  Tab modes · Enter submit · ←/→ move · Ctrl+W word"),
            Line::raw("  Home/End · Backspace/Delete · Ctrl+U clear · ↓ results"),
            Line::raw(""),
            Line::raw("Results and views"),
            Line::raw("  ↑/↓ or j/k select · PgUp/PgDn · Enter open · / query"),
            Line::raw("  g/G first/last · o officers · i identifiers · h ownership · r refresh"),
            Line::raw("  a auth · Esc back"),
            Line::raw(""),
            Line::raw("Global"),
            Line::raw("  F1 help · Ctrl+C cancel/exit · Ctrl+Q quit · Ctrl+Z suspend (Unix)"),
            Line::raw(""),
            Line::styled(
                "Headless parity includes cgd documents get <doc_id> --metadata",
                Style::default().fg(theme.muted),
            ),
        ]
    } else {
        vec![
            heading,
            Line::raw("Tab mode · Enter submit/open · ↑/↓ select"),
            Line::raw("←/→ edit · Ctrl+W word · Ctrl+U clear"),
            Line::raw("/ query · a auth · r refresh · Esc back"),
            Line::raw("o officers · i identifiers · h ownership"),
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
    let notice = app.notice.as_deref().unwrap_or("ready");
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
                Paragraph::new(format!("request {request_id} "))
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

fn contextual_hints(app: &App, width: u16) -> &'static str {
    if app.overlay == Some(Overlay::Help) {
        return "F1/Esc close help · Ctrl+Q quit ";
    }
    if width < 75 {
        return "F1 help · Ctrl+Q quit ";
    }
    match (app.route, app.focus) {
        (Route::Search, Focus::Query) => {
            "Enter submit · Tab mode · ↓ results · F1 help · Ctrl+Q quit "
        }
        (Route::Search, Focus::Results) => {
            "↑/↓ select · Enter open · / query · F1 help · Ctrl+Q quit "
        }
        (Route::Detail, _) if width < 100 => {
            "o officers · i identifiers · h ownership · Esc back · F1 help "
        }
        (Route::Detail, _) => {
            "o officers · i identifiers · h ownership · r refresh · Esc back · F1 help · Ctrl+Q quit "
        }
        (Route::Identifiers, _) => "↑/↓ select · Esc company · F1 help · Ctrl+Q quit ",
        (Route::Ownership, _) if app.ownership_fields.is_some() => {
            "↑/↓ scroll · Esc list · F1 help · Ctrl+Q quit "
        }
        (Route::Ownership, _) => {
            "↑/↓ select · r refresh · Esc company · F1 help · Ctrl+Q quit "
        }
        (Route::Officers, _) => "↑/↓ select · r refresh · Esc company · F1 help · Ctrl+Q quit ",
        (Route::Document, _) => "↑/↓ fields · r refresh · Esc back · F1 help · Ctrl+Q quit ",
        (Route::Auth, _) => "a retry · Esc back · F1 help · Ctrl+Q quit ",
    }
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
}
