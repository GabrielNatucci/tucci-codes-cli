//! Drawing. Text reaching this module has been through `sanitize`, or is cleaned here.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Padding, Paragraph};

use crate::app::{App, Focus, Mode, Target};
use crate::icons::Icons;
use crate::input::Input;
use crate::markdown::{Look, render};
use crate::request::Kind;
use crate::sanitize::clean_line;
use crate::shell::Row;
use crate::status::{Connection, Status};
use crate::term::{TermPane, TermStatus};
use crate::text::{fit, width, wrap};
use crate::theme::Theme;
use crate::thread::{Entry, EntryKind, ThreadView};

pub fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    frame.buffer_mut().set_style(area, app.theme.base());
    let [main, status] = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(area);
    let sidebar_width = (area.width * 2 / 5).clamp(1, 42);
    let [sidebar, right] =
        Layout::horizontal([Constraint::Length(sidebar_width), Constraint::Min(0)]).areas(main);

    let terminal_height = right.height * 2 / 5;
    app.set_terminal_size(
        terminal_height.saturating_sub(2),
        right.width.saturating_sub(2),
    );
    let terminal_height = if app.terminal_visible() {
        terminal_height
    } else {
        0
    };
    // Borders and one cell of padding on each side.
    let inner_width = right.width.saturating_sub(4);
    let composer_lines = wrap(app.composer_text(), inner_width).len().clamp(1, 6) as u16;
    let request = request_text(app, inner_width);
    let request_height = request.as_ref().map_or(0, |(detail, options)| {
        ((detail.len() + options.len()) as u16)
            .saturating_add(2)
            .min(right.height / 2)
    });
    let [chat, request_area, composer, terminal] = Layout::vertical([
        Constraint::Min(0),
        Constraint::Length(request_height),
        Constraint::Length(composer_lines + 2),
        Constraint::Length(terminal_height),
    ])
    .areas(right);

    draw_sidebar(frame, app, sidebar);
    draw_chat(frame, app, chat);
    if let Some((detail, options)) = request {
        draw_request(frame, app, request_area, detail, options);
    }
    draw_composer(frame, app, composer);
    if app.terminal_visible() {
        draw_terminal(frame, app, terminal);
    }
    draw_status(frame, app, status);
}

/// The color of the current mode, shared by the footer and the pane in focus.
fn accent(app: &App) -> Color {
    match app.mode {
        Mode::Insert => app.theme.green,
        Mode::Normal => app.theme.blue,
    }
}

fn pane(app: &App, focus: Focus, title: String) -> Block<'static> {
    tinted_pane(app, focus, title, app.theme.fg_dark)
}

/// `color` is the title's while the focus is elsewhere.
fn tinted_pane(app: &App, focus: Focus, title: String, color: Color) -> Block<'static> {
    let theme = app.theme;
    let (border, title_style) = if app.focus == focus {
        let style = Style::new().fg(accent(app));
        (style, style.add_modifier(Modifier::BOLD))
    } else {
        (theme.lines(), Style::new().fg(color))
    };
    // Insets the text, except in the terminal, where every cell belongs to the shell.
    let inset = u16::from(!matches!(focus, Focus::Terminal | Focus::Sidebar));
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(border)
        .padding(Padding::horizontal(inset))
        .title(Span::styled(format!(" {title} "), title_style))
}

fn status_style(status: Status, theme: &Theme) -> Style {
    Style::new().fg(match status {
        Status::PendingApproval => theme.yellow,
        Status::AwaitingInput | Status::NeedsYou | Status::GuestRequest => theme.magenta,
        Status::Working | Status::SettingUp => theme.blue,
        Status::Failed => theme.red,
        Status::Limited => theme.orange,
        Status::PlanReady => theme.purple,
        Status::Completed => theme.green,
        Status::Connecting | Status::Reconnecting | Status::Offline | Status::Waiting => {
            theme.fg_dark
        }
        Status::Idle => theme.muted,
    })
}

/// Idle threads carry no label.
fn status_label(status: Status) -> &'static str {
    match status {
        Status::Idle => "",
        status => status.label(),
    }
}

