//! Rendering della TUI in stile Material You: header, chat markdown, pannello Kimih,
//! input con autocompletamento e modale di approvazione.

use crate::agent::{media_icon, stream_visible, MediaMode};
use crate::jyaq;
use crate::kimih::MascotState;
use crate::store::Message;
use crate::tui::{
    App, ApprovalHits, AutocompleteHits, LiveTurn, PendingApproval, TabState, UiHits, MAX_TABS,
};
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap};
use ratatui::Frame;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub bg: Color,
    pub surface: Color,
    pub surface2: Color,
    pub surface3: Color,
    pub primary_container: Color,
    pub on_primary_container: Color,
    pub accent: Color,
    pub accent3: Color,
    pub text: Color,
    pub dim: Color,
    pub green: Color,
    pub gold: Color,
    pub red: Color,
    pub border: Color,
    pub code_bg: Color,
    pub code_fg: Color,
}

fn rgb(hex: u32) -> Color {
    Color::Rgb(
        ((hex >> 16) & 0xff) as u8,
        ((hex >> 8) & 0xff) as u8,
        (hex & 0xff) as u8,
    )
}

impl Theme {
    pub fn dark() -> Self {
        Self {
            dark: true,
            bg: rgb(0x0b080d),
            surface: rgb(0x1b151f),
            surface2: rgb(0x241e28),
            surface3: rgb(0x302934),
            primary_container: rgb(0x512b84),
            on_primary_container: rgb(0xf6ecff),
            accent: rgb(0xff6873),
            accent3: rgb(0xd3b6ff),
            text: rgb(0xf3ecf7),
            dim: rgb(0xb8aabd),
            green: rgb(0x7ee0a3),
            gold: rgb(0xffd36e),
            red: rgb(0xff8a8a),
            border: rgb(0x4a3d57),
            code_bg: rgb(0x15101a),
            code_fg: rgb(0xe9d8ff),
        }
    }

    pub fn light() -> Self {
        Self {
            dark: false,
            bg: rgb(0xfff8f8),
            surface: rgb(0xffffff),
            surface2: rgb(0xf6edf2),
            surface3: rgb(0xefe2e8),
            primary_container: rgb(0xffd9de),
            on_primary_container: rgb(0x3f0714),
            accent: rgb(0xd83b52),
            accent3: rgb(0x6f42c1),
            text: rgb(0x221a1f),
            dim: rgb(0x6f5f68),
            green: rgb(0x1f8a52),
            gold: rgb(0xa06b00),
            red: rgb(0xc62f45),
            border: rgb(0xdcc8d1),
            code_bg: rgb(0xf4eef2),
            code_fg: rgb(0x5b2d8e),
        }
    }

    pub fn from_config(config: &crate::store::Config) -> Self {
        if config.theme.eq_ignore_ascii_case("light") {
            Self::light()
        } else {
            Self::dark()
        }
    }
}

fn bold(color: Color) -> Style {
    Style::default().fg(color).add_modifier(Modifier::BOLD)
}

fn fg(color: Color) -> Style {
    Style::default().fg(color)
}

pub fn draw(f: &mut Frame, app: &App) -> UiHits {
    let mut hits = UiHits::default();
    let area = f.area();
    let theme = Theme::from_config(&app.store.config);
    let base = Block::default().style(Style::default().bg(theme.bg).fg(theme.text));
    f.render_widget(base, area);
    if area.width < 12 || area.height < 4 {
        return hits;
    }

    let tabbar_area = Rect {
        x: area.x,
        y: area.y,
        width: area.width,
        height: 1,
    };
    draw_tab_bar(f, tabbar_area, app, &theme, &mut hits);
    let body = Rect {
        x: area.x,
        y: area.y + 1,
        width: area.width,
        height: area.height - 1,
    };
    if app.tiled && app.tabs.len() > 1 {
        draw_tiled(f, body, app, &theme, &mut hits);
    } else {
        draw_single(f, body, app, &theme, &mut hits);
    }
    if let Some(p) = &app.pending_approval {
        hits.approval = draw_approval(f, area, p, &theme);
    }
    hits
}

fn draw_single(f: &mut Frame, area: Rect, app: &App, theme: &Theme, hits: &mut UiHits) {
    hits.panes.push((app.active, area));
    if area.width < 12 || area.height < 3 {
        return;
    }
    let show_panel = app.show_kimih_panel(area);
    let mascot_allowed = app.mascot_allowed();
    let show_compact = !show_panel && mascot_allowed && area.height >= 9;

    let mut constraints: Vec<Constraint> = vec![Constraint::Length(1), Constraint::Min(3)];
    if show_panel {
        constraints.push(Constraint::Length(12));
    } else if show_compact {
        constraints.push(Constraint::Length(1));
    }
    constraints.push(Constraint::Length(3));
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(area);

    let mut idx = 0usize;
    let header_area = chunks[idx];
    idx += 1;
    let chat_area = chunks[idx];
    idx += 1;
    let panel_area = if show_panel {
        let r = chunks[idx];
        idx += 1;
        Some(r)
    } else {
        None
    };
    let compact_area = if show_compact {
        let r = chunks[idx];
        idx += 1;
        Some(r)
    } else {
        None
    };
    let input_area = chunks[idx];

    draw_header(f, header_area, app, theme);
    draw_chat_for(f, chat_area, app.tab(), theme);
    if let Some(pa) = panel_area {
        draw_kimih_panel(f, pa, app, theme);
    }
    if let Some(ca) = compact_area {
        draw_compact(f, ca, app, theme);
    }
    hits.input = draw_input(f, input_area, app, theme);
    hits.autocomplete = draw_autocomplete(f, chat_area, input_area, app, theme);
}

fn clip_text(text: &str, max_width: usize) -> String {
    if max_width == 0 {
        return String::new();
    }
    if UnicodeWidthStr::width(text) <= max_width {
        return text.to_string();
    }
    let ell = "…";
    let ell_w = UnicodeWidthStr::width(ell);
    let mut out = String::new();
    let mut used = 0usize;
    for ch in text.chars() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + cw + ell_w > max_width {
            break;
        }
        out.push(ch);
        used += cw;
    }
    out.push('…');
    out
}

