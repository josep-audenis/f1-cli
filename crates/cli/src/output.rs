//! Output contract: versioned JSON envelope, CSV, and human tables (see README "Output for scripts and agents").

use std::io::Write;

use comfy_table::{
    Attribute, Cell, CellAlignment, ContentArrangement, LineStyle, Table, TableStyle,
};
use f1_cli_engine::{Error, Resolution, SourceInfo, Sourced};
use jiff::{Timestamp, tz::TimeZone};
use schemars::JsonSchema;
use serde::Serialize;

use crate::args::Format;

/// Every JSON output: `{ schema, meta, data }`.
#[derive(Serialize, JsonSchema)]
pub struct Envelope<T> {
    /// Payload type and major version, e.g. "f1/standings.drivers@1".
    pub schema: String,
    pub meta: Meta,
    pub data: T,
}

#[derive(Serialize, JsonSchema)]
pub struct Meta {
    /// How defaults and selectors were resolved.
    pub resolved: Vec<Resolution>,
    /// Every provider document used, with fetch time and cache status.
    pub sources: Vec<SourceInfo>,
    #[schemars(with = "String")]
    pub generated_at: Timestamp,
    pub tool_version: String,
    /// Data licence and disclaimer.
    pub notice: String,
}

pub const NOTICE: &str = "Data from Jolpica F1 and OpenF1 (CC BY-NC-SA 4.0, non-commercial use). Unofficial; not associated with the Formula 1 companies.";

pub fn schema_id(kind: &str) -> String {
    format!("f1/{kind}@1")
}

pub fn meta(resolved: Vec<Resolution>, sources: Vec<SourceInfo>, now: Timestamp) -> Meta {
    Meta {
        resolved,
        sources,
        generated_at: now,
        tool_version: env!("CARGO_PKG_VERSION").to_owned(),
        notice: NOTICE.to_owned(),
    }
}

pub struct Col {
    pub key: &'static str,
    pub title: &'static str,
    pub right: bool,
    /// Machine-oriented column: emitted in CSV, hidden from tables.
    pub csv_only: bool,
}

pub const fn col(key: &'static str, title: &'static str) -> Col {
    Col {
        key,
        title,
        right: false,
        csv_only: false,
    }
}

pub const fn num(key: &'static str, title: &'static str) -> Col {
    Col {
        key,
        title,
        right: true,
        csv_only: false,
    }
}

pub const fn csv_only(key: &'static str) -> Col {
    Col {
        key,
        title: "",
        right: false,
        csv_only: true,
    }
}

pub struct Section {
    pub heading: Option<String>,
    pub columns: Vec<Col>,
    pub rows: Vec<Vec<String>>,
    /// Key/value layout: two columns, no header.
    pub kv: bool,
}

impl Section {
    pub fn table(heading: Option<String>, columns: Vec<Col>, rows: Vec<Vec<String>>) -> Self {
        Section {
            heading,
            columns,
            rows,
            kv: false,
        }
    }

