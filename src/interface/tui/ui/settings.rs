//! The settings screen: the sections down the left, the section's rows on
//! the right with their values, the help of the row under the cursor below
//! them, and config.toml's path top right.

use ratatui::{
    Frame,
    layout::{Alignment, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Paragraph, Wrap},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::widgets::{fit, truncate};
use crate::config::Theme;
use crate::core::entity::settings::{Origin, Section};
use crate::core::usecase::settings::Row;
use crate::interface::tui::app::{App, Input, InputMode};

/// The column the sections take, "This directory" and its margins.
const SECTIONS_WIDTH: u16 = 18;

pub fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    let th = app.theme;
    if let Some(path) = &app.config_file {
        let path = truncate(path, (area.width as usize).saturating_sub(2));
        f.render_widget(
            Paragraph::new(Span::styled(
                format!("{path} "),
                Style::default().fg(th.muted),
            ))
            .alignment(Alignment::Right),
            Rect { height: 1, ..area },
        );
    }
    let body = Rect {
        y: area.y + 2,
        height: area.height.saturating_sub(2),
        ..area
    };
    let sections_width = SECTIONS_WIDTH.min(body.width / 3);
    draw_sections(
        f,
        app,
        Rect {
            width: sections_width,
            ..body
        },
    );
    draw_rows(
        f,
        app,
        Rect {
            x: body.x + sections_width,
            width: body.width - sections_width,
            ..body
        },
    );
}

/// A section's name on screen.
fn title(section: Section) -> &'static str {
    match section {
        Section::General => "General",
        Section::Appearance => "Appearance",
        Section::Agents => "Agents",
        Section::Directory => "This directory",
        Section::Teams => "Repositories",
    }
}

/// A row's name on screen: a team's row is named by the team's key.
fn label(row: &Row) -> &str {
    match row.definition.section {
        Section::Teams => &row.key.0[1],
        _ => row.definition.label,
    }
}

fn draw_sections(f: &mut Frame, app: &App, area: Rect) {
    let th = app.theme;
    let current = app.settings_section();
    let width = area.width as usize;
    let lines: Vec<Line> = app
        .settings_sections()
        .into_iter()
        .map(|section| {
            let text = fit(&format!(" {}", title(section)), width.saturating_sub(1));
            if section == current {
                Line::from(Span::styled(
                    text,
                    Style::default()
                        .fg(th.text)
                        .bg(th.selection_bg)
                        .add_modifier(Modifier::BOLD),
                ))
            } else {
                Line::from(Span::styled(text, Style::default().fg(th.text_dim)))
            }
        })
        .collect();
    f.render_widget(Paragraph::new(lines), area);
}

/// The most lines kept under the rows for the full value and the help, when
/// the rows would otherwise fill the screen.
const BELOW_ROWS: u16 = 4;

