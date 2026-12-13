use crate::audio::{probe_duration, GraphMode};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const SUPPORTED_EXTENSIONS: &[&str] = &["mp3", "flac", "wav", "ogg", "m4a", "aac", "opus"];
const MAX_SCAN_FILES: usize = 10_000;

/// Strip terminal control characters and Unicode bidi overrides from display strings
/// to prevent terminal escape injection or filename spoofing.
pub fn sanitize_display(s: &str) -> String {
    s.chars()
        .filter(|&c| {
            !c.is_control()
                && !matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RepeatMode {
    Off,
    All,
    One,
}

impl RepeatMode {
    pub fn next(self) -> Self {
        match self {
            RepeatMode::Off => RepeatMode::All,
            RepeatMode::All => RepeatMode::One,
            RepeatMode::One => RepeatMode::Off,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            RepeatMode::Off => "Off",
            RepeatMode::All => "All",
            RepeatMode::One => "One",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    pub path: PathBuf,
    pub title: String,
    pub folder: PathBuf,
    #[serde(default)]
    pub duration_secs: Option<u64>,
}

impl Track {
    pub fn from_path(path: PathBuf) -> Self {
        let raw_title = path
            .file_stem()
            .or_else(|| path.file_name())
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string_lossy().to_string());
        let title = sanitize_display(&raw_title);
        let folder = path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("/"));
        let duration_secs = probe_duration(&path).map(|d| d.as_secs());
        Self {
            path,
            title,
            folder,
            duration_secs,
        }
    }

    pub fn duration(&self) -> Option<Duration> {
        self.duration_secs.map(Duration::from_secs)
    }

    pub fn extension_upper(&self) -> String {
        self.path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_uppercase())
            .unwrap_or_else(|| "AUD".to_string())
    }
}

#[derive(Debug, Clone)]
pub struct FolderGroup {
    pub folder: PathBuf,
    pub count: usize,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PersistedState {
    pub tracks: Vec<Track>,
    pub volume: f32,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub graph_mode: GraphMode,
    pub last_browse_dir: Option<PathBuf>,
}

impl Default for PersistedState {
    fn default() -> Self {
        Self {
            tracks: Vec::new(),
            volume: 0.8,
            shuffle: false,
            repeat: RepeatMode::Off,
            graph_mode: GraphMode::Spectrum,
            last_browse_dir: dirs::audio_dir().or_else(dirs::home_dir),
        }
    }
}

pub fn is_audio_file(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| {
            let lower = ext.to_ascii_lowercase();
            SUPPORTED_EXTENSIONS.iter().any(|&s| s == lower)
        })
        .unwrap_or(false)
}

pub fn config_path() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("linamp").join("state.json")
}

pub fn load_state() -> PersistedState {
    let path = config_path();
    if let Ok(raw) = fs::read_to_string(&path) {
        if let Ok(mut st) = serde_json::from_str::<PersistedState>(&raw) {
            if !st.volume.is_finite() {
                st.volume = 0.8;
            } else {
                st.volume = st.volume.clamp(0.0, 1.0);
            }
            // Keep only files that still exist on disk and sanitize display titles
            st.tracks.retain(|t| t.path.exists());
            for t in &mut st.tracks {
                t.title = sanitize_display(&t.title);
            }
            return st;
        }
    }
    PersistedState::default()
}

pub fn save_state(state: &PersistedState) {
    let path = config_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
        }
    }
    if let Ok(json) = serde_json::to_string_pretty(state) {
        let tmp_path = path.with_extension("json.tmp");
        if fs::write(&tmp_path, json).is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600));
            }
            let _ = fs::rename(&tmp_path, &path);
        }
    }
}

/// Expand leading `~` to the user's home directory.
pub fn expand_tilde(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    } else if trimmed == "~" {
        if let Some(home) = dirs::home_dir() {
            return home;
        }
    }
    PathBuf::from(trimmed)
}

pub fn shorten_home(path: &Path) -> String {
    let s = path.to_string_lossy();
    let raw = if let Some(home) = dirs::home_dir() {
        let hs = home.to_string_lossy();
        if let Some(rest) = s.strip_prefix(hs.as_ref()) {
            if rest.is_empty() {
                "~".to_string()
            } else if rest.starts_with('/') {
                format!("~{rest}")
            } else {
                s.to_string()
            }
        } else {
            s.to_string()
        }
    } else {
        s.to_string()
    };
    sanitize_display(&raw)
}

