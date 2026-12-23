//! termnl: a tiling terminal multiplexer that runs inside any terminal.

mod anim;
mod app;
mod cli;
mod client;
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
mod protocol;
mod render;
mod runner;
mod server;
mod session;
mod theme;
mod tty;
mod util;
mod watch;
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
        Action::Server { name } => {
            let cfg = config::load(&config_path).map_err(|e| error::Error(e.to_string()))?;
            let (cols, rows) = std::env::var("TERMNL_SIZE")
                .ok()
                .and_then(|s| s.split_once('x').and_then(|(c, r)| Some((c.parse().ok()?, r.parse().ok()?))))
                .unwrap_or((80, 24));
            server::run(&name, cfg, config_path, cols, rows)?;
            Ok(0)
        }
        Action::List => {
            let names = session::list()?;
            if names.is_empty() {
                println!("no sessions");
            }
            for n in names {
                match session::command(&n, "session-info") {
                    Ok(Ok(info)) => println!("{info}"),
                    _ => println!("{n}"),
                }
            }
            Ok(0)
        }
        Action::Kill { name, all } => {
            let names = if all { session::list()? } else { vec![session::resolve(name.as_deref())?] };
            for n in &names {
                session::command(n, "quit")?.map_err(error::Error)?;
                println!("killed {n}");
            }
            Ok(0)
        }
        Action::Msg { name, command } => {
            let n = session::resolve(name.as_deref())?;
            match session::command(&n, if command.trim().is_empty() { "help" } else { &command })? {
                Ok(out) => {
                    print!("{out}");
                    if !out.is_empty() && !out.ends_with('\n') {
                        println!();
                    }
                    Ok(0)
                }
                Err(e) => {
                    eprintln!("termnl: {e}");
                    Ok(1)
                }
            }
        }
        Action::Attach { name } => {
            let n = session::resolve(name.as_deref())?;
            finish(&n, client::attach(&n)?)
        }
        Action::New { name } => {
            let cfg = config::load(&config_path).map_err(|e| error::Error(e.to_string()))?;
            if cli.no_server {
                runner::run_local(cfg, config_path)?;
                return Ok(0);
            }
            let n = match name {
                Some(n) if !session::valid_name(&n) => return Err(err!("invalid session name `{n}` (use letters, digits, - _ .)")),
                Some(n) => n,
                None => session::next_name()?,
            };
            if session::list()?.contains(&n) {
                return Err(err!("session `{n}` already exists (use `termnl attach {n}`)"));
            }
            if std::env::var("TERMNL_SESSION").is_ok_and(|s| !s.is_empty()) {
                return Err(err!("refusing to nest termnl inside a session (unset TERMNL_SESSION to force)"));
            }
            let (cols, rows) = tty::window_size(libc::STDOUT_FILENO).unwrap_or((80, 24));
            client::spawn_server(&n, cli.config.as_deref(), cols, rows)?;
            finish(&n, client::attach(&n)?)
        }
    }
}

fn finish(name: &str, reason: protocol::ExitReason) -> error::Result<i32> {
    match reason {
        protocol::ExitReason::Detach => println!("[detached from {name}]"),
        protocol::ExitReason::Replaced => println!("[detached from {name}: attached elsewhere]"),
        protocol::ExitReason::Quit => {}
    }
    Ok(0)
}
