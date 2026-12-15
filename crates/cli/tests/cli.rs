//! End-to-end: runs the real `f1` binary offline against the recorded fixture cache.
//! Asserts the output contract (see README "Output for scripts and agents"): formats, schemas, exit codes, streams.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;

const NOW: &str = "2026-12-14T12:00:00Z";

fn f1(args: &[&str]) -> Output {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    Command::new(env!("CARGO_BIN_EXE_f1"))
        .args(["--offline", "--cache-dir"])
        .arg(&fixtures)
        .args(args)
        .env("F1_NOW", NOW)
        .env("TZ", "UTC")
        .env_remove("F1_FORMAT")
        .env_remove("F1_CACHE_DIR")
        .env_remove("F1_OFFLINE")
        .output()
        .expect("run f1")
}

fn stdout(o: &Output) -> String {
    String::from_utf8(o.stdout.clone()).unwrap()
}

fn stderr(o: &Output) -> String {
    String::from_utf8(o.stderr.clone()).unwrap()
}

fn ok(args: &[&str]) -> String {
    let o = f1(args);
    assert!(o.status.success(), "f1 {args:?} failed: {}", stderr(&o));
    stdout(&o)
}

fn json(args: &[&str]) -> Value {
    let mut a = args.to_vec();
    a.extend(["--format", "json"]);
    serde_json::from_str(&ok(&a)).unwrap()
}

/// AC-4: output validates against `f1 schema <kind>`.
fn assert_valid(kind: &str, doc: &Value) {
    let schema: Value = serde_json::from_str(&ok(&["schema", kind])).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let errors: Vec<_> = validator
        .iter_errors(doc)
        .map(|e| format!("{e} at {}", e.instance_path()))
        .collect();
    assert!(errors.is_empty(), "{kind}: {errors:#?}");
    assert_eq!(doc["schema"], format!("f1/{kind}@1"));
}

// ---- JSON contract, every data command ----

#[test]
fn every_data_command_emits_a_valid_envelope() {
    let cases: &[(&str, &[&str])] = &[
        ("next", &["next"]),
        ("calendar", &["calendar", "-s", "2025"]),
        ("standings.drivers", &["standings"]),
        (
            "standings.constructors",
            &["standings", "--constructors", "-s", "2010"],
        ),
        ("results", &["results", "monaco", "-s", "2010"]),
        ("results", &["results", "china", "-s", "2025", "--sprint"]),
        ("results", &["results", "1", "-s", "1955"]),
        ("qualifying", &["qualifying", "monaco", "-s", "2010"]),
        (
            "qualifying",
            &["qualifying", "china", "-s", "2025", "--sprint"],
        ),
        ("driver", &["driver", "NOR", "-s", "2025"]),
        ("team", &["team", "ferrari", "-s", "2025"]),
        ("circuit", &["circuit", "monaco"]),
        ("circuit", &["history", "monaco"]),
        (
            "driver.career",
            &["driver", "piastri", "--career", "-s", "2025"],
        ),
        ("team.career", &["team", "haas", "--career", "-s", "2025"]),
        ("compare", &["compare", "NOR", "PIA", "-s", "2025"]),
        ("laps", &["laps", "webber", "monaco", "-s", "2010"]),
        ("pitstops", &["pitstops", "monza", "-s", "2025"]),
        (
            "laps",
            &["laps", "NOR", "monza", "-s", "2025", "--session", "q"],
        ),
        ("stints", &["stints", "monza", "-s", "2025"]),
        (
            "sectors",
            &["sectors", "NOR", "PIA", "-e", "monza", "-s", "2025"],
        ),
        ("overtakes", &["overtakes", "monza", "-s", "2025"]),
        ("gaps", &["gaps", "NOR", "PIA", "-e", "monza", "-s", "2025"]),
        ("replay", &["replay", "monza", "-s", "2025", "--lap", "20"]),
        (
            "telemetry",
            &["telemetry", "NOR", "monza", "-s", "2025", "--vs", "PIA"],
        ),
        ("weather", &["weather", "monza", "-s", "2025"]),
        ("race-control", &["race-control", "monza", "-s", "2025"]),
        ("pace", &["pace", "NOR", "PIA", "-e", "monza", "-s", "2025"]),
        (
            "backtest",
            &["backtest", "monza", "-s", "2025", "--runs", "100"],
        ),
        (
            "optimize.strategy",
            &[
                "optimize", "strategy", "monza", "-s", "2025", "-d", "NOR", "--runs", "100",
            ],
        ),
        (
            "simulate",
            &[
                "simulate",
                "monza",
                "-s",
                "2025",
                "--driver",
                "NOR",
                "--pit-laps",
                "40",
                "--runs",
                "200",
            ],
        ),
        ("cache.download", &["cache", "download", "-s", "1950"]),
        ("about", &["about"]),
        ("cache.status", &["cache", "status"]),
    ];
    for (kind, args) in cases {
        let doc = json(args);
        assert_valid(kind, &doc);
        assert!(
            doc["meta"]["notice"]
                .as_str()
                .unwrap()
                .contains("CC BY-NC-SA")
        );
    }
}