/// Fills a line up to the width, so its background reaches the edge.
fn filled(mut line: Line<'static>, room: usize) -> Line<'static> {
    let used: usize = line.spans.iter().map(|span| width(&span.content)).sum();
    line.spans
        .push(Span::raw(" ".repeat(room.saturating_sub(used))));
    line
}

fn draw_sidebar(frame: &mut Frame, app: &App, area: Rect) {
    let theme = app.theme;
    let block = pane(
        app,
        Focus::Sidebar,
        format!("{}conversas", app.icons.pane(Focus::Sidebar)),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let rows = app.rows();
    if rows.is_empty() {
        let text = if app.shell.loaded {
            " nenhum projeto"
        } else {
            " carregando…"
        };
        frame.render_widget(Paragraph::new(text).style(theme.muted()), inner);
        return;
    }
    let height = usize::from(inner.height);
    let room = usize::from(inner.width);
    let projects = rows
        .iter()
        .filter(|row| matches!(row, Row::Project { .. }))
        .count();
    // Projects are set apart while that does not push any row out of view.
    let airy = rows.len() + projects.saturating_sub(1) <= height;
    let mut lines = Vec::new();
    let mut selected = 0;
    for row in &rows {
        if airy && !lines.is_empty() && matches!(row, Row::Project { .. }) {
            lines.push(Line::default());
        }
        let line = sidebar_row(app, row, room.saturating_sub(1));
        if Some(row.id()) == app.selected.as_deref() {
            selected = lines.len();
            let (mark, background) = if app.focus == Focus::Sidebar {
                (accent(app), theme.bg_selected)
            } else {
                (theme.muted, theme.bg_raised)
            };
            let mut line = filled(line, room.saturating_sub(1));
            line.spans
                .insert(0, Span::styled("▌", Style::new().fg(mark)));
            lines.push(line.style(Style::new().bg(background).add_modifier(Modifier::BOLD)));
        } else {
            let mut line = line;
            line.spans.insert(0, Span::raw(" "));
            lines.push(line);
        }
    }
    let first = (selected + 1).saturating_sub(height);
    let lines: Vec<_> = lines.into_iter().skip(first).take(height).collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

fn sidebar_row(app: &App, row: &Row, room: usize) -> Line<'static> {
    let theme = app.theme;
    match row {
        Row::Project {
            id,
            title,
            threads,
            status,
        } => {
            let fold = Style::new().fg(theme.muted);
            let icon = format!("{} ", app.icons.project(app.is_collapsed(id)));
            let bold = Style::new().fg(theme.fg).add_modifier(Modifier::BOLD);
            if !app.is_collapsed(id) {
                let title = fit(title, room.saturating_sub(2));
                return Line::from(vec![Span::styled(icon, fold), Span::styled(title, bold)]);
            }
            let style = status_style(*status, &theme);
            let label = status_label(*status);
            let count = format!(" ({threads})");
            let room = room.saturating_sub(width(label) + width(&count) + 3);
            let title = fit(title, room);
            let gap = " ".repeat(room.saturating_sub(width(&title)) + 1);
            Line::from(vec![
                Span::styled(icon, fold),
                Span::styled(title, bold),
                Span::styled(count, theme.muted()),
                Span::raw(gap),
                Span::styled(label, style),
            ])
        }
        Row::Thread {
            id,
            title,
            status,
            pinned,
            settled,
            last,
            ..
        } => {
            let icon = app.icons.status(*status);
            let style = status_style(*status, &theme);
            let label = match status {
                Status::Idle if *settled => "encerrada",
                status => status_label(*status),
            };
            let guide = if *last { "└ " } else { "├ " };
            let pin = if *pinned { app.icons.pinned() } else { "" };
            let room = room.saturating_sub(width(label) + 5);
            let title_style = if app.open_thread() == Some(id) {
                Style::new().fg(theme.cyan).add_modifier(Modifier::BOLD)
            } else if *settled {
                theme.muted()
            } else {
                Style::new().fg(theme.fg_dark)
            };
            let title = fit(&format!("{pin}{title}"), room);
            let gap = " ".repeat(room.saturating_sub(width(&title)) + 1);
            Line::from(vec![
                Span::styled(guide, theme.muted()),
                Span::styled(format!("{icon} "), style),
                Span::styled(title, title_style),
                Span::raw(gap),
                Span::styled(label, style),
            ])
        }
    }
}

fn draw_chat(frame: &mut Frame, app: &mut App, area: Rect) {
    let theme = app.theme;
    let open = app.open_thread().and_then(|id| app.shell.thread(id));
    let status = open.and_then(|open| {
        let rows = app.shell.rows(app.connection);
        rows.into_iter().find_map(|row| match row {
            Row::Thread { id, status, .. } if id == open.id => Some(status),
            _ => None,
        })
    });
    let status = status.filter(|status| *status != Status::Idle);
    let status = status.map(|status| {
        let icon = app.icons.status(status);
        let text = format!(" {icon} {} ", status.label());
        Span::styled(text, status_style(status, &theme))
    });
    let room = usize::from(area.width).saturating_sub(6);
    // The status is only drawn, and only takes room, if enough is left for the title.
    let status = status.filter(|status| room >= width(&status.content) + 12);
    let taken = status.as_ref().map_or(0, |status| width(&status.content));
    let room = room - taken;
    let title = match (&app.view, open) {
        (Some(_), Some(thread)) => fit(&thread.title, room),
        (Some(_), None) => "conversa".into(),
        _ => "T3 Code".into(),
    };
    let mut block = pane(app, Focus::Chat, title);
    if let Some(status) = status {
        block = block.title(Line::from(status).right_aligned());
    }
    let inner = block.inner(area);
    app.chat_height = usize::from(inner.height);
    let Some(view) = &app.view else {
        frame.render_widget(block, area);
        frame.render_widget(Paragraph::new(welcome(&theme)), inner);
        return;
    };
    let key = (app.revision, inner.width);
    if app
        .chat_cache
        .as_ref()
        .map(|(revision, width, _)| (*revision, *width))
        != Some(key)
    {
        app.chat_cache = Some((
            key.0,
            key.1,
            transcript(view, inner.width, theme, app.icons),
        ));
    }
    let lines = app
        .chat_cache
        .as_ref()
        .map_or(&[][..], |(_, _, lines)| lines);
    app.chat_lines = lines.len();
    let last = lines.len().saturating_sub(app.chat_height);
    let top = app.chat_top.unwrap_or(last).min(last);
    if top < last {
        let below = format!(" ↓ {} linha(s) · G ", last - top);
        let below = Line::styled(below, Style::new().fg(theme.yellow));
        block = block.title_bottom(below.right_aligned());
    }
    frame.render_widget(block, area);
    let visible: Vec<_> = lines
        .iter()
        .skip(top)
        .take(app.chat_height)
        .cloned()
        .collect();
    frame.render_widget(Paragraph::new(visible), inner);
}

fn welcome(theme: &Theme) -> Vec<Line<'static>> {
    let title = Style::new().fg(theme.blue).add_modifier(Modifier::BOLD);
    let mut lines = vec![
        Line::default(),
        Line::styled("Tucci codes", title),
        Line::styled("Escolha uma conversa na lista ou crie uma.", theme.muted()),
        Line::default(),
    ];
    for (key, action) in [
        ("Enter", "abre a conversa"),
        ("n", "nova conversa no projeto"),
        ("i", "escreve"),
        ("a", "responde ao pedido pendente"),
        ("Ctrl+t", "terminal"),
        ("q", "sai"),
    ] {
        lines.push(Line::from(vec![
            Span::styled(format!("{key:<8}"), Style::new().fg(theme.cyan)),
            Span::styled(action, Style::new().fg(theme.fg_dark)),
        ]));
    }
    lines
}

fn transcript(view: &ThreadView, room: u16, theme: Theme, icons: Icons) -> Vec<Line<'static>> {
    if !view.loaded {
        return vec![Line::styled("carregando…", theme.muted())];
    }
    let mut lines = Vec::new();
    if view.has_more {
        let note = "(histórico anterior: abra no T3 Code)";
        lines.push(Line::styled(note, theme.muted()));
    }
    let mut role = "";
    let mut before = None;
    for entry in view.entries() {
        // Consecutive tool calls read as one block.
        let joined = entry.kind == EntryKind::Tool && before == Some(EntryKind::Tool);
        if !lines.is_empty() && !joined {
            lines.push(Line::default());
        }
        before = Some(entry.kind);
        lines.extend(message(&entry, &mut role, room, theme, icons));
    }
    lines
}

