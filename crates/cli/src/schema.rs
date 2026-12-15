//! `f1 schema`: JSON Schemas generated from the output types, and the command tree.

use clap::CommandFactory;
use f1_cli_engine::cache::{CacheStatus, ClearReport};
use f1_cli_engine::model::*;
use schemars::{JsonSchema, Schema, schema_for};
use serde::Serialize;
use serde_json::{Value, json};

use crate::args::Cli;
use crate::output::{Envelope, schema_id};

pub struct Kind {
    pub name: &'static str,
    pub command: &'static str,
    pub description: &'static str,
    pub schema: fn() -> Schema,
}

/// Version, sources and licences (`f1 about`).
#[derive(Serialize, JsonSchema)]
pub struct About {
    pub name: String,
    pub version: String,
    pub cache_dir: Option<String>,
    pub sources: Vec<DataSource>,
    pub disclaimer: String,
}

#[derive(Serialize, JsonSchema)]
pub struct DataSource {
    pub provider: String,
    pub name: String,
    pub url: String,
    pub license: String,
    pub coverage: String,
}

pub const KINDS: &[Kind] = &[
    Kind {
        name: "next",
        command: "f1 next",
        description: "Next event (or null) with its sessions",
        schema: || schema_for!(Envelope<Option<Event>>),
    },
    Kind {
        name: "calendar",
        command: "f1 calendar",
        description: "Season schedule",
        schema: || schema_for!(Envelope<Calendar>),
    },
    Kind {
        name: "standings.drivers",
        command: "f1 standings",
        description: "Drivers' championship",
        schema: || schema_for!(Envelope<DriverStandings>),
    },
    Kind {
        name: "standings.constructors",
        command: "f1 standings --constructors",
        description: "Constructors' championship",
        schema: || schema_for!(Envelope<ConstructorStandings>),
    },
    Kind {
        name: "results",
        command: "f1 results",
        description: "Race or sprint classification",
        schema: || schema_for!(Envelope<RaceResults>),
    },
    Kind {
        name: "qualifying",
        command: "f1 qualifying",
        description: "Qualifying classification",
        schema: || schema_for!(Envelope<QualifyingResults>),
    },
    Kind {
        name: "driver",
        command: "f1 driver",
        description: "Driver profile and season summary",
        schema: || schema_for!(Envelope<DriverProfile>),
    },
    Kind {
        name: "driver.career",
        command: "f1 driver --career",
        description: "Driver season-by-season record and career totals",
        schema: || schema_for!(Envelope<DriverCareer>),
    },
    Kind {
        name: "team.career",
        command: "f1 team --career",
        description: "Constructor season-by-season record and all-time totals",
        schema: || schema_for!(Envelope<TeamCareer>),
    },
    Kind {
        name: "compare",
        command: "f1 compare",
        description: "Season head-to-head of two drivers",
        schema: || schema_for!(Envelope<Comparison>),
    },
    Kind {
        name: "records",
        command: "f1 records",
        description: "All-time leaders (wins, pole starts, podiums)",
        schema: || schema_for!(Envelope<Records>),
    },
    Kind {
        name: "laps",
        command: "f1 laps",
        description: "One driver's laps in a race",
        schema: || schema_for!(Envelope<DriverLaps>),
    },
    Kind {
        name: "telemetry",
        command: "f1 telemetry",
        description: "One lap's car telemetry by distance, optionally against another lap",
        schema: || schema_for!(Envelope<LapTelemetry>),
    },
    Kind {
        name: "stints",
        command: "f1 stints",
        description: "Tyre stints of every car in a session",
        schema: || schema_for!(Envelope<Stints>),
    },
    Kind {
        name: "weather",
        command: "f1 weather",
        description: "Weather samples through a session",
        schema: || schema_for!(Envelope<Weather>),
    },
    Kind {
        name: "race-control",
        command: "f1 race-control",
        description: "Race control messages of a session",
        schema: || schema_for!(Envelope<RaceControl>),
    },
    Kind {
        name: "simulate",
        command: "f1 simulate",
        description: "A pit strategy run through a lap-time model fitted to the race",
        schema: || schema_for!(Envelope<Simulation>),
    },
    Kind {
        name: "optimize.strategy",
        command: "f1 optimize strategy",
        description: "The fastest pit strategies the race's model finds for one driver",
        schema: || schema_for!(Envelope<StrategyOptimization>),
    },
    Kind {
        name: "backtest",
        command: "f1 backtest",
        description: "The simulate model fitted on the start of a race, checked on the rest",
        schema: || schema_for!(Envelope<Backtest>),
    },
    Kind {
        name: "pace",
        command: "f1 pace",
        description: "Clean-lap pace and stint degradation, with method notes",
        schema: || schema_for!(Envelope<Pace>),
    },
    Kind {
        name: "sectors",
        command: "f1 sectors",
        description: "Best sectors, ideal lap and speed trap per driver, with method notes",
        schema: || schema_for!(Envelope<Sectors>),
    },
    Kind {
        name: "gaps",
        command: "f1 gaps",
        description: "Gap to the leader and to the car ahead per lap, with method notes",
        schema: || schema_for!(Envelope<Gaps>),
    },
    Kind {
        name: "overtakes",
        command: "f1 overtakes",
        description: "Overtakes in a race or sprint, with counts per driver and method notes",
        schema: || schema_for!(Envelope<Overtakes>),
    },
    Kind {
        name: "replay",
        command: "f1 replay --lap N",
        description: "The state of a race or sprint after a lap: running order, gaps, tyres, race control, weather",
        schema: || schema_for!(Envelope<ReplayFrame>),
    },
    Kind {
        name: "pitstops",
        command: "f1 pitstops",
        description: "Pit stops of a race",
        schema: || schema_for!(Envelope<PitStops>),
    },
    Kind {
        name: "team",
        command: "f1 team",
        description: "Constructor profile, season summary, drivers",
        schema: || schema_for!(Envelope<TeamProfile>),
    },
    Kind {
        name: "circuit",
        command: "f1 circuit",
        description: "Circuit and every race there (winner, grid, P1 starter)",
        schema: || schema_for!(Envelope<CircuitProfile>),
    },
    Kind {
        name: "cache.status",
        command: "f1 cache status",
        description: "Cache contents per provider",
        schema: || schema_for!(Envelope<CacheStatus>),
    },
    Kind {
        name: "cache.download",
        command: "f1 cache download",
        description: "Season fetched into the cache",
        schema: || schema_for!(Envelope<DownloadReport>),
    },
    Kind {
        name: "cache.clear",
        command: "f1 cache clear",
        description: "What was deleted",
        schema: || schema_for!(Envelope<ClearReport>),
    },
    Kind {
        name: "about",
        command: "f1 about",
        description: "Version, data sources, licences",
        schema: || schema_for!(Envelope<About>),
    },
];