fn tab_label(i: usize, tab: &TabState) -> String {
    let mark = if tab.pending_approval.is_some() {
        "⚠ "
    } else if tab.busy {
        "● "
    } else {
        ""
    };
    let title = tab.session.current.title.trim();
    let title = if title.is_empty() {
        "Nuova chat"
    } else {
        title
    };
    let mode = if tab.session.media_mode != MediaMode::Text {
        format!(" ·{}", tab.session.media_mode.label())
    } else {
        String::new()
    };
    format!(" {}{} {}{} ", i + 1, mark, clip_text(title, 18), mode)
}

fn draw_bar_button(f: &mut Frame, rect: Rect, label: &str, fg_color: Color, bg_color: Color) {
    let style = Style::default()
        .fg(fg_color)
        .bg(bg_color)
        .add_modifier(Modifier::BOLD);
    f.render_widget(
        Paragraph::new(Span::styled(label.to_string(), style)).style(Style::default().bg(bg_color)),
        rect,
    );
}

fn draw_tab_bar(f: &mut Frame, area: Rect, app: &App, theme: &Theme, hits: &mut UiHits) {
    f.render_widget(
        Paragraph::new("").style(Style::default().bg(theme.surface2)),
        area,
    );
    if area.width == 0 || area.height == 0 {
        return;
    }

    // Pulsanti cliccabili a destra: nuova tab, tiling, chiudi tab attiva.
    let (new_lbl, tile_lbl, close_lbl) = if area.width >= 96 {
        (" + Nuova tab ", " ▦ Tiling ", " × Chiudi tab ")
    } else if area.width >= 52 {
        (" + Nuova ", " ▦ Tiling ", " × Chiudi ")
    } else {
        (" + ", " ▦ ", " × ")
    };
    let w_new = UnicodeWidthStr::width(new_lbl) as u16;
    let w_tile = UnicodeWidthStr::width(tile_lbl) as u16;
    let w_close = UnicodeWidthStr::width(close_lbl) as u16;
    let close_rect = Rect {
        x: area.right().saturating_sub(w_close),
        y: area.y,
        width: w_close.min(area.width),
        height: 1,
    };
    let tile_rect = Rect {
        x: close_rect.x.saturating_sub(w_tile),
        y: area.y,
        width: w_tile,
        height: 1,
    };
    let new_rect = Rect {
        x: tile_rect.x.saturating_sub(w_new),
        y: area.y,
        width: w_new,
        height: 1,
    };
    let tabs_end = new_rect.x.max(area.x);
    let tabs_width = tabs_end.saturating_sub(area.x);

    // Ogni tab riceve uno slot cliccabile, anche con 5 tab su terminali stretti.
    let n = app.tabs.len();
    if n > 0 && tabs_width > 0 {
        let slot = (tabs_width as usize / n).max(1) as u16;
        for (i, tab) in app.tabs.iter().enumerate() {
            let x = area.x.saturating_add((i as u16).saturating_mul(slot));
            if x >= tabs_end {
                break;
            }
            let w = slot.min(tabs_end.saturating_sub(x));
            if w == 0 {
                continue;
            }
            let avail = w as usize;
            let label = clip_text(&tab_label(i, tab), avail);
            let w_used = UnicodeWidthStr::width(label.as_str()) as u16;
            if w_used == 0 {
                continue;
            }
            let (style, style_bg) = if i == app.active {
                (
                    Style::default()
                        .fg(theme.on_primary_container)
                        .add_modifier(Modifier::BOLD),
                    theme.primary_container,
                )
            } else {
                (Style::default().fg(theme.dim), theme.surface2)
            };
            let rect = Rect {
                x,
                y: area.y,
                width: w_used.min(w),
                height: 1,
            };
            f.render_widget(
                Paragraph::new(Span::styled(label, style)).style(Style::default().bg(style_bg)),
                rect,
            );
            hits.tabs.push((
                i,
                Rect {
                    x,
                    y: area.y,
                    width: w,
                    height: 1,
                },
            ));
        }
    }

    draw_bar_button(f, new_rect, new_lbl, theme.green, theme.surface3);
    hits.new_tab = Some(new_rect);
    let (tile_fg, tile_bg) = if app.tiled {
        (theme.on_primary_container, theme.primary_container)
    } else {
        (theme.gold, theme.surface3)
    };
    draw_bar_button(f, tile_rect, tile_lbl, tile_fg, tile_bg);
    hits.tile = Some(tile_rect);
    draw_bar_button(f, close_rect, close_lbl, theme.red, theme.surface3);
    hits.close_tab = Some(close_rect);
}

fn split_cols(area: Rect, n: usize) -> Vec<Rect> {
    if n == 0 {
        return Vec::new();
    }
    let base = area.width / n as u16;
    let rem = area.width % n as u16;
    let mut x = area.x;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let w = base + if (i as u16) < rem { 1 } else { 0 };
        out.push(Rect {
            x,
            y: area.y,
            width: w,
            height: area.height,
        });
        x = x.saturating_add(w);
    }
    out
}

fn split_rows(area: Rect, n: usize) -> Vec<Rect> {
    if n == 0 {
        return Vec::new();
    }
    let base = area.height / n as u16;
    let rem = area.height % n as u16;
    let mut y = area.y;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let h = base + if (i as u16) < rem { 1 } else { 0 };
        out.push(Rect {
            x: area.x,
            y,
            width: area.width,
            height: h,
        });
        y = y.saturating_add(h);
    }
    out
}

/// Divide l'area in pannelli per il tiling di 1..=5 tab.
/// Con 2 tab: double-tab affiancata; con 5: colonna sinistra 2, destra 3.
pub fn tile_areas(area: Rect, n: usize) -> Vec<Rect> {
    let n = n.clamp(1, MAX_TABS);
    match n {
        1 => vec![area],
        2 => split_cols(area, 2),
        3 => {
            let cols = split_cols(area, 2);
            let mut out = vec![cols[0]];
            out.extend(split_rows(cols[1], 2));
            out
        }
        4 => {
            let cols = split_cols(area, 2);
            let mut out = split_rows(cols[0], 2);
            out.extend(split_rows(cols[1], 2));
            out
        }
        5 => {
            let cols = split_cols(area, 2);
            let mut out = split_rows(cols[0], 2);
            out.extend(split_rows(cols[1], 3));
            out
        }
        _ => vec![area],
    }
}

fn pane_inner(rect: Rect) -> Rect {
    Rect {
        x: rect.x.saturating_add(1),
        y: rect.y.saturating_add(1),
        width: rect.width.saturating_sub(2),
        height: rect.height.saturating_sub(2),
    }
}