/// One entry. The agent is only named again after someone else has spoken.
fn message(
    entry: &Entry,
    role: &mut &'static str,
    room: u16,
    theme: Theme,
    icons: Icons,
) -> Vec<Line<'static>> {
    let (label, color) = match entry.kind {
        EntryKind::User => ("você", theme.blue),
        EntryKind::Queued => ("você (na fila)", theme.muted),
        EntryKind::Assistant => ("agente", theme.magenta),
        EntryKind::Reasoning => ("raciocínio", theme.muted),
        EntryKind::Plan | EntryKind::Tasks => ("plano", theme.purple),
        EntryKind::Error => ("erro", theme.red),
        EntryKind::Tool => ("", theme.line),
        EntryKind::Notice => ("", theme.yellow),
    };
    let user = matches!(entry.kind, EntryKind::User | EntryKind::Queued);
    let mut lines = Vec::new();
    let named = user || label != *role;
    if !label.is_empty() {
        if named {
            let style = Style::new().fg(color).add_modifier(Modifier::BOLD);
            let icon = icons.role(entry.kind);
            lines.push(Line::styled(format!("{icon}{label}"), style));
        }
        *role = label;
    }
    // Everything but the agent's own words has a colored bar at its left.
    let bar = match entry.kind {
        EntryKind::Assistant => None,
        EntryKind::Tool => Some("┊ "),
        _ => Some("▌ "),
    };
    // A bar also needs a free cell at the other side, where a message has a background.
    let inside = room
        .saturating_sub(if bar.is_some() { 3 } else { 0 })
        .max(1);
    let look = Look {
        theme,
        base: Style::new().fg(theme.fg),
        breaks: user,
        streaming: entry.streaming,
    };
    let plain = |style: Style| {
        let cursor = if entry.streaming { "▍" } else { "" };
        wrap(&format!("{}{cursor}", entry.text), inside)
            .into_iter()
            .map(|line| Line::styled(line, style))
            .collect::<Vec<_>>()
    };
    lines.extend(match entry.kind {
        EntryKind::User | EntryKind::Queued => {
            let base = look.base.bg(theme.bg_raised);
            render(&entry.text, inside, Look { base, ..look })
        }
        EntryKind::Assistant | EntryKind::Plan => render(&entry.text, inside, look),
        EntryKind::Reasoning => {
            let base = theme.muted().add_modifier(Modifier::ITALIC);
            render(&entry.text, inside, Look { base, ..look })
        }
        EntryKind::Tasks => tasks(&entry.text, inside, &theme),
        EntryKind::Tool => plain(Style::new().fg(theme.fg_dark)),
        EntryKind::Notice | EntryKind::Error => plain(Style::new().fg(color)),
    });
    let Some(bar) = bar else {
        return lines;
    };
    for line in &mut lines {
        line.spans
            .insert(0, Span::styled(bar, Style::new().fg(color)));
        if user {
            *line = filled(std::mem::take(line), room.into());
            line.style = line.style.bg(theme.bg_raised);
        }
    }
    lines
}

