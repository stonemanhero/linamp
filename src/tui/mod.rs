pub mod app;
pub mod theme;
pub mod views;

use app::{App, LoopAction};
use crossterm::event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, size as terminal_size, EnterAlternateScreen,
    LeaveAlternateScreen, SetTitle,
};
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use std::io::{self, Write};
use std::time::{Duration, Instant};

const MIN_TARGET_COLS: u16 = 132;
const MIN_TARGET_ROWS: u16 = 40;

fn should_auto_resize() -> bool {
    if std::env::var_os("TMUX").is_some()
        || std::env::var_os("STY").is_some()
        || std::env::var_os("ZELLIJ").is_some()
    {
        return false;
    }
    if let Ok(v) = std::env::var("LINAMP_NO_RESIZE") {
        let lower = v.trim().to_ascii_lowercase();
        if lower == "1" || lower == "true" || lower == "yes" {
            return false;
        }
    }
    if let Ok(term) = std::env::var("TERM") {
        if term == "dumb" || term == "linux" {
            return false;
        }
    }
    true
}

fn request_window_size(cols: u16, rows: u16) {
    let mut stdout = io::stdout();
    // xterm / VTE CSI 8 ; rows ; cols t (ignored harmlessly by terminals that disallow resize)
    let _ = write!(stdout, "\x1b[8;{rows};{cols}t");
    let _ = stdout.flush();
}

fn restore_window_size_if_unchanged(resized: Option<((u16, u16), (u16, u16))>) {
    if let Some(((orig_cols, orig_rows), (target_cols, target_rows))) = resized {
        if let Ok((cur_cols, cur_rows)) = terminal_size() {
            if cur_cols == target_cols && cur_rows == target_rows {
                request_window_size(orig_cols, orig_rows);
            }
        }
    }
}

fn restore_terminal() {
    let _ = disable_raw_mode();
    let _ = execute!(io::stdout(), LeaveAlternateScreen, DisableMouseCapture);
}

pub fn run_tui(cli_paths: &[String]) -> io::Result<()> {
    let resized = if should_auto_resize() {
        if let Ok((orig_cols, orig_rows)) = terminal_size() {
            if orig_cols > 0 && orig_rows > 0 {
                let target_cols = orig_cols.max(MIN_TARGET_COLS);
                let target_rows = orig_rows.max(MIN_TARGET_ROWS);
                if target_cols > orig_cols || target_rows > orig_rows {
                    Some(((orig_cols, orig_rows), (target_cols, target_rows)))
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    // Always restore terminal state even if a panic occurs
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal();
        restore_window_size_if_unchanged(resized);
        prev_hook(info);
    }));

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(
        stdout,
        EnterAlternateScreen,
        EnableMouseCapture,
        SetTitle("Linamp")
    )?;
    if let Some((_, (target_cols, target_rows))) = resized {
        request_window_size(target_cols, target_rows);
    }

    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;
    terminal.clear()?;

    let mut app = App::new(cli_paths);
    let res = run_event_loop(&mut terminal, &mut app);

    restore_terminal();
    restore_window_size_if_unchanged(resized);
    terminal.show_cursor()?;
    res
}

fn run_event_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
) -> io::Result<()> {
    let tick_rate = Duration::from_millis(33); // ~30 FPS for crisp song graph
    let mut last_tick = Instant::now();

    loop {
        terminal.draw(|f| views::render(f, app))?;

        let timeout = tick_rate.saturating_sub(last_tick.elapsed());
        if event::poll(timeout)? {
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    if app.handle_key(key) == LoopAction::Quit {
                        break;
                    }
                }
                Event::Mouse(mouse) => {
                    app.handle_mouse(mouse);
                }
                _ => {}
            }
        }

        if last_tick.elapsed() >= tick_rate {
            app.on_tick();
            last_tick = Instant::now();
        }
    }
    Ok(())
}
