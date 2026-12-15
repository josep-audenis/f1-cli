//! `f1 mcp serve`: the read commands as MCP tools over stdio. A tool call runs the same
//! code as `f1 <command> --format json` and returns its JSON envelope; tool inputs and
//! names are generated from the clap command tree, output schemas from `f1 schema`.
//! Schemas are also served as resources (`schema://f1/<kind>`, `schema://f1/commands`).

use anyhow::Result;
use clap::{ArgAction, CommandFactory, Parser};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    InitializeResult, ListResourcesResult, ListToolsResult, PaginatedRequestParams,
    ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult, Resource,
    ResourceContents, ServerCapabilities, Tool, ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt};
use serde_json::{Map, Value, json};

use crate::args::{Cli, Format, Global};
use crate::schema;

/// Not tools: interactive views, the schema documents (served as resources), the server
/// itself, and cache writes (`clear` deletes data; `download` makes hundreds of requests).
const SKIP: &[&str] = &[
    "f1 dashboard",
    "f1 schema",
    "f1 completions",
    "f1 mcp",
    "f1 cache clear",
    "f1 cache download",
];

const INSTRUCTIONS: &str = "Formula 1 data: schedule, results, standings, careers, lap timing, \
telemetry and race analysis. Each tool returns {schema, meta, data}; meta.resolved says which \
season and event a selector resolved to. Durations are integer milliseconds, timestamps UTC, \
missing values null. Analytics (pace, sectors, telemetry, gaps, overtakes, replay) carry \
`method` notes: pass them on with the numbers. The data comes from free, volunteer-run \
services: prefer one filtered call over loops. Data is CC BY-NC-SA 4.0, for non-commercial \
use; keep meta.notice when passing data on.";

struct Server {
    /// The server's own global flags, with JSON output; used for every call.
    global: Global,
    /// Each tool with its command path below `f1`, e.g. ["cache", "status"].
    tools: Vec<(Tool, Vec<String>)>,
}

pub fn serve(g: &Global) -> Result<()> {
    let mut global = g.clone();
    global.format = Format::Json;
    let server = Server {
        global,
        tools: tools(),
    };
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            server
                .serve(rmcp::transport::stdio())
                .await?
                .waiting()
                .await?;
            Ok(())
        })
}

/// Leaf subcommands of `f1` not in `SKIP`, as tools.
fn tools() -> Vec<(Tool, Vec<String>)> {
    fn walk(c: &clap::Command, path: Vec<String>, out: &mut Vec<(Tool, Vec<String>)>) {
        let full = format!("f1 {}", path.join(" "));
        if SKIP.iter().any(|s| full.starts_with(s)) {
            return;
        }
        if c.has_subcommands() {
            for s in c.get_subcommands().filter(|s| s.get_name() != "help") {
                let mut p = path.clone();
                p.push(s.get_name().to_owned());
                walk(s, p, out);
            }
            return;
        }
        let about = c.get_about().map(|a| a.to_string()).unwrap_or_default();
        let mut tool = Tool::new(path.join("_"), about, input_schema(c))
            .with_title(full.clone())
            .with_annotations(ToolAnnotations::new().read_only(true).open_world(true));
        // One output kind gives an output schema; commands with several have none.
        if let [kind] = schema::kinds_for(&full)[..]
            && let Some(Value::Object(s)) = schema::get(kind)
        {
            tool = tool.with_raw_output_schema(s.into());
        }
        out.push((tool, path));
    }
    let mut cmd = Cli::command();
    cmd.build();
    let mut out = Vec::new();
    walk(&cmd, Vec::new(), &mut out);
    out
}

/// The command's own arguments (global flags are the server's), as a JSON Schema.
fn args(c: &clap::Command) -> impl Iterator<Item = &clap::Arg> {
    c.get_arguments()
        .filter(|a| !a.is_global_set() && !matches!(a.get_id().as_str(), "help" | "version"))
}

