pub mod cli;
pub mod config;
pub mod core;
pub mod logging;
pub mod multiplex;
pub mod paths;
pub mod profiles;
pub mod summon;
pub mod ui;

/// Program entry: dispatch CLI commands, otherwise run the TUI loop.
/// Returns the process exit code (the sole std::process::exit lives in main).
pub fn run() -> i32 {
    let args: Vec<String> = std::env::args().collect();

    // --glassroot forces TUI mode regardless of other args.
    let glassroot = args.iter().any(|a| a == "--glassroot");

    if !glassroot && let Some(code) = cli::handle_cli(&args) {
        return code;
    }

    let dir = match paths::config_dir() {
        Ok(dir) => dir,
        Err(e) => {
            eprintln!("could not get config dir: {e}");
            return 1;
        }
    };
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("could not create config dir: {e}");
        return 1;
    }
    logging::init(&dir);

    ui::run_app(glassroot)
}
