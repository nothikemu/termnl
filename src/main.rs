//! termnl: a tiling terminal multiplexer that runs inside any terminal.

// Drawing helpers land before the code that uses them (milestones 2-5).
// TODO(milestone 5): remove this allow.
#![allow(dead_code)]

mod anim;
mod app;
mod cli;
mod command;
mod config;
mod error;
mod frame;
mod input;
mod keymap;
mod keys;
mod layout;
mod notify;
mod pane;
mod render;
mod runner;
mod theme;
mod tty;
mod workspace;

use cli::Action;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cli = match cli::parse(&args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("termnl: {e}");
            std::process::exit(2);
        }
    };
    let code = match run(cli) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("termnl: {e}");
            1
        }
    };
    std::process::exit(code);
}

fn run(cli: cli::Cli) -> error::Result<i32> {
    let config_path = cli.config.clone().unwrap_or_else(config::config_path);
    match cli.action {
        Action::Help => {
            print!("{}", cli::USAGE);
            Ok(0)
        }
        Action::Version => {
            println!("termnl {}", env!("CARGO_PKG_VERSION"));
            Ok(0)
        }
        Action::PrintDefaultConfig => {
            print!("{}", config::DEFAULT_CONFIG);
            Ok(0)
        }
        Action::CheckConfig => match config::load(&config_path) {
            Ok(cfg) => match theme::Theme::load(&cfg.theme, &config::config_dir().join("themes")) {
                Ok(_) => {
                    println!("{}: ok", config_path.display());
                    Ok(0)
                }
                Err(e) => {
                    let src = std::fs::read_to_string(&config_path).unwrap_or_default();
                    match src.lines().position(|l| l.trim_start().starts_with("theme")) {
                        Some(i) => eprintln!("{}:{}:1: {e}", config_path.display(), i + 1),
                        None => eprintln!("{}: {e}", config_path.display()),
                    }
                    Ok(1)
                }
            },
            Err(e) => {
                eprintln!("{e}");
                Ok(1)
            }
        },
        _ => {
            let cfg = config::load(&config_path).map_err(|e| error::Error(e.to_string()))?;
            runner::run_local(cfg)?;
            Ok(0)
        }
    }
}