fn input_schema(c: &clap::Command) -> Map<String, Value> {
    let (mut props, mut required) = (Map::new(), Vec::new());
    for a in args(c) {
        let values: Vec<_> = a
            .get_possible_values()
            .iter()
            .map(|v| v.get_name().to_owned())
            .collect();
        let one = if values.is_empty() {
            json!({ "type": ["string", "integer"] })
        } else {
            json!({ "type": "string", "enum": values })
        };
        let mut s = match a.get_action() {
            ArgAction::SetTrue => json!({ "type": "boolean" }),
            ArgAction::Append => json!({ "type": "array", "items": one }),
            _ => one,
        };
        if let Some(h) = a.get_help() {
            s["description"] = h.to_string().into();
        }
        if a.is_required_set() {
            required.push(a.get_id().as_str());
        }
        props.insert(a.get_id().to_string(), s);
    }
    let Value::Object(o) = json!({
        "type": "object",
        "properties": props,
        "required": required,
        "additionalProperties": false,
    }) else {
        unreachable!()
    };
    o
}

/// The argv for a tool call. Options are passed as `--name=value` and positionals after
/// `--`, so no value can be read as a flag.
fn argv(
    path: &[String],
    c: &clap::Command,
    input: &Map<String, Value>,
) -> Result<Vec<String>, String> {
    let text = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_owned);
    let (mut opts, mut pos) = (Vec::new(), Vec::new());
    for (k, v) in input {
        let a = args(c)
            .find(|a| a.get_id() == k.as_str())
            .ok_or_else(|| format!("unknown argument {k:?}"))?;
        let values: Vec<String> = match v {
            Value::Null | Value::Bool(false) => continue,
            Value::Array(xs) => xs.iter().map(text).collect(),
            Value::Bool(true) if !a.get_action().takes_values() => vec![],
            v => vec![text(v)],
        };
        match (a.get_index(), a.get_long()) {
            (Some(i), _) => pos.push((i, values)),
            (None, Some(long)) if values.is_empty() => opts.push(format!("--{long}")),
            (None, Some(long)) => opts.extend(values.iter().map(|x| format!("--{long}={x}"))),
            (None, None) => return Err(format!("argument {k:?} cannot be passed")),
        }
    }
    pos.sort_by_key(|p| p.0);
    let mut out: Vec<String> = std::iter::once("f1".to_owned())
        .chain(path.iter().cloned())
        .collect();
    out.extend(opts);
    if !pos.is_empty() {
        out.push("--".into());
        out.extend(pos.into_iter().flat_map(|p| p.1));
    }
    Ok(out)
}

fn subcommand<'a>(root: &'a clap::Command, path: &[String]) -> Option<&'a clap::Command> {
    path.iter()
        .try_fold(root, |c, name| c.find_subcommand(name))
}

/// Runs one tool call; errors become tool results with the `-f json` error object.
fn call(global: &Global, path: &[String], input: &Map<String, Value>) -> CallToolResult {
    let error = |v: Value| CallToolResult::error(vec![ContentBlock::text(v.to_string())]);
    let mut root = Cli::command();
    root.build();
    let usage =
        |m: String| error(json!({ "error": { "code": "usage", "message": m, "exit_code": 2 } }));
    let argv = match subcommand(&root, path).map(|c| argv(path, c, input)) {
        Some(Ok(a)) => a,
        Some(Err(m)) => return usage(m),
        None => return usage("unknown command".into()),
    };
    let cli = match Cli::try_parse_from(argv) {
        Ok(c) => c,
        Err(e) => return usage(e.render().to_string().trim().to_owned()),
    };
    match crate::report(&cli.command, global) {
        Ok(r) => CallToolResult::structured(r.json),
        Err(e) => error(crate::error_json(&e)),
    }
}

