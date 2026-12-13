use crate::audio::{format_duration, GraphMode, PlaybackState, NUM_BANDS, WAVEFORM_SAMPLES};
use crate::playlist::{shorten_home, RepeatMode};
use crate::tui::app::{
    App, BrowserModal, Overlay, PathInputModal, RemoveFolderModal, SongInfoModal,
};
use crate::tui::theme;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::symbols::Marker;
use ratatui::text::{Line, Span};
use ratatui::widgets::canvas::{Canvas, Line as CanvasLine};
use ratatui::widgets::{
    Cell, Clear, List, ListItem, ListState, Paragraph, Row, Table, TableState, Wrap,
};
use ratatui::Frame;

pub fn render(f: &mut Frame, app: &mut App) {
    let area = f.area();
    app.seekbar_area = Rect::default();
    app.graph_area = Rect::default();
    app.search_area = Rect::default();
    app.playlist_rows_area = Rect::default();
    app.modal_list_area = Rect::default();

    let deck_height = if area.height >= 30 {
        13
    } else if area.height >= 22 {
        11
    } else {
        9
    };

    let has_toast = app.active_toast().is_some();
    let mut constraints = vec![
        Constraint::Length(3),
        Constraint::Length(deck_height),
        Constraint::Fill(1), // Playlist (with search input inside)
    ];
    if has_toast {
        constraints.push(Constraint::Length(1));
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(area);

    render_header(f, app, chunks[0]);
    render_player_deck(f, app, chunks[1]);
    render_playlist(f, app, chunks[2]);
    if has_toast {
        render_toast(f, app, chunks[3]);
    }

    // Active overlay modal with dimmed backdrop
    if !matches!(app.overlay, Overlay::None) {
        dim_background(f, area);
    }
    match app.overlay.clone() {
        Overlay::None => {}
        Overlay::Browser(modal) => render_browser_modal(f, app, &modal, area),
        Overlay::RemoveFolder(modal) => render_remove_folder_modal(f, app, &modal, area),
        Overlay::PathInput(modal) => render_path_input_modal(f, &modal, area),
        Overlay::SongInfo(modal) => render_song_info_modal(f, &modal, area),
        Overlay::ConfirmClear => render_confirm_clear_modal(f, app.tracks.len(), area),
        Overlay::Help { scroll } => render_help_modal(f, scroll, area),
    }
}

fn render_header(f: &mut Frame, app: &App, area: Rect) {
    let inner_w = area.width.saturating_sub(2) as usize;
    let folder_count = crate::playlist::folder_groups(&app.tracks).len();

    let left_label = " Linamp ";
    let stats = format!(
        "│ {} track{} · {} folder{}",
        app.tracks.len(),
        if app.tracks.len() == 1 { "" } else { "s" },
        folder_count,
        if folder_count == 1 { "" } else { "s" }
    );

    let (status_txt, status_style) = match app.audio.state {
        PlaybackState::Playing => ("● Playing", theme::running()),
        PlaybackState::Paused => ("❚❚ Paused", theme::warn()),
        PlaybackState::Stopped => ("■ Stopped", theme::muted()),
    };

    let vol_pct = (app.audio.volume * 100.0).round() as u32;
    let (vol_txt, vol_style) = if app.audio.muted {
        ("✕ Muted ".to_string(), theme::danger())
    } else {
        (format!("♪ {vol_pct}% "), theme::cyan())
    };

    let mut mode_spans: Vec<Span> = Vec::new();
    let mut mode_len = 0usize;
    if app.shuffle {
        let s = "⇄ Shuf │ ";
        mode_len += s.chars().count();
        mode_spans.push(Span::styled("⇄ Shuf", theme::accent()));
        mode_spans.push(Span::styled(" │ ", theme::muted()));
    }
    if app.repeat != RepeatMode::Off {
        let r = format!("↻ {}", app.repeat.label());
        mode_len += r.chars().count() + 3;
        mode_spans.push(Span::styled(r, theme::accent()));
        mode_spans.push(Span::styled(" │ ", theme::muted()));
    }

    let left_len = left_label.chars().count() + stats.chars().count();
    let right_len = mode_len + status_txt.chars().count() + 3 + vol_txt.chars().count();
    let pad = inner_w.saturating_sub(left_len + right_len);

    let mut spans = vec![
        Span::styled(left_label, theme::title()),
        Span::styled(stats, theme::muted()),
        Span::raw(" ".repeat(pad)),
    ];
    spans.extend(mode_spans);
    spans.push(Span::styled(status_txt, status_style));
    spans.push(Span::styled(" │ ", theme::muted()));
    spans.push(Span::styled(vol_txt, vol_style));

    let line = Line::from(spans);

    let block = theme::rounded_block();
    f.render_widget(Paragraph::new(line).block(block), area);
}

fn render_player_deck(f: &mut Frame, app: &mut App, area: Rect) {
    let block = if app.audio.state == PlaybackState::Playing {
        theme::rounded_block_active().title(Span::styled(" Now Playing ", theme::accent()))
    } else {
        theme::rounded_block().title(Span::styled(" Now Playing ", theme::muted()))
    };
    let inner = block.inner(area);
    f.render_widget(block, area);

    if inner.height < 4 || inner.width < 10 {
        return;
    }

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // Track title + metadata
            Constraint::Fill(1),   // Song Graph (Spectrum / Waveform / Mirrored)
            Constraint::Length(1), // Breathing space between visualizer and progress bar
            Constraint::Length(1), // Interactive Seekbar
        ])
        .split(inner);

    // 1. Track Info Line
    render_now_playing_info(f, app, rows[0]);

    // 2. Song Graph (or Program Info when no track is loaded)
    app.graph_area = rows[1];
    if app.current_track().is_some() {
        render_song_graph(f, app, rows[1]);
    } else {
        render_idle_info(f, rows[1]);
    }

    // 3. Seekbar (rows[2] is intentional breathing space)
    render_seekbar(f, app, rows[3]);
}