fn pane_areas(rect: Rect, active: bool) -> (Rect, Option<Rect>) {
    let inner = pane_inner(rect);
    if inner.width < 4 || inner.height < 2 {
        return (inner, None);
    }
    if active {
        if inner.height >= 4 {
            let chat_h = inner.height - 3;
            let chat = Rect {
                x: inner.x,
                y: inner.y,
                width: inner.width,
                height: chat_h,
            };
            let input = Rect {
                x: inner.x,
                y: inner.y + chat_h,
                width: inner.width,
                height: 3,
            };
            (chat, Some(input))
        } else {
            (inner, None)
        }
    } else {
        let chat_h = inner.height - 1;
        let chat = Rect {
            x: inner.x,
            y: inner.y,
            width: inner.width,
            height: chat_h,
        };
        let foot = Rect {
            x: inner.x,
            y: inner.y + chat_h,
            width: inner.width,
            height: 1,
        };
        (chat, Some(foot))
    }
}

fn draw_tiled_pane(
    f: &mut Frame,
    rect: Rect,
    app: &App,
    index: usize,
    tab: &TabState,
    active: bool,
    theme: &Theme,
    hits: &mut UiHits,
) {
    if rect.width < 2 || rect.height < 2 {
        return;
    }
    let border_color = if active { theme.accent } else { theme.border };
    let title = clip_text(
        &tab_label(index, tab),
        rect.width.saturating_sub(2) as usize,
    );
    let title_style = if active {
        bold(theme.accent3)
    } else {
        fg(theme.dim)
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border_color))
        .title_top(Line::from(Span::styled(title, title_style)))
        .style(Style::default().bg(theme.bg).fg(theme.text));
    f.render_widget(block, rect);
    let (chat_area, input_area) = pane_areas(rect, active);
    if chat_area.height > 0 && chat_area.width > 0 {
        draw_chat_for(f, chat_area, tab, theme);
    }
    if let Some(ia) = input_area {
        if active {
            hits.input = draw_input(f, ia, app, theme);
        } else {
            let text = if !tab.input.trim().is_empty() {
                format!(" ▸ {}", tab.input.trim())
            } else if tab.busy {
                format!(
                    " ● {}",
                    tab.live
                        .current_tool
                        .as_deref()
                        .or(tab.live.status.as_deref())
                        .unwrap_or("in corso…")
                )
            } else {
                " ◦ in background".to_string()
            };
            let line = clip_text(&text, ia.width as usize);
            f.render_widget(
                Paragraph::new(Span::styled(
                    line,
                    Style::default().fg(theme.dim).bg(theme.surface),
                )),
                ia,
            );
        }
    }
}

fn draw_tiled(f: &mut Frame, area: Rect, app: &App, theme: &Theme, hits: &mut UiHits) {
    let rects = tile_areas(area, app.tabs.len());
    for (i, rect) in rects.iter().enumerate() {
        hits.panes.push((i, *rect));
        if let Some(tab) = app.tabs.get(i) {
            draw_tiled_pane(f, *rect, app, i, tab, i == app.active, theme, hits);
        }
    }
    if let Some(rect) = rects.get(app.active) {
        let (chat_a, input_a) = pane_areas(*rect, true);
        if let Some(ia) = input_a {
            if ia.height >= 3 {
                hits.autocomplete = draw_autocomplete(f, chat_a, ia, app, theme);
            }
        }
    }
}

// ----------------------------------------------------------------------
// Header
// ----------------------------------------------------------------------
fn draw_header(f: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let style_bg = Style::default().bg(theme.surface).fg(theme.text);
    let parts = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(10), Constraint::Length(44)])
        .split(area);
    let dir_name = app
        .workspace
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| app.workspace.display().to_string());
    let left = Line::from(vec![
        Span::styled(" ✦ SKOLA QYAL ", bold(theme.accent)),
        Span::styled("│", fg(theme.border)),
        Span::styled(
            " Jyaq ",
            Style::default()
                .bg(theme.primary_container)
                .fg(theme.on_primary_container)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!("  📁 {dir_name}"), fg(theme.dim)),
    ]);
    f.render_widget(Paragraph::new(left).style(style_bg), parts[0]);

    let state_color = if app.busy { theme.accent } else { theme.dim };
    let chat = app.current_chat();
    let mut right_spans = vec![Span::styled(
        format!("● {} ", app.kimih.state.label().to_lowercase()),
        fg(state_color),
    )];
    if chat.temp {
        right_spans.push(Span::styled(
            " temp ",
            Style::default()
                .bg(theme.primary_container)
                .fg(theme.on_primary_container)
                .add_modifier(Modifier::BOLD),
        ));
        right_spans.push(Span::raw(" "));
    }
    if app.media_mode() != MediaMode::Text {
        right_spans.push(Span::styled(
            format!("mode:{} ", app.media_mode().label()),
            fg(theme.accent3),
        ));
    }
    right_spans.push(Span::styled(
        format!(
            "{} · agent {} · {} ",
            app.store.config.approvals.label(),
            if app.store.config.agent { "on" } else { "off" },
            app.store.config.theme
        ),
        fg(theme.dim),
    ));
    f.render_widget(
        Paragraph::new(Line::from(right_spans).alignment(Alignment::Right)).style(style_bg),
        parts[1],
    );
}

// ----------------------------------------------------------------------
// Chat
// ----------------------------------------------------------------------
fn draw_chat_for(f: &mut Frame, area: Rect, tab: &TabState, theme: &Theme) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let chat = &tab.session.current;
    let inner_width = area.width.saturating_sub(2).max(10);
    let mut lines: Vec<Line<'static>> = Vec::new();
    if tab.live.is_empty() {
        if chat.messages.is_empty() {
            push_welcome(&mut lines, tab, theme);
        } else {
            for m in &chat.messages {
                push_message(&mut lines, m, theme);
            }
        }
    } else {
        for m in &chat.messages {
            push_message(&mut lines, m, theme);
        }
        push_live(&mut lines, &tab.live, tab.busy, tab.kimih.frame, theme);
    }
    let text = Text::from(lines);
    let para = Paragraph::new(text.clone()).wrap(Wrap { trim: false });
    let total = para.line_count(inner_width) as usize;
    let viewport = area.height as usize;
    let max_scroll = total.saturating_sub(viewport);
    let offset = max_scroll.saturating_sub(tab.scroll_back as usize) as u16;
    let widget = Paragraph::new(text)
        .style(Style::default().bg(theme.bg).fg(theme.text))
        .wrap(Wrap { trim: false })
        .scroll((offset, 0));
    f.render_widget(widget, area);

    // Indicatore di scroll (se l'utente è salito nel testo)
    if tab.scroll_back > 0 && total > viewport {
        let label = format!(" ↕ {} righe su {} ", offset + 1, total);
        let w = UnicodeWidthStr::width(label.as_str()) as u16;
        if w + 2 < area.width {
            let r = Rect {
                x: area.right().saturating_sub(w + 2),
                y: area.y,
                width: w,
                height: 1,
            };
            f.render_widget(Clear, r);
            f.render_widget(
                Paragraph::new(Span::styled(
                    label,
                    Style::default().bg(theme.surface3).fg(theme.gold),
                )),
                r,
            );
        }
    }
}

