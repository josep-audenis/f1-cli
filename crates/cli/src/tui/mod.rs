//! Interactive replay (ratatui). Drawing is a pure function of a frame and the view state,
//! so it is tested on a `TestBackend` buffer; only `run` touches the real terminal.

pub mod dashboard;

use std::time::{Duration, Instant};

use anyhow::Result;
use f1_cli_engine::model::ReplayFrame;
use f1_cli_engine::replay::Replay;
use jiff::{SignedDuration, Timestamp};
use ratatui::Frame;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::symbols::Marker;
use ratatui::text::Line;
use ratatui::widgets::canvas::{Canvas, Points};
use ratatui::widgets::{Block, Paragraph, Row, Table, TableState};

use crate::commands::tower_cells;
use crate::output::{duration_ms, opt};

/// Playback speeds, in times real time.
const SPEEDS: [u32; 7] = [1, 2, 5, 10, 20, 50, 100];
const DEFAULT_SPEED: usize = 3;

/// What the map panel draws: the reference lap's path and labelled car dots.
pub struct Map {
    pub outline: Vec<(f64, f64)>,
    /// (label, x, y, selected).
    pub cars: Vec<(String, f64, f64, bool)>,
}

/// The map for a frame: estimated car positions, labelled with driver codes.
fn map(r: &Replay, fr: &ReplayFrame, outline: &[(f64, f64)], selected: usize) -> Option<Map> {
    if outline.is_empty() {
        return None;
    }
    let chosen = fr.cars.get(selected).map(|c| c.car_number);
    let cars = r
        .car_positions(fr.time)
        .into_iter()
        .map(|(n, x, y)| {
            let label = fr
                .cars
                .iter()
                .find(|c| c.car_number == n)
                .map_or_else(|| format!("#{n}"), |c| tower_cells(c)[1].clone());
            (label, x, y, chosen == Some(n))
        })
        .collect();
    Some(Map {
        outline: outline.to_vec(),
        cars,
    })
}

pub struct View {
    pub time: Timestamp,
    pub speed: usize,
    pub paused: bool,
    pub selected: usize,
}

pub fn run(r: &Replay) -> Result<()> {
    let (Some(start), Some(end)) = (r.start(), r.end()) else {
        anyhow::bail!("no lap timing in this session");
    };
    let mut v = View {
        time: start,
        speed: DEFAULT_SPEED,
        paused: false,
        selected: 0,
    };
    let outline: Vec<(f64, f64)> = r
        .track
        .iter()
        .flat_map(|t| t.points.iter().map(|p| (p.1, p.2)))
        .collect();
    let mut term = ratatui::init();
    let mut last = Instant::now();
    let out = loop {
        let frame = r.frame(v.time, false);
        let m = map(r, &frame, &outline, v.selected);
        if let Err(e) = term.draw(|f| draw(f, &frame, m.as_ref(), &v)) {
            break Err(e.into());
        }
        match event::poll(Duration::from_millis(100)) {
            Err(e) => break Err(e.into()),
            Ok(true) => match event::read() {
                Err(e) => break Err(e.into()),
                Ok(Event::Key(k)) if k.kind == KeyEventKind::Press => match k.code {
                    KeyCode::Char('q') | KeyCode::Esc => break Ok(()),
                    KeyCode::Char(' ') => v.paused = !v.paused,
                    KeyCode::Char('+') | KeyCode::Char('=') => {
                        v.speed = (v.speed + 1).min(SPEEDS.len() - 1)
                    }
                    KeyCode::Char('-') => v.speed = v.speed.saturating_sub(1),
                    KeyCode::Right => {
                        if let Some(t) = r.time_after_lap(frame.lap) {
                            v.time = t;
                        }
                    }
                    KeyCode::Left => {
                        v.time = match frame.lap.checked_sub(2) {
                            Some(l) if l > 0 => r.time_after_lap(l).unwrap_or(start),
                            _ => start,
                        }
                    }
                    KeyCode::Up => v.selected = v.selected.saturating_sub(1),
                    KeyCode::Down => v.selected = (v.selected + 1).min(frame.cars.len().max(1) - 1),
                    KeyCode::Home => v.time = start,
                    _ => {}
                },
                Ok(_) => {}
            },
            Ok(false) => {}
        }
        let now = Instant::now();
        if !v.paused {
            let step = now.duration_since(last).as_millis() as i64 * SPEEDS[v.speed] as i64;
            v.time = (v.time + SignedDuration::from_millis(step)).min(end);
        }
        last = now;
    };
    ratatui::restore();
    out
}