fn tasks(text: &str, room: u16, theme: &Theme) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for step in text.split('\n') {
        let (icon, color, step) = match step.split_at_checked(4) {
            Some(("[x] ", step)) => ("✓ ", theme.mint, step),
            Some(("[~] ", step)) => ("● ", theme.blue, step),
            Some(("[ ] ", step)) => ("○ ", theme.muted, step),
            _ => ("  ", theme.muted, step),
        };
        for (at, part) in wrap(step, room.saturating_sub(2)).into_iter().enumerate() {
            let icon = if at == 0 { icon } else { "  " };
            lines.push(Line::from(vec![
                Span::styled(icon, Style::new().fg(color)),
                Span::styled(part, Style::new().fg(theme.fg)),
            ]));
        }
    }
    lines
}

/// The request's description and, separately, its options, which must always stay visible.
fn request_text(app: &App, width: u16) -> Option<(Vec<String>, Vec<Line<'static>>)> {
    let theme = app.theme;
    let draft = app.draft.as_ref()?;
    let pending = app.pending();
    let request = pending.first()?;
    let mut detail = match &request.kind {
        Kind::Approval { detail, .. } => detail.clone(),
        Kind::Questions(questions) => match draft.current() {
            Some(question) => format!(
                "({}/{}) {}\n{}",
                draft.question + 1,
                questions.len(),
                question.header,
                question.text
            ),
            None => "pergunta sem conteúdo".into(),
        },
        Kind::Unsupported(kind) => format!("pedido do tipo {kind}"),
    };
    if pending.len() > 1 {
        detail.push_str(&format!(
            "\n(+{} pedido(s) depois deste)",
            pending.len() - 1
        ));
    }
    let multi = draft.current().is_some_and(|question| question.multi);
    let mut options: Vec<_> = draft
        .options(&request.kind)
        .into_iter()
        .enumerate()
        .map(|(at, (picked, label))| {
            let mark = match (multi, picked) {
                (true, true) => "[x] ",
                (true, false) => "[ ] ",
                _ => "",
            };
            let chosen = draft.cursor == Some(at);
            let line = fit(
                &format!("{} {mark}{label}", if chosen { '>' } else { ' ' }),
                width.into(),
            );
            if chosen {
                let style = Style::new().bg(theme.bg_selected);
                filled(Line::raw(line), width.into()).style(style.add_modifier(Modifier::BOLD))
            } else {
                Line::raw(line)
            }
        })
        .collect();
    if app.focus == Focus::Request && app.mode == Mode::Insert {
        options.push(Line::raw(fit(
            &format!("resposta: {}▍", clean_line(&app.answer.text)),
            width.into(),
        )));
    } else if !draft.custom.trim().is_empty() {
        options.push(Line::raw(fit(
            &format!(
                "resposta escrita (tem prioridade): {}",
                clean_line(&draft.custom)
            ),
            width.into(),
        )));
    }
    if let Some(reason) = &request.blocked {
        options.push(Line::styled(
            fit(reason, width.into()),
            Style::new().fg(theme.red),
        ));
    }
    Some((wrap(&detail, width), options))
}