fn render_now_playing_info(f: &mut Frame, app: &App, area: Rect) {
    let w = area.width as usize;
    let line = if let Some(track) = app.current_track() {
        let icon = match app.audio.state {
            PlaybackState::Playing => Span::styled(" ▶ ", theme::running()),
            PlaybackState::Paused => Span::styled(" ❚❚ ", theme::warn()),
            PlaybackState::Stopped => Span::styled(" ■ ", theme::muted()),
        };
        let fmt_badge = format!(
            " {} · {:.1}kHz · {} ",
            track.extension_upper(),
            app.audio.sample_rate as f32 / 1000.0,
            if app.audio.channels <= 1 {
                "Mono"
            } else {
                "Stereo"
            }
        );
        let right_len = fmt_badge.chars().count();
        let max_title = w.saturating_sub(right_len + 6).max(12);
        let title_str = truncate_str(&track.title, max_title);
        let left_len = 4 + title_str.chars().count();
        let pad = w.saturating_sub(left_len + right_len);

        Line::from(vec![
            icon,
            Span::styled(title_str, theme::heading()),
            Span::raw(" ".repeat(pad)),
            Span::styled(fmt_badge, theme::cyan()),
        ])
    } else {
        Line::from(vec![
            Span::styled(" ♪ ", theme::accent()),
            Span::styled("No track playing...", theme::muted()),
        ])
    };
    f.render_widget(Paragraph::new(line), area);
}

fn render_idle_info(f: &mut Frame, area: Rect) {
    if area.height == 0 || area.width < 10 {
        return;
    }
    let version = env!("CARGO_PKG_VERSION");
    let content = vec![
        Line::from(vec![
            Span::styled("Linamp", theme::title()),
            Span::styled(format!("  v{version}"), theme::cyan()),
            Span::styled("  —  Pure Rust Terminal Audio Player", theme::muted()),
        ]),
        Line::from(vec![
            Span::styled("Author: ", theme::muted()),
            Span::styled("stone", theme::heading()),
            Span::styled("  ·  ", theme::muted()),
            Span::styled("stonemanhero@gmail.com", theme::cyan()),
        ]),
        Line::from(vec![
            Span::styled("Press ", theme::muted()),
            Span::styled("[h]", theme::key_badge()),
            Span::styled(" for shortcuts", theme::muted()),
        ]),
    ];

    let top_pad = area.height.saturating_sub(content.len() as u16) / 2;
    let mut lines = Vec::with_capacity(top_pad as usize + content.len());
    for _ in 0..top_pad {
        lines.push(Line::from(""));
    }
    lines.extend(content);

    f.render_widget(
        Paragraph::new(lines).alignment(ratatui::layout::Alignment::Center),
        area,
    );
}

fn render_song_graph(f: &mut Frame, app: &App, area: Rect) {
    if area.height == 0 || area.width < 4 {
        return;
    }

    match app.graph_mode {
        GraphMode::Spectrum => render_spectrum_bars(f, app, area, false),
        GraphMode::Mirrored => render_spectrum_bars(f, app, area, true),
        GraphMode::Waveform => render_waveform_canvas(f, app, area),
    }
}

