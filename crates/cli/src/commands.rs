//! One function per data command: engine call → Report (JSON envelope + table/CSV sections).

use anyhow::Result;
use f1_cli_engine::model::*;
use f1_cli_engine::{Engine, EventSel, SeasonSel};

use crate::output::{Report, Section, col, csv_only, duration_ms, local_time, num, opt, points};

fn event_sel(e: &Option<String>) -> EventSel {
    e.as_deref()
        .unwrap_or("last")
        .parse()
        .unwrap_or(EventSel::Last)
}

fn session_time(s: &Session) -> String {
    match s.start {
        Some(t) => local_time(t),
        None => format!("{} (time TBC)", s.date),
    }
}

fn driver_name(d: &Driver) -> String {
    d.full_name()
}

fn teams(ts: &[Team]) -> String {
    ts.iter()
        .map(|t| t.name.as_str())
        .collect::<Vec<_>>()
        .join(" / ")
}

pub fn calendar(e: &Engine, season: SeasonSel) -> Result<Report> {
    let (mut r, cal) = Report::new("calendar", e.calendar(season)?, e.now())?;
    let next = cal
        .events
        .iter()
        .find(|ev| !e.event_completed(ev))
        .map(|ev| ev.round);
    let rows = cal
        .events
        .iter()
        .map(|ev| {
            let status = if e.event_completed(ev) {
                "done"
            } else if Some(ev.round) == next {
                "next"
            } else {
                ""
            };
            vec![
                ev.round.to_string(),
                ev.name.clone(),
                ev.circuit.id.clone(),
                format!("{}, {}", ev.circuit.locality, ev.circuit.country),
                ev.date.to_string(),
                if ev.sprint_weekend {
                    "yes".into()
                } else {
                    String::new()
                },
                status.into(),
            ]
        })
        .collect();
    r.sections.push(Section::table(
        Some(format!(
            "{} season · {} rounds",
            cal.season,
            cal.events.len()
        )),
        vec![
            num("round", "Rd"),
            col("name", "Grand Prix"),
            col("circuit_id", "Circuit"),
            col("location", "Location"),
            col("date", "Race date"),
            col("sprint", "Sprint"),
            col("status", "Status"),
        ],
        rows,
    ));
    r.csv = Some(0);
    Ok(r)
}

pub fn next(e: &Engine) -> Result<Report> {
    let (mut r, ev) = Report::new("next", e.next_event()?, e.now())?;
    match ev {
        None => r.sections.push(Section::kv(
            Some("No upcoming event is published yet.".into()),
            vec![],
        )),
        Some(ev) => {
            let rows = ev
                .sessions
                .iter()
                .map(|s| {
                    vec![
                        s.kind.label().to_owned(),
                        session_time(s),
                        s.start.map(|t| countdown(e.now(), t)).unwrap_or_default(),
                    ]
                })
                .collect();
            r.sections.push(Section::table(
                Some(format!(
                    "{} · Round {} · {}\n{}, {}, {}",
                    ev.season,
                    ev.round,
                    ev.name,
                    ev.circuit.name,
                    ev.circuit.locality,
                    ev.circuit.country
                )),
                vec![
                    col("session", "Session"),
                    col("start", "Starts (local time)"),
                    col("in", "In"),
                ],
                rows,
            ));
            r.csv = Some(0);
        }
    }
    Ok(r)
}

fn countdown(now: jiff::Timestamp, t: jiff::Timestamp) -> String {
    let secs = t.duration_since(now).as_secs();
    if secs <= 0 {
        return "started".into();
    }
    let (d, h, m) = (secs / 86_400, secs / 3600 % 24, secs / 60 % 60);
    match d {
        0 => format!("{h}h {m}m"),
        _ => format!("{d}d {h}h"),
    }
}