fn draw_request(
    frame: &mut Frame,
    app: &mut App,
    area: Rect,
    detail: Vec<String>,
    options: Vec<Line<'static>>,
) {
    let kind = app
        .pending()
        .first()
        .map(|request| matches!(request.kind, Kind::Approval { .. }));
    let (status, title, color) = if kind == Some(true) {
        let status = Status::PendingApproval;
        (status, status.label(), app.theme.yellow)
    } else {
        let title = "o agente pergunta";
        (Status::AwaitingInput, title, app.theme.magenta)
    };
    let title = format!("{} {title}", app.icons.status(status));
    let block = tinted_pane(app, Focus::Request, title, color);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [top, bottom] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(options.len() as u16)])
            .areas(inner);
    let mut room = usize::from(top.height);
    let clipped = detail.len() > room;
    if clipped {
        room = room.saturating_sub(1);
    }
    app.request_top = app.request_top.min(detail.len().saturating_sub(room));
    let hidden = detail.len().saturating_sub(room);
    let mut lines: Vec<_> = detail
        .into_iter()
        .skip(app.request_top)
        .take(room)
        .map(Line::from)
        .collect();
    if clipped {
        let hint = format!("… {hidden} linha(s) fora da tela: Ctrl+d/Ctrl+u");
        lines.push(Line::styled(hint, Style::new().fg(app.theme.yellow)));
    }
    frame.render_widget(Paragraph::new(lines), top);
    frame.render_widget(Paragraph::new(options), bottom);
}