    pub fn kv(heading: Option<String>, pairs: Vec<(&'static str, String)>) -> Self {
        Section {
            heading,
            columns: vec![col("field", "Field"), col("value", "Value")],
            rows: pairs
                .into_iter()
                .map(|(k, v)| vec![k.to_owned(), v])
                .collect(),
            kv: true,
        }
    }
}

pub struct Report {
    pub kind: &'static str,
    pub json: serde_json::Value,
    pub sections: Vec<Section>,
    /// Index of the section that is emitted for `--format csv`; `None` = CSV unsupported.
    pub csv: Option<usize>,
}

impl Report {
    pub fn new<T: Serialize>(
        kind: &'static str,
        s: Sourced<T>,
        now: Timestamp,
    ) -> anyhow::Result<(Self, T)> {
        let env = Envelope {
            schema: schema_id(kind),
            meta: meta(s.resolved, s.sources, now),
            data: &s.data,
        };
        let json = serde_json::to_value(&env)?;
        Ok((
            Report {
                kind,
                json,
                sections: Vec::new(),
                csv: None,
            },
            s.data,
        ))
    }
}

pub struct Style {
    pub color: bool,
}

pub fn render(
    r: &Report,
    format: Format,
    style: &Style,
    out: &mut dyn Write,
) -> anyhow::Result<()> {
    match format {
        Format::Json => {
            serde_json::to_writer_pretty(&mut *out, &r.json)?;
            writeln!(out)?;
        }
        Format::Csv => {
            let Some(i) = r.csv else {
                return Err(Error::Usage(format!(
                    "--format csv is not supported for this output ({}); use --format json",
                    r.kind
                ))
                .into());
            };
            let s = &r.sections[i];
            let mut w = csv::Writer::from_writer(out);
            w.write_record(s.columns.iter().map(|c| c.key))?;
            for row in &s.rows {
                w.write_record(row)?;
            }
            w.flush()?;
        }
        Format::Table => {
            // Sections whose columns are all CSV-only exist for CSV and are not drawn.
            let shown = r
                .sections
                .iter()
                .filter(|s| s.columns.iter().any(|c| !c.csv_only));
            for (i, s) in shown.enumerate() {
                if i > 0 {
                    writeln!(out)?;
                }
                if let Some(h) = &s.heading {
                    writeln!(out, "{h}")?;
                }
                if s.rows.is_empty() {
                    if !s.kv {
                        writeln!(out, "(none)")?;
                    }
                    continue;
                }
                writeln!(out, "{}", table(s, style))?;
            }
        }
    }
    Ok(())
}

fn table(s: &Section, style: &Style) -> Table {
    // Header rule only: compact and still readable without colour.
    const HEADER_RULE: TableStyle =
        TableStyle::new().header_separator(LineStyle::none().fill('\u{2500}').junction(' '));
    let mut t = Table::new();
    t.load_style(HEADER_RULE)
        .set_content_arrangement(ContentArrangement::Dynamic);
    if !style.color {
        t.force_no_tty();
    }
    let shown = |i: &usize| !s.columns.get(*i).is_some_and(|c| c.csv_only);
    if s.kv {
        t.load_style(TableStyle::new());
    } else {
        t.set_header(
            (0..s.columns.len())
                .filter(shown)
                .map(|i| Cell::new(s.columns[i].title).add_attribute(Attribute::Bold)),
        );
    }
    for row in &s.rows {
        t.add_row(
            row.iter()
                .enumerate()
                .filter(|(i, _)| shown(i))
                .map(|(i, v)| {
                    let cell = Cell::new(v);
                    match s.columns.get(i) {
                        Some(c) if c.right => cell.set_alignment(CellAlignment::Right),
                        _ if s.kv && i == 0 => cell.add_attribute(Attribute::Bold),
                        _ => cell,
                    }
                }),
        );
    }
    t
}

// ---- value formatting (tables / CSV) ----

pub fn opt<T: ToString>(v: Option<T>) -> String {
    v.map(|v| v.to_string()).unwrap_or_default()
}

pub fn points(p: f64) -> String {
    if p.fract() == 0.0 {
        format!("{p:.0}")
    } else {
        p.to_string()
    }
}

/// 81046 → "1:21.046"; 5504742 → "1:31:44.742".
pub fn duration_ms(ms: u64) -> String {
    let (h, m, s, milli) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000);
    match (h, m) {
        (0, 0) => format!("{s}.{milli:03}"),
        (0, _) => format!("{m}:{s:02}.{milli:03}"),
        _ => format!("{h}:{m:02}:{s:02}.{milli:03}"),
    }
}

pub fn local_time(t: Timestamp) -> String {
    t.to_zoned_datetime(TimeZone::system())
        .strftime("%a %Y-%m-%d %H:%M %Z")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(duration_ms(81_046), "1:21.046");
        assert_eq!(duration_ms(5_504_742), "1:31:44.742");
        assert_eq!(duration_ms(9_005), "9.005");
        assert_eq!(points(25.0), "25");
        assert_eq!(points(0.5), "0.5");
    }
}
