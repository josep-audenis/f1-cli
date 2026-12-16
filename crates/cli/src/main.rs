mod args;
mod commands;
#[cfg(feature = "mcp")]
mod mcp;
mod output;
mod schema;
#[cfg(feature = "tui")]
mod tui;

use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{CommandFactory, Parser};
use f1_cli_engine::{Engine, EngineConfig, Error, NetworkMode};
use serde_json::json;

use args::{CacheCmd, Cli, Cmd, Format, Global, OptimizeCmd, RecordArg};
use f1_cli_engine::model::RecordKind;
use output::{Report, Section, Style, col, num, opt};

const USER_AGENT: &str = concat!(
    "f1-cli/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/josep-audenis/f1-cli)"
);

fn main() -> ExitCode {
    let cli = Cli::parse();
    let g = &cli.global;
    let no_color_env = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
    let color_ok = !g.no_color && !no_color_env;
    init_tracing(g, color_ok && io::stderr().is_terminal());

    let style = Style {
        color: color_ok && io::stdout().is_terminal(),
    };
    match run(&cli, &style) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => report_error(&e, g.format, color_ok && io::stderr().is_terminal()),
    }
}

fn init_tracing(g: &Global, ansi: bool) {
    use tracing::Level;
    let level = match (g.quiet, g.verbose) {
        (true, _) => Level::ERROR,
        (_, 0) => Level::WARN,
        (_, 1) => Level::INFO,
        (_, 2) => Level::DEBUG,
        _ => Level::TRACE,
    };
    tracing_subscriber::fmt()
        .with_writer(io::stderr)
        .with_max_level(level)
        .with_ansi(ansi)
        .with_target(false)
        .without_time()
        .init();
}

fn engine(g: &Global) -> Result<Engine> {
    let cache_dir = match &g.cache_dir {
        Some(d) => d.clone(),
        None => EngineConfig::default_cache_dir()
            .context("could not determine a cache directory; pass --cache-dir")?,
    };
    let mut cfg = EngineConfig::new(cache_dir, USER_AGENT);
    cfg.network = match (g.offline, g.refresh) {
        (true, _) => NetworkMode::Offline,
        (_, true) => NetworkMode::Refresh,
        _ => NetworkMode::Online,
    };
    // Undocumented test/reproducibility hooks.
    if let Ok(now) = std::env::var("F1_NOW") {
        cfg.now = Some(
            now.parse()
                .map_err(|e| Error::Usage(format!("invalid F1_NOW {now:?}: {e}")))?,
        );
    }
    if let Ok(url) = std::env::var("F1_JOLPICA_URL") {
        cfg.jolpica_base_url = url;
    }
    if let Ok(url) = std::env::var("F1_OPENF1_URL") {
        cfg.openf1_base_url = url;
    }
    Ok(Engine::new(cfg)?)
}

fn run(cli: &Cli, style: &Style) -> Result<()> {
    let g = &cli.global;
    let report = match &cli.command {
        Cmd::Completions { shell } => {
            let mut buf = Vec::new();
            clap_complete::generate(*shell, &mut Cli::command(), "f1", &mut buf);
            return emit(&buf);
        }
        Cmd::Schema { kind, commands } => {
            let doc = match (kind, commands) {
                (_, true) => schema::commands(),
                (Some(k), _) => schema::get(k).ok_or_else(|| Error::NotFound {
                    what: "schema kind",
                    query: k.clone(),
                })?,
                (None, false) => schema::list(),
            };
            return emit(format!("{}\n", serde_json::to_string_pretty(&doc)?).as_bytes());
        }
        Cmd::Mcp { .. } => {
            #[cfg(feature = "mcp")]
            return mcp::serve(g);
            #[cfg(not(feature = "mcp"))]
            return Err(
                Error::Usage("this build has no MCP server (the `mcp` feature)".into()).into(),
            );
        }
        #[cfg(feature = "tui")]
        Cmd::Dashboard if terminal(g) => return tui::dashboard::run(&engine(g)?),
        #[cfg(feature = "tui")]
        Cmd::Replay {
            event,
            season,
            session,
            lap: None,
        } if terminal(g) => {
            let data =
                engine(g)?.replay(season.sel(), &commands::event_sel(event), session.sel())?;
            return tui::run(&data.data);
        }
        cmd => report(cmd, g)?,
    };
    let mut buf = Vec::new();
    output::render(&report, g.format, style, &mut buf)?;
    emit(&buf)
}

