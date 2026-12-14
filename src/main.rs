mod audio;
mod playlist;
mod tui;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!(
            "Linamp — Pure Rust Terminal UI MP3 & Audio Player\n\n\
             USAGE:\n\
               linamp [FILES_OR_FOLDERS...]\n\n\
             EXAMPLES:\n\
               linamp                    Launch TUI with saved playlist\n\
               linamp ~/Music            Add folder and launch TUI\n\
               linamp song.mp3 album/    Add files/folders and launch TUI\n\n\
             SHORTCUTS:\n\
               Space       Play / Pause          ← / →       Seek -5s / +5s\n\
               n / p       Next / Previous       + / - / m   Volume / Mute\n\
               a           Add Files / Folders   P           Add by Path\n\
               d           Remove Track          D           Remove Folder\n\
               g           Switch Song Graph     \\ / /       Search Playlist\n\
               i           Song Info             h / ?       Help\n\
               q           Quit"
        );
        return;
    }

    if let Err(e) = tui::run_tui(&args) {
        eprintln!("Linamp error: {e}");
        std::process::exit(1);
    }
}