#[test]
fn json_meta_reports_defaults_and_cache_provenance() {
    let doc = json(&["standings"]);
    let resolved = doc["meta"]["resolved"].as_array().unwrap();
    assert!(
        resolved
            .iter()
            .any(|r| r["field"] == "season" && r["value"] == "2026" && r["how"] == "default")
    );
    let sources = doc["meta"]["sources"].as_array().unwrap();
    assert!(!sources.is_empty());
    assert!(
        sources
            .iter()
            .all(|s| s["from_cache"] == true && s["provider"] == "jolpica")
    );
    assert_eq!(doc["meta"]["generated_at"], NOW);
}

#[test]
fn numbers_are_numbers_and_missing_is_null() {
    let doc = json(&["results", "monaco", "-s", "2010"]);
    let winner = &doc["data"]["entries"][0];
    assert_eq!(winner["points"], 25.0);
    assert!(winner["time_ms"].is_u64());
    let retired = doc["data"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["outcome"] == "retired")
        .unwrap();
    assert!(retired["time_ms"].is_null());
    let old = json(&["results", "1", "-s", "1955"]);
    assert!(old["data"]["entries"][0]["driver"]["code"].is_null());
}

// ---- human and CSV output ----

#[test]
fn table_standings() {
    insta::assert_snapshot!(ok(&["standings", "-s", "2010"]));
}

#[test]
fn table_results_early_era() {
    insta::assert_snapshot!(ok(&["results", "1", "-s", "1955"]));
}

#[test]
fn table_qualifying() {
    insta::assert_snapshot!(ok(&["qualifying", "monaco", "-s", "2010"]));
}

#[test]
fn table_sprint_qualifying() {
    insta::assert_snapshot!(ok(&["qualifying", "china", "-s", "2025", "--sprint"]));
}

#[test]
fn table_compare_and_career() {
    insta::assert_snapshot!("compare", ok(&["compare", "NOR", "PIA", "-s", "2025"]));
    insta::assert_snapshot!(
        "career",
        ok(&["driver", "piastri", "--career", "-s", "2025"])
    );
    insta::assert_snapshot!(
        "pace",
        ok(&["pace", "NOR", "PIA", "-e", "monza", "-s", "2025"])
    );
}

#[test]
fn table_calendar_and_next() {
    insta::assert_snapshot!(ok(&["calendar", "-s", "2025"]));
    insta::assert_snapshot!(ok(&["next"]));
}

#[test]
fn table_profiles() {
    insta::assert_snapshot!(ok(&["driver", "VER", "-s", "2025"]));
    insta::assert_snapshot!(ok(&["team", "red bull", "-s", "2025"]));
}

#[test]
fn csv_results_with_disqualifications() {
    let out = ok(&["results", "china", "-s", "2025", "-f", "csv"]);
    let mut lines = out.lines();
    assert_eq!(
        lines.next().unwrap(),
        "position,number,code,driver,driver_id,team,grid,laps,time_text,status,time_ms,points,fastest_lap"
    );
    assert!(
        out.lines()
            .any(|l| l.starts_with("D,") && l.contains("Disqualified"))
    );
    insta::assert_snapshot!(out);
}