/// Whether the interactive views can run: table output, and a terminal on both ends.
#[cfg(feature = "tui")]
fn terminal(g: &Global) -> bool {
    g.format == Format::Table && io::stdout().is_terminal() && io::stdin().is_terminal()
}

/// The report of a non-interactive command. Shared by the CLI and the MCP server, so it
/// never writes to stdout.
fn report(cmd: &Cmd, g: &Global) -> Result<Report> {
    Ok(match cmd {
        Cmd::About => about(g)?,
        Cmd::Completions { .. } | Cmd::Schema { .. } | Cmd::Mcp { .. } => {
            return Err(Error::Usage("this command has no report".into()).into());
        }
        cmd => {
            let e = engine(g)?;
            match cmd {
                Cmd::Next => commands::next(&e)?,
                Cmd::Calendar { season } => commands::calendar(&e, season.sel())?,
                Cmd::Standings {
                    constructors,
                    season,
                    round,
                } => commands::standings(&e, *constructors, season.sel(), *round)?,
                Cmd::Results {
                    event,
                    season,
                    sprint,
                } => commands::results(&e, event, season.sel(), *sprint)?,
                Cmd::Qualifying {
                    event,
                    season,
                    sprint,
                } => commands::qualifying(&e, event, season.sel(), *sprint)?,
                Cmd::Driver {
                    driver,
                    season,
                    career: false,
                } => commands::driver(&e, driver, season.sel())?,
                Cmd::Driver { driver, season, .. } => {
                    commands::driver_career(&e, driver, season.sel())?
                }
                Cmd::Team {
                    team,
                    season,
                    career: false,
                } => commands::team(&e, team, season.sel())?,
                Cmd::Team { team, season, .. } => commands::team_career(&e, team, season.sel())?,
                Cmd::Compare { a, b, season } => commands::compare(&e, a, b, season.sel())?,
                Cmd::Records { what, teams, limit } => {
                    let kind = match what {
                        RecordArg::Wins => RecordKind::Wins,
                        RecordArg::PoleStarts => RecordKind::PoleStarts,
                        RecordArg::Podiums => RecordKind::Podiums,
                    };
                    commands::records(&e, kind, *teams, *limit)?
                }
                Cmd::Laps {
                    driver,
                    event,
                    season,
                    session,
                } => commands::laps(&e, driver, event, season.sel(), session.sel())?,
                Cmd::Telemetry {
                    driver,
                    event,
                    season,
                    session,
                    lap,
                    vs,
                } => commands::telemetry(
                    &e,
                    driver,
                    event,
                    season.sel(),
                    session.sel(),
                    *lap,
                    vs.as_deref(),
                )?,
                Cmd::Stints {
                    event,
                    season,
                    session,
                } => commands::stints(&e, event, season.sel(), session.sel())?,
                Cmd::Weather {
                    event,
                    season,
                    session,
                } => commands::weather(&e, event, season.sel(), session.sel())?,
                Cmd::RaceControl {
                    event,
                    season,
                    session,
                } => commands::race_control(&e, event, season.sel(), session.sel())?,
                Cmd::Pace {
                    drivers,
                    event,
                    season,
                    session,
                } => commands::pace(&e, drivers, event, season.sel(), session.sel())?,
                Cmd::Sectors {
                    drivers,
                    event,
                    season,
                    session,
                } => commands::sectors(&e, drivers, event, season.sel(), session.sel())?,
                Cmd::Gaps {
                    drivers,
                    event,
                    season,
                    session,
                } => commands::gaps(&e, drivers, event, season.sel(), session.sel())?,
                Cmd::Overtakes {
                    event,
                    season,
                    session,
                    driver,
                } => {
                    commands::overtakes(&e, event, season.sel(), session.sel(), driver.as_deref())?
                }
                Cmd::Dashboard => {
                    return Err(Error::Usage(
                        "the dashboard is interactive and needs a terminal (and the `tui` feature); \
                         for scripts use `f1 next`, `f1 results` and `f1 standings`"
                            .into(),
                    )
                    .into());
                }
                Cmd::Replay {
                    event,
                    season,
                    session,
                    lap,
                } => {
                    let data =
                        e.replay(season.sel(), &commands::event_sel(event), session.sel())?;
                    commands::replay_frame(&e, data, *lap)?
                }
                Cmd::Simulate {
                    event,
                    season,
                    session,
                    driver,
                    pit_laps,
                    compounds,
                    runs,
                    seed,
                    safety_cars,
                } => commands::simulate(
                    &e,
                    event,
                    season.sel(),
                    session.sel(),
                    driver,
                    pit_laps,
                    compounds.as_deref(),
                    *runs,
                    *seed,
                    (*safety_cars).into(),
                )?,
                Cmd::Backtest {
                    event,
                    season,
                    session,
                    fit_share,
                    runs,
                    seed,
                } => commands::backtest(
                    &e,
                    event,
                    season.sel(),
                    session.sel(),
                    *fit_share,
                    *runs,
                    *seed,
                )?,
                Cmd::Optimize {
                    target:
                        OptimizeCmd::Strategy {
                            event,
                            season,
                            session,
                            driver,
                            runs,
                            seed,
                            safety_cars,
                        },
                } => commands::optimize_strategy(
                    &e,
                    event,
                    season.sel(),
                    session.sel(),
                    driver,
                    *runs,
                    *seed,
                    (*safety_cars).into(),
                )?,
                Cmd::Pitstops { event, season } => commands::pitstops(&e, event, season.sel())?,
                Cmd::Circuit { circuit } => commands::circuit(&e, circuit)?,
                Cmd::Cache { action } => cache(&e, action, g)?,
                Cmd::Completions { .. } | Cmd::Schema { .. } | Cmd::About | Cmd::Mcp { .. } => {
                    unreachable!("handled above")
                }
            }
        }
    })
}