fn push_welcome(lines: &mut Vec<Line<'static>>, tab: &TabState, theme: &Theme) {
    let lang = jyaq::resolve_lang(&tab.session.store.config.response_lang, "Ciao");
    let name = tab.session.store.config.user_name.clone().or_else(|| {
        std::env::var("USER")
            .ok()
            .or_else(|| std::env::var("USERNAME").ok())
    });
    let greeting = jyaq::greeting(name.as_deref(), lang);
    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        Span::styled("  ✦ ", bold(theme.accent)),
        Span::styled("Skola Qyal", bold(theme.accent)),
        Span::styled("  ·  terminal coding agent", fg(theme.dim)),
    ]));
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        format!("  {greeting}"),
        Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
    )));
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "  Jyaq sceglie il modello giusto per ogni richiesta, Kimih ti fa compagnia.",
        fg(theme.dim),
    )));
    lines.push(Line::from(""));
    let suggestions = [
        ("/code", "aggiungi i test a questo progetto"),
        ("/image", "un gattino astronauta nello spazio"),
        ("/music", "una melodia allegra per studiare"),
        ("/attach", "src/main.rs  e chiedi una revisione"),
    ];
    for (cmd, hint) in suggestions {
        lines.push(Line::from(vec![
            Span::styled("  ▸ ", fg(theme.accent3)),
            Span::styled(format!("{cmd:<8}"), bold(theme.accent)),
            Span::styled(hint.to_string(), fg(theme.dim)),
        ]));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        Span::styled("  /help", bold(theme.accent3)),
        Span::styled(" tutti i comandi  ·  ", fg(theme.dim)),
        Span::styled("Invio", bold(theme.accent3)),
        Span::styled(" invia  ·  ", fg(theme.dim)),
        Span::styled("Esc", bold(theme.accent3)),
        Span::styled(" annulla  ·  ", fg(theme.dim)),
        Span::styled("rotellina/PgUp/PgDn", bold(theme.accent3)),
        Span::styled(" scorrono", fg(theme.dim)),
    ]));
    lines.push(Line::from(""));
}

fn push_message(lines: &mut Vec<Line<'static>>, m: &Message, theme: &Theme) {
    match m.role.as_str() {
        "user" => {
            lines.push(Line::from(vec![
                Span::styled(" ▎ ", bold(theme.accent)),
                Span::styled("Tu", bold(theme.accent)),
            ]));
            for l in m.content.lines() {
                lines.push(Line::from(vec![
                    Span::styled("  ", fg(theme.text)),
                    Span::styled(l.to_string(), fg(theme.text)),
                ]));
            }
            for a in &m.attachments {
                lines.push(Line::from(Span::styled(
                    format!("  📎 {}", a.name),
                    fg(theme.dim),
                )));
            }
            lines.push(Line::from(""));
        }
        "assistant" => {
            let mut head = vec![
                Span::styled(" ✦ ", bold(theme.accent3)),
                Span::styled("Jyaq", bold(theme.accent3)),
            ];
            if let Some(model) = &m.model {
                head.push(Span::styled(format!(" · {model}"), fg(theme.text)));
            }
            if let Some(th) = &m.thinking {
                head.push(Span::styled(format!(" · thinking {th}"), fg(theme.dim)));
            }
            if m.ts > 0 {
                head.push(Span::styled(
                    format!("  · {}", fmt_time(m.ts)),
                    fg(theme.dim),
                ));
            }
            lines.push(Line::from(head));
            for n in &m.notes {
                lines.push(Line::from(Span::styled(
                    format!("   {n}"),
                    Style::default()
                        .fg(theme.dim)
                        .add_modifier(Modifier::ITALIC),
                )));
            }
            if !m.content.trim().is_empty() {
                let rendered = render_markdown(&m.content, theme);
                lines.extend(rendered);
            }
            for med in &m.media {
                lines.push(Line::from(vec![
                    Span::styled(format!("  {} ", media_icon(&med.kind)), fg(theme.accent)),
                    Span::styled(format!("{} · ", med.label), bold(theme.accent3)),
                    Span::styled(med.path.clone(), fg(theme.text)),
                ]));
            }
            for file in &m.files {
                lines.push(Line::from(vec![
                    Span::styled("  📄 ", fg(theme.green)),
                    Span::styled(format!("{} ", file.name), bold(theme.green)),
                    Span::styled(format!("→ {}", file.path), fg(theme.dim)),
                ]));
            }
            lines.push(Line::from(""));
        }
        _ => {
            for l in m.content.lines() {
                let color = if l.starts_with('⚠') {
                    theme.gold
                } else {
                    theme.text
                };
                lines.push(Line::from(vec![
                    Span::styled(" ▏ ", fg(theme.accent3)),
                    Span::styled(l.to_string(), fg(color)),
                ]));
            }
            lines.push(Line::from(""));
        }
    }
}

fn fmt_time(ts: u64) -> String {
    use chrono::TimeZone;
    if let Some(dt) = chrono::Local.timestamp_opt(ts as i64, 0).single() {
        dt.format("%H:%M").to_string()
    } else {
        String::new()
    }
}