fn render_spectrum_bars(f: &mut Frame, app: &App, area: Rect, mirrored: bool) {
    const BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let buf = f.buffer_mut();
    let w = area.width as usize;
    let h = area.height as usize;

    // Slight horizontal inset for aesthetics
    let left_pad = if w > 8 { 1 } else { 0 };
    let usable_w = w.saturating_sub(left_pad * 2);
    if usable_w == 0 {
        return;
    }

    // Group columns into bars (1 char bar + 1 space if wide enough, else 1 char bars)
    let stride = if usable_w >= NUM_BANDS * 2 { 2 } else { 1 };
    let bar_count = (usable_w / stride).max(1);

    for b in 0..bar_count {
        let band_f = (b as f32 / bar_count as f32) * (NUM_BANDS - 1) as f32;
        let idx0 = band_f.floor() as usize;
        let idx1 = (idx0 + 1).min(NUM_BANDS - 1);
        let frac = band_f - idx0 as f32;

        let val = app.audio.visualizer.bands[idx0] * (1.0 - frac)
            + app.audio.visualizer.bands[idx1] * frac;
        let peak = app.audio.visualizer.peaks[idx0] * (1.0 - frac)
            + app.audio.visualizer.peaks[idx1] * frac;

        let x = area.x + (left_pad + b * stride) as u16;
        if x >= area.x + area.width {
            break;
        }

        if !mirrored {
            let total_steps = (val * (h * 8) as f32).round() as usize;
            let full_rows = total_steps / 8;
            let rem = total_steps % 8;

            for row_from_bottom in 0..h {
                let y = area.y + (h - 1 - row_from_bottom) as u16;
                let norm_y = (row_from_bottom as f32 + 0.5) / h as f32;
                let color = spectrum_color(norm_y);

                let cell = &mut buf[(x, y)];
                if row_from_bottom < full_rows {
                    cell.set_char('█');
                    cell.set_style(Style::default().fg(color));
                } else if row_from_bottom == full_rows && rem > 0 {
                    cell.set_char(BLOCKS[rem - 1]);
                    cell.set_style(Style::default().fg(color));
                } else if row_from_bottom == 0 {
                    // Subtle baseline dot
                    cell.set_char('▁');
                    cell.set_style(Style::default().fg(theme::BORDER));
                }
            }

            // Floating peak-hold marker
            if peak > 0.04 {
                let peak_row = ((peak * (h as f32 - 0.01)).floor() as usize).min(h - 1);
                let y = area.y + (h - 1 - peak_row) as u16;
                if peak_row >= full_rows {
                    let cell = &mut buf[(x, y)];
                    if cell.symbol() == " " || cell.symbol() == "▁" {
                        cell.set_char('▔');
                        cell.set_style(Style::default().fg(theme::WARNING));
                    }
                }
            }
        } else {
            // Mirrored symmetric wave expanding from vertical center
            let mid = h as f32 / 2.0;
            let half_h = (val * mid).max(0.15);
            for row in 0..h {
                let y = area.y + row as u16;
                let dist = ((row as f32 + 0.5) - mid).abs();
                let cell = &mut buf[(x, y)];
                if dist <= half_h {
                    let norm = (dist / mid.max(1.0)).clamp(0.0, 1.0);
                    let color = if norm > 0.72 {
                        theme::DANGER
                    } else if norm > 0.42 {
                        theme::ACCENT
                    } else {
                        theme::ACCENT_ALT
                    };
                    cell.set_char('█');
                    cell.set_style(Style::default().fg(color));
                } else if (dist - half_h) < 0.5 {
                    cell.set_char('▪');
                    cell.set_style(Style::default().fg(theme::BORDER));
                }
            }
        }
    }
}

fn spectrum_color(norm_height: f32) -> Color {
    if norm_height > 0.80 {
        theme::DANGER
    } else if norm_height > 0.55 {
        theme::ACCENT
    } else if norm_height > 0.30 {
        theme::ACCENT_ALT
    } else {
        theme::SUCCESS
    }
}

fn render_waveform_canvas(f: &mut Frame, app: &App, area: Rect) {
    let samples = app.audio.visualizer.waveform;
    let is_playing = app.audio.state == PlaybackState::Playing;
    let canvas = Canvas::default()
        .marker(Marker::Braille)
        .x_bounds([0.0, (WAVEFORM_SAMPLES - 1) as f64])
        .y_bounds([-1.05, 1.05])
        .paint(move |ctx| {
            // Subtle center axis
            ctx.draw(&CanvasLine {
                x1: 0.0,
                y1: 0.0,
                x2: (WAVEFORM_SAMPLES - 1) as f64,
                y2: 0.0,
                color: theme::BORDER,
            });

            let wave_color = if is_playing {
                theme::ACCENT_ALT
            } else {
                theme::MUTED
            };

            for i in 0..(WAVEFORM_SAMPLES - 1) {
                let y1 = (samples[i] as f64 * 1.35).clamp(-1.0, 1.0);
                let y2 = (samples[i + 1] as f64 * 1.35).clamp(-1.0, 1.0);
                let seg_color = if y1.abs() > 0.75 || y2.abs() > 0.75 {
                    theme::ACCENT
                } else {
                    wave_color
                };
                ctx.draw(&CanvasLine {
                    x1: i as f64,
                    y1,
                    x2: (i + 1) as f64,
                    y2,
                    color: seg_color,
                });
            }
        });
    f.render_widget(canvas, area);
}