fn draw_composer(frame: &mut Frame, app: &App, area: Rect) {
    let icon = app.icons.pane(Focus::Composer);
    let title = match &app.target {
        None => format!("{icon}mensagem"),
        Some(Target::Thread(id)) => {
            let mode = app
                .shell
                .thread(id)
                .map_or("", |thread| &thread.runtime_mode);
            format!("{icon}mensagem · {}", clean_line(mode))
        }
        Some(Target::New(project)) => {
            let name = app
                .shell
                .project(project)
                .map_or("", |project| &project.title);
            let model = app.model_for(project);
            let model = model
                .as_ref()
                .and_then(|model| model["model"].as_str())
                .unwrap_or("sem modelo");
            format!(
                "{}nova conversa em {name} · {} · {}",
                app.icons.new_chat(),
                clean_line(model),
                app.runtime_mode
            )
        }
    };
    let block = pane(app, Focus::Composer, title);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let empty = Input::default();
    let input = app.composer().unwrap_or(&empty);
    if input.text.is_empty() {
        let hint = match (&app.target, app.mode) {
            (None, _) => "abra uma conversa com Enter ou crie com n",
            (_, Mode::Insert) if app.focus == Focus::Composer => "escreva para o agente…",
            _ => "i para escrever",
        };
        frame.render_widget(Paragraph::new(hint).style(app.theme.muted()), inner);
    }
    let before = wrap(&input.text[..input.cursor], inner.width);
    let row = before.len().saturating_sub(1);
    let first = (row + 1).saturating_sub(usize::from(inner.height));
    let lines: Vec<_> = wrap(&input.text, inner.width)
        .into_iter()
        .skip(first)
        .map(Line::from)
        .collect();
    if !input.text.is_empty() {
        frame.render_widget(Paragraph::new(lines), inner);
    }
    if app.focus == Focus::Composer && app.mode == Mode::Insert && !inner.is_empty() {
        let column = before.last().map_or(0, |line| width(line)) as u16;
        frame.set_cursor_position(Position {
            x: inner.x + column.min(inner.width - 1),
            y: inner.y + (row - first) as u16,
        });
    }
}

fn draw_terminal(frame: &mut Frame, app: &App, area: Rect) {
    let Some(terminal) = app.terminal() else {
        return;
    };
    let title = match &terminal.status {
        TermStatus::Starting => "terminal · iniciando",
        TermStatus::Running if terminal.screen().scrollback() > 0 => "terminal · histórico",
        TermStatus::Running => "terminal",
        TermStatus::Ended(why) => &format!("terminal · {why} · i reabre"),
    };
    let title = format!("{}{title}", app.icons.pane(Focus::Terminal));
    let block = pane(app, Focus::Terminal, title);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    // The shell keeps the colors of the user's own terminal.
    frame.render_widget(Clear, inner);
    draw_grid(frame, terminal, inner);
    let screen = terminal.screen();
    let (row, col) = screen.cursor_position();
    let typing = app.focus == Focus::Terminal && app.mode == Mode::Insert;
    if typing
        && !screen.hide_cursor()
        && screen.scrollback() == 0
        && row < inner.height
        && col < inner.width
    {
        frame.set_cursor_position(Position {
            x: inner.x + col,
            y: inner.y + row,
        });
    }
}

fn draw_grid(frame: &mut Frame, terminal: &TermPane, area: Rect) {
    let (rows, cols) = terminal.size();
    let buffer = frame.buffer_mut();
    for row in 0..rows.min(area.height) {
        for col in 0..cols.min(area.width) {
            let Some(cell) = terminal.screen().cell(row, col) else {
                continue;
            };
            if cell.is_wide_continuation() {
                continue;
            }
            let mut style = Style::new()
                .fg(color(cell.fgcolor()))
                .bg(color(cell.bgcolor()));
            for (on, modifier) in [
                (cell.bold(), Modifier::BOLD),
                (cell.dim(), Modifier::DIM),
                (cell.italic(), Modifier::ITALIC),
                (cell.underline(), Modifier::UNDERLINED),
                (cell.inverse(), Modifier::REVERSED),
            ] {
                if on {
                    style = style.add_modifier(modifier);
                }
            }
            let text = clean_line(cell.contents());
            // A wide character on the last column would spill over the border.
            let fits = !(cell.is_wide() && col + 1 >= area.width);
            let symbol = if text.is_empty() || !fits { " " } else { &text };
            buffer[(area.x + col, area.y + row)]
                .set_symbol(symbol)
                .set_style(style);
        }
    }
}

