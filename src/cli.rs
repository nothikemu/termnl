//! Command-line parsing (hand-rolled; the surface is small).

use std::path::PathBuf;

pub const USAGE: &str = "\
termnl - a tiling terminal multiplexer that runs inside your terminal

USAGE:
    termnl [OPTIONS]                  start a new session and attach to it
    termnl new [-s NAME]              same, with a session name
    termnl attach [-t NAME]           attach to a running session (default: most recent)
    termnl ls                         list running sessions
    termnl kill [NAME|--all]          end a session (default: most recent)
    termnl msg [-s NAME] COMMAND...   send a command to a session, like hyprctl
    termnl msg help                   list commands
    termnl check-config               validate the config file and exit

OPTIONS:
    -c, --config PATH          use this config file
        --no-server            run in this process; no detach, no attach later
        --print-default-config print the commented default config and exit
    -V, --version              print the version
    -h, --help                 print this help
";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Start a session (optionally named) and attach.
    New { name: Option<String> },
    Attach { name: Option<String> },
    List,
    Kill { name: Option<String>, all: bool },
    Msg { name: Option<String>, command: String },
    CheckConfig,
    PrintDefaultConfig,
    Version,
    Help,
    /// Internal: run the background server for a session.
    Server { name: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cli {
    pub action: Action,
    pub config: Option<PathBuf>,
    pub no_server: bool,
}

pub fn parse(args: &[String]) -> Result<Cli, String> {
    let mut config = None;
    let mut no_server = false;
    let mut rest: Vec<String> = Vec::new();
    let mut it = args.iter().peekable();
    // Global options may appear before the subcommand.
    while let Some(a) = it.next() {
        match a.as_str() {
            "-c" | "--config" => config = Some(PathBuf::from(it.next().ok_or("--config needs a path")?)),
            "--no-server" => no_server = true,
            "--print-default-config" => return Ok(Cli { action: Action::PrintDefaultConfig, config, no_server }),
            "-V" | "--version" => return Ok(Cli { action: Action::Version, config, no_server }),
            "-h" | "--help" => return Ok(Cli { action: Action::Help, config, no_server }),
            _ => {
                rest.push(a.clone());
                rest.extend(it.by_ref().cloned());
                break;
            }
        }
    }
    let name_flag = |args: &[String], flags: &[&str]| -> Result<(Option<String>, Vec<String>), String> {
        let mut name = None;
        let mut others = Vec::new();
        let mut i = 0;
        while i < args.len() {
            if flags.contains(&args[i].as_str()) {
                name = Some(args.get(i + 1).ok_or_else(|| format!("{} needs a session name", args[i]))?.clone());
                i += 2;
            } else {
                others.push(args[i].clone());
                i += 1;
            }
        }
        Ok((name, others))
    };
    let action = match rest.first().map(String::as_str) {
        None => Action::New { name: None },
        Some("new" | "new-session") => {
            let (name, _) = name_flag(&rest[1..], &["-s", "-t", "--name"])?;
            Action::New { name }
        }
        Some("attach" | "a" | "at") => {
            let (name, others) = name_flag(&rest[1..], &["-t", "-s"])?;
            Action::Attach { name: name.or_else(|| others.first().cloned()) }
        }
        Some("ls" | "list" | "list-sessions") => Action::List,
        Some("kill" | "kill-session") => {
            let all = rest[1..].iter().any(|a| a == "--all" || a == "-a");
            let (name, others) = name_flag(&rest[1..], &["-t", "-s"])?;
            let name = name.or_else(|| others.into_iter().find(|a| !a.starts_with('-')));
            Action::Kill { name, all }
        }
        Some("msg" | "send" | "ctl") => {
            let (name, others) = name_flag(&rest[1..], &["-s", "-t"])?;
            if others.is_empty() {
                return Err("msg needs a command, e.g. `termnl msg workspace 2` (try `termnl msg help`)".into());
            }
            Action::Msg { name, command: others.join(" ") }
        }
        Some("check-config" | "check") => Action::CheckConfig,
        Some("server") => Action::Server { name: rest.get(1).cloned().ok_or("server needs a session name")? },
        Some("help") => Action::Help,
        Some(other) => return Err(format!("unknown argument `{other}`\n\n{USAGE}")),
    };
    Ok(Cli { action, config, no_server })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Cli {
        let args: Vec<String> = s.split_whitespace().map(String::from).collect();
        parse(&args).unwrap()
    }

    #[test]
    fn parses_subcommands() {
        assert_eq!(p("").action, Action::New { name: None });
        assert_eq!(p("new -s work").action, Action::New { name: Some("work".into()) });
        assert_eq!(p("attach -t work").action, Action::Attach { name: Some("work".into()) });
        assert_eq!(p("attach work").action, Action::Attach { name: Some("work".into()) });
        assert_eq!(p("ls").action, Action::List);
        assert_eq!(p("kill --all").action, Action::Kill { name: None, all: true });
        assert_eq!(p("kill work").action, Action::Kill { name: Some("work".into()), all: false });
        assert_eq!(p("msg -s w resize left 4").action, Action::Msg { name: Some("w".into()), command: "resize left 4".into() });
    }

    #[test]
    fn global_options() {
        let c = p("--config /tmp/x.toml --no-server");
        assert_eq!(c.config, Some(PathBuf::from("/tmp/x.toml")));
        assert!(c.no_server);
        assert_eq!(p("--print-default-config").action, Action::PrintDefaultConfig);
        assert!(parse(&["bogus".to_string()]).is_err());
        assert!(parse(&["msg".to_string()]).is_err());
    }
}