fn push_live(
    lines: &mut Vec<Line<'static>>,
    live: &LiveTurn,
    busy: bool,
    frame: usize,
    theme: &Theme,
) {
    let mut head = vec![
        Span::styled(" ✦ ", bold(theme.accent3)),
        Span::styled("Jyaq", bold(theme.accent3)),
    ];
    if let Some(model) = &live.model_label {
        head.push(Span::styled(format!(" · {model}"), fg(theme.text)));
    }
    if let Some(th) = &live.thinking {
        head.push(Span::styled(format!(" · thinking {th}"), fg(theme.dim)));
    }
    if busy {
        head.push(Span::styled("  · in corso…", fg(theme.gold)));
    }
    lines.push(Line::from(head));
    if let Some(note) = &live.route_note {
        lines.push(Line::from(Span::styled(
            format!("   {note}"),
            Style::default()
                .fg(theme.dim)
                .add_modifier(Modifier::ITALIC),
        )));
    }
    let clean = stream_visible(&live.raw_text);
    if !clean.trim().is_empty() {
        let mut rendered = render_markdown(&clean, theme);
        if busy {
            if let Some(last) = rendered.last_mut() {
                last.spans.push(Span::styled("▌", bold(theme.accent)));
            }
        }
        lines.extend(rendered);
    } else if busy && live.tool_log.is_empty() && live.current_tool.is_none() {
        let dots = match (frame / 2) % 4 {
            0 => "",
            1 => ".",
            2 => "..",
            _ => "...",
        };
        lines.push(Line::from(Span::styled(
            format!("   ⋯ Kimih sta pensando{dots}"),
            Style::default()
                .fg(theme.accent3)
                .add_modifier(Modifier::ITALIC),
        )));
    }
    for (ok, summary) in &live.tool_log {
        let (mark, color) = if *ok {
            ("✓", theme.green)
        } else {
            ("✗", theme.red)
        };
        lines.push(Line::from(vec![
            Span::styled(format!("   {mark} "), fg(color)),
            Span::styled(summary.clone(), fg(theme.dim)),
        ]));
    }
    if let Some(cur) = &live.current_tool {
        lines.push(Line::from(vec![
            Span::styled("   ⚙ ", fg(theme.gold)),
            Span::styled(format!("{cur}…"), fg(theme.gold)),
        ]));
    }
    if let Some(status) = &live.status {
        lines.push(Line::from(Span::styled(
            format!("   {status}"),
            Style::default()
                .fg(theme.gold)
                .add_modifier(Modifier::ITALIC),
        )));
    }
    if let Some(err) = &live.error {
        lines.push(Line::from(Span::styled(
            format!("   ⚠ {err}"),
            bold(theme.red),
        )));
    }
    lines.push(Line::from(""));
}

// ----------------------------------------------------------------------
// Markdown
// ----------------------------------------------------------------------
pub fn render_markdown(text: &str, theme: &Theme) -> Vec<Line<'static>> {
    let mut out: Vec<Line<'static>> = Vec::new();
    let mut in_code = false;
    let base = Style::default().fg(theme.text);
    for raw in text.lines() {
        let trimmed_start = raw.trim_start();
        if trimmed_start.starts_with("```") {
            if in_code {
                out.push(Line::from(Span::styled("  └─", fg(theme.dim))));
                in_code = false;
            } else {
                in_code = true;
                let lang = trimmed_start.trim_start_matches('`').trim();
                let label = if lang.is_empty() { "codice" } else { lang };
                out.push(Line::from(Span::styled(
                    format!("  ┌─ {label}"),
                    fg(theme.dim),
                )));
            }
            continue;
        }
        if in_code {
            out.push(Line::from(Span::styled(
                format!("  {raw}"),
                Style::default().fg(theme.code_fg).bg(theme.code_bg),
            )));
            continue;
        }
        let trimmed = raw.trim_end();
        if trimmed.trim().is_empty() {
            out.push(Line::from(""));
            continue;
        }
        let leading = trimmed.len() - trimmed_start.len();
        if trimmed_start.starts_with('#') {
            let level = trimmed_start.chars().take_while(|c| *c == '#').count();
            let rest = trimmed_start[level..].trim_start();
            if (1..=6).contains(&level) && trimmed_start[level..].starts_with(' ') {
                let style = if level <= 2 {
                    bold(theme.accent)
                } else {
                    bold(theme.accent3)
                };
                let mut spans = vec![Span::styled("  ".to_string(), base)];
                spans.extend(inline_spans(rest, style, theme));
                out.push(Line::from(spans));
                continue;
            }
        }
        let is_hr = trimmed_start.len() >= 3
            && (trimmed_start.chars().all(|c| c == '-')
                || trimmed_start.chars().all(|c| c == '*')
                || trimmed_start.chars().all(|c| c == '_'));
        if is_hr && trimmed_start.contains("---")
            || (is_hr && trimmed_start.len() >= 3 && trimmed_start.chars().all(|c| c == '-'))
        {
            out.push(Line::from(Span::styled(
                format!("  {}", "─".repeat(46)),
                fg(theme.border),
            )));
            continue;
        }
        if let Some(rest) = trimmed_start.strip_prefix('>') {
            let rest = rest.trim_start();
            let mut spans = vec![
                Span::raw(format!("  {}", " ".repeat(leading))),
                Span::styled("▎ ", fg(theme.accent3)),
            ];
            let st = Style::default()
                .fg(theme.dim)
                .add_modifier(Modifier::ITALIC);
            spans.extend(inline_spans(rest, st, theme));
            out.push(Line::from(spans));
            continue;
        }
        let bullet = trimmed_start
            .strip_prefix("- ")
            .or_else(|| trimmed_start.strip_prefix("* "))
            .or_else(|| trimmed_start.strip_prefix("+ "));
        if let Some(rest) = bullet {
            let mut spans = vec![
                Span::raw(format!("  {}", " ".repeat(leading))),
                Span::styled("• ", bold(theme.accent)),
            ];
            spans.extend(inline_spans(rest, base, theme));
            out.push(Line::from(spans));
            continue;
        }
        // Liste numerate "1. ..."
        let digits: String = trimmed_start
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if !digits.is_empty() && trimmed_start[digits.len()..].starts_with(". ") {
            let rest = &trimmed_start[digits.len() + 2..];
            let mut spans = vec![
                Span::raw(format!("  {}", " ".repeat(leading))),
                Span::styled(format!("{digits}. "), bold(theme.accent)),
            ];
            spans.extend(inline_spans(rest, base, theme));
            out.push(Line::from(spans));
            continue;
        }
        let mut spans = vec![Span::raw("  ".to_string())];
        spans.extend(inline_spans(trimmed, base, theme));
        out.push(Line::from(spans));
    }
    if in_code {
        out.push(Line::from(Span::styled("  └─", fg(theme.dim))));
    }
    out
}