pub fn standings(
    e: &Engine,
    constructors: bool,
    season: SeasonSel,
    round: Option<u8>,
) -> Result<Report> {
    if constructors {
        let (mut r, st) = Report::new(
            "standings.constructors",
            e.constructor_standings(season, round)?,
            e.now(),
        )?;
        let rows = st
            .entries
            .iter()
            .map(|s| {
                vec![
                    s.position_text.clone(),
                    s.team.id.clone(),
                    s.team.name.clone(),
                    points(s.points),
                    s.wins.to_string(),
                ]
            })
            .collect();
        r.sections.push(Section::table(
            Some(format!(
                "{} constructors' championship · after round {}",
                st.season, st.round
            )),
            vec![
                num("position", "Pos"),
                col("team_id", "Id"),
                col("team", "Team"),
                num("points", "Pts"),
                num("wins", "Wins"),
            ],
            rows,
        ));
        r.csv = Some(0);
        return Ok(r);
    }
    let (mut r, st) = Report::new(
        "standings.drivers",
        e.driver_standings(season, round)?,
        e.now(),
    )?;
    let rows = st
        .entries
        .iter()
        .map(|s| {
            vec![
                s.position_text.clone(),
                opt(s.driver.code.clone()),
                driver_name(&s.driver),
                s.driver.id.clone(),
                teams(&s.teams),
                points(s.points),
                s.wins.to_string(),
            ]
        })
        .collect();
    r.sections.push(Section::table(
        Some(format!(
            "{} drivers' championship · after round {}",
            st.season, st.round
        )),
        vec![
            num("position", "Pos"),
            col("code", "Code"),
            col("driver", "Driver"),
            csv_only("driver_id"),
            col("teams", "Team"),
            num("points", "Pts"),
            num("wins", "Wins"),
        ],
        rows,
    ));
    r.csv = Some(0);
    Ok(r)
}

pub fn results(
    e: &Engine,
    event: &Option<String>,
    season: SeasonSel,
    sprint: bool,
) -> Result<Report> {
    let kind = if sprint {
        RaceKind::Sprint
    } else {
        RaceKind::Race
    };
    let (mut r, res) = Report::new(
        "results",
        e.race_results(season, &event_sel(event), kind)?,
        e.now(),
    )?;
    let rows = res
        .entries
        .iter()
        .map(|x| {
            let fastest = x.fastest_lap.as_ref().filter(|f| f.rank == Some(1));
            vec![
                x.position_text.clone(),
                opt(x.number),
                opt(x.driver.code.clone()),
                driver_name(&x.driver),
                x.driver.id.clone(),
                x.team.name.clone(),
                match x.grid {
                    Some(0) => "pit".into(),
                    g => opt(g),
                },
                opt(x.laps),
                x.time_text.clone().unwrap_or_else(|| x.status.clone()),
                x.status.clone(),
                opt(x.time_ms),
                points(x.points),
                fastest
                    .and_then(|f| f.time_ms)
                    .map(duration_ms)
                    .unwrap_or_default(),
            ]
        })
        .collect();
    let what = if sprint { "Sprint" } else { "Race" };
    r.sections.push(Section::table(
        Some(format!(
            "{} {} · Round {} · {what}",
            res.event.season, res.event.name, res.event.round
        )),
        vec![
            num("position", "Pos"),
            num("number", "No"),
            col("code", "Code"),
            col("driver", "Driver"),
            csv_only("driver_id"),
            col("team", "Team"),
            num("grid", "Grid"),
            num("laps", "Laps"),
            col("time_text", "Time/Status"),
            csv_only("status"),
            csv_only("time_ms"),
            num("points", "Pts"),
            col("fastest_lap", "Fastest lap"),
        ],
        rows,
    ));
    r.csv = Some(0);
    Ok(r)
}

