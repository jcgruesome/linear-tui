//! The Build dialog (`b`), as Linear's Build prompt: the agent, where it
//! starts, the repository, and the first message.

use ratatui::{
    Frame,
    layout::{Constraint, Layout},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph, Wrap},
};

use crate::config::{Theme, home_relative};
use crate::core::entity::{Terminal, harness};
use crate::interface::tui::app::{App, BuildField};

/// How an agent is named: as the table names it, `custom` as the command.
fn agent_label(id: &str) -> String {
    match harness(id) {
        Some(agent) => agent.name.to_string(),
        None => "Custom command".to_string(),
    }
}

/// How a place an agent starts is named.
fn terminal_label(terminal: Terminal) -> &'static str {
    match terminal {
        Terminal::Embedded => "Lineup's own terminal",
        Terminal::Command => "Your build command",
        Terminal::Cmux => "A cmux workspace",
    }
}

/// Draw the Build dialog over the board.
pub fn draw(f: &mut Frame, app: &mut App) {
    if app.view.build_form.is_none() {
        return;
    }
    let area = super::new_issue::centered(80, 20, f.area());
    super::clear_overlay(f, app, area);
    let form = app.view.build_form.as_ref().expect("checked above");
    let th = &app.theme;

    let outer = Block::default()
        .borders(Borders::ALL)
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(Style::default().fg(th.accent))
        .title(format!(" Build {} ", form.draft.identifier))
        .title_style(Style::default().fg(th.accent).add_modifier(Modifier::BOLD))
        .title_bottom(Line::from(Span::styled(
            " Tab: next · ←/→: change · Enter: build · Esc: cancel ",
            Style::default().fg(th.muted),
        )));
    let inner = outer.inner(area);
    f.render_widget(outer, area);

    let rows = Layout::vertical([
        Constraint::Length(1), // agent
        Constraint::Length(1), // environment
        Constraint::Length(1), // repository
        Constraint::Length(1),
        Constraint::Min(3), // description
    ])
    .split(inner);

    let agent = form
        .agent
        .map(|at| agent_label(&form.draft.agents[at]))
        .unwrap_or_else(|| "none chosen".to_string());
    let terminal = terminal_label(form.draft.terminals[form.terminal]).to_string();
    let repository = home_relative(&form.draft.repositories[form.repository]);
    for (row, (label, value, field, count)) in [
        ("Agent", agent, BuildField::Agent, form.draft.agents.len()),
        (
            "Environment",
            terminal,
            BuildField::Environment,
            form.draft.terminals.len(),
        ),
        (
            "Repository",
            repository,
            BuildField::Repository,
            form.draft.repositories.len(),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        f.render_widget(
            Paragraph::new(choice_line(
                label,
                &value,
                field == form.field,
                count > 1,
                th,
            )),
            rows[row],
        );
    }

    let active = form.field == BuildField::Description;
    f.render_widget(
        Paragraph::new(super::input_lines(&form.description, th))
            .wrap(Wrap { trim: false })
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(if active { th.accent } else { th.muted }))
                    .title(" What to build ")
                    .title_style(Style::default().fg(if active { th.accent } else { th.text_dim })),
            ),
        rows[4],
    );
}

/// One choice: its label, its value, and the arrows when it has focus and
/// more than one to choose from.
fn choice_line(
    label: &str,
    value: &str,
    focused: bool,
    choosable: bool,
    th: &Theme,
) -> Line<'static> {
    let label_style = Style::default().fg(if focused { th.accent } else { th.text_dim });
    let value_style = if focused {
        Style::default().fg(th.text).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(th.text)
    };
    let arrows = focused && choosable;
    Line::from(vec![
        Span::styled(format!(" {label:<12}"), label_style),
        Span::styled(
            if arrows { "‹ " } else { "  " },
            Style::default().fg(th.muted),
        ),
        Span::styled(value.to_string(), value_style),
        Span::styled(
            if arrows { " ›" } else { "" },
            Style::default().fg(th.muted),
        ),
    ])
}