/// Bounds padded by 5% and widened so the track keeps its shape: a terminal cell is about
/// twice as tall as it is wide.
fn bounds(pts: &[(f64, f64)], area: Rect) -> ([f64; 2], [f64; 2]) {
    let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for &(x, y) in pts {
        (x0, x1, y0, y1) = (x0.min(x), x1.max(x), y0.min(y), y1.max(y));
    }
    let (w, h) = ((x1 - x0).max(1.0) * 1.1, (y1 - y0).max(1.0) * 1.1);
    let (cols, rows) = (area.width.max(1) as f64, area.height.max(1) as f64 * 2.0);
    // Units per cell-width needed on each axis; use the larger for both.
    let unit = (w / cols).max(h / rows);
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    (
        [cx - unit * cols / 2.0, cx + unit * cols / 2.0],
        [cy - unit * rows / 2.0, cy + unit * rows / 2.0],
    )
}

fn draw_map(f: &mut Frame, area: Rect, m: Option<&Map>) {
    let block = Block::bordered().title(" Track (estimated positions) ");
    let Some(m) = m else {
        f.render_widget(
            Paragraph::new("No location data for this session.").block(block),
            area,
        );
        return;
    };
    let (xb, yb) = bounds(&m.outline, block.inner(area));
    f.render_widget(
        Canvas::default()
            .block(block)
            .marker(Marker::Braille)
            .x_bounds(xb)
            .y_bounds(yb)
            .paint(|ctx| {
                ctx.draw(&Points {
                    coords: &m.outline,
                    color: ratatui::style::Color::DarkGray,
                });
                ctx.layer();
                for (label, x, y, chosen) in &m.cars {
                    let style = if *chosen {
                        Style::new().add_modifier(Modifier::REVERSED | Modifier::BOLD)
                    } else {
                        Style::new()
                    };
                    ctx.print(*x, *y, Line::styled(label.clone(), style));
                }
            }),
        area,
    );
}

