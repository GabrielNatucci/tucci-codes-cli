//! Drawing. Text reaching this module has been through `sanitize`, or is cleaned here.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::{App, Focus, Mode, Target};
use crate::input::Input;
use crate::request::Kind;
use crate::sanitize::{clean, clean_line};
use crate::shell::Row;
use crate::status::{Connection, Status};
use crate::term::{TermPane, TermStatus};
use crate::thread::{EntryKind, ThreadView};

const DIM: Style = Style::new().fg(Color::DarkGray);

pub fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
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
    let inner_width = right.width.saturating_sub(2);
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

fn pane(app: &App, focus: Focus, title: String) -> Block<'static> {
    let style = match (app.focus == focus, app.mode) {
        (true, Mode::Insert) => Style::new().fg(Color::Green),
        (true, Mode::Normal) => Style::new().fg(Color::Cyan),
        _ => DIM,
    };
    Block::bordered()
        .border_style(style)
        .title(format!(" {title} "))
}

fn status_style(status: Status) -> (char, Style) {
    let (icon, color) = match status {
        Status::PendingApproval => ('!', Color::Yellow),
        Status::AwaitingInput | Status::NeedsYou => ('?', Color::Magenta),
        Status::GuestRequest => ('@', Color::Magenta),
        Status::Working | Status::SettingUp => ('●', Color::Blue),
        Status::Failed => ('✗', Color::Red),
        Status::Limited => ('◌', Color::Yellow),
        Status::PlanReady => ('▣', Color::LightMagenta),
        Status::Completed => ('✓', Color::Green),
        Status::Connecting | Status::Reconnecting | Status::Offline | Status::Waiting => {
            ('◌', Color::Gray)
        }
        Status::Idle => ('·', Color::DarkGray),
    };
    (icon, Style::new().fg(color))
}

/// Idle threads carry no label.
fn status_label(status: Status) -> &'static str {
    match status {
        Status::Idle => "",
        status => status.label(),
    }
}

fn draw_sidebar(frame: &mut Frame, app: &App, area: Rect) {
    let block = pane(app, Focus::Sidebar, "conversas".into());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let rows = app.rows();
    if rows.is_empty() {
        let text = if app.shell.loaded {
            "nenhum projeto"
        } else {
            "carregando…"
        };
        frame.render_widget(Paragraph::new(text).style(DIM), inner);
        return;
    }
    let selected = rows
        .iter()
        .position(|row| Some(row.id()) == app.selected.as_deref());
    let height = usize::from(inner.height);
    let first = (selected.unwrap_or(0) + 1).saturating_sub(height);
    let width = usize::from(inner.width);
    let lines = rows
        .iter()
        .enumerate()
        .skip(first)
        .take(height)
        .map(|(at, row)| {
            let line = match row {
                Row::Project {
                    id,
                    title,
                    threads,
                    status,
                } => {
                    let bold = Style::new().add_modifier(Modifier::BOLD);
                    if app.is_collapsed(id) {
                        let (_, style) = status_style(*status);
                        let label = status_label(*status);
                        let count = format!(" ({threads})");
                        let room = width.saturating_sub(label.width() + count.width() + 3);
                        let title = fit(title, room);
                        let gap = " ".repeat(room.saturating_sub(title.width()) + 1);
                        Line::from(vec![
                            Span::styled(format!("▸ {title}"), bold),
                            Span::styled(count, DIM),
                            Span::raw(gap),
                            Span::styled(label, style),
                        ])
                    } else {
                        Line::styled(format!("▾ {}", fit(title, width.saturating_sub(2))), bold)
                    }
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
                    let (icon, style) = status_style(*status);
                    let label = match status {
                        Status::Idle if *settled => "encerrada",
                        status => status_label(*status),
                    };
                    let guide = if *last { "└ " } else { "├ " };
                    let pin = if *pinned { "^" } else { "" };
                    let room = width.saturating_sub(label.width() + 5);
                    let mut title_style = if *settled { DIM } else { Style::new() };
                    if app.open_thread() == Some(id) {
                        title_style = title_style.add_modifier(Modifier::UNDERLINED);
                    }
                    let title = fit(&format!("{pin}{title}"), room);
                    let gap = " ".repeat(room.saturating_sub(title.width()) + 1);
                    Line::from(vec![
                        Span::styled(guide, DIM),
                        Span::styled(format!("{icon} "), style),
                        Span::styled(title, title_style),
                        Span::raw(gap),
                        Span::styled(label, style),
                    ])
                }
            };
            if Some(at) == selected {
                line.patch_style(Modifier::REVERSED)
            } else {
                line
            }
        });
    frame.render_widget(Paragraph::new(lines.collect::<Vec<_>>()), inner);
}