/// The rows of the section, scrolled to keep the one under the cursor in
/// view, and below them the full value of that row when its column cuts it
/// short, then its help (or why a typed value was refused).
fn draw_rows(f: &mut Frame, app: &mut App, area: Rect) {
    let th = app.theme;
    let rows = app.settings_rows();
    let width = area.width as usize;
    let labels = rows
        .iter()
        .map(|row| label(row).width())
        .max()
        .unwrap_or(0)
        .min(width / 2);
    // Two cells before the label and two after it.
    let room = width.saturating_sub(labels + 4);
    let cursor = app.view.settings_row.min(rows.len().saturating_sub(1));
    let editing = app.view.input_mode == InputMode::Setting;

    // Room for the rows, keeping some for what goes under them.
    let visible = area
        .height
        .saturating_sub((area.height / 3).min(BELOW_ROWS))
        .max(1) as usize;
    let mut offset = app.frame.offsets.settings;
    if cursor < offset {
        offset = cursor;
    } else if cursor >= offset + visible {
        offset = cursor + 1 - visible;
    }
    offset = offset.min(rows.len().saturating_sub(visible));
    app.frame.offsets.settings = offset;

    let mut lines: Vec<Line> = Vec::new();
    for (i, row) in rows.iter().enumerate().skip(offset).take(visible) {
        let selected = i == cursor;
        let mut spans = vec![Span::styled(
            format!("  {}  ", fit(label(row), labels)),
            Style::default().fg(th.text),
        )];
        if editing && selected && app.view.setting_key.as_ref() == Some(&row.key) {
            spans.extend(field_spans(&app.view.setting, room, &th));
        } else {
            spans.push(value(row, room, app));
        }
        let mut line = Line::from(spans);
        if selected {
            line = line.style(
                Style::default()
                    .bg(th.selection_bg)
                    .add_modifier(Modifier::BOLD),
            );
        }
        lines.push(line);
    }
    let rows_height = (lines.len() as u16).min(area.height);
    f.render_widget(
        Paragraph::new(lines),
        Rect {
            height: rows_height,
            ..area
        },
    );

    // Under the rows: why a typed value was refused, else the row's value
    // in full when its column cut it short, then the row's help.
    let below = Rect {
        x: area.x + 2,
        y: area.y + rows_height + 1,
        width: area.width.saturating_sub(4),
        height: area.height.saturating_sub(rows_height + 1),
    };
    let text: Vec<Line> = match (&app.view.setting_error, rows.get(cursor)) {
        (Some(error), _) if editing => vec![Line::from(Span::styled(
            error.clone(),
            Style::default().fg(th.error),
        ))],
        (_, Some(row)) => {
            let mut text = Vec::new();
            let (shown, _) = value_text(row);
            if !editing && shown.width() > room {
                text.push(Line::from(Span::styled(
                    shown,
                    Style::default().fg(th.text),
                )));
            }
            text.push(Line::from(Span::styled(
                row.definition.help,
                Style::default().fg(th.text_dim),
            )));
            text
        }
        (_, None) => return,
    };
    f.render_widget(Paragraph::new(text).wrap(Wrap { trim: true }), below);
}

/// How a row's value reads, and whether it is the file's own: as the file
/// sets it, with "(default)" after it when it is the default (or, when a
/// rule gave it, "(default: <why>)"), "(none)" when there is none.
fn value_text(row: &Row) -> (String, Option<Origin>) {
    match (&row.value, row.origin) {
        (None, _) => ("(none)".to_string(), None),
        (Some(value), Origin::Default) => match row.because {
            Some(because) => (
                format!("{value} (default: {because})"),
                Some(Origin::Default),
            ),
            None => (format!("{value} (default)"), Some(Origin::Default)),
        },
        (Some(value), Origin::File) => (value.to_string(), Some(Origin::File)),
    }
}

/// A row's value in `room` cells, cut short with an ellipsis when it does
/// not fit: the file's own value in full colour, a default dim, "(none)"
/// muted.
fn value(row: &Row, room: usize, app: &App) -> Span<'static> {
    let th = app.theme;
    let (text, origin) = value_text(row);
    let color = match origin {
        None => th.muted,
        Some(Origin::Default) => th.text_dim,
        Some(Origin::File) => th.text,
    };
    Span::styled(truncate(&text, room), Style::default().fg(color))
}

/// The field being typed in `width` cells, scrolled so the cursor stays in
/// view: text cut off on the left starts with an ellipsis, and so does the
/// end of text that runs past the right edge.
fn field_spans(input: &Input, width: usize, th: &Theme) -> Vec<Span<'static>> {
    let (before, after) = input.value.split_at(input.cursor);
    let mut chars = after.chars();
    let under = chars.next().map_or_else(|| " ".to_string(), String::from);
    let rest: String = chars.collect();
    let room_before = width.saturating_sub(under.width().max(1));
    let before = if before.width() <= room_before {
        before.to_string()
    } else {
        format!(
            "\u{2026}{}",
            tail_within(before, room_before.saturating_sub(1))
        )
    };
    let room_after = width.saturating_sub(before.width() + under.width().max(1));
    vec![
        Span::raw(before),
        Span::styled(
            under,
            Style::default()
                .fg(th.highlight_fg)
                .add_modifier(Modifier::REVERSED),
        ),
        Span::raw(truncate(&rest, room_after)),
    ]
}

/// The longest end of `text` that takes at most `width` cells.
fn tail_within(text: &str, width: usize) -> &str {
    let mut used = 0;
    let mut start = text.len();
    for (at, c) in text.char_indices().rev() {
        let w = c.width().unwrap_or(0);
        if used + w > width {
            break;
        }
        used += w;
        start = at;
    }
    &text[start..]
}
