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
use unicode_width::UnicodeWidthStr;

use super::widgets::{fit, truncate};
use crate::core::entity::settings::{Origin, Section};
use crate::core::usecase::settings::Row;
use crate::interface::tui::app::{App, InputMode};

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

fn draw_rows(f: &mut Frame, app: &App, area: Rect) {
    let th = app.theme;
    let rows = app.settings_rows();
    let width = area.width as usize;
    let labels = rows
        .iter()
        .map(|row| row.definition.label.width())
        .max()
        .unwrap_or(0)
        .min(width / 2);
    // Two cells before the label and two after it.
    let room = width.saturating_sub(labels + 4);
    let cursor = app.view.settings_row.min(rows.len().saturating_sub(1));
    let editing = app.view.input_mode == InputMode::Setting;

    let mut lines: Vec<Line> = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let selected = i == cursor;
        let mut spans = vec![Span::styled(
            format!("  {}  ", fit(row.definition.label, labels)),
            Style::default().fg(th.text),
        )];
        if editing && selected && app.view.setting_key.as_ref() == Some(&row.key) {
            spans.extend(super::input_spans(&app.view.setting, &th));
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

    // Under the rows: why a typed value was refused, else the row's help.
    let below = Rect {
        x: area.x + 2,
        y: area.y + rows_height + 1,
        width: area.width.saturating_sub(4),
        height: area.height.saturating_sub(rows_height + 1),
    };
    let (text, color) = match (&app.view.setting_error, rows.get(cursor)) {
        (Some(error), _) if editing => (error.as_str(), th.error),
        (_, Some(row)) => (row.definition.help, th.text_dim),
        (_, None) => return,
    };
    f.render_widget(
        Paragraph::new(Span::styled(text, Style::default().fg(color))).wrap(Wrap { trim: true }),
        below,
    );
}

/// A row's value in `room` cells: as the file sets it, dim with
/// "(default)" after it when it is the default, "(none)" when there is none.
fn value(row: &Row, room: usize, app: &App) -> Span<'static> {
    let th = app.theme;
    match (&row.value, row.origin) {
        (None, _) => Span::styled(truncate("(none)", room), Style::default().fg(th.muted)),
        (Some(value), Origin::Default) => Span::styled(
            truncate(&format!("{value} (default)"), room),
            Style::default().fg(th.text_dim),
        ),
        (Some(value), Origin::File) => Span::styled(
            truncate(&value.to_string(), room),
            Style::default().fg(th.text),
        ),
    }
}