/// Writes to stdout; a closed pipe (`f1 ... | head`) is not an error.
fn emit(bytes: &[u8]) -> Result<()> {
    let mut out = io::stdout().lock();
    match out.write_all(bytes).and_then(|()| out.flush()) {
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        r => Ok(r?),
    }
}

fn now() -> jiff::Timestamp {
    std::env::var("F1_NOW")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(jiff::Timestamp::now)
}

fn envelope_report<T: serde::Serialize>(kind: &'static str, data: &T) -> Result<Report> {
    let env = output::Envelope {
        schema: output::schema_id(kind),
        meta: output::meta(vec![], vec![], now()),
        data,
    };
    Ok(Report {
        kind,
        json: serde_json::to_value(&env)?,
        sections: vec![],
        csv: None,
    })
}

fn cache(e: &Engine, action: &CacheCmd, g: &Global) -> Result<Report> {
    match action {
        CacheCmd::Download { season } => {
            let show = !g.quiet && io::stderr().is_terminal();
            let mut progress = |done: usize, total: usize| {
                if show {
                    eprint!("\rDownloading: {done}/{total} steps");
                    if done == total {
                        eprintln!();
                    }
                }
            };
            let (mut r, d) = Report::new(
                "cache.download",
                e.download_season(season.sel(), &mut progress)?,
                e.now(),
            )?;
            r.sections.push(Section::kv(
                Some(format!("{} season cached", d.season)),
                vec![
                    ("Rounds", d.rounds.to_string()),
                    ("Responses", d.requests.to_string()),
                    ("Fetched now", d.fetched.to_string()),
                ],
            ));
            Ok(r)
        }
        CacheCmd::Status => {
            let s = e.cache().status();
            let mut r = envelope_report("cache.status", &s)?;
            let rows = s
                .providers
                .iter()
                .map(|p| {
                    vec![
                        p.provider.clone(),
                        p.entries.to_string(),
                        p.bytes.to_string(),
                        opt(p.oldest),
                        opt(p.newest),
                    ]
                })
                .collect();
            r.sections.push(Section::table(
                Some(format!("Cache: {}", s.path)),
                vec![
                    col("provider", "Provider"),
                    num("entries", "Entries"),
                    num("bytes", "Bytes"),
                    col("oldest", "Oldest"),
                    col("newest", "Newest"),
                ],
                rows,
            ));
            r.csv = Some(0);
            Ok(r)
        }
        CacheCmd::Clear { provider } => {
            let c = e.cache().clear(provider.as_deref())?;
            let mut r = envelope_report("cache.clear", &c)?;
            r.sections.push(Section::kv(
                Some("Cache cleared".into()),
                vec![
                    ("Path", c.path.clone()),
                    ("Entries removed", c.removed_entries.to_string()),
                    ("Bytes removed", c.removed_bytes.to_string()),
                ],
            ));
            Ok(r)
        }
    }
}

