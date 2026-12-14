//! `f1 dashboard`: the next weekend, the last race and both championships on one screen.
//! Loading and drawing are separate so drawing is tested on a `TestBackend`.

use std::time::Duration;

use anyhow::Result;
use f1_cli_engine::model::{ConstructorStandings, DriverStandings, Event, RaceKind, RaceResults};
use f1_cli_engine::{Engine, EventSel, SeasonSel};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use ratatui::Frame;
use ratatui::crossterm::event::{self, Event as TermEvent, KeyCode, KeyEventKind};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, Paragraph, Row, Table};

use crate::output::{duration_ms, points};

/// Each panel keeps its own error, so one missing piece does not blank the screen.
pub struct Dash {
    pub next: Result<Option<Event>, String>,
    pub last: Result<RaceResults, String>,
    pub drivers: Result<DriverStandings, String>,
    pub teams: Result<ConstructorStandings, String>,
}

pub fn load(e: &Engine) -> Dash {
    let s = SeasonSel::Default;
    Dash {
        next: e.next_event().map(|x| x.data).map_err(|x| x.to_string()),
        last: e
            .race_results(s, &EventSel::Last, RaceKind::Race)
            .map(|x| x.data)
            .map_err(|x| x.to_string()),
        drivers: e
            .driver_standings(s, None)
            .map(|x| x.data)
            .map_err(|x| x.to_string()),
        teams: e
            .constructor_standings(s, None)
            .map(|x| x.data)
            .map_err(|x| x.to_string()),
    }
}

pub fn run(e: &Engine) -> Result<()> {
    let d = load(e);
    let tz = TimeZone::system();
    let mut term = ratatui::init();
    let out = loop {
        // Redrawn every second for the countdown.
        if let Err(x) = term.draw(|f| draw(f, &d, e.now(), &tz)) {
            break Err(x.into());
        }
        match event::poll(Duration::from_secs(1)) {
            Err(x) => break Err(x.into()),
            Ok(true) => match event::read() {
                Err(x) => break Err(x.into()),
                Ok(TermEvent::Key(k))
                    if k.kind == KeyEventKind::Press
                        && matches!(k.code, KeyCode::Char('q') | KeyCode::Esc) =>
                {
                    break Ok(());
                }
                Ok(_) => {}
            },
            Ok(false) => {}
        }
    };
    ratatui::restore();
    out
}

fn bold() -> Style {
    Style::new().add_modifier(Modifier::BOLD)
}

/// "in 3d 4h", "in 2h 5m", "in 12m".
fn countdown(now: Timestamp, t: Timestamp) -> String {
    let m = (t.as_second() - now.as_second()).max(0) / 60;
    match (m / 1440, m / 60 % 24, m % 60) {
        (0, 0, m) => format!("in {m}m"),
        (0, h, m) => format!("in {h}h {m}m"),
        (d, h, _) => format!("in {d}d {h}h"),
    }
}

fn error(f: &mut Frame, area: Rect, title: &str, msg: &str) {
    f.render_widget(
        Paragraph::new(msg.to_owned()).block(Block::bordered().title(format!(" {title} "))),
        area,
    );
}

