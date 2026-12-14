use crate::audio::{probe_audio_info, AudioEngine, GraphMode, PlaybackState};
use crate::playlist::{
    add_path_to_tracks, expand_tilde, folder_groups, is_audio_file, load_state,
    remove_folder_from_tracks, sanitize_display, save_state, shorten_home, FolderGroup,
    PersistedState, RepeatMode, Track,
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use rand::Rng;
use ratatui::layout::Rect;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopAction {
    None,
    Quit,
}

#[derive(Debug, Clone)]
pub struct BrowserEntry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub is_parent: bool,
}

#[derive(Debug, Clone)]
pub struct BrowserModal {
    pub current_dir: PathBuf,
    pub entries: Vec<BrowserEntry>,
    pub selected: usize,
    pub scroll: usize,
    pub show_hidden: bool,
    pub added_paths: HashSet<PathBuf>,
    pub feedback: Option<(String, bool)>, // (message, is_success)
}

impl BrowserModal {
    pub fn open(start_dir: PathBuf) -> Self {
        let dir = if start_dir.is_dir() {
            start_dir
        } else {
            dirs::audio_dir()
                .or_else(dirs::home_dir)
                .unwrap_or_else(|| PathBuf::from("/"))
        };
        let mut modal = Self {
            current_dir: dir,
            entries: Vec::new(),
            selected: 0,
            scroll: 0,
            show_hidden: false,
            added_paths: HashSet::new(),
            feedback: None,
        };
        modal.reload();
        modal
    }

    pub fn reload(&mut self) {
        self.entries.clear();
        if let Some(parent) = self.current_dir.parent() {
            self.entries.push(BrowserEntry {
                path: parent.to_path_buf(),
                name: "..".to_string(),
                is_dir: true,
                is_parent: true,
            });
        }

        let mut dirs_list = Vec::new();
        let mut files_list = Vec::new();
        if let Ok(rd) = fs::read_dir(&self.current_dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                let raw_name = entry.file_name().to_string_lossy().to_string();
                if !self.show_hidden && raw_name.starts_with('.') {
                    continue;
                }
                let name = sanitize_display(&raw_name);
                if p.is_dir() {
                    dirs_list.push(BrowserEntry {
                        path: p,
                        name,
                        is_dir: true,
                        is_parent: false,
                    });
                } else if is_audio_file(&p) {
                    files_list.push(BrowserEntry {
                        path: p,
                        name,
                        is_dir: false,
                        is_parent: false,
                    });
                }
            }
        }
        dirs_list.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
        files_list.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
        self.entries.extend(dirs_list);
        self.entries.extend(files_list);