impl ServerHandler for Server {
    fn get_info(&self) -> InitializeResult {
        InitializeResult::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .build(),
        )
        .with_server_info(Implementation::new("f1", env!("CARGO_PKG_VERSION")))
        .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(
            self.tools.iter().map(|t| t.0.clone()).collect(),
        ))
    }

    async fn call_tool(
        &self,
        req: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let Some((_, path)) = self.tools.iter().find(|t| t.0.name == req.name) else {
            return Err(ErrorData::invalid_params(
                format!("unknown tool {:?}", req.name),
                None,
            ));
        };
        let (global, path, input) = (
            self.global.clone(),
            path.clone(),
            req.arguments.unwrap_or_default(),
        );
        // The engine is blocking (ureq); keep it off the runtime thread.
        // shortcut: one engine per call, so request spacing is per call, not per server;
        // calls from an agent are seconds apart. Share an engine if that stops holding.
        tokio::task::spawn_blocking(move || call(&global, &path, &input))
            .await
            .map(Into::into)
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))
    }

    async fn list_resources(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        let doc = |name: &str, about: &str| {
            Resource::new(format!("schema://f1/{name}"), name)
                .with_description(about)
                .with_mime_type("application/json")
        };
        let mut all = vec![doc(
            "commands",
            "Every command, flag, accepted value and exit code",
        )];
        all.extend(schema::KINDS.iter().map(|k| doc(k.name, k.description)));
        Ok(ListResourcesResult::with_all_items(all))
    }

    async fn read_resource(
        &self,
        req: ReadResourceRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        let doc = match req.uri.strip_prefix("schema://f1/") {
            Some("commands") => Some(schema::commands()),
            Some(kind) => schema::get(kind),
            None => None,
        }
        .ok_or_else(|| ErrorData::resource_not_found(format!("no resource {}", req.uri), None))?;
        let text = serde_json::to_string_pretty(&doc)
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        Ok(ReadResourceResult::new(vec![
            ResourceContents::text(text, req.uri).with_mime_type("application/json"),
        ])
        .into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(path: &[&str]) -> (Vec<String>, clap::Command) {
        let mut root = Cli::command();
        root.build();
        let p: Vec<String> = path.iter().map(|s| s.to_string()).collect();
        let c = subcommand(&root, &p).unwrap().clone();
        (p, c)
    }

    #[test]
    fn tools_cover_read_commands_only() {
        let names: Vec<String> = tools().into_iter().map(|t| t.0.name.to_string()).collect();
        for n in [
            "results",
            "standings",
            "pace",
            "replay",
            "race-control",
            "optimize_strategy",
            "cache_status",
            "about",
        ] {
            assert!(names.contains(&n.to_owned()), "{n} missing from {names:?}");
        }
        for n in [
            "dashboard",
            "schema",
            "completions",
            "mcp_serve",
            "cache_clear",
            "cache_download",
        ] {
            assert!(!names.contains(&n.to_owned()), "{n} should not be a tool");
        }
    }

    #[test]
    fn input_schema_matches_the_arguments() {
        let (_, c) = cmd(&["pace"]);
        let s = Value::Object(input_schema(&c));
        assert_eq!(s["properties"]["drivers"]["type"], "array");
        assert_eq!(s["properties"]["session"]["enum"][0], "fp1");
        assert!(
            s["properties"].get("format").is_none(),
            "global flags are the server's"
        );
        let (_, c) = cmd(&["results"]);
        let s = Value::Object(input_schema(&c));
        assert_eq!(s["properties"]["sprint"]["type"], "boolean");
    }

    #[test]
    fn argv_keeps_values_as_values() {
        let (p, c) = cmd(&["pace"]);
        let input = json!({ "drivers": ["NOR", "--refresh"], "event": "monza", "season": 2025 });
        let a = argv(&p, &c, input.as_object().unwrap()).unwrap();
        assert_eq!(
            a,
            [
                "f1",
                "pace",
                "--event=monza",
                "--season=2025",
                "--",
                "NOR",
                "--refresh"
            ]
        );
        // Global flags and unknown names are refused.
        for bad in [
            json!({ "offline": true }),
            json!({ "cache_dir": "/tmp" }),
            json!({ "x": 1 }),
        ] {
            assert!(argv(&p, &c, bad.as_object().unwrap()).is_err(), "{bad}");
        }
    }
}
