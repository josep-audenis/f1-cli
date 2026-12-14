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

/// Width of the sparklines in table output.
pub const SPARK_WIDTH: usize = 60;

/// Block-character sparklines, one per series, on a shared x range and y scale so rows
/// compare. Up to `width` buckets over the x range (at most one per unit of x, so lap
/// numbers get one bar each); each bar is the mean y of its points. A bucket with no
/// points is a space.
pub fn sparklines(series: &[Vec<(f64, f64)>], width: usize) -> Vec<String> {
    const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let xs = series.iter().flatten().map(|p| p.0);
    let (Some(x0), Some(x1)) = (xs.clone().reduce(f64::min), xs.reduce(f64::max)) else {
        return vec![String::new(); series.len()];
    };
    let n = width.min((x1 - x0) as usize + 1);
    let means: Vec<Vec<Option<f64>>> = series
        .iter()
        .map(|pts| {
            let mut sums = vec![(0.0, 0u32); n];
            for &(x, y) in pts {
                let i = if x1 > x0 {
                    ((x - x0) / (x1 - x0) * (n - 1) as f64).round() as usize
                } else {
                    0
                };
                sums[i].0 += y;
                sums[i].1 += 1;
            }
            sums.iter()
                .map(|&(s, c)| (c > 0).then(|| s / c as f64))
                .collect()
        })
        .collect();
    let ys = means.iter().flatten().flatten().copied();
    let (lo, hi) = (
        ys.clone().reduce(f64::min).unwrap_or(0.0),
        ys.reduce(f64::max).unwrap_or(0.0),
    );
    means
        .iter()
        .map(|m| {
            m.iter()
                .map(|m| match m {
                    None => ' ',
                    Some(_) if hi <= lo => BARS[0],
                    Some(v) => BARS[((v - lo) / (hi - lo) * 7.0).round() as usize],
                })
                .collect()
        })
        .collect()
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
    fn sparklines_share_scale() {
        let p = |v: &[f64]| -> Vec<(f64, f64)> {
            v.iter().enumerate().map(|(i, &y)| (i as f64, y)).collect()
        };
        let one = |v: &[f64], w| sparklines(&[p(v)], w).remove(0);
        assert_eq!(one(&[0.0, 7.0, 14.0], 60), "▁▅█");
        // Two points per bucket, averaged.
        assert_eq!(one(&[0.0, 0.0, 10.0, 10.0], 2), "▁█");
        // A missing x leaves an empty bucket.
        assert_eq!(sparklines(&[vec![(0.0, 1.0), (2.0, 2.0)]], 60), ["▁ █"]);
        assert_eq!(one(&[5.0, 5.0], 60), "▁▁");
        // Rows share one scale: the second series sits in the upper half.
        assert_eq!(
            sparklines(&[p(&[0.0, 7.0]), p(&[7.0, 14.0])], 60),
            ["▁▅", "▅█"]
        );
        assert_eq!(sparklines(&[vec![]], 60), [""]);
    }

    #[test]
    fn formats() {
        assert_eq!(duration_ms(81_046), "1:21.046");
        assert_eq!(duration_ms(5_504_742), "1:31:44.742");
        assert_eq!(duration_ms(9_005), "9.005");
        assert_eq!(points(25.0), "25");
        assert_eq!(points(0.5), "0.5");
    }
}