fn color(color: vt100::Color) -> Color {
    match color {
        vt100::Color::Default => Color::Reset,
        vt100::Color::Idx(index) => Color::Indexed(index),
        vt100::Color::Rgb(r, g, b) => Color::Rgb(r, g, b),
    }
}

fn draw_status(frame: &mut Frame, app: &App, area: Rect) {
    let theme = app.theme;
    let mode = match (app.mode, app.focus) {
        (Mode::Insert, Focus::Terminal) => " TERMINAL ",
        (Mode::Insert, _) => " INSERÇÃO ",
        (Mode::Normal, _) => " NORMAL ",
    };
    let connection = match app.connection {
        Connection::Connected => "",
        Connection::Connecting => "conectando…",
        Connection::Reconnecting => "reconectando…",
        Connection::Offline => "offline",
    };
    let connection = if connection.is_empty() {
        String::new()
    } else {
        format!(" {}{connection} ", app.icons.disconnected())
    };
    let place = match app.focus {
        Focus::Sidebar => "conversas",
        Focus::Chat => "conversa",
        Focus::Request => "pedido",
        Focus::Composer => "mensagem",
        Focus::Terminal => "terminal",
    };
    let place = format!(" {}{place} ", app.icons.pane(app.focus));
    let hints = match (app.focus, app.mode) {
        (Focus::Terminal, Mode::Insert) => "Ctrl+] volta ao NORMAL · Ctrl+t esconde",
        (Focus::Terminal, _) => "i digita · j/k histórico · Ctrl+h/k foco · Ctrl+t esconde",
        (Focus::Request, Mode::Insert) => "Enter responde · Esc volta",
        (Focus::Request, _) => "j/k escolhe · espaço marca · i escreve · Enter confirma",
        (_, Mode::Insert) => "Enter envia · Alt+Enter nova linha · Esc NORMAL",
        (Focus::Sidebar, _) => {
            "Enter abre · n nova · h/l recolhe/expande · i escreve · q sai · Ctrl+l foco · j/k move"
        }
        _ => "j/k rola · i escreve · a responde · q sai · Ctrl+h/j/k/l foco · Ctrl+t terminal",
    };
    let raised = Style::new().bg(theme.bg_raised);
    frame.buffer_mut().set_style(area, raised.fg(theme.fg_dark));
    let mut spans = vec![
        Span::styled(mode, theme.badge(accent(app))),
        Span::styled(connection, theme.badge(theme.yellow)),
        Span::styled(place, Style::new().fg(accent(app)).bg(theme.bg_selected)),
        Span::raw(" "),
    ];
    if app.draft.is_some() && app.focus != Focus::Request {
        spans.push(Span::styled(
            "[a: pedido pendente] ",
            Style::new().fg(theme.yellow),
        ));
    }
    let used: usize = spans.iter().map(|span| width(&span.content)).sum();
    let mut left = usize::from(area.width).saturating_sub(used);
    if let Some(notice) = &app.notice {
        let style = Style::new().fg(theme.orange);
        spans.push(Span::styled(fit(notice, left), style));
    } else {
        for (at, hint) in hints.split(" · ").enumerate() {
            let between = if at == 0 { "" } else { " · " };
            // A hint that does not fit whole says nothing.
            if width(between) + width(hint) > left {
                break;
            }
            left -= width(between) + width(hint);
            let (key, action) = hint.split_at(hint.find(' ').unwrap_or(hint.len()));
            spans.push(Span::styled(between, Style::new().fg(theme.muted)));
            spans.push(Span::styled(key, Style::new().fg(theme.cyan)));
            spans.push(Span::raw(action));
        }
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}