        if self.entries.is_empty() {
            self.selected = 0;
        } else {
            self.selected = self.selected.min(self.entries.len() - 1);
        }
        self.scroll = 0;
    }

    pub fn enter_dir(&mut self, dir: PathBuf) {
        if dir.is_dir() {
            self.current_dir = dir;
            self.selected = 0;
            self.scroll = 0;
            self.reload();
        }
    }

    pub fn go_up(&mut self) {
        if let Some(parent) = self.current_dir.parent().map(|p| p.to_path_buf()) {
            let prev_name = self
                .current_dir
                .file_name()
                .map(|s| s.to_string_lossy().to_string());
            self.current_dir = parent;
            self.reload();
            if let Some(name) = prev_name {
                if let Some(idx) = self.entries.iter().position(|e| e.name == name) {
                    self.selected = idx;
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct RemoveFolderModal {
    pub groups: Vec<FolderGroup>,
    pub selected: usize,
}

#[derive(Debug, Clone)]
pub struct PathInputModal {
    pub input: String,
    pub cursor: usize,
}

#[derive(Debug, Clone)]
pub struct SongInfoModal {
    pub title: String,
    pub filename: String,
    pub folder: String,
    pub full_path: String,
    pub format: String,
    pub file_size_bytes: Option<u64>,
    pub duration_secs: Option<u64>,
    pub sample_rate: Option<u32>,
    pub channels: Option<u16>,
    pub is_playing: bool,
}

#[derive(Debug, Clone)]
pub enum Overlay {
    None,
    Browser(BrowserModal),
    RemoveFolder(RemoveFolderModal),
    PathInput(PathInputModal),
    SongInfo(SongInfoModal),
    ConfirmClear,
    Help { scroll: u16 },
}

pub struct App {
    pub audio: AudioEngine,
    pub tracks: Vec<Track>,
    pub current_index: Option<usize>,
    pub selected_filtered: usize,
    pub table_scroll: usize,
    pub search_query: String,
    pub search_active: bool,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub graph_mode: GraphMode,
    pub last_browse_dir: PathBuf,
    pub overlay: Overlay,

    pub toast: Option<(String, Instant)>,
    pub tick_count: u64,

    // Interactive mouse regions updated each render frame
    pub seekbar_area: Rect,
    pub graph_area: Rect,
    pub search_area: Rect,
    pub playlist_rows_area: Rect,
    pub modal_list_area: Rect,
    pub last_click: Option<(Instant, usize)>,
}

impl App {
    pub fn new(cli_paths: &[String]) -> Self {
        let saved = load_state();
        let audio = AudioEngine::new(saved.volume);
        let last_browse_dir = saved
            .last_browse_dir
            .filter(|p| p.is_dir())
            .or_else(dirs::audio_dir)
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("/"));

        let mut app = Self {
            audio,
            tracks: saved.tracks,
            current_index: None,
            selected_filtered: 0,
            table_scroll: 0,
            search_query: String::new(),
            search_active: false,
            shuffle: saved.shuffle,
            repeat: saved.repeat,
            graph_mode: saved.graph_mode,
            last_browse_dir,
            overlay: Overlay::None,
            toast: None,
            tick_count: 0,
            seekbar_area: Rect::default(),
            graph_area: Rect::default(),
            search_area: Rect::default(),
            playlist_rows_area: Rect::default(),
            modal_list_area: Rect::default(),
            last_click: None,
        };

        if !app.audio.audio_available {
            app.set_toast("Warning: No audio output device detected");
        }

        if !cli_paths.is_empty() {
            let mut total_added = 0usize;
            let first_before = app.tracks.len();
            for raw in cli_paths {
                let p = expand_tilde(raw);
                total_added += add_path_to_tracks(&mut app.tracks, &p);
            }
            if total_added > 0 {
                app.save();
                app.set_toast(format!("Added {total_added} track(s) from arguments"));
                app.play_index(first_before.min(app.tracks.len() - 1));
            }
        }

        app
    }

    pub fn save(&self) {
        let st = PersistedState {
            tracks: self.tracks.clone(),
            volume: self.audio.volume,
            shuffle: self.shuffle,
            repeat: self.repeat,
            graph_mode: self.graph_mode,
            last_browse_dir: Some(self.last_browse_dir.clone()),
        };
        save_state(&st);
    }

    pub fn set_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now() + Duration::from_secs(4)));
    }

    pub fn active_toast(&self) -> Option<&str> {
        self.toast.as_ref().and_then(|(msg, until)| {
            if Instant::now() < *until {
                Some(msg.as_str())
            } else {
                None
            }
        })
    }

    /// Indices into `self.tracks` matching the current search query.
    pub fn filtered_indices(&self) -> Vec<usize> {
        let q = self.search_query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return (0..self.tracks.len()).collect();
        }
        self.tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                t.title.to_ascii_lowercase().contains(&q)
                    || t.folder.to_string_lossy().to_ascii_lowercase().contains(&q)
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub fn clamp_selection(&mut self) {
        let len = self.filtered_indices().len();
        if len == 0 {
            self.selected_filtered = 0;
        } else if self.selected_filtered >= len {
            self.selected_filtered = len - 1;
        }
    }

    pub fn selected_track_index(&self) -> Option<usize> {
        let filtered = self.filtered_indices();
        filtered.get(self.selected_filtered).copied()
    }

    pub fn current_track(&self) -> Option<&Track> {
        self.current_index.and_then(|i| self.tracks.get(i))
    }

    pub fn on_tick(&mut self) {
        self.tick_count = self.tick_count.wrapping_add(1);
        self.audio.update_visualizer();

        if self.audio.is_finished() {
            self.advance_after_end();
        }
    }

    fn advance_after_end(&mut self) {
        if self.tracks.is_empty() {
            self.audio.stop();
            self.current_index = None;
            return;
        }
        match self.repeat {
            RepeatMode::One => {
                if let Some(idx) = self.current_index {
                    self.play_index(idx);
                }
            }
            RepeatMode::All => {
                self.play_next(true);
            }
            RepeatMode::Off => {
                if self.shuffle {
                    self.play_next(true);
                } else if let Some(cur) = self.current_index {
                    if cur + 1 < self.tracks.len() {
                        self.play_index(cur + 1);
                    } else {
                        self.audio.stop();
                    }
                }
            }
        }
    }

    pub fn play_index(&mut self, idx: usize) {
        let Some(track) = self.tracks.get(idx).cloned() else {
            return;
        };
        match self.audio.play_file(&track.path) {
            Ok(()) => {
                self.current_index = Some(idx);
                // Update duration if it wasn't probed yet
                if let Some(dur) = self.audio.duration {
                    if let Some(t) = self.tracks.get_mut(idx) {
                        t.duration_secs = Some(dur.as_secs());
                    }
                }
                // Keep selection in sync if visible in current filter
                if let Some(pos) = self.filtered_indices().iter().position(|&i| i == idx) {
                    self.selected_filtered = pos;
                }
            }
            Err(e) => {
                self.set_toast(format!("Failed to play {}: {e}", track.title));
            }
        }
    }

    pub fn play_or_toggle(&mut self) {
        match self.audio.state {
            PlaybackState::Playing | PlaybackState::Paused => {
                self.audio.toggle_pause();
            }
            PlaybackState::Stopped => {
                if let Some(idx) = self.current_index.or_else(|| self.selected_track_index()) {
                    self.play_index(idx);
                } else if !self.tracks.is_empty() {
                    self.play_index(0);
                } else {
                    self.set_toast("Playlist is empty — press 'a' to add files or folders");
                }
            }
        }
    }

    pub fn play_next(&mut self, wrap: bool) {
        if self.tracks.is_empty() {
            return;
        }
        let next = if self.shuffle && self.tracks.len() > 1 {
            let mut rng = rand::thread_rng();
            let cur = self.current_index.unwrap_or(0);
            let mut pick = rng.gen_range(0..self.tracks.len());
            while pick == cur {
                pick = rng.gen_range(0..self.tracks.len());
            }
            pick
        } else {
            match self.current_index {
                Some(cur) if cur + 1 < self.tracks.len() => cur + 1,
                Some(_) if wrap => 0,
                Some(cur) => cur,
                None => 0,
            }
        };
        self.play_index(next);
    }

    pub fn play_prev(&mut self) {
        if self.tracks.is_empty() {
            return;
        }
        // If more than 3 seconds into the song, restart current track first
        if self.audio.state != PlaybackState::Stopped && self.audio.position().as_secs() > 3 {
            if let Some(cur) = self.current_index {
                if self.audio.seek_to(Duration::ZERO).is_err() {
                    self.play_index(cur);
                }
                return;
            }
        }
        let prev = match self.current_index {
            Some(0) => self.tracks.len() - 1,
            Some(cur) => cur - 1,
            None => 0,
        };
        self.play_index(prev);
    }

    pub fn remove_selected_track(&mut self) {
        let Some(idx) = self.selected_track_index() else {
            return;
        };
        let removed_title = self.tracks[idx].title.clone();
        self.tracks.remove(idx);

        if let Some(cur) = self.current_index {
            if cur == idx {
                self.audio.stop();
                self.current_index = None;
            } else if cur > idx {
                self.current_index = Some(cur - 1);
            }
        }
        self.clamp_selection();
        self.save();
        self.set_toast(format!("Removed track: {removed_title}"));
    }

    pub fn move_selected_track(&mut self, delta: isize) {
        if !self.search_query.trim().is_empty() {
            self.set_toast("Clear search filter before reordering tracks");
            return;
        }
        let len = self.tracks.len();
        if len < 2 {
            return;
        }
        let idx = self.selected_filtered;
        let target = (idx as isize + delta).clamp(0, (len - 1) as isize) as usize;
        if target == idx {
            return;
        }
        self.tracks.swap(idx, target);
        if let Some(cur) = self.current_index {
            if cur == idx {
                self.current_index = Some(target);
            } else if cur == target {
                self.current_index = Some(idx);
            }
        }
        self.selected_filtered = target;
        self.save();
    }

    pub fn add_path(&mut self, path: &Path) -> usize {
        if !path.exists() {
            self.set_toast(format!("Path not found: {}", shorten_home(path)));
            return 0;
        }
        let added = add_path_to_tracks(&mut self.tracks, path);
        if added > 0 {
            if path.is_dir() {
                self.last_browse_dir = path.to_path_buf();
            } else if let Some(parent) = path.parent() {
                self.last_browse_dir = parent.to_path_buf();
            }
            self.save();
            self.set_toast(format!("Added {added} track(s) from {}", shorten_home(path)));
        } else {
            self.set_toast(format!(
                "No new audio files found in {}",
                shorten_home(path)
            ));
        }
        added
    }

    pub fn open_browser(&mut self) {
        let modal = BrowserModal::open(self.last_browse_dir.clone());
        self.overlay = Overlay::Browser(modal);
    }

    pub fn open_remove_folder(&mut self) {
        let groups = folder_groups(&self.tracks);
        if groups.is_empty() {
            self.set_toast("No folders in playlist to remove");
            return;
        }
        self.overlay = Overlay::RemoveFolder(RemoveFolderModal {
            groups,
            selected: 0,
        });
    }

    pub fn open_path_input(&mut self) {
        let initial = format!("{}/", shorten_home(&self.last_browse_dir).trim_end_matches('/'));
        let cursor = initial.chars().count();
        self.overlay = Overlay::PathInput(PathInputModal {
            input: initial,
            cursor,
        });
    }

    pub fn open_song_info(&mut self) {
        let target_idx = self.selected_track_index().or(self.current_index);
        let Some(idx) = target_idx else {
            self.set_toast("No song selected");
            return;
        };
        let Some(track) = self.tracks.get(idx) else {
            return;
        };
        let filename = track
            .path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| track.title.clone());
        let file_size_bytes = fs::metadata(&track.path).ok().map(|m| m.len());
        let is_current = self.current_index == Some(idx);

        let (duration_secs, sample_rate, channels) = if is_current && self.audio.state != PlaybackState::Stopped {
            (
                self.audio
                    .duration
                    .map(|d| d.as_secs())
                    .or(track.duration_secs),
                Some(self.audio.sample_rate),
                Some(self.audio.channels),
            )
        } else if let Some((dur, sr, ch)) = probe_audio_info(&track.path) {
            (
                dur.map(|d| d.as_secs()).or(track.duration_secs),
                Some(sr),
                Some(ch),
            )
        } else {
            (track.duration_secs, None, None)
        };

        self.overlay = Overlay::SongInfo(SongInfoModal {
            title: track.title.clone(),
            filename,
            folder: shorten_home(&track.folder),
            full_path: shorten_home(&track.path),
            format: track.extension_upper(),
            file_size_bytes,
            duration_secs,
            sample_rate,
            channels,
            is_playing: is_current && self.audio.state == PlaybackState::Playing,
        });
    }

    pub fn toggle_shuffle(&mut self) {
        self.shuffle = !self.shuffle;
        self.save();
        self.set_toast(if self.shuffle {
            "Shuffle enabled"
        } else {
            "Shuffle disabled"
        });
    }

    pub fn cycle_repeat(&mut self) {
        self.repeat = self.repeat.next();
        self.save();
        self.set_toast(format!("Repeat: {}", self.repeat.label()));
    }

    pub fn cycle_graph_mode(&mut self) {
        self.graph_mode = self.graph_mode.next();
        self.save();
        self.set_toast(format!("Song graph: {}", self.graph_mode.label()));
    }

    pub fn confirm_clear_playlist(&mut self) {
        if self.tracks.is_empty() {
            self.set_toast("Playlist is already empty");
        } else {
            self.overlay = Overlay::ConfirmClear;
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> LoopAction {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.save();
            return LoopAction::Quit;
        }

        // Handle active overlay first
        if !matches!(self.overlay, Overlay::None) {
            self.handle_overlay_key(key);
            return LoopAction::None;
        }

        // Handle search bar input mode
        if self.search_active {
            match key.code {
                KeyCode::Esc => {
                    self.search_query.clear();
                    self.search_active = false;
                    self.clamp_selection();
                }
                KeyCode::Enter => {
                    self.search_active = false;
                    self.clamp_selection();
                }
                KeyCode::Backspace => {
                    self.search_query.pop();
                    self.clamp_selection();
                }
                KeyCode::Char(c) => {
                    self.search_query.push(c);
                    self.clamp_selection();
                }
                _ => {}
            }
            return LoopAction::None;
        }

        match key.code {
            KeyCode::Char('q') => {
                self.save();
                return LoopAction::Quit;
            }
            KeyCode::Char(' ') => self.play_or_toggle(),
            KeyCode::Char('s') => {
                self.audio.stop();
                self.set_toast("Stopped");
            }
            KeyCode::Char('n') | KeyCode::Char('>') => self.play_next(true),
            KeyCode::Char('p') | KeyCode::Char('<') => self.play_prev(),
            KeyCode::Left => {
                let step = if key.modifiers.contains(KeyModifiers::SHIFT) {
                    -15.0
                } else {
                    -5.0
                };
                if let Err(e) = self.audio.seek_relative(step) {
                    self.set_toast(e);
                }
            }
            KeyCode::Right => {
                let step = if key.modifiers.contains(KeyModifiers::SHIFT) {
                    15.0
                } else {
                    5.0
                };
                if let Err(e) = self.audio.seek_relative(step) {
                    self.set_toast(e);
                }
            }
            KeyCode::Char('+') | KeyCode::Char('=') | KeyCode::Char(']') => {
                self.audio.adjust_volume(0.05);
                self.save();
            }
            KeyCode::Char('-') | KeyCode::Char('[') => {
                self.audio.adjust_volume(-0.05);
                self.save();
            }
            KeyCode::Char('m') => self.audio.toggle_mute(),
            KeyCode::Char('z') => self.toggle_shuffle(),
            KeyCode::Char('r') => self.cycle_repeat(),
            KeyCode::Char('g') | KeyCode::Char('v') => self.cycle_graph_mode(),
            KeyCode::Char('\\') | KeyCode::Char('/') => {
                self.search_active = true;
            }
            KeyCode::Esc => {
                if !self.search_query.is_empty() {
                    self.search_query.clear();
                    self.clamp_selection();
                }
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if key.modifiers.contains(KeyModifiers::SHIFT) {
                    self.move_selected_track(1);
                } else {
                    let len = self.filtered_indices().len();
                    if len > 0 {
                        self.selected_filtered = (self.selected_filtered + 1).min(len - 1);
                    }
                }
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if key.modifiers.contains(KeyModifiers::SHIFT) {
                    self.move_selected_track(-1);
                } else {
                    self.selected_filtered = self.selected_filtered.saturating_sub(1);
                }
            }
            KeyCode::Char('J') => self.move_selected_track(1),
            KeyCode::Char('K') => self.move_selected_track(-1),
            KeyCode::PageDown => {
                let len = self.filtered_indices().len();
                if len > 0 {
                    self.selected_filtered = (self.selected_filtered + 10).min(len - 1);
                }
            }
            KeyCode::PageUp => {
                self.selected_filtered = self.selected_filtered.saturating_sub(10);
            }
            KeyCode::Home => {
                self.selected_filtered = 0;
            }
            KeyCode::End | KeyCode::Char('G') => {
                let len = self.filtered_indices().len();
                if len > 0 {
                    self.selected_filtered = len - 1;
                }
            }
            KeyCode::Enter => {
                if let Some(idx) = self.selected_track_index() {
                    self.play_index(idx);
                }
            }
            KeyCode::Char('a') => self.open_browser(),
            KeyCode::Char('P') => self.open_path_input(),
            KeyCode::Char('d') | KeyCode::Delete => self.remove_selected_track(),
            KeyCode::Char('D') => self.open_remove_folder(),
            KeyCode::Char('C') => self.confirm_clear_playlist(),
            KeyCode::Char('i') => self.open_song_info(),
            KeyCode::Char('?') | KeyCode::Char('h') => {
                self.overlay = Overlay::Help { scroll: 0 };
            }
            _ => {}
        }
        LoopAction::None
    }

    fn handle_overlay_key(&mut self, key: KeyEvent) {
        let overlay = std::mem::replace(&mut self.overlay, Overlay::None);
        match overlay {
            Overlay::Browser(mut modal) => match key.code {
                KeyCode::Esc | KeyCode::Char('q') => {
                    self.last_browse_dir = modal.current_dir;
                    self.save();
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if !modal.entries.is_empty() {
                        modal.selected = (modal.selected + 1).min(modal.entries.len() - 1);
                    }
                    self.overlay = Overlay::Browser(modal);
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    modal.selected = modal.selected.saturating_sub(1);
                    self.overlay = Overlay::Browser(modal);
                }
                KeyCode::PageDown => {
                    if !modal.entries.is_empty() {
                        modal.selected = (modal.selected + 10).min(modal.entries.len() - 1);
                    }
                    self.overlay = Overlay::Browser(modal);
                }
                KeyCode::PageUp => {
                    modal.selected = modal.selected.saturating_sub(10);
                    self.overlay = Overlay::Browser(modal);
                }
                KeyCode::Backspace | KeyCode::Left | KeyCode::Char('h') => {
                    modal.go_up();
                    self.overlay = Overlay::Browser(modal);
                }
                KeyCode::Char('~') => {
                    if let Some(home) = dirs::home_dir() {
                        modal.enter_dir(home);
                    }
                    self.overlay = Overlay::Browser(modal);
                }
                KeyCode::Char('.') => {
                    modal.show_hidden = !modal.show_hidden;
                    modal.reload();
                    self.overlay = Overlay::Browser(modal);
                }
                KeyCode::Right | KeyCode::Char('l') => {
                    if let Some(entry) = modal.entries.get(modal.selected).cloned() {
                        if entry.is_dir {
                            modal.enter_dir(entry.path);
                        }
                    }
                    self.overlay = Overlay::Browser(modal);
                }
                KeyCode::Enter => {
                    if let Some(entry) = modal.entries.get(modal.selected).cloned() {
                        if entry.is_dir {
                            modal.enter_dir(entry.path);
                            self.overlay = Overlay::Browser(modal);
                        } else {
                            self.last_browse_dir = modal.current_dir.clone();
                            let added = self.add_path(&entry.path);
                            let canon = fs::canonicalize(&entry.path).unwrap_or(entry.path.clone());
                            modal.added_paths.insert(canon);
                            modal.feedback = if added > 0 {
                                Some((format!("✓ Added {}", entry.name), true))
                            } else {
                                Some((format!("Already in playlist: {}", entry.name), false))
                            };
                            self.overlay = Overlay::Browser(modal);
                        }
                    } else {
                        self.overlay = Overlay::Browser(modal);
                    }
                }
                KeyCode::Char(' ') | KeyCode::Char('a') => {
                    if let Some(entry) = modal.entries.get(modal.selected).cloned() {
                        if !entry.is_parent {
                            self.last_browse_dir = modal.current_dir.clone();
                            let added = self.add_path(&entry.path);
                            let canon = fs::canonicalize(&entry.path).unwrap_or(entry.path.clone());
                            if added > 0 {
                                modal.added_paths.insert(canon);
                                modal.feedback = Some((
                                    format!(
                                        "✓ Added {} track{} from {}",
                                        added,
                                        if added == 1 { "" } else { "s" },
                                        entry.name
                                    ),
                                    true,
                                ));
                            } else {
                                modal.feedback = Some((
                                    format!("No new tracks in {}", entry.name),
                                    false,
                                ));
                            }
                        }
                    }
                    self.overlay = Overlay::Browser(modal);
                }
                KeyCode::Char('A') => {
                    let dir = modal.current_dir.clone();
                    self.last_browse_dir = dir.clone();
                    let added = self.add_path(&dir);
                    let canon = fs::canonicalize(&dir).unwrap_or(dir.clone());
                    if added > 0 {
                        modal.added_paths.insert(canon);
                        modal.feedback = Some((
                            format!(
                                "✓ Added {} track{} from {}",
                                added,
                                if added == 1 { "" } else { "s" },
                                shorten_home(&dir)
                            ),
                            true,
                        ));
                    } else {
                        modal.feedback = Some((
                            format!("No new tracks in {}", shorten_home(&dir)),
                            false,
                        ));
                    }
                    self.overlay = Overlay::Browser(modal);
                }
                KeyCode::Char('p') => {
                    self.last_browse_dir = modal.current_dir;
                    self.open_path_input();
                }
                _ => {
                    self.overlay = Overlay::Browser(modal);
                }
            },
            Overlay::RemoveFolder(mut modal) => match key.code {
                KeyCode::Esc | KeyCode::Char('q') => {}
                KeyCode::Down | KeyCode::Char('j') => {
                    if !modal.groups.is_empty() {
                        modal.selected = (modal.selected + 1).min(modal.groups.len() - 1);
                    }
                    self.overlay = Overlay::RemoveFolder(modal);
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    modal.selected = modal.selected.saturating_sub(1);
                    self.overlay = Overlay::RemoveFolder(modal);
                }
                KeyCode::Enter | KeyCode::Char('d') | KeyCode::Delete => {
                    if let Some(group) = modal.groups.get(modal.selected).cloned() {
                        let (removed, cur_removed) = remove_folder_from_tracks(
                            &mut self.tracks,
                            &mut self.current_index,
                            &group.folder,
                        );
                        if cur_removed {
                            self.audio.stop();
                        }
                        self.clamp_selection();
                        self.save();
                        self.set_toast(format!(
                            "Removed {removed} track(s) from {}",
                            shorten_home(&group.folder)
                        ));
                        let remaining = folder_groups(&self.tracks);
                        if !remaining.is_empty() {
                            let next_sel = modal.selected.min(remaining.len() - 1);
                            self.overlay = Overlay::RemoveFolder(RemoveFolderModal {
                                groups: remaining,
                                selected: next_sel,
                            });
                        }
                    }
                }
                _ => {
                    self.overlay = Overlay::RemoveFolder(modal);
                }
            },
            Overlay::PathInput(mut modal) => match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => {
                    let target = expand_tilde(&modal.input);
                    self.add_path(&target);
                }
                KeyCode::Backspace => {
                    if modal.cursor > 0 {
                        let mut chars: Vec<char> = modal.input.chars().collect();
                        chars.remove(modal.cursor - 1);
                        modal.input = chars.into_iter().collect();
                        modal.cursor -= 1;
                    }
                    self.overlay = Overlay::PathInput(modal);
                }
                KeyCode::Left => {
                    modal.cursor = modal.cursor.saturating_sub(1);
                    self.overlay = Overlay::PathInput(modal);
                }
                KeyCode::Right => {
                    let len = modal.input.chars().count();
                    modal.cursor = (modal.cursor + 1).min(len);
                    self.overlay = Overlay::PathInput(modal);
                }
                KeyCode::Char(c) => {
                    let mut chars: Vec<char> = modal.input.chars().collect();
                    chars.insert(modal.cursor, c);
                    modal.input = chars.into_iter().collect();
                    modal.cursor += 1;
                    self.overlay = Overlay::PathInput(modal);
                }
                _ => {
                    self.overlay = Overlay::PathInput(modal);
                }
            },
            Overlay::SongInfo(modal) => match key.code {
                KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('i') | KeyCode::Enter => {}
                _ => {
                    self.overlay = Overlay::SongInfo(modal);
                }
            },
            Overlay::ConfirmClear => match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                    let count = self.tracks.len();
                    self.audio.stop();
                    self.tracks.clear();
                    self.current_index = None;
                    self.selected_filtered = 0;
                    self.save();
                    self.set_toast(format!("Cleared {count} track(s) from playlist"));
                }
                KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {}
                _ => {
                    self.overlay = Overlay::ConfirmClear;
                }
            },
            Overlay::Help { mut scroll } => match key.code {
                KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('?') | KeyCode::Char('h') => {}
                KeyCode::Down | KeyCode::Char('j') => {
                    scroll = scroll.saturating_add(1);
                    self.overlay = Overlay::Help { scroll };
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    scroll = scroll.saturating_sub(1);
                    self.overlay = Overlay::Help { scroll };
                }
                _ => {
                    self.overlay = Overlay::Help { scroll };
                }
            },
            Overlay::None => {}
        }
    }

    pub fn handle_mouse(&mut self, mouse: MouseEvent) {
        let col = mouse.column;
        let row = mouse.row;

        // If an overlay is open, support scrolling / clicking inside it
        if !matches!(self.overlay, Overlay::None) {
            self.handle_overlay_mouse(mouse);
            return;
        }

        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                // 1. Check seekbar click
                if rect_contains(self.seekbar_area, col, row) {
                    self.seek_from_mouse_x(col);
                    return;
                }

                // 2. Check search bar click -> focus search
                if rect_contains(self.search_area, col, row) {
                    self.search_active = true;
                    return;
                } else if self.search_active {
                    self.search_active = false;
                }

                // 3. Check graph click -> cycle graph mode
                if rect_contains(self.graph_area, col, row) {
                    self.cycle_graph_mode();
                    return;
                }

                // 4. Check playlist row click / double-click
                if rect_contains(self.playlist_rows_area, col, row) {
                    let rel_row = (row - self.playlist_rows_area.y) as usize;
                    let idx = self.table_scroll + rel_row;
                    let filtered = self.filtered_indices();
                    if idx < filtered.len() {
                        let is_double = self.last_click.map_or(false, |(t, prev)| {
                            prev == idx && t.elapsed() < Duration::from_millis(450)
                        });
                        self.selected_filtered = idx;
                        if is_double {
                            self.last_click = None;
                            self.play_index(filtered[idx]);
                        } else {
                            self.last_click = Some((Instant::now(), idx));
                        }
                    }
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if rect_contains(self.seekbar_area, col, row) {
                    self.seek_from_mouse_x(col);
                }
            }
            MouseEventKind::ScrollDown => {
                let len = self.filtered_indices().len();
                if len > 0 {
                    self.selected_filtered = (self.selected_filtered + 3).min(len - 1);
                }
            }
            MouseEventKind::ScrollUp => {
                self.selected_filtered = self.selected_filtered.saturating_sub(3);
            }
            _ => {}
        }
    }

    fn handle_overlay_mouse(&mut self, mouse: MouseEvent) {
        let overlay = std::mem::replace(&mut self.overlay, Overlay::None);
        match overlay {
            Overlay::Browser(mut modal) => {
                match mouse.kind {
                    MouseEventKind::ScrollDown => {
                        if !modal.entries.is_empty() {
                            modal.selected = (modal.selected + 3).min(modal.entries.len() - 1);
                        }
                    }
                    MouseEventKind::ScrollUp => {
                        modal.selected = modal.selected.saturating_sub(3);
                    }
                    MouseEventKind::Down(MouseButton::Left) => {
                        if rect_contains(self.modal_list_area, mouse.column, mouse.row) {
                            let rel = (mouse.row - self.modal_list_area.y) as usize;
                            let idx = modal.scroll + rel;
                            if idx < modal.entries.len() {
                                let is_double = self.last_click.map_or(false, |(t, prev)| {
                                    prev == idx && t.elapsed() < Duration::from_millis(450)
                                });
                                modal.selected = idx;
                                if is_double {
                                    self.last_click = None;
                                    let entry = modal.entries[idx].clone();
                                    if entry.is_dir {
                                        modal.enter_dir(entry.path);
                                    } else {
                                        self.last_browse_dir = modal.current_dir.clone();
                                        let added = self.add_path(&entry.path);
                                        let canon = fs::canonicalize(&entry.path).unwrap_or(entry.path.clone());
                                        modal.added_paths.insert(canon);
                                        modal.feedback = if added > 0 {
                                            Some((format!("✓ Added {}", entry.name), true))
                                        } else {
                                            Some((format!("Already in playlist: {}", entry.name), false))
                                        };
                                    }
                                } else {
                                    self.last_click = Some((Instant::now(), idx));
                                }
                            }
                        }
                    }
                    _ => {}
                }
                self.overlay = Overlay::Browser(modal);
            }
            Overlay::RemoveFolder(mut modal) => {
                match mouse.kind {
                    MouseEventKind::ScrollDown => {
                        if !modal.groups.is_empty() {
                            modal.selected = (modal.selected + 1).min(modal.groups.len() - 1);
                        }
                    }
                    MouseEventKind::ScrollUp => {
                        modal.selected = modal.selected.saturating_sub(1);
                    }
                    MouseEventKind::Down(MouseButton::Left) => {
                        if rect_contains(self.modal_list_area, mouse.column, mouse.row) {
                            let rel = (mouse.row - self.modal_list_area.y) as usize;
                            if rel < modal.groups.len() {
                                modal.selected = rel;
                            }
                        }
                    }
                    _ => {}
                }
                self.overlay = Overlay::RemoveFolder(modal);
            }
            Overlay::Help { mut scroll } => {
                match mouse.kind {
                    MouseEventKind::ScrollDown => scroll = scroll.saturating_add(2),
                    MouseEventKind::ScrollUp => scroll = scroll.saturating_sub(2),
                    _ => {}
                }
                self.overlay = Overlay::Help { scroll };
            }
            other => {
                self.overlay = other;
            }
        }
    }

    fn seek_from_mouse_x(&mut self, col: u16) {
        let Some(dur) = self.audio.duration else {
            return;
        };
        if self.seekbar_area.width == 0 {
            return;
        }
        let rel = col.saturating_sub(self.seekbar_area.x) as f64;
        let frac = (rel / self.seekbar_area.width.max(1) as f64).clamp(0.0, 1.0);
        let target = Duration::from_secs_f64(dur.as_secs_f64() * frac);
        if let Err(e) = self.audio.seek_to(target) {
            self.set_toast(e);
        }
    }
}

fn rect_contains(r: Rect, x: u16, y: u16) -> bool {
    r.width > 0 && r.height > 0 && x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height
}