fn render_seekbar(f: &mut Frame, app: &mut App, area: Rect) {
    let pos = app.audio.position();
    let dur = app
        .audio
        .duration
        .or_else(|| app.current_track().and_then(|t| t.duration()));

    let pos_str = format!(" {} ", format_duration(pos));
    let dur_str = match dur {
        Some(d) => format!(" {} ", format_duration(d)),
        None => " --:-- ".to_string(),
    };

    let left_w = pos_str.chars().count() as u16;
    let right_w = dur_str.chars().count() as u16;
    let bar_w = area.width.saturating_sub(left_w + right_w);

    app.seekbar_area = Rect {
        x: area.x + left_w,
        y: area.y,
        width: bar_w,
        height: 1,
    };

    let frac = match dur {
        Some(d) if d.as_secs_f64() > 0.0 => (pos.as_secs_f64() / d.as_secs_f64()).clamp(0.0, 1.0),
        _ => 0.0,
    };

    let bar_len = bar_w as usize;
    let knob_pos = if bar_len == 0 {
        0
    } else {
        ((frac * (bar_len.saturating_sub(1)) as f64).round() as usize)
            .min(bar_len.saturating_sub(1))
    };

    let denom = bar_len.saturating_sub(1).max(1) as f32;
    let mut spans: Vec<Span> = Vec::with_capacity(bar_len + 2);
    spans.push(Span::styled(pos_str, theme::cyan()));

    for i in 0..bar_len {
        let t = i as f32 / denom;
        if i < knob_pos {
            spans.push(Span::styled("▬", Style::default().fg(seekbar_gradient(t))));
        } else if i == knob_pos {
            spans.push(Span::styled(
                "●",
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ));
        } else {
            spans.push(Span::styled("━", Style::default().fg(theme::BORDER)));
        }
    }

    spans.push(Span::styled(dur_str, theme::muted()));
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// Smooth multi-stop RGB gradient across the progress bar:
/// Green (#56d364) -> Cyan (#6ed6f5) -> Purple (#c68aff) -> Coral Pink (#f86699)
fn seekbar_gradient(t: f32) -> Color {
    const STOPS: [(f32, f32, f32); 4] = [
        (86.0, 211.0, 100.0),  // Start: Green
        (110.0, 214.0, 245.0), // 33%: Cyan
        (198.0, 138.0, 255.0), // 66%: Purple
        (248.0, 102.0, 153.0), // End: Coral Pink
    ];
    let t = t.clamp(0.0, 1.0);
    let scaled = t * (STOPS.len() - 1) as f32;
    let idx = (scaled.floor() as usize).min(STOPS.len() - 2);
    let local = scaled - idx as f32;
    let (r0, g0, b0) = STOPS[idx];
    let (r1, g1, b1) = STOPS[idx + 1];
    Color::Rgb(
        (r0 + (r1 - r0) * local).round() as u8,
        (g0 + (g1 - g0) * local).round() as u8,
        (b0 + (b1 - b0) * local).round() as u8,
    )
}

fn render_playlist(f: &mut Frame, app: &mut App, area: Rect) {
    let filtered = app.filtered_indices();
    let title = if app.search_query.trim().is_empty() {
        format!(" Playlist ({}) ", app.tracks.len())
    } else {
        format!(" Playlist ({} / {} matching) ", filtered.len(), app.tracks.len())
    };

    let block = if app.search_active {
        theme::rounded_block_active().title(Span::styled(title, theme::accent()))
    } else {
        theme::rounded_block().title(Span::styled(title, theme::heading()))
    };
    let inner = block.inner(area);
    f.render_widget(block, area);

    if inner.height < 4 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Full-width Search input inside Playlist
            Constraint::Fill(1),   // Playlist table
        ])
        .split(inner);

    // Search input filling the row inside Playlist
    let search_rect = chunks[0];
    app.search_area = search_rect;
    let search_block = if app.search_active {
        theme::rounded_block_active()
    } else {
        theme::rounded_block()
    };
    let search_line = if app.search_active {
        Line::from(vec![
            Span::styled(" / ", theme::accent()),
            Span::styled(
                format!("{}▌", app.search_query),
                Style::default().add_modifier(Modifier::BOLD),
            ),
        ])
    } else if !app.search_query.is_empty() {
        Line::from(vec![
            Span::styled(" / ", theme::warn()),
            Span::styled(app.search_query.clone(), theme::warn()),
            Span::styled("  (Esc to clear)", theme::muted()),
        ])
    } else {
        Line::from(Span::styled(" / Search...", theme::muted()))
    };
    f.render_widget(Paragraph::new(search_line).block(search_block), search_rect);

    let table_area = chunks[1];
    if app.tracks.is_empty() {
        let empty = Paragraph::new(vec![
            Line::from(""),
            Line::from(Span::styled(
                "Playlist is empty",
                theme::heading(),
            )),
            Line::from(vec![
                Span::styled("Press ", theme::muted()),
                Span::styled("[a]", theme::key_badge()),
                Span::styled(" to browse and add files or folders, or ", theme::muted()),
                Span::styled("[P]", theme::key_badge()),
                Span::styled(" to enter a path directly.", theme::muted()),
            ]),
        ])
        .alignment(ratatui::layout::Alignment::Center);
        f.render_widget(empty, table_area);
        return;
    }

    if filtered.is_empty() {
        let no_match = Paragraph::new(vec![
            Line::from(""),
            Line::from(Span::styled(
                format!("No tracks match \"{}\"", app.search_query),
                theme::warn(),
            )),
            Line::from(Span::styled("Press Esc to clear filter", theme::muted())),
        ])
        .alignment(ratatui::layout::Alignment::Center);
        f.render_widget(no_match, table_area);
        return;
    }

    // Reserve 1 row for table header
    let rows_area = Rect {
        x: table_area.x,
        y: table_area.y + 1,
        width: table_area.width,
        height: table_area.height.saturating_sub(1),
    };
    app.playlist_rows_area = rows_area;

    let visible_rows = rows_area.height as usize;
    if visible_rows > 0 {
        if app.selected_filtered < app.table_scroll {
            app.table_scroll = app.selected_filtered;
        } else if app.selected_filtered >= app.table_scroll + visible_rows {
            app.table_scroll = app.selected_filtered + 1 - visible_rows;
        }
    }

    let header = Row::new(vec![
        Cell::from(" #"),
        Cell::from("Track"),
        Cell::from("Fmt"),
        Cell::from("Time"),
    ])
    .style(theme::muted().add_modifier(Modifier::BOLD));

    let rows: Vec<Row> = filtered
        .iter()
        .enumerate()
        .map(|(vis_idx, &track_idx)| {
            let track = &app.tracks[track_idx];
            let is_playing_track = app.current_index == Some(track_idx);
            let num_cell = if is_playing_track {
                let sym = match app.audio.state {
                    PlaybackState::Playing => " ▶",
                    PlaybackState::Paused => " ❚❚",
                    PlaybackState::Stopped => " ■",
                };
                Cell::from(sym).style(theme::running())
            } else {
                Cell::from(format!("{:>3}", vis_idx + 1)).style(theme::muted())
            };

            let title_style = if is_playing_track {
                theme::running()
            } else {
                Style::default()
            };

            let dur_str = track
                .duration()
                .map(format_duration)
                .unwrap_or_else(|| "--:--".to_string());

            Row::new(vec![
                num_cell,
                Cell::from(track.title.clone()).style(title_style),
                Cell::from(track.extension_upper()).style(theme::muted()),
                Cell::from(dur_str).style(theme::muted()),
            ])
        })
        .collect();

    let table = Table::new(
        rows,
        [
            Constraint::Length(4),
            Constraint::Fill(1),
            Constraint::Length(5),
            Constraint::Length(7),
        ],
    )
    .header(header)
    .row_highlight_style(theme::selected_row());

    let mut state = TableState::default()
        .with_selected(Some(app.selected_filtered))
        .with_offset(app.table_scroll);
    f.render_stateful_widget(table, table_area, &mut state);
    app.table_scroll = state.offset();
}