fn inline_spans(input: &str, base: Style, theme: &Theme) -> Vec<Span<'static>> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut buf = String::new();
    let mut pos = 0usize;
    let s = input;
    while pos < s.len() {
        let rest = &s[pos..];
        if rest.starts_with("**") {
            if let Some(end) = rest[2..].find("**") {
                if end > 0 {
                    if !buf.is_empty() {
                        spans.push(Span::styled(std::mem::take(&mut buf), base));
                    }
                    let inner = &rest[2..2 + end];
                    spans.push(Span::styled(
                        inner.to_string(),
                        base.add_modifier(Modifier::BOLD),
                    ));
                    pos += 2 + end + 2;
                    continue;
                }
            }
        }
        if rest.starts_with('`') {
            if let Some(end) = rest[1..].find('`') {
                if !buf.is_empty() {
                    spans.push(Span::styled(std::mem::take(&mut buf), base));
                }
                let inner = &rest[1..1 + end];
                spans.push(Span::styled(
                    format!(" {inner} "),
                    Style::default().fg(theme.code_fg).bg(theme.code_bg),
                ));
                pos += 1 + end + 1;
                continue;
            }
        }
        if rest.starts_with('[') {
            if let Some(cb) = rest.find("](") {
                if let Some(cp) = rest[cb + 2..].find(')') {
                    if !buf.is_empty() {
                        spans.push(Span::styled(std::mem::take(&mut buf), base));
                    }
                    let label = &rest[1..cb];
                    let url = &rest[cb + 2..cb + 2 + cp];
                    spans.push(Span::styled(
                        label.to_string(),
                        base.fg(theme.accent3).add_modifier(Modifier::UNDERLINED),
                    ));
                    spans.push(Span::styled(format!(" ({url})"), base.fg(theme.dim)));
                    pos += cb + 2 + cp + 1;
                    continue;
                }
            }
        }
        if rest.starts_with('*') || rest.starts_with('_') {
            let marker = rest.chars().next().unwrap();
            if let Some(end) = rest[1..].find(marker) {
                let inner = &rest[1..1 + end];
                if !inner.is_empty() && !inner.starts_with(' ') && !inner.ends_with(' ') {
                    if !buf.is_empty() {
                        spans.push(Span::styled(std::mem::take(&mut buf), base));
                    }
                    spans.push(Span::styled(
                        inner.to_string(),
                        base.add_modifier(Modifier::ITALIC),
                    ));
                    pos += 1 + end + marker.len_utf8();
                    continue;
                }
            }
        }
        let ch = rest.chars().next().unwrap();
        buf.push(ch);
        pos += ch.len_utf8();
    }
    if !buf.is_empty() {
        spans.push(Span::styled(buf, base));
    }
    spans
}

// ----------------------------------------------------------------------
// Kimih
// ----------------------------------------------------------------------
fn draw_kimih_panel(f: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.border))
        .style(Style::default().bg(theme.surface).fg(theme.text));
    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.height < 10 || inner.width < 40 {
        return;
    }
    let cat_x = inner.x + 1;
    let cat_y = inner.y;
    let panel_bg = match theme.surface {
        Color::Rgb(r, g, b) => Color::Rgb(r, g, b),
        _ => Color::Rgb(27, 21, 31),
    };
    app.kimih
        .render_grid(f.buffer_mut(), cat_x, cat_y, panel_bg);

    let bubble_x = cat_x + 37;
    if inner.right() > bubble_x + 12 {
        let bubble_w = inner.right().saturating_sub(bubble_x + 1);
        let rect = Rect {
            x: bubble_x,
            y: inner.y,
            width: bubble_w,
            height: inner.height,
        };
        let lines = bubble_lines(app, theme);
        let p = Paragraph::new(Text::from(lines))
            .style(Style::default().bg(theme.surface).fg(theme.text))
            .wrap(Wrap { trim: false });
        f.render_widget(p, rect);
    }
}

fn bubble_lines(app: &App, theme: &Theme) -> Vec<Line<'static>> {
    let state = app.kimih.state;
    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.push(Line::from(vec![
        Span::styled("✦ ", bold(theme.accent)),
        Span::styled(app.kimih.title().to_string(), bold(theme.accent3)),
    ]));
    let desc = match state {
        MascotState::Idle => "Scrivo con Jyaq e ti tengo compagnia: premi / per i comandi.",
        MascotState::Thinking => "Sto pensando a come aiutarti…",
        MascotState::Writing => "Sto scrivendo la risposta di Jyaq, parola dopo parola.",
        MascotState::Working => "Sto usando i tool nel workspace.",
        MascotState::Happy => "Fatto! Turno completato, pronto per il prossimo.",
        MascotState::Error => "Qualcosa non ha funzionato: controlla il messaggio qui sopra.",
    };
    lines.push(Line::from(Span::styled(desc.to_string(), fg(theme.text))));
    if let Some(model) = &app.live.model_label {
        lines.push(Line::from(Span::styled(
            format!("Jyaq → {model}"),
            fg(theme.accent3),
        )));
    }
    if let Some(th) = &app.live.thinking {
        lines.push(Line::from(Span::styled(
            format!("thinking: {th}"),
            fg(theme.dim),
        )));
    }
    if let Some(tool) = &app.live.current_tool {
        lines.push(Line::from(Span::styled(
            format!("⚙ {tool}…"),
            fg(theme.gold),
        )));
    } else if let Some(status) = &app.live.status {
        lines.push(Line::from(Span::styled(status.clone(), fg(theme.gold))));
    }
    if app.chat().temp {
        lines.push(Line::from(Span::styled(
            "Chat temporanea: non verrà salvata.",
            Style::default()
                .fg(theme.dim)
                .add_modifier(Modifier::ITALIC),
        )));
    }
    lines
}

fn draw_compact(f: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let face = app.kimih.mini_face();
    let mut spans = vec![
        Span::styled(format!(" {face} "), fg(app.kimih.mini_color())),
        Span::styled(app.kimih.title().to_string(), bold(theme.accent3)),
    ];
    let extra = if let Some(tool) = &app.live.current_tool {
        format!(" · ⚙ {tool}")
    } else if let Some(status) = &app.live.status {
        format!(" · {status}")
    } else if app.busy {
        " · in corso…".to_string()
    } else {
        String::new()
    };
    if !extra.is_empty() {
        spans.push(Span::styled(format!("{extra} "), fg(theme.dim)));
    }
    f.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(theme.surface).fg(theme.text)),
        area,
    );
}

