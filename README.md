# Linamp — Terminal UI Audio Player (Pure Rust)

A fast, lightweight, distraction-free **Terminal UI (TUI)** MP3 & audio player written in 100% Pure Rust (`ratatui` + `crossterm` + `rodio`/`symphonia`).

- **Real-Time Song Graph** — taps live PCM audio samples into a 512-point FFT analyzer & Braille oscilloscope with three modes: **Spectrum** (gradient bars + floating peak-hold), **Waveform**, and **Mirrored**.
- **Interactive Gradient Seekbar** — smooth multi-color RGB progress bar (Green → Cyan → Purple → Coral Pink) with click/drag seeking and keyboard scrubbing.
- **Full Playlist Management** — built-in File & Folder Browser, direct path input, recursive folder scanning with deduplication, per-track removal, per-folder removal, reordering, and live search/filter.
- **Detailed Song Info (`i`)** — inspect file size, folder, full path, format, duration, estimated bitrate, sample rate, and channels.
- **Clean, Translucent-Friendly TUI** — rounded borders, dimmed modal backdrops, automatic terminal sizing (`132×40` minimum, restored on exit), and full keyboard + mouse support.
- **Persistent State** — automatically saves playlist, volume, shuffle/repeat mode, and graph mode to `~/.config/linamp/state.json`.

---

## Screenshots

### Now Playing & Playlist
![Linamp Player](assets/images/player.png)

### Help Overlay (`h`)
![Linamp Help](assets/images/help.png)

---

## Supported Formats

`MP3` · `FLAC` · `WAV` · `OGG` · `M4A` · `AAC` · `OPUS`

---

## Quick Start

### Requirements
- **Rust / Cargo** (stable toolchain)
- **ALSA development headers** on Linux (`libasound2-dev` on Debian/Ubuntu)

### Build & Run
```bash
# Run directly (auto-builds release binary if needed)
./linamp

# Launch with specific files or folders
./linamp ~/Music
./linamp song.mp3 album/

# Or build manually
cargo build --release
./target/release/linamp
```

### Install Globally (`linamp` command + Linux desktop icon)
```bash
git clone https://github.com/stonemanhero/linamp.git
cd linamp
./linamp install
```
`./linamp install` automatically:
- Checks and installs required dependencies (`build-essential`, `pkg-config`, ALSA dev headers, and Rust/Cargo via `rustup` if missing).
- Checks `origin` for newer commits and notifies you if a newer version is available.
- Compiles the optimized release binary and symlinks `~/.local/bin/linamp`.
- Installs the Linux SVG icon (`~/.local/share/icons/hicolor/scalable/apps/linamp.svg`) and `.desktop` launcher (`~/.local/share/applications/linamp.desktop`).

### Update & Version Check
```bash
# Check if a newer version is available on GitHub
linamp check-update

# Pull latest code from git, rebuild, and refresh icon/desktop entry
linamp update
```

### Uninstall
```bash
linamp uninstall          # keeps ~/.config/linamp/state.json
linamp uninstall --purge  # also deletes saved state
```

---

## Keyboard & Mouse Controls

Press **`h`** (or **`?`**) at any time inside Linamp to open the full interactive Help overlay.

### Playback Controls
| Input | Action |
|---|---|
| `Space` | Play / Pause / Resume |
| `Enter` / Double-click row | Play selected track |
| `s` | Stop playback |
| `n` / `>` and `p` / `<` | Next / Previous track (restarts current track if >3s elapsed) |
| `←` / `→` (`Shift+←` / `Shift+→`) | Seek `-5s` / `+5s` (`-15s` / `+15s`) |
| Click / Drag Seekbar | Jump directly to position in track |
| `+` / `-` or `]` / `[` | Volume up / down (5% steps) |
| `m` | Toggle mute |
| `z` | Toggle Shuffle |
| `r` | Cycle Repeat (`Off` → `All` → `One`) |

### Song Graph
| Input | Action |
|---|---|
| `g` / `v` / Click Graph | Cycle visualizer: `Spectrum` → `Waveform` → `Mirrored` |

### Playlist & Library
| Input | Action |
|---|---|
| `↑` / `↓` or `j` / `k` / Mouse Wheel | Move selection up / down |
| `PgUp` / `PgDn` / `Home` / `G` | Jump 10 rows or jump to top / bottom |
| `J` / `K` or `Shift+↑` / `Shift+↓` | Reorder selected track up / down |
| `\` or `/` | Open search bar (`Enter` confirms & hides bar, `Esc` clears filter & hides) |
| `a` | Open File & Folder Browser (`Space`/`a` adds selected file/folder, `A` adds current folder) |
| `P` | Add a file or folder by typing/pasting its path (supports `~`) |
| `d` / `Delete` | Remove selected track from playlist |
| `D` | Open Remove Folder modal to remove all tracks belonging to a folder |
| `C` | Clear entire playlist (with confirmation; never deletes files on disk) |

### General
| Input | Action |
|---|---|
| `i` | Open Song Info modal (file size, folder, path, format, bitrate, sample rate, channels) |
| `h` / `?` | Open / close Help overlay |
| `q` / `Ctrl+C` | Save state and quit |

---

## Configuration & Environment

- **State file**: `~/.config/linamp/state.json` (created with `0700` directory and `0600` file permissions on Unix via atomic rename).
- **Disable auto-resize**: set `LINAMP_NO_RESIZE=1` if you do not want Linamp to request a `132×40` terminal size on startup (auto-resize is automatically skipped inside `tmux`, `screen`, and `zellij`).

---

## Project Structure

```text
linamp/
├── Cargo.toml           # Crate manifest & release profile
├── linamp               # Launcher & global installer script
├── README.md            # Documentation
└── src/
    ├── main.rs          # CLI entry point & argument handling
    ├── audio.rs         # rodio/symphonia playback engine, PCM sample tap, 512-pt FFT & waveform
    ├── playlist.rs      # Track model, recursive folder scanner, state persistence, sanitization
    └── tui/
        ├── mod.rs       # Terminal lifecycle, auto-resize, panic-safe restore, 30 FPS event loop
        ├── theme.rs     # Color palette & rounded block styling
        ├── app.rs       # Application state, keyboard/mouse handlers, modal logic
        └── views.rs     # Header, Now Playing deck, Song Graph, gradient seekbar, playlist & modals
```

---

## Security & Safety

- **Zero `unsafe` code** across the entire Rust codebase.
- **Zero external shell execution** in the player binary (file/folder browsing and audio decoding are handled natively in-process).
- **Terminal Escape & Bidi Sanitization**: control characters (`C0`/`C1`, ANSI escapes) and Unicode bidi override characters are stripped from filenames, track titles, and folder paths before display.
- **Safe Directory Traversal**: recursive folder scanning ignores symlinks, tracks canonical visited directories to prevent loops, limits recursion depth to 12, and caps per-scan ingestion at 10,000 tracks.
- **Safe Persistence**: state files are written atomically (`state.json.tmp` → `rename`) with restrictive Unix permissions (`0700` dir, `0600` file), and loaded numeric fields (such as volume) are validated and clamped.
- **Non-Destructive Playlist Operations**: removing tracks, removing folders, or clearing the playlist only modifies the in-memory/saved playlist — audio files on disk are never deleted or modified.

---

## Testing

```bash
cargo test
```

---

## Author

**stone** — `stonemanhero@gmail.com`