/// Dim and soften the underlying screen behind an open modal so the popup stands out cleanly.
fn dim_background(f: &mut Frame, area: Rect) {
    let buf = f.buffer_mut();
    let scrim_style = Style::default()
        .fg(Color::Rgb(62, 56, 84))
        .bg(Color::Reset)
        .add_modifier(Modifier::DIM);
    for y in area.y..area.y + area.height {
        for x in area.x..area.x + area.width {
            let cell = &mut buf[(x, y)];
            cell.set_style(scrim_style);
        }
    }
}

fn render_toast(f: &mut Frame, app: &App, area: Rect) {
    if let Some(toast) = app.active_toast() {
        let line = Line::from(vec![
            Span::styled(" ✦ ", theme::accent()),
            Span::styled(toast, theme::cyan().add_modifier(Modifier::BOLD)),
        ]);
        f.render_widget(Paragraph::new(line), area);
    }
}

fn render_song_info_modal(f: &mut Frame, modal: &SongInfoModal, area: Rect) {
    let popup = centered_rect(72, 54, area);
    f.render_widget(Clear, popup);

    let block = theme::rounded_block_active()
        .title(Span::styled(" Song Info ", theme::accent()));
    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let size_str = match modal.file_size_bytes {
        Some(bytes) => format!("{} ({} bytes)", format_bytes(bytes), bytes),
        None => "Unknown".to_string(),
    };
    let dur_str = match modal.duration_secs {
        Some(s) => format_duration(std::time::Duration::from_secs(s)),
        None => "Unknown".to_string(),
    };
    let bitrate_str = match (modal.file_size_bytes, modal.duration_secs) {
        (Some(bytes), Some(secs)) if secs > 0 => {
            let kbps = (bytes as f64 * 8.0 / 1000.0 / secs as f64).round() as u64;
            format!("~{kbps} kbps")
        }
        _ => "Unknown".to_string(),
    };
    let sr_str = match modal.sample_rate {
        Some(sr) => format!("{:.1} kHz ({sr} Hz)", sr as f64 / 1000.0),
        None => "Unknown".to_string(),
    };
    let ch_str = match modal.channels {
        Some(1) => "Mono (1 ch)".to_string(),
        Some(2) => "Stereo (2 ch)".to_string(),
        Some(n) => format!("{n} channels"),
        None => "Unknown".to_string(),
    };

    let lines = vec![
        info_row("Title", &modal.title, theme::heading()),
        info_row("File", &modal.filename, Style::default()),
        info_row("Folder", &modal.folder, theme::cyan()),
        info_row("Path", &modal.full_path, theme::muted()),
        Line::from(""),
        info_row("Format", &modal.format, theme::accent()),
        info_row("File Size", &size_str, Style::default()),
        info_row("Duration", &dur_str, theme::cyan()),
        info_row("Avg Bitrate", &bitrate_str, Style::default()),
        info_row("Sample Rate", &sr_str, Style::default()),
        info_row("Channels", &ch_str, Style::default()),
        info_row(
            "Status",
            if modal.is_playing { "Playing" } else { "In Playlist" },
            if modal.is_playing { theme::running() } else { theme::muted() },
        ),
        Line::from(""),
        Line::from(vec![
            Span::styled("  [i / Esc]", theme::key_badge()),
            Span::styled(" Close", theme::muted()),
        ]),
    ];

    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn info_row<'a>(label: &'a str, value: &'a str, val_style: Style) -> Line<'a> {
    Line::from(vec![
        Span::styled(format!("  {label:<14}"), theme::muted()),
        Span::styled(value, val_style),
    ])
}

fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.2} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn render_browser_modal(f: &mut Frame, app: &mut App, modal: &BrowserModal, area: Rect) {
    let popup = centered_rect(82, 80, area);
    f.render_widget(Clear, popup);

    let title = format!(" Add Files / Folders — {} ", shorten_home(&modal.current_dir));
    let block = theme::rounded_block_active().title(Span::styled(title, theme::accent()));
    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let has_feedback = modal.feedback.is_some();
    let mut constraints = vec![Constraint::Fill(1)];
    if has_feedback {
        constraints.push(Constraint::Length(1));
    }
    constraints.push(Constraint::Length(2));

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(inner);

    app.modal_list_area = chunks[0];

    let existing_files: std::collections::HashSet<&std::path::Path> =
        app.tracks.iter().map(|t| t.path.as_path()).collect();

    let items: Vec<ListItem> = modal
        .entries
        .iter()
        .map(|entry| {
            if entry.is_parent {
                ListItem::new(Line::from(vec![
                    Span::styled("  ↰ ", theme::muted()),
                    Span::styled(".. (parent directory)", theme::muted()),
                ]))
            } else if entry.is_dir {
                let canon = std::fs::canonicalize(&entry.path).unwrap_or_else(|_| entry.path.clone());
                let in_pl_count = app
                    .tracks
                    .iter()
                    .filter(|t| t.folder == canon || t.folder.starts_with(&canon))
                    .count();
                let just_added = modal.added_paths.contains(&canon);
                if in_pl_count > 0 || just_added {
                    ListItem::new(Line::from(vec![
                        Span::styled("  ✓ ", theme::running()),
                        Span::styled(
                            format!("{}/", entry.name),
                            theme::cyan().add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            format!(
                                "  [✓ {} track{} in playlist]",
                                in_pl_count,
                                if in_pl_count == 1 { "" } else { "s" }
                            ),
                            theme::running(),
                        ),
                    ]))
                } else {
                    ListItem::new(Line::from(vec![
                        Span::styled("  ▸ ", theme::cyan()),
                        Span::styled(
                            format!("{}/", entry.name),
                            theme::cyan().add_modifier(Modifier::BOLD),
                        ),
                    ]))
                }
            } else {
                let canon = std::fs::canonicalize(&entry.path).unwrap_or_else(|_| entry.path.clone());
                let is_added =
                    existing_files.contains(canon.as_path()) || modal.added_paths.contains(&canon);
                if is_added {
                    ListItem::new(Line::from(vec![
                        Span::styled("  ✓ ", theme::running()),
                        Span::styled(entry.name.clone(), theme::running()),
                        Span::styled("  [Added]", theme::running()),
                    ]))
                } else {
                    ListItem::new(Line::from(vec![
                        Span::styled("  ♪ ", theme::muted()),
                        Span::raw(entry.name.clone()),
                    ]))
                }
            }
        })
        .collect();

    let mut state = ListState::default().with_selected(Some(modal.selected));
    let list = List::new(items).highlight_style(theme::selected_row());
    f.render_stateful_widget(list, chunks[0], &mut state);

    let help_chunk = if let Some((ref msg, ok)) = modal.feedback {
        let fb_style = if ok { theme::running() } else { theme::warn() };
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(format!(" {msg}"), fb_style))),
            chunks[1],
        );
        chunks[2]
    } else {
        chunks[1]
    };

    let help = Paragraph::new(vec![
        Line::from(vec![
            Span::styled(" [Space/a]", theme::key_badge()),
            Span::styled(" Add Selected File or Folder   ", theme::muted()),
            Span::styled("[A]", theme::key_badge()),
            Span::styled(" Add Current Folder   ", theme::muted()),
            Span::styled("[Enter]", theme::key_badge()),
            Span::styled(" Open Dir / Add File", theme::muted()),
        ]),
        Line::from(vec![
            Span::styled(" [Bksp/←]", theme::key_badge()),
            Span::styled(" Up   ", theme::muted()),
            Span::styled("[~]", theme::key_badge()),
            Span::styled(" Home   ", theme::muted()),
            Span::styled("[.]", theme::key_badge()),
            Span::styled(" Hidden   ", theme::muted()),
            Span::styled("[p]", theme::key_badge()),
            Span::styled(" Type Path   ", theme::muted()),
            Span::styled("[Esc]", theme::key_badge()),
            Span::styled(" Close", theme::muted()),
        ]),
    ]);
    f.render_widget(help, help_chunk);
}