// ----------------------------------------------------------------------
// Input + autocomplete
// ----------------------------------------------------------------------
fn draw_input(f: &mut Frame, area: Rect, app: &App, theme: &Theme) -> Option<Rect> {
    let border = if app.busy { theme.border } else { theme.accent };
    let title = if app.busy {
        " ✎ Messaggio · Jyaq sta lavorando… ".to_string()
    } else {
        " ✎ Messaggio ".to_string()
    };
    let hint = if app.busy {
        " Esc annulla · rotellina/PgUp/PgDn scorri "
    } else {
        " Invio invia · / comandi · rotellina/PgUp/PgDn scorri "
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border))
        .title_top(Line::from(Span::styled(title, bold(border))))
        .title_bottom(Line::from(Span::styled(hint, fg(theme.dim))).alignment(Alignment::Right))
        .style(Style::default().bg(theme.surface).fg(theme.text));
    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.width < 4 || inner.height == 0 {
        return None;
    }
    let avail = inner.width.saturating_sub(2) as usize;
    let text_area = Rect {
        x: inner.x + 1,
        y: inner.y,
        width: inner.width.saturating_sub(2),
        height: 1,
    };
    let line = input_line(app, theme, avail);
    f.render_widget(
        Paragraph::new(line).style(Style::default().bg(theme.surface).fg(theme.text)),
        text_area,
    );
    Some(text_area)
}

fn input_line(app: &App, theme: &Theme, avail: usize) -> Line<'static> {
    let avail = avail.max(4);
    if app.input.is_empty() {
        return Line::from(vec![
            Span::styled(
                " ",
                Style::default()
                    .bg(theme.accent)
                    .fg(theme.bg)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" Chiedi qualcosa a Jyaq…", fg(theme.dim)),
        ]);
    }
    let cursor = app.cursor.min(app.input.len());
    let cursor = floor_boundary(&app.input, cursor);
    let before = &app.input[..cursor];
    let max_before = avail.saturating_sub(1).max(1);
    let mut start = 0usize;
    let mut w = UnicodeWidthStr::width(before);
    if w > max_before {
        for (idx, ch) in app.input.char_indices() {
            if idx >= cursor || w <= max_before {
                break;
            }
            w -= UnicodeWidthChar::width(ch).unwrap_or(0);
            start = idx + ch.len_utf8();
        }
    }
    let before_vis = &app.input[start..cursor];
    let used_before = UnicodeWidthStr::width(before_vis);
    let cursor_char = app.input[cursor..].chars().next();
    let cursor_len = cursor_char.map(|c| c.len_utf8()).unwrap_or(0);
    let after_cursor = cursor + cursor_len;
    let mut end = after_cursor;
    let mut used = used_before + 1;
    for (rel, ch) in app.input[after_cursor..].char_indices() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + cw > avail {
            break;
        }
        used += cw;
        end = after_cursor + rel + ch.len_utf8();
    }
    let mut spans: Vec<Span<'static>> = Vec::new();
    let text_style = Style::default().fg(theme.text);
    if !before_vis.is_empty() {
        spans.push(Span::styled(before_vis.to_string(), text_style));
    }
    let cursor_style = Style::default()
        .bg(theme.accent)
        .fg(theme.bg)
        .add_modifier(Modifier::BOLD);
    if let Some(c) = cursor_char {
        spans.push(Span::styled(c.to_string(), cursor_style));
    } else {
        spans.push(Span::styled(" ", cursor_style));
    }
    let rest = &app.input[after_cursor..end];
    if !rest.is_empty() {
        spans.push(Span::styled(rest.to_string(), text_style));
    }
    Line::from(spans)
}