pub fn draw(f: &mut Frame, fr: &ReplayFrame, m: Option<&Map>, v: &View) {
    let [head, body, foot] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(f.area());
    let clock = fr.time.strftime("%H:%M:%S UTC");
    f.render_widget(
        Line::from(format!(
            " {} {} · {} · Lap {}/{} · {clock} · {}x{}",
            fr.event.season,
            fr.event.name,
            fr.session.label(),
            fr.lap,
            fr.total_laps,
            SPEEDS[v.speed],
            if v.paused { " · paused" } else { "" }
        ))
        .style(Style::new().add_modifier(Modifier::BOLD)),
        head,
    );
    let [tower, side] =
        Layout::horizontal([Constraint::Length(74), Constraint::Min(20)]).areas(body);
    let rows = fr.cars.iter().map(|c| Row::new(tower_cells(c)));
    let table = Table::new(
        rows,
        [
            Constraint::Length(3),
            Constraint::Length(4),
            Constraint::Length(9),
            Constraint::Length(8),
            Constraint::Length(9),
            Constraint::Length(9),
            Constraint::Length(12),
            Constraint::Length(3),
            Constraint::Length(4),
        ],
    )
    .header(
        Row::new([
            "Pos", "Car", "Gap", "Int", "Last", "Best", "Tyre", "Age", "Pits",
        ])
        .style(Style::new().add_modifier(Modifier::BOLD)),
    )
    .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED))
    .block(Block::bordered().title(" Timing "));
    let mut state = TableState::default().with_selected(Some(v.selected));
    f.render_stateful_widget(table, tower, &mut state);

    let [track, rc, weather] = Layout::vertical([
        Constraint::Min(8),
        Constraint::Length(8),
        Constraint::Length(5),
    ])
    .areas(side);
    draw_map(f, track, m);
    let lines: Vec<Line> = fr
        .race_control
        .iter()
        .rev()
        .map(|m| {
            Line::from(format!(
                "{} L{} {}",
                m.time.strftime("%H:%M:%S"),
                opt(m.lap),
                m.message
            ))
        })
        .collect();
    f.render_widget(
        Paragraph::new(lines)
            .wrap(ratatui::widgets::Wrap { trim: true })
            .block(Block::bordered().title(" Race control (newest first) ")),
        rc,
    );
    let w = fr.weather.as_ref();
    f.render_widget(
        Paragraph::new(vec![
            Line::from(format!(
                "Air {} °C · Track {} °C",
                opt(w.and_then(|w| w.air_c)),
                opt(w.and_then(|w| w.track_c))
            )),
            Line::from(format!(
                "Rain {} · Wind {} m/s",
                opt(w.and_then(|w| w.rainfall)),
                opt(w.and_then(|w| w.wind_speed_ms))
            )),
            Line::from(format!(
                "Leader best {}",
                fr.cars
                    .first()
                    .and_then(|c| c.best_lap_ms)
                    .map(duration_ms)
                    .unwrap_or_default()
            )),
        ])
        .block(Block::bordered().title(" Weather ")),
        weather,
    );
    f.render_widget(
        Line::from(" space pause · +/- speed · ←/→ lap · ↑/↓ select · home restart · q quit"),
        foot,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use f1_cli_engine::model::{EventRef, ReplayCar, SessionKind};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    /// Obviously fake data: the layout is what is under test.
    fn frame() -> ReplayFrame {
        let car = |n: u32, pos: u32, gap: u64| ReplayCar {
            position: Some(pos),
            car_number: n,
            driver: None,
            laps_completed: 3,
            gap_to_leader_ms: Some(gap),
            laps_down: None,
            interval_ms: (gap > 0).then_some(1_500),
            last_lap_ms: Some(90_000 + gap),
            best_lap_ms: Some(89_000),
            compound: Some("FAKE".into()),
            tyre_age: Some(3),
            pit_stops: 0,
        };
        ReplayFrame {
            event: EventRef {
                season: 2099,
                round: 1,
                name: "Fake Grand Prix".into(),
                circuit_id: "fake".into(),
                date: jiff::civil::date(2099, 1, 1),
            },
            session: SessionKind::Race,
            time: "2099-01-01T12:00:00Z".parse().unwrap(),
            lap: 4,
            total_laps: 10,
            cars: vec![car(98, 1, 0), car(99, 2, 1_500)],
            race_control: Vec::new(),
            weather: None,
            method: Vec::new(),
        }
    }

    #[test]
    fn draws_tower_header_and_keys() {
        let mut t = Terminal::new(TestBackend::new(110, 26)).unwrap();
        let v = View {
            time: frame().time,
            speed: DEFAULT_SPEED,
            paused: true,
            selected: 1,
        };
        // A fake square track with two cars on it.
        let m = Map {
            outline: (0..40)
                .map(|i| {
                    let k = i as f64 / 10.0;
                    match i / 10 {
                        0 => (k * 100.0, 0.0),
                        1 => (100.0, (k - 1.0) * 100.0),
                        2 => ((3.0 - k) * 100.0, 100.0),
                        _ => (0.0, (4.0 - k) * 100.0),
                    }
                })
                .collect(),
            cars: vec![
                ("#98".into(), 100.0, 50.0, false),
                ("#99".into(), 0.0, 50.0, true),
            ],
        };
        t.draw(|f| draw(f, &frame(), Some(&m), &v)).unwrap();
        insta::assert_snapshot!(t.backend().to_string());
    }
}