fn render_remove_folder_modal(
    f: &mut Frame,
    app: &mut App,
    modal: &RemoveFolderModal,
    area: Rect,
) {
    let popup = centered_rect(70, 60, area);
    f.render_widget(Clear, popup);

    let block = theme::rounded_block_active()
        .title(Span::styled(" Remove Folder from Playlist ", theme::danger()));
    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Fill(1), Constraint::Length(1)])
        .split(inner);

    app.modal_list_area = chunks[0];

    let items: Vec<ListItem> = modal
        .groups
        .iter()
        .map(|g| {
            ListItem::new(Line::from(vec![
                Span::styled("  ▸ ", theme::danger()),
                Span::styled(shorten_home(&g.folder), theme::cyan()),
                Span::styled(
                    format!(
                        "  ({} track{})",
                        g.count,
                        if g.count == 1 { "" } else { "s" }
                    ),
                    theme::muted(),
                ),
            ]))
        })
        .collect();

    let mut state = ListState::default().with_selected(Some(modal.selected));
    let list = List::new(items).highlight_style(theme::selected_row());
    f.render_stateful_widget(list, chunks[0], &mut state);

    let hint = Paragraph::new(Line::from(vec![
        Span::styled(" [Enter/d]", theme::key_badge()),
        Span::styled(" Remove all tracks in selected folder   ", theme::muted()),
        Span::styled("[Esc]", theme::key_badge()),
        Span::styled(" Close", theme::muted()),
    ]));
    f.render_widget(hint, chunks[1]);
}