pub fn qualifying(
    e: &Engine,
    event: &Option<String>,
    season: SeasonSel,
    sprint: bool,
) -> Result<Report> {
    let sel = event_sel(event);
    let res = if sprint {
        e.sprint_qualifying(season, &sel)?
    } else {
        e.qualifying(season, &sel)?
    };
    let (mut r, q) = Report::new("qualifying", res, e.now())?;
    let (label, [t1, t2, t3]) = if sprint {
        ("Sprint Qualifying", ["SQ1", "SQ2", "SQ3"])
    } else {
        ("Qualifying", ["Q1", "Q2", "Q3"])
    };
    let t = |ms: Option<u64>| ms.map(duration_ms).unwrap_or_default();
    let rows = q
        .entries
        .iter()
        .map(|x| {
            vec![
                opt(x.position),
                opt(x.number),
                opt(x.driver.code.clone()),
                driver_name(&x.driver),
                x.driver.id.clone(),
                x.team.name.clone(),
                t(x.q1_ms),
                t(x.q2_ms),
                t(x.q3_ms),
            ]
        })
        .collect();
    r.sections.push(Section::table(
        Some(format!(
            "{} {} · Round {} · {label}",
            q.event.season, q.event.name, q.event.round
        )),
        vec![
            num("position", "Pos"),
            num("number", "No"),
            col("code", "Code"),
            col("driver", "Driver"),
            csv_only("driver_id"),
            col("team", "Team"),
            num("q1", t1),
            num("q2", t2),
            num("q3", t3),
        ],
        rows,
    ));
    r.csv = Some(0);
    Ok(r)
}

pub fn driver(e: &Engine, sel: &str, season: SeasonSel) -> Result<Report> {
    let (mut r, p) = Report::new("driver", e.driver(sel, season)?, e.now())?;
    let d = &p.driver;
    r.sections.push(Section::kv(
        Some(driver_name(d)),
        vec![
            ("Id", d.id.clone()),
            ("Code", opt(d.code.clone())),
            ("Number", opt(d.permanent_number)),
            ("Nationality", opt(d.nationality.clone())),
            ("Born", opt(d.date_of_birth)),
            ("Info", opt(d.url.clone())),
        ],
    ));
    r.sections.push(Section::kv(
        Some(format!("{} season", p.season)),
        vec![
            ("Team", teams(&p.teams)),
            ("Position", opt(p.position)),
            ("Points", p.points.map(points).unwrap_or_default()),
            ("Wins", opt(p.wins)),
        ],
    ));
    Ok(r)
}

pub fn team(e: &Engine, sel: &str, season: SeasonSel) -> Result<Report> {
    let (mut r, p) = Report::new("team", e.team(sel, season)?, e.now())?;
    r.sections.push(Section::kv(
        Some(p.team.name.clone()),
        vec![
            ("Id", p.team.id.clone()),
            ("Nationality", opt(p.team.nationality.clone())),
            ("Info", opt(p.team.url.clone())),
            ("Season", p.season.to_string()),
            ("Position", opt(p.position)),
            ("Points", p.points.map(points).unwrap_or_default()),
            ("Wins", opt(p.wins)),
        ],
    ));
    let rows = p
        .drivers
        .iter()
        .map(|d| {
            vec![
                opt(d.code.clone()),
                driver_name(d),
                d.id.clone(),
                opt(d.nationality.clone()),
            ]
        })
        .collect();
    r.sections.push(Section::table(
        Some(format!("{} drivers", p.season)),
        vec![
            col("code", "Code"),
            col("driver", "Driver"),
            col("driver_id", "Id"),
            col("nationality", "Nationality"),
        ],
        rows,
    ));
    r.csv = Some(1);
    Ok(r)
}

pub fn circuit(e: &Engine, sel: &str) -> Result<Report> {
    let (mut r, p) = Report::new("circuit", e.circuit(sel)?, e.now())?;
    let c = &p.circuit;
    r.sections.push(Section::kv(
        Some(c.name.clone()),
        vec![
            ("Id", c.id.clone()),
            ("Location", format!("{}, {}", c.locality, c.country)),
            (
                "Coordinates",
                match (c.lat, c.long) {
                    (Some(a), Some(b)) => format!("{a}, {b}"),
                    _ => String::new(),
                },
            ),
            ("Races held", p.winners.len().to_string()),
            ("Info", opt(c.url.clone())),
        ],
    ));
    let rows = p
        .winners
        .iter()
        .map(|w| {
            vec![
                w.event.season.to_string(),
                w.event.name.clone(),
                driver_name(&w.driver),
                w.driver.id.clone(),
                w.team.name.clone(),
                opt(w.grid),
                w.pole_start.as_ref().map(driver_name).unwrap_or_default(),
                opt(w.pole_start.as_ref().map(|d| d.id.clone())),
            ]
        })
        .collect();
    r.sections.push(Section::table(
        Some("Winners".into()),
        vec![
            num("season", "Season"),
            col("event", "Grand Prix"),
            col("driver", "Winner"),
            csv_only("driver_id"),
            col("team", "Team"),
            num("grid", "Grid"),
            col("pole_start", "Started P1"),
            csv_only("pole_start_id"),
        ],
        rows,
    ));
    r.csv = Some(1);
    Ok(r)
}