/// Collect audio files from a single file or recursively from a directory.
pub fn collect_audio_paths(target: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let canonical = fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
    if canonical.is_file() {
        if is_audio_file(&canonical) {
            out.push(canonical);
        }
        return out;
    }
    if canonical.is_dir() {
        let mut visited_dirs = HashSet::new();
        visited_dirs.insert(canonical.clone());
        walk_dir_recursive(&canonical, &mut out, &mut visited_dirs, 0);
        out.sort_by(|a, b| {
            a.to_string_lossy()
                .to_ascii_lowercase()
                .cmp(&b.to_string_lossy().to_ascii_lowercase())
        });
    }
    out
}

fn walk_dir_recursive(
    dir: &Path,
    out: &mut Vec<PathBuf>,
    visited_dirs: &mut HashSet<PathBuf>,
    depth: usize,
) {
    if depth > 12 || out.len() >= MAX_SCAN_FILES {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut dirs_to_visit = Vec::new();
    for entry in entries.flatten() {
        if out.len() >= MAX_SCAN_FILES {
            break;
        }
        let p = entry.path();
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            // Skip symlinks during recursive directory walks to prevent loops/traversal
            continue;
        }
        if ft.is_dir() {
            let canon = fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
            if visited_dirs.insert(canon) {
                dirs_to_visit.push(p);
            }
        } else if ft.is_file() && is_audio_file(&p) {
            out.push(p);
        }
    }
    dirs_to_visit.sort();
    for sub in dirs_to_visit {
        walk_dir_recursive(&sub, out, visited_dirs, depth + 1);
    }
}

/// Add files or folders into `tracks`, skipping duplicates already in the playlist.
/// Returns the number of newly added tracks.
pub fn add_path_to_tracks(tracks: &mut Vec<Track>, target: &Path) -> usize {
    let existing: HashSet<PathBuf> = tracks.iter().map(|t| t.path.clone()).collect();
    let found = collect_audio_paths(target);
    let mut added = 0;
    for p in found {
        if !existing.contains(&p) {
            tracks.push(Track::from_path(p));
            added += 1;
        }
    }
    added
}

/// Compute unique folders currently present in the playlist, with track counts.
pub fn folder_groups(tracks: &[Track]) -> Vec<FolderGroup> {
    let mut map: BTreeMap<PathBuf, usize> = BTreeMap::new();
    for t in tracks {
        *map.entry(t.folder.clone()).or_insert(0) += 1;
    }
    map.into_iter()
        .map(|(folder, count)| FolderGroup { folder, count })
        .collect()
}

/// Remove all tracks belonging to `folder` (exact folder or any subfolder inside it).
/// Returns `(removed_count, current_track_was_removed)`.
pub fn remove_folder_from_tracks(
    tracks: &mut Vec<Track>,
    current_index: &mut Option<usize>,
    folder: &Path,
) -> (usize, bool) {
    let current_path = current_index
        .and_then(|i| tracks.get(i))
        .map(|t| t.path.clone());
    let before = tracks.len();
    tracks.retain(|t| !(t.folder == folder || t.folder.starts_with(folder)));
    let removed = before - tracks.len();

    let mut current_removed = false;
    if let Some(cur_p) = current_path {
        if let Some(new_idx) = tracks.iter().position(|t| t.path == cur_p) {
            *current_index = Some(new_idx);
        } else {
            *current_index = None;
            current_removed = true;
        }
    }
    (removed, current_removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_folder_updates_tracks_and_current_index() {
        let mut tracks = vec![
            Track {
                path: PathBuf::from("/music/rock/a.mp3"),
                title: "a".into(),
                folder: PathBuf::from("/music/rock"),
                duration_secs: Some(180),
            },
            Track {
                path: PathBuf::from("/music/rock/b.mp3"),
                title: "b".into(),
                folder: PathBuf::from("/music/rock"),
                duration_secs: Some(200),
            },
            Track {
                path: PathBuf::from("/music/jazz/c.mp3"),
                title: "c".into(),
                folder: PathBuf::from("/music/jazz"),
                duration_secs: Some(240),
            },
        ];

        let groups = folder_groups(&tracks);
        assert_eq!(groups.len(), 2);

        let mut cur = Some(2);
        let (removed, cur_removed) =
            remove_folder_from_tracks(&mut tracks, &mut cur, Path::new("/music/rock"));
        assert_eq!(removed, 2);
        assert!(!cur_removed);
        assert_eq!(tracks.len(), 1);
        assert_eq!(cur, Some(0));
    }

    #[test]
    fn sanitize_display_strips_escape_and_bidi_chars() {
        let malicious = "song\x1b[31m\r\n\u{202E}3pm.exe";
        assert_eq!(sanitize_display(malicious), "song[31m3pm.exe");
    }
}