pub fn list() -> Value {
    json!({
        "kinds": KINDS.iter().map(|k| json!({
            "kind": k.name,
            "schema": schema_id(k.name),
            "command": k.command,
            "description": k.description,
        })).collect::<Vec<_>>()
    })
}

pub fn get(name: &str) -> Option<Value> {
    let k = KINDS.iter().find(|k| k.name == name)?;
    let mut s = serde_json::to_value((k.schema)()).ok()?;
    if let Some(o) = s.as_object_mut() {
        o.insert("$id".into(), json!(schema_id(k.name)));
    }
    Some(s)
}

pub fn kinds_for(path: &str) -> Vec<&'static str> {
    KINDS
        .iter()
        .filter(|k| {
            let cmd = k.command.split(" --").next().unwrap_or(k.command);
            cmd == path
        })
        .map(|k| k.name)
        .collect()
}

/// The whole CLI as data: commands, arguments, accepted values, output kinds.
pub fn commands() -> Value {
    fn walk(c: &clap::Command, path: &str) -> Value {
        let args: Vec<Value> = c
            .get_arguments()
            .filter(|a| !a.is_hide_set() && a.get_id() != "help" && a.get_id() != "version")
            .map(|a| {
                json!({
                    "name": a.get_id().as_str(),
                    "long": a.get_long().map(|l| format!("--{l}")),
                    "short": a.get_short().map(|s| format!("-{s}")),
                    "positional": a.is_positional(),
                    "required": a.is_required_set(),
                    "global": a.is_global_set(),
                    "takes_value": a.get_action().takes_values(),
                    "values": a.get_possible_values().iter().map(|v| v.get_name().to_owned()).collect::<Vec<_>>(),
                    "default": a.get_default_values().iter().map(|v| v.to_string_lossy().into_owned()).collect::<Vec<_>>(),
                    "env": a.get_env().map(|e| e.to_string_lossy().into_owned()),
                    "help": a.get_help().map(|h| h.to_string()),
                })
            })
            .collect();
        let subs: Vec<Value> = c
            .get_subcommands()
            .filter(|s| s.get_name() != "help")
            .map(|s| walk(s, &format!("{path} {}", s.get_name())))
            .collect();
        json!({
            "command": path,
            "about": c.get_about().map(|a| a.to_string()),
            "output_kinds": kinds_for(path),
            "args": args,
            "subcommands": subs,
        })
    }
    let mut v = walk(&Cli::command(), "f1");
    if let Some(o) = v.as_object_mut() {
        o.insert("format".into(), json!("f1/commands@1"));
        o.insert(
            "exit_codes".into(),
            json!({
                "0": "success (empty data is not an error)",
                "1": "internal error (bug)",
                "2": "usage error",
                "3": "selector not found or ambiguous",
                "4": "provider or network error",
                "5": "offline and not cached",
                "6": "data not available"
            }),
        );
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_a_schema_and_a_command() {
        for k in KINDS {
            let s = get(k.name).unwrap();
            assert_eq!(s["$id"], schema_id(k.name));
            assert!(s["properties"]["data"].is_object(), "{}", k.name);
        }
        let tree = commands().to_string();
        for k in KINDS {
            assert!(
                tree.contains(&format!("\"{}\"", k.name)),
                "{} not linked to a command",
                k.name
            );
        }
    }
}