#[test]
fn no_ansi_when_not_a_terminal() {
    for args in [&["standings"][..], &["results", "monaco", "-s", "2010"]] {
        assert!(!ok(args).contains('\x1b'));
    }
}

// ---- exit codes and error contract (AC-8) ----

fn code(args: &[&str]) -> (i32, String, String) {
    let o = f1(args);
    (o.status.code().unwrap(), stdout(&o), stderr(&o))
}

#[test]
fn exit_codes() {
    // 2 usage: unsupported format for output, bad flag value
    assert_eq!(code(&["driver", "NOR", "-s", "2025", "-f", "csv"]).0, 2);
    assert_eq!(code(&["standings", "-s", "1900"]).0, 2);
    // 3 not found / ambiguous
    assert_eq!(code(&["results", "zzz", "-s", "2010"]).0, 3);
    assert_eq!(code(&["pitstops", "monaco", "-s", "2010"]).0, 6);
    assert_eq!(code(&["weather", "silverstone", "-s", "2021"]).0, 6);
    assert_eq!(
        code(&["overtakes", "monza", "-s", "2025", "--session", "q"]).0,
        2
    );
    assert_eq!(code(&["replay", "monza", "-s", "2025", "--lap", "60"]).0, 6);
    assert_eq!(
        code(&["telemetry", "NOR", "monza", "-s", "2025", "--lap", "99"]).0,
        6
    );
    assert_eq!(code(&["pace", "-e", "monza", "-s", "2025"]).0, 2);
    assert_eq!(code(&["compare", "NOR", "NOR", "-s", "2025"]).0, 2);
    assert_eq!(code(&["results", "usa", "-s", "2025"]).0, 3);
    // 5 offline miss
    assert_eq!(code(&["standings", "-s", "1999"]).0, 5);
    // 6 not available
    assert_eq!(code(&["results", "24", "-s", "2025", "--sprint"]).0, 6);
    assert_eq!(code(&["qualifying", "1", "-s", "1955"]).0, 6);
    assert_eq!(
        code(&["qualifying", "silverstone", "-s", "2021", "--sprint"]).0,
        6
    );
}

#[test]
fn errors_go_to_stderr_and_are_json_in_json_mode() {
    let (c, out, err) = code(&["results", "usa", "-s", "2025", "-f", "json"]);
    assert_eq!(c, 3);
    assert!(out.is_empty(), "stdout must stay clean: {out}");
    let e: Value = serde_json::from_str(err.trim()).unwrap();
    assert_eq!(e["error"]["code"], "ambiguous_selector");
    assert_eq!(e["error"]["candidates"].as_array().unwrap().len(), 3);

    let (_, out, err) = code(&["results", "usa", "-s", "2025"]);
    assert!(out.is_empty());
    assert!(err.starts_with("error: "));
    assert!(err.contains("miami"));
}

#[test]
fn verbose_logs_do_not_pollute_stdout() {
    let out = ok(&["-vv", "standings", "-f", "json"]);
    serde_json::from_str::<Value>(&out).unwrap();
}

// ---- discovery ----

#[test]
fn schema_discovery() {
    let list: Value = serde_json::from_str(&ok(&["schema"])).unwrap();
    assert!(list["kinds"].as_array().unwrap().len() >= 10);
    let tree: Value = serde_json::from_str(&ok(&["schema", "--commands"])).unwrap();
    let subs = tree["subcommands"].as_array().unwrap();
    let standings = subs
        .iter()
        .find(|s| s["command"] == "f1 standings")
        .unwrap();
    assert_eq!(
        standings["output_kinds"],
        serde_json::json!(["standings.drivers", "standings.constructors"])
    );
    assert!(
        tree["args"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["long"] == "--format")
    );
    assert_eq!(code(&["schema", "nope"]).0, 3);
}

#[test]
fn completions() {
    for shell in ["bash", "zsh", "fish", "powershell"] {
        assert!(ok(&["completions", shell]).contains("standings"));
    }
}