fn render_path_input_modal(f: &mut Frame, modal: &PathInputModal, area: Rect) {
    let popup = centered_rect(70, 24, area);
    f.render_widget(Clear, popup);

    let block = theme::rounded_block_active()
        .title(Span::styled(" Add File or Folder Path ", theme::accent()));
    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let chars: Vec<char> = modal.input.chars().collect();
    let before: String = chars[..modal.cursor.min(chars.len())].iter().collect();
    let after: String = chars[modal.cursor.min(chars.len())..].iter().collect();

    let text = vec![
        Line::from(Span::styled(
            "Enter a file or folder path (supports ~, scans folders recursively):",
            theme::muted(),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled(" > ", theme::accent()),
            Span::raw(before),
            Span::styled("▌", theme::accent()),
            Span::raw(after),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::styled(" [Enter]", theme::key_badge()),
            Span::styled(" Add   ", theme::muted()),
            Span::styled("[Esc]", theme::key_badge()),
            Span::styled(" Cancel", theme::muted()),
        ]),
    ];
    f.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }), inner);
}

fn render_confirm_clear_modal(f: &mut Frame, count: usize, area: Rect) {
    let popup = centered_rect(52, 24, area);
    f.render_widget(Clear, popup);

    let block =
        theme::rounded_block_active().title(Span::styled(" Clear Playlist? ", theme::danger()));
    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let text = vec![
        Line::from(""),
        Line::from(Span::styled(
            format!("Remove all {count} track(s) from the playlist?"),
            theme::heading(),
        )),
        Line::from(Span::styled(
            "(Audio files on disk will not be deleted.)",
            theme::muted(),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled(" [y/Enter]", theme::danger()),
            Span::styled(" Clear Playlist   ", theme::muted()),
            Span::styled("[n/Esc]", theme::key_badge()),
            Span::styled(" Cancel", theme::muted()),
        ]),
    ];
    f.render_widget(
        Paragraph::new(text).alignment(ratatui::layout::Alignment::Center),
        inner,
    );
}