fn career_sections(r: &mut Report, t: &CareerTotals, seasons: &[SeasonRecord], with_teams: bool) {
    r.sections.push(Section::kv(
        Some("Career".into()),
        vec![
            ("Seasons", t.seasons.to_string()),
            ("Titles", t.titles.to_string()),
            ("Entries", t.entries.to_string()),
            ("Wins", t.wins.to_string()),
            ("Podiums", t.podiums.to_string()),
            ("Pole starts", t.pole_starts.to_string()),
        ],
    ));
    let rows = seasons
        .iter()
        .map(|s| {
            let mut row = vec![
                s.season.to_string(),
                opt(s.position),
                s.points.map(points).unwrap_or_default(),
                opt(s.wins),
            ];
            if with_teams {
                row.push(teams(&s.teams));
            }
            row
        })
        .collect();
    let mut cols = vec![
        num("season", "Season"),
        num("position", "Pos"),
        num("points", "Points"),
        num("wins", "Wins"),
    ];
    if with_teams {
        cols.push(col("teams", "Team"));
    }
    r.sections
        .push(Section::table(Some("By season".into()), cols, rows));
    r.csv = Some(1);
}

pub fn driver_career(e: &Engine, sel: &str, season: SeasonSel) -> Result<Report> {
    let (mut r, c) = Report::new("driver.career", e.driver_career(sel, season)?, e.now())?;
    r.sections.push(Section::kv(
        Some(driver_name(&c.driver)),
        vec![
            ("Id", c.driver.id.clone()),
            ("Nationality", opt(c.driver.nationality.clone())),
        ],
    ));
    career_sections(&mut r, &c.totals, &c.seasons, true);
    Ok(r)
}

pub fn team_career(e: &Engine, sel: &str, season: SeasonSel) -> Result<Report> {
    let (mut r, c) = Report::new("team.career", e.team_career(sel, season)?, e.now())?;
    r.sections.push(Section::kv(
        Some(c.team.name.clone()),
        vec![
            ("Id", c.team.id.clone()),
            ("Nationality", opt(c.team.nationality.clone())),
        ],
    ));
    career_sections(&mut r, &c.totals, &c.seasons, false);
    Ok(r)
}

pub fn compare(e: &Engine, a: &str, b: &str, season: SeasonSel) -> Result<Report> {
    let (mut r, c) = Report::new("compare", e.compare(a, b, season)?, e.now())?;
    let (ca, cb) = (opt(c.a.driver.code.clone()), opt(c.b.driver.code.clone()));
    let pair = |f: fn(&H2hDriver) -> String| format!("{} – {}", f(&c.a), f(&c.b));
    r.sections.push(Section::kv(
        Some(format!(
            "{} season: {} vs {}",
            c.season,
            driver_name(&c.a.driver),
            driver_name(&c.b.driver)
        )),
        vec![
            ("Championship", pair(|d| opt(d.position))),
            ("Points", pair(|d| d.points.map(points).unwrap_or_default())),
            ("Wins", pair(|d| d.wins.to_string())),
            ("Podiums", pair(|d| d.podiums.to_string())),
            ("Finished ahead", pair(|d| d.races_ahead.to_string())),
            ("Qualified ahead", pair(|d| d.qualifying_ahead.to_string())),
        ],
    ));
    let side = |x: &Option<H2hEntry>| match x {
        Some(x) => [opt(x.qualifying), opt(x.grid), x.position_text.clone()],
        None => Default::default(),
    };
    let rows = c
        .races
        .iter()
        .map(|race| {
            let mut row = vec![race.event.round.to_string(), race.event.name.clone()];
            row.extend(side(&race.a));
            row.extend(side(&race.b));
            row
        })
        .collect();
    r.sections.push(Section::table(
        Some(format!("Race by race ({ca} | {cb})")),
        vec![
            num("round", "Rd"),
            col("event", "Grand Prix"),
            num("a_qualifying", "Q"),
            num("a_grid", "Grid"),
            num("a_finish", "Fin"),
            num("b_qualifying", "Q"),
            num("b_grid", "Grid"),
            num("b_finish", "Fin"),
        ],
        rows,
    ));
    r.csv = Some(1);
    Ok(r)
}