fn draw_chat(frame: &mut Frame, app: &mut App, area: Rect) {
    let open = app.open_thread().and_then(|id| app.shell.thread(id));
    let title = match (&app.view, open) {
        (Some(_), Some(thread)) => fit(&thread.title, usize::from(area.width.saturating_sub(6))),
        (Some(_), None) => "conversa".into(),
        _ => "T3 Code".into(),
    };
    let block = pane(app, Focus::Chat, title);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    app.chat_height = usize::from(inner.height);
    let Some(view) = &app.view else {
        let help = "Enter abre · n cria · i escreve · a responde pedidos · Ctrl+t terminal · q sai";
        let help: Vec<_> = wrap(help, inner.width)
            .into_iter()
            .map(Line::from)
            .collect();
        frame.render_widget(Paragraph::new(help).style(DIM), inner);
        return;
    };
    let key = (app.revision, inner.width);
    if app
        .chat_cache
        .as_ref()
        .map(|(revision, width, _)| (*revision, *width))
        != Some(key)
    {
        app.chat_cache = Some((key.0, key.1, transcript(view, inner.width)));
    }
    let lines = app
        .chat_cache
        .as_ref()
        .map_or(&[][..], |(_, _, lines)| lines);
    app.chat_lines = lines.len();
    let last = lines.len().saturating_sub(app.chat_height);
    let top = app.chat_top.unwrap_or(last).min(last);
    let visible: Vec<_> = lines
        .iter()
        .skip(top)
        .take(app.chat_height)
        .cloned()
        .collect();
    frame.render_widget(Paragraph::new(visible), inner);
}

fn transcript(view: &ThreadView, width: u16) -> Vec<Line<'static>> {
    if !view.loaded {
        return vec![Line::styled("carregando…", DIM)];
    }
    let mut lines = Vec::new();
    if view.has_more {
        lines.push(Line::styled("(histórico anterior: abra no T3 Code)", DIM));
    }
    for entry in view.entries() {
        let (label, style) = match entry.kind {
            EntryKind::User => ("você", Style::new().fg(Color::Cyan)),
            EntryKind::Queued => ("você (na fila)", DIM),
            EntryKind::Assistant => ("agente", Style::new()),
            EntryKind::Reasoning => ("raciocínio", DIM),
            EntryKind::Plan => ("plano", Style::new().fg(Color::LightMagenta)),
            EntryKind::Tool => ("", DIM),
            EntryKind::Notice => ("", Style::new().fg(Color::Yellow)),
            EntryKind::Error => ("erro", Style::new().fg(Color::Red)),
        };
        if !label.is_empty() {
            lines.push(Line::default());
            lines.push(Line::styled(label, style.add_modifier(Modifier::BOLD)));
        }
        let mut text = entry.text;
        if entry.streaming {
            text.push('▍');
        }
        lines.extend(
            wrap(&text, width)
                .into_iter()
                .map(|line| Line::styled(line, style)),
        );
    }
    lines
}

/// The request's description and, separately, its options, which must always stay visible.
fn request_text(app: &App, width: u16) -> Option<(Vec<String>, Vec<Line<'static>>)> {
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
            Line::styled(
                line,
                if chosen {
                    Modifier::REVERSED
                } else {
                    Modifier::empty()
                },
            )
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
            Style::new().fg(Color::Red),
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
    let title = if kind == Some(true) {
        "aprovação pendente"
    } else {
        "o agente pergunta"
    };
    let block = pane(app, Focus::Request, title.into());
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
        lines.push(Line::styled(hint, Style::new().fg(Color::Yellow)));
    }
    frame.render_widget(Paragraph::new(lines), top);
    frame.render_widget(Paragraph::new(options), bottom);
}