fn about(g: &Global) -> Result<Report> {
    let cache_dir = g.cache_dir.clone().or_else(EngineConfig::default_cache_dir);
    let a = schema::About {
        name: "f1".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        cache_dir: cache_dir.map(|d| d.display().to_string()),
        sources: vec![
            schema::DataSource {
                provider: f1_cli_engine::JOLPICA.into(),
                name: "Jolpica F1".into(),
                url: "https://github.com/jolpica/jolpica-f1".into(),
                license: f1_cli_engine::JOLPICA_LICENSE.into(),
                coverage: "Schedule, results, qualifying, standings: 1950 onwards".into(),
            },
            schema::DataSource {
                provider: f1_cli_engine::OPENF1.into(),
                name: "OpenF1".into(),
                url: "https://openf1.org".into(),
                license: f1_cli_engine::OPENF1_LICENSE.into(),
                coverage: "Sprint qualifying, laps with sectors, telemetry, stints, weather, race control, gaps, overtakes, replay: 2023 onwards".into(),
            },
        ],
        disclaimer: args::DATA_NOTICE.replace('\n', " "),
    };
    let mut r = envelope_report("about", &a)?;
    r.sections.push(Section::kv(
        Some(format!("f1 {}", a.version)),
        vec![
            ("Cache", a.cache_dir.clone().unwrap_or_default()),
            (
                "Data",
                a.sources
                    .iter()
                    .map(|s| format!("{} <{}> ({}): {}", s.name, s.url, s.license, s.coverage))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            (
                "Note",
                "Unofficial project, not associated with the Formula 1 companies.".into(),
            ),
        ],
    ));
    Ok(r)
}

fn exit_code(e: &anyhow::Error) -> u8 {
    match e.downcast_ref::<Error>() {
        Some(Error::Usage(_)) => 2,
        Some(Error::NotFound { .. } | Error::Ambiguous { .. }) => 3,
        Some(Error::Provider { .. }) => 4,
        Some(Error::OfflineMiss { .. }) => 5,
        Some(Error::NotAvailable(_)) => 6,
        _ => 1,
    }
}

/// `{"error": {code, message, exit_code, candidates?}}`, as printed on stderr with `-f json`.
fn error_json(e: &anyhow::Error) -> serde_json::Value {
    let engine_err = e.downcast_ref::<Error>();
    let mut body = json!({
        "code": engine_err.map_or("internal", |e| e.code()),
        "message": format!("{e:#}"),
        "exit_code": exit_code(e),
    });
    if let Some(Error::Ambiguous { candidates, .. }) = engine_err {
        body["candidates"] = json!(candidates);
    }
    json!({ "error": body })
}

fn report_error(e: &anyhow::Error, format: Format, color: bool) -> ExitCode {
    let code = exit_code(e);
    let engine_err = e.downcast_ref::<Error>();
    let candidates = match engine_err {
        Some(Error::Ambiguous { candidates, .. }) => Some(candidates.clone()),
        _ => None,
    };
    let mut err = io::stderr().lock();
    if format == Format::Json {
        let _ = writeln!(err, "{}", error_json(e));
    } else {
        let label = if color {
            "\x1b[1;31merror:\x1b[0m"
        } else {
            "error:"
        };
        let _ = writeln!(err, "{label} {e:#}");
        if let Some(c) = &candidates {
            let _ = writeln!(err, "candidates:");
            for c in c {
                let _ = writeln!(err, "  {c}");
            }
        }
        if let Some(Error::OfflineMiss { .. }) = engine_err {
            let _ = writeln!(err, "hint: run without --offline to fetch it");
        }
    }
    ExitCode::from(code)
}