/// `f1 mcp serve` over real stdio: handshake, tool list, a tool call, an error, a resource.
#[cfg(feature = "mcp")]
#[test]
fn mcp_server_round_trip() {
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Write};
    use std::process::Stdio;

    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let mut child = Command::new(env!("CARGO_BIN_EXE_f1"))
        .args(["mcp", "serve", "--offline", "--cache-dir"])
        .arg(&fixtures)
        .env("F1_NOW", NOW)
        .env_remove("F1_FORMAT")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("run f1 mcp serve");
    let mut stdin = child.stdin.take().unwrap();
    let requests = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"results","arguments":{"event":"monza","season":2025}}}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"results","arguments":{"event":"nowhere","season":2025}}}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"resources/read","params":{"uri":"schema://f1/results"}}"#,
    ];
    for r in requests {
        writeln!(stdin, "{r}").unwrap();
    }
    // Responses can come in any order; read until all five are in, then close stdin.
    let mut got: HashMap<u64, Value> = HashMap::new();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    while got.len() < 5 {
        let m: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
        got.insert(m["id"].as_u64().unwrap(), m["result"].clone());
    }
    drop(stdin);
    child.wait().unwrap();

    assert_eq!(got[&1]["serverInfo"]["name"], "f1");
    let tools = got[&2]["tools"].as_array().unwrap();
    let results = tools.iter().find(|t| t["name"] == "results").unwrap();
    assert_eq!(results["outputSchema"]["$id"], "f1/results@1");
    assert!(!tools.iter().any(|t| t["name"] == "cache_clear"));

    let doc = &got[&3]["structuredContent"];
    assert_eq!(got[&3]["isError"], false);
    assert_valid("results", doc);
    assert_eq!(doc["meta"]["resolved"][1]["note"], "monza");

    assert_eq!(got[&4]["isError"], true);
    let err: Value = serde_json::from_str(got[&4]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(err["error"]["exit_code"], 3);

    assert_eq!(got[&5]["contents"][0]["mimeType"], "application/json");
}

/// The AGENTS.md recipes: every command runs offline and every field they name exists.
#[test]
fn agents_md_recipes_hold() {
    let recipes: &[(&[&str], &[&str])] = &[
        (
            &["pace", "NOR", "PIA", "-e", "monza", "-s", "2025"],
            &[
                "/data/median_delta_ms",
                "/data/drivers/0/median_ms",
                "/data/drivers/0/laps_clean",
                "/data/drivers/0/stdev_ms",
                "/data/drivers/0/stints/0/compound",
                "/data/drivers/0/stints/0/laps",
                "/data/drivers/0/stints/0/median_ms",
                "/data/drivers/0/stints/0/slope_ms_per_lap",
                "/data/drivers/0/stints/0/slope_stderr_ms",
                "/data/method",
            ],
        ),
        (
            &["pitstops", "monza", "-s", "2025"],
            &["/data/entries/0/duration_ms"],
        ),
        (
            &["replay", "monza", "-s", "2025", "--lap", "41"],
            &["/data/cars/0/gap_to_leader_ms", "/data/cars/0/laps_down"],
        ),
        (
            &["circuit", "monaco"],
            &[
                "/data/winners/0/driver/id",
                "/data/winners/0/team/id",
                "/data/winners/0/grid",
                "/data/winners/0/pole_start",
            ],
        ),
        (
            &["gaps", "PIA", "-e", "monza", "-s", "2025"],
            &[
                "/data/drivers/0/laps/0/lap",
                "/data/drivers/0/laps/0/interval_ms",
                "/data/drivers/0/laps/0/position",
                "/data/method",
            ],
        ),
        (
            &["laps", "PIA", "monza", "-s", "2025"],
            &[
                "/data/laps/0/lap",
                "/data/laps/0/pit_out_lap",
                "/data/laps/0/stint",
                "/data/laps/0/time_ms",
            ],
        ),
        (&["race-control", "monza", "-s", "2025"], &["/data"]),
    ];
    for (args, fields) in recipes {
        let doc = json(args);
        for f in *fields {
            assert!(doc.pointer(f).is_some(), "f1 {args:?}: no {f}");
        }
    }
}