fn floor_boundary(s: &str, mut idx: usize) -> usize {
    if idx > s.len() {
        idx = s.len();
    }
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn draw_autocomplete(
    f: &mut Frame,
    chat_area: Rect,
    input_area: Rect,
    app: &App,
    theme: &Theme,
) -> Option<AutocompleteHits> {
    if app.pending_approval.is_some() {
        return None;
    }
    let matches = app.autocomplete();
    if matches.is_empty() || app.input.is_empty() {
        return None;
    }
    let height = matches.len() as u16;
    if chat_area.height < height + 1 || input_area.y < chat_area.y + height {
        return None;
    }
    let width = chat_area.width.saturating_sub(2).min(72).max(20);
    let x = input_area.x + 1;
    let y = input_area.y.saturating_sub(height);
    let rect = Rect {
        x,
        y,
        width,
        height,
    };
    f.render_widget(Clear, rect);
    let selected = app.autocomplete_idx.min(matches.len().saturating_sub(1));
    let mut lines: Vec<Line<'static>> = Vec::new();
    for (i, (name, desc)) in matches.iter().enumerate() {
        let is_sel = i == selected;
        let line_bg = if is_sel {
            theme.primary_container
        } else {
            theme.surface2
        };
        let name_style = if is_sel {
            Style::default()
                .fg(theme.on_primary_container)
                .add_modifier(Modifier::BOLD)
        } else {
            bold(theme.accent3)
        };
        let desc_style = if is_sel {
            Style::default().fg(theme.on_primary_container)
        } else {
            fg(theme.dim)
        };
        let prefix = if is_sel { " ▸ " } else { "   " };
        let line = Line::from(vec![
            Span::styled(prefix.to_string(), Style::default().fg(theme.accent)),
            Span::styled(format!("{name:<12}"), name_style),
            Span::styled(desc.to_string(), desc_style),
        ])
        .style(Style::default().bg(line_bg));
        lines.push(line);
    }
    f.render_widget(
        Paragraph::new(Text::from(lines)).style(Style::default().bg(theme.surface2).fg(theme.text)),
        rect,
    );
    Some(AutocompleteHits {
        rect,
        rows: matches.len(),
    })
}

// ----------------------------------------------------------------------
// Modale approvazione
// ----------------------------------------------------------------------
fn draw_approval(
    f: &mut Frame,
    area: Rect,
    pending: &PendingApproval,
    theme: &Theme,
) -> Option<ApprovalHits> {
    let width = area.width.saturating_sub(4).clamp(20, 88).min(area.width);
    let height = area.height.saturating_sub(2).clamp(8, 22).min(area.height);
    let x = area.x + (area.width.saturating_sub(width)) / 2;
    let y = area.y + (area.height.saturating_sub(height)) / 2;
    let rect = Rect {
        x,
        y,
        width,
        height,
    };
    f.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.accent))
        .title_top(Line::from(Span::styled(
            " ⚠ Approvazione richiesta ",
            bold(theme.accent),
        )))
        .title_bottom(
            Line::from(Span::styled(
                " [s] Sì · [n] No · [a] Sempre per la sessione ",
                fg(theme.dim),
            ))
            .alignment(Alignment::Center),
        )
        .style(Style::default().bg(theme.surface).fg(theme.text));
    let inner = block.inner(rect);
    f.render_widget(block, rect);

    let req = &pending.req;
    let labels = if inner.width >= 24 {
        Some(([" Sì ", " No ", " Sempre "], 2u16))
    } else if inner.width >= 17 {
        Some(([" Sì ", " No ", " Tutto "], 1u16))
    } else {
        None
    };
    let show_buttons = labels.is_some() && inner.height >= 2;
    let content_h = inner
        .height
        .saturating_sub(if show_buttons { 1 } else { 0 }) as usize;

    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.push(Line::from(Span::styled(
        req.title.clone(),
        bold(theme.text),
    )));
    if let Some(w) = &req.warning {
        lines.push(Line::from(Span::styled(w.clone(), bold(theme.gold))));
    }
    lines.push(Line::from(Span::styled(
        format!("tool: {}", req.tool),
        fg(theme.dim),
    )));
    let mut detail_lines: Vec<Line<'static>> = Vec::new();
    for l in req.detail.lines() {
        let style = if l.starts_with('+') {
            fg(theme.green)
        } else if l.starts_with('-') {
            fg(theme.red)
        } else if l.starts_with('$') {
            bold(theme.accent3)
        } else if l.starts_with("Anteprima") || l.starts_with("Nuovo file") {
            bold(theme.text)
        } else {
            fg(theme.dim)
        };
        detail_lines.push(Line::from(Span::styled(l.to_string(), style)));
    }
    let fixed = lines.len();
    let room_for_details = content_h.saturating_sub(fixed + 1);
    if detail_lines.len() > room_for_details {
        let keep = room_for_details.saturating_sub(1);
        detail_lines.truncate(keep);
        detail_lines.push(Line::from(Span::styled(
            "… (anteprima troncata)",
            fg(theme.dim),
        )));
    }
    lines.extend(detail_lines);
    if lines.len() < content_h {
        lines.push(Line::from(Span::styled(
            "Clicca un pulsante o premi s / n / a.",
            Style::default()
                .fg(theme.accent3)
                .add_modifier(Modifier::ITALIC),
        )));
    }
    lines.truncate(content_h);
    if content_h > 0 {
        let content_rect = Rect {
            x: inner.x,
            y: inner.y,
            width: inner.width,
            height: content_h as u16,
        };
        let p = Paragraph::new(Text::from(lines))
            .style(Style::default().bg(theme.surface).fg(theme.text))
            .wrap(Wrap { trim: false });
        f.render_widget(p, content_rect);
    }

    let (labels, gap) = labels?;
    if !show_buttons {
        return None;
    }
    let widths = labels.map(|l| UnicodeWidthStr::width(l) as u16);
    let total = widths[0] + widths[1] + widths[2] + gap * 2;
    if total > inner.width {
        return None;
    }
    let by = inner.y + inner.height - 1;
    let mut bx = inner.x + (inner.width - total) / 2;
    let yes_rect = Rect {
        x: bx,
        y: by,
        width: widths[0],
        height: 1,
    };
    bx += widths[0] + gap;
    let no_rect = Rect {
        x: bx,
        y: by,
        width: widths[1],
        height: 1,
    };
    bx += widths[1] + gap;
    let always_rect = Rect {
        x: bx,
        y: by,
        width: widths[2],
        height: 1,
    };
    draw_bar_button(f, yes_rect, labels[0], theme.bg, theme.green);
    draw_bar_button(f, no_rect, labels[1], theme.bg, theme.red);
    draw_bar_button(f, always_rect, labels[2], theme.bg, theme.accent3);
    Some(ApprovalHits {
        yes: yes_rect,
        no: no_rect,
        always: always_rect,
    })
}

// ----------------------------------------------------------------------
// Test
// ----------------------------------------------------------------------
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_renders_headings_bold_and_code() {
        let th = Theme::dark();
        let md = "# Titolo\n\n- **grassetto** e `code`\n\n```rust\nfn main() {}\n```\n\n> citazione\n\n---\n";
        let lines = render_markdown(md, &th);
        let flat: String = lines
            .iter()
            .flat_map(|l| l.spans.iter().map(|s| s.content.to_string()))
            .collect::<Vec<_>>()
            .join("");
        assert!(flat.contains("Titolo"));
        assert!(flat.contains("grassetto"));
        assert!(flat.contains("code"));
        assert!(flat.contains("fn main()"));
        assert!(flat.contains("citazione"));
        assert!(flat.contains("─"));
    }

    #[test]
    fn inline_handles_links() {
        let th = Theme::dark();
        let spans = inline_spans(
            "vedi [Skola](https://skola-app.org) ora",
            Style::default(),
            &th,
        );
        let flat: String = spans.iter().map(|s| s.content.to_string()).collect();
        assert!(flat.contains("Skola"));
        assert!(flat.contains("https://skola-app.org"));
    }

    #[test]
    fn theme_light_and_dark_differ() {
        let d = Theme::dark();
        let l = Theme::light();
        assert_ne!(format!("{:?}", d.bg), format!("{:?}", l.bg));
    }

    #[test]
    fn tiled_areas_cover_up_to_five_tabs() {
        let area = Rect {
            x: 0,
            y: 0,
            width: 120,
            height: 40,
        };
        for n in 1..=MAX_TABS {
            let rects = tile_areas(area, n);
            assert_eq!(rects.len(), n);
            let total: u32 = rects.iter().map(|r| r.width as u32 * r.height as u32).sum();
            assert_eq!(total, area.width as u32 * area.height as u32, "n={n}");
        }
        let two = tile_areas(area, 2);
        assert_eq!(two[0].y, two[1].y);
        assert!(two[0].x < two[1].x);
        assert_eq!(two[0].height, area.height);
        assert_eq!(two[1].height, area.height);
    }
}