pub fn records(e: &Engine, kind: RecordKind, teams: bool, limit: usize) -> Result<Report> {
    let (mut r, rec) = Report::new(
        "records",
        e.records(kind, teams, (limit > 0).then_some(limit))?,
        e.now(),
    )?;
    let what = match kind {
        RecordKind::Wins => "Wins",
        RecordKind::PoleStarts => "Pole starts",
        RecordKind::Podiums => "Podiums",
    };
    let rows = rec
        .entries
        .iter()
        .map(|x| {
            vec![
                x.rank.to_string(),
                x.name.clone(),
                x.id.clone(),
                x.count.to_string(),
            ]
        })
        .collect();
    r.sections.push(Section::table(
        Some(format!(
            "All-time {}{}",
            what.to_lowercase(),
            if teams { " by team" } else { "" }
        )),
        vec![
            num("rank", "#"),
            col("name", if teams { "Team" } else { "Driver" }),
            csv_only("id"),
            num("count", what),
        ],
        rows,
    ));
    r.csv = Some(0);
    Ok(r)
}

pub fn laps(e: &Engine, driver: &str, event: &Option<String>, season: SeasonSel) -> Result<Report> {
    let (mut r, l) = Report::new("laps", e.laps(driver, season, &event_sel(event))?, e.now())?;
    let rows = l
        .laps
        .iter()
        .map(|x| {
            vec![
                x.lap.to_string(),
                opt(x.position),
                x.time_ms.map(duration_ms).unwrap_or_default(),
                opt(x.time_ms),
            ]
        })
        .collect();
    r.sections.push(Section::table(
        Some(format!(
            "{} {} · Round {} · {} laps",
            l.event.season,
            l.event.name,
            l.event.round,
            driver_name(&l.driver)
        )),
        vec![
            num("lap", "Lap"),
            num("position", "Pos"),
            num("time", "Time"),
            csv_only("time_ms"),
        ],
        rows,
    ));
    r.csv = Some(0);
    Ok(r)
}

pub fn pitstops(e: &Engine, event: &Option<String>, season: SeasonSel) -> Result<Report> {
    let (mut r, p) = Report::new("pitstops", e.pit_stops(season, &event_sel(event))?, e.now())?;
    let rows = p
        .entries
        .iter()
        .map(|x| {
            vec![
                x.lap.to_string(),
                opt(x.driver.code.clone()),
                driver_name(&x.driver),
                x.driver.id.clone(),
                x.stop.to_string(),
                x.duration_ms.map(duration_ms).unwrap_or_default(),
                opt(x.duration_ms),
            ]
        })
        .collect();
    r.sections.push(Section::table(
        Some(format!(
            "{} {} · Round {} · Pit stops",
            p.event.season, p.event.name, p.event.round
        )),
        vec![
            num("lap", "Lap"),
            col("code", "Code"),
            col("driver", "Driver"),
            csv_only("driver_id"),
            num("stop", "Stop"),
            num("duration", "Duration"),
            csv_only("duration_ms"),
        ],
        rows,
    ));
    r.csv = Some(0);
    Ok(r)
}