fn draw_composer(frame: &mut Frame, app: &App, area: Rect) {
    let title = match &app.target {
        None => "mensagem".into(),
        Some(Target::Thread(id)) => {
            let mode = app
                .shell
                .thread(id)
                .map_or("", |thread| &thread.runtime_mode);
            format!("mensagem · {}", clean_line(mode))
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
                "nova conversa em {name} · {} · {}",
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
    let before = wrap(&input.text[..input.cursor], inner.width);
    let row = before.len().saturating_sub(1);
    let first = (row + 1).saturating_sub(usize::from(inner.height));
    let lines: Vec<_> = wrap(&input.text, inner.width)
        .into_iter()
        .skip(first)
        .map(Line::from)
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
    if app.focus == Focus::Composer && app.mode == Mode::Insert && !inner.is_empty() {
        let column = before.last().map_or(0, |line| line.width()) as u16;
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
        TermStatus::Starting => "terminal · iniciando".into(),
        TermStatus::Running if terminal.screen().scrollback() > 0 => "terminal · histórico".into(),
        TermStatus::Running => "terminal".into(),
        TermStatus::Ended(why) => format!("terminal · {why} · i reabre"),
    };
    let block = pane(app, Focus::Terminal, title);
    let inner = block.inner(area);
    frame.render_widget(block, area);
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
    let (mode, background) = match (app.mode, app.focus) {
        (Mode::Insert, Focus::Terminal) => (" TERMINAL ", Color::Green),
        (Mode::Insert, _) => (" INSERÇÃO ", Color::Green),
        (Mode::Normal, _) => (" NORMAL ", Color::Cyan),
    };
    let connection = match app.connection {
        Connection::Connected => "",
        Connection::Connecting => " conectando… ",
        Connection::Reconnecting => " reconectando… ",
        Connection::Offline => " offline ",
    };
    let hint = match (app.focus, app.mode) {
        (Focus::Terminal, Mode::Insert) => "Ctrl+] volta ao NORMAL · Ctrl+t esconde",
        (Focus::Terminal, _) => "i digita · j/k histórico · Ctrl+h/k foco · Ctrl+t esconde",
        (Focus::Request, Mode::Insert) => "Enter responde · Esc volta",
        (Focus::Request, _) => "j/k escolhe · espaço marca · i escreve · Enter confirma",
        (_, Mode::Insert) => "Enter envia · Alt+Enter nova linha · Esc NORMAL",
        (Focus::Sidebar, _) => {
            "j/k · h/l recolhe/expande · Enter abre · n nova · i escreve · Ctrl+l foco · q sai"
        }
        _ => "j/k rola · i escreve · a responde · Ctrl+h/j/k/l foco · Ctrl+t terminal · q sai",
    };
    let hint = app.notice.as_deref().unwrap_or(hint);
    let mut spans = vec![
        Span::styled(mode, Style::new().fg(Color::Black).bg(background)),
        Span::styled(connection, Style::new().fg(Color::Black).bg(Color::Yellow)),
        Span::raw(" "),
    ];
    if app.draft.is_some() && app.focus != Focus::Request {
        spans.push(Span::styled(
            "[a: pedido pendente] ",
            Style::new().fg(Color::Yellow),
        ));
    }
    spans.push(Span::raw(hint.to_string()));
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// Cuts text to a width in terminal cells.
fn fit(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.into();
    }
    let mut used = 1;
    let kept = text.chars().take_while(|c| {
        used += c.width().unwrap_or(0);
        used <= width
    });
    let mut out: String = kept.collect();
    if width > 0 {
        out.push('…');
    }
    out
}

/// Breaks text at spaces where it can, and inside words where it must.
pub fn wrap(text: &str, width: u16) -> Vec<String> {
    let width = usize::from(width.max(1));
    let mut lines = Vec::new();
    for paragraph in clean(text).split('\n') {
        let mut line = String::new();
        let mut used = 0;
        for word in paragraph.split_inclusive(' ') {
            if used > 0 && used + word.trim_end().width() > width {
                lines.push(std::mem::take(&mut line));
                used = 0;
            }
            for c in word.chars() {
                let size = c.width().unwrap_or(0);
                if used + size > width && used > 0 {
                    if c == ' ' {
                        continue;
                    }
                    lines.push(std::mem::take(&mut line));
                    used = 0;
                }
                line.push(c);
                used += size;
            }
        }
        lines.push(line);
    }
    lines
}