fn render_help_modal(f: &mut Frame, scroll: u16, area: Rect) {
    let popup = centered_rect(86, 88, area);
    f.render_widget(Clear, popup);

    let block = theme::rounded_block_active()
        .title(Span::styled(" Linamp — Keyboard & Mouse Shortcuts ", theme::accent()));
    let inner = block.inner(popup);
    f.render_widget(block, popup);

    let section_style = theme::warn();
    let lines = vec![
        Line::from(""),
        Line::from(Span::styled("  Playback Controls", section_style)),
        help_row("Space", "Play / Pause / Resume"),
        help_row("Enter / Double-click", "Play selected track"),
        help_row("s", "Stop playback"),
        help_row("n / >  and  p / <", "Next / Previous track"),
        help_row("← / →  (Shift+←/→)", "Seek -5s / +5s (-15s / +15s)"),
        help_row("Click / Drag Seekbar", "Jump directly to position in song"),
        help_row("+ / -  or  [ / ]", "Volume up / down (5% steps)"),
        help_row("m", "Toggle Mute"),
        help_row("z", "Toggle Shuffle"),
        help_row("r", "Cycle Repeat (Off → All → One)"),
        Line::from(""),
        Line::from(Span::styled("  Song Graph (Real-Time Audio Visualizer)", section_style)),
        help_row("g / v / Click Graph", "Cycle graph: Spectrum → Waveform → Mirrored"),
        Line::from(""),
        Line::from(Span::styled("  Playlist & Library Management", section_style)),
        help_row("↑ / ↓  or  j / k", "Move selection up / down (also Mouse Wheel)"),
        help_row("PgUp / PgDn / Home / G", "Jump 10 rows or jump to top / bottom"),
        help_row("J / K  or  Shift+↑/↓", "Move selected track up / down in playlist"),
        help_row("/  or  Click Search", "Filter / search playlist (Enter confirms, Esc clears)"),
        help_row("a", "Open File & Folder Browser to add files or folders"),
        help_row("P", "Add a file or folder by typing/pasting its path"),
        help_row("d / Delete", "Remove selected track from playlist"),
        help_row("D", "Open Remove Folder modal to remove all tracks in a folder"),
        help_row("C", "Clear entire playlist (with confirmation)"),
        Line::from(""),
        Line::from(Span::styled("  General", section_style)),
        help_row("i", "Show detailed song info (file size, folder, path, bitrate, sample rate)"),
        help_row("h / ?", "Open / close this help screen (all actions)"),
        help_row("q / Ctrl+C", "Save playlist & quit Linamp"),
    ];

    f.render_widget(Paragraph::new(lines).scroll((scroll, 0)), inner);
}

fn help_row<'a>(key: &'a str, desc: &'a str) -> Line<'a> {
    Line::from(vec![
        Span::styled(format!("    {key:<26}"), theme::key_badge()),
        Span::raw(desc),
    ])
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let vert = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vert[1])[1]
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else if max_chars <= 1 {
        "…".to_string()
    } else {
        let mut out: String = s.chars().take(max_chars - 1).collect();
        out.push('…');
        out
    }
}