pub fn draw(f: &mut Frame, d: &Dash, now: Timestamp, tz: &TimeZone) {
    let [head, top, bottom, foot] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(13),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(f.area());
    f.render_widget(
        Line::from(format!(
            " f1 dashboard · {}",
            now.to_zoned_datetime(tz.clone())
                .strftime("%a %Y-%m-%d %H:%M %Z")
        ))
        .style(bold()),
        head,
    );
    let [next, last] =
        Layout::horizontal([Constraint::Percentage(50), Constraint::Min(0)]).areas(top);
    let [drivers, teams] =
        Layout::horizontal([Constraint::Percentage(55), Constraint::Min(0)]).areas(bottom);

    match &d.next {
        Err(m) => error(f, next, "Next", m),
        Ok(None) => error(f, next, "Next", "No upcoming event is published yet."),
        Ok(Some(e)) => {
            let mut lines = vec![
                Line::from(format!("{} · Round {}", e.name, e.round)).style(bold()),
                Line::from(format!(
                    "{}, {}, {}",
                    e.circuit.name, e.circuit.locality, e.circuit.country
                )),
                Line::from(""),
            ];
            let upcoming = e.sessions.iter().find(|s| s.start.is_some_and(|t| t > now));
            lines.extend(e.sessions.iter().map(|s| {
                let when = s.start.map_or_else(
                    || s.date.to_string(),
                    |t| {
                        t.to_zoned_datetime(tz.clone())
                            .strftime("%a %d %b %H:%M")
                            .to_string()
                    },
                );
                let mark = match (upcoming, s.start) {
                    (Some(u), Some(t)) if u.start == Some(t) => {
                        format!("  ← {}", countdown(now, t))
                    }
                    _ => String::new(),
                };
                Line::from(format!("{:<17} {when}{mark}", s.kind.label()))
            }));
            f.render_widget(
                Paragraph::new(lines).block(Block::bordered().title(" Next ")),
                next,
            );
        }
    }

    match &d.last {
        Err(m) => error(f, last, "Last race", m),
        Ok(r) => {
            let rows = r.entries.iter().take(10).map(|x| {
                Row::new([
                    x.position_text.clone(),
                    x.driver
                        .code
                        .clone()
                        .unwrap_or_else(|| x.driver.family_name.clone()),
                    x.team.name.clone(),
                    x.time_text
                        .clone()
                        .or_else(|| x.time_ms.map(duration_ms))
                        .unwrap_or_else(|| x.status.clone()),
                    points(x.points),
                ])
            });
            f.render_widget(
                Table::new(
                    rows,
                    [
                        Constraint::Length(3),
                        Constraint::Length(4),
                        Constraint::Min(10),
                        Constraint::Length(12),
                        Constraint::Length(3),
                    ],
                )
                .block(
                    Block::bordered()
                        .title(format!(" Last race: {} {} ", r.event.season, r.event.name)),
                ),
                last,
            );
        }
    }

    match &d.drivers {
        Err(m) => error(f, drivers, "Drivers", m),
        Ok(s) => {
            let rows = s.entries.iter().map(|x| {
                Row::new([
                    x.position_text.clone(),
                    x.driver.full_name(),
                    x.teams.last().map(|t| t.name.clone()).unwrap_or_default(),
                    points(x.points),
                    x.wins.to_string(),
                ])
            });
            f.render_widget(
                Table::new(
                    rows,
                    [
                        Constraint::Length(3),
                        Constraint::Min(16),
                        Constraint::Min(12),
                        Constraint::Length(5),
                        Constraint::Length(4),
                    ],
                )
                .header(Row::new(["Pos", "Driver", "Team", "Pts", "Wins"]).style(bold()))
                .block(
                    Block::bordered()
                        .title(format!(" Drivers {} · after round {} ", s.season, s.round)),
                ),
                drivers,
            );
        }
    }

    match &d.teams {
        Err(m) => error(f, teams, "Constructors", m),
        Ok(s) => {
            let rows = s.entries.iter().map(|x| {
                Row::new([
                    x.position_text.clone(),
                    x.team.name.clone(),
                    points(x.points),
                    x.wins.to_string(),
                ])
            });
            f.render_widget(
                Table::new(
                    rows,
                    [
                        Constraint::Length(3),
                        Constraint::Min(12),
                        Constraint::Length(5),
                        Constraint::Length(4),
                    ],
                )
                .header(Row::new(["Pos", "Team", "Pts", "Wins"]).style(bold()))
                .block(Block::bordered().title(format!(" Constructors {} ", s.season))),
                teams,
            );
        }
    }
    f.render_widget(Line::from(" q quit"), foot);
}

#[cfg(test)]
mod tests {
    use super::*;
    use f1_cli_engine::model::{Circuit, Session, SessionKind};
    use f1_cli_engine::{EngineConfig, NetworkMode};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    #[test]
    fn countdowns() {
        let t = |s: i64| Timestamp::from_second(s).unwrap();
        assert_eq!(countdown(t(0), t(12 * 60 + 59)), "in 12m");
        assert_eq!(countdown(t(0), t(2 * 3600 + 5 * 60)), "in 2h 5m");
        assert_eq!(
            countdown(t(0), t(3 * 86400 + 4 * 3600 + 59 * 60)),
            "in 3d 4h"
        );
        assert_eq!(countdown(t(10), t(0)), "in 0m");
    }

    /// Obviously fake upcoming event; the other panels show their error text.
    #[test]
    fn draws_panels_and_countdown() {
        let at = |s: &str| s.parse::<Timestamp>().unwrap();
        let session = |kind, t: &str| Session {
            kind,
            date: at(t).to_zoned_datetime(TimeZone::UTC).date(),
            start: Some(at(t)),
        };
        let d = Dash {
            next: Ok(Some(Event {
                season: 2099,
                round: 1,
                name: "Fake Grand Prix".into(),
                circuit: Circuit {
                    id: "fake".into(),
                    name: "Fake Ring".into(),
                    locality: "Nowhere".into(),
                    country: "Fakeland".into(),
                    lat: None,
                    long: None,
                    url: None,
                },
                date: jiff::civil::date(2099, 1, 3),
                start: Some(at("2099-01-03T14:00:00Z")),
                sprint_weekend: false,
                sessions: vec![
                    session(SessionKind::Qualifying, "2099-01-02T15:00:00Z"),
                    session(SessionKind::Race, "2099-01-03T14:00:00Z"),
                ],
                url: None,
            })),
            last: Err("no race yet".into()),
            drivers: Err("no standings yet".into()),
            teams: Err("no standings yet".into()),
        };
        let mut t = Terminal::new(TestBackend::new(100, 20)).unwrap();
        t.draw(|f| draw(f, &d, at("2099-01-02T12:00:00Z"), &TimeZone::UTC))
            .unwrap();
        insta::assert_snapshot!(t.backend().to_string());
    }

    /// Loading from the recorded fixtures (offline) fills every panel.
    #[test]
    fn loads_from_fixtures() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
        let mut cfg = EngineConfig::new(dir, "f1-cli-test");
        cfg.network = NetworkMode::Offline;
        cfg.now = Some("2026-12-14T12:00:00Z".parse().unwrap());
        let d = load(&Engine::new(cfg).unwrap());
        assert!(matches!(d.next, Ok(None)));
        assert_eq!(d.last.unwrap().event.season, 2026);
        assert!(!d.drivers.unwrap().entries.is_empty());
        assert!(!d.teams.unwrap().entries.is_empty());
    }
}
