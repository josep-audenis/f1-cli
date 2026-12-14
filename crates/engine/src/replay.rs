//! Historical replay: the state of a race or sprint at any moment, computed from cached
//! session data. Pure and deterministic: the same data and time give the same frame.

use jiff::{SignedDuration, Timestamp};

use crate::model::{
    Driver, EventRef, Lap, RaceControlMessage, ReplayCar, ReplayFrame, SessionKind, WeatherSample,
};

/// What frame values mean. Shipped with every `ReplayFrame` output.
pub const METHOD: &[&str] = &[
    "Running order is OpenF1 position data at the frame time.",
    "Gaps are measured at the timing line, from lap start times and lap durations, so they update once per lap. OpenF1 lap start times are approximate: gaps are good to about 0.2 s (Monza 2025: 19.03 s here against an official 19.21 s). Use `f1 gaps` for published intervals.",
    "An interval is omitted when running order and the latest crossings disagree, e.g. just after a pass or a pit stop.",
    "Pit stops count pit-out laps.",
];

/// How many race control messages a frame carries.
const RC_LINES: usize = 10;

/// One car's laps and the time each lap ended.
pub struct CarLaps {
    pub number: u32,
    pub driver: Option<Driver>,
    /// Sorted by lap.
    pub laps: Vec<Lap>,
    /// End of each lap in `laps`: start plus lap time, else the next lap's start.
    ends: Vec<Option<Timestamp>>,
}

impl CarLaps {
    pub fn new(number: u32, driver: Option<Driver>, laps: Vec<Lap>) -> Self {
        let ends = (0..laps.len())
            .map(|i| {
                let l = &laps[i];
                l.start
                    .zip(l.time_ms)
                    .map(|(s, ms)| s + SignedDuration::from_millis(ms as i64))
                    .or_else(|| laps.get(i + 1).and_then(|n| n.start))
            })
            .collect();
        CarLaps {
            number,
            driver,
            laps,
            ends,
        }
    }

    /// Laps completed by `t`.
    fn completed(&self, t: Timestamp) -> usize {
        self.ends
            .iter()
            .take_while(|e| e.is_some_and(|e| e <= t))
            .count()
    }

    /// When lap number `lap` ended.
    fn end_of(&self, lap: u32) -> Option<Timestamp> {
        let i = self.laps.iter().position(|l| l.lap == lap)?;
        self.ends[i]
    }
}

/// Everything needed to replay a session.
pub struct Replay {
    pub event: EventRef,
    pub session: SessionKind,
    pub cars: Vec<CarLaps>,
    /// (time, car number, position), oldest first.
    pub positions: Vec<(Timestamp, u32, u32)>,
    /// Oldest first.
    pub race_control: Vec<RaceControlMessage>,
    /// Oldest first.
    pub weather: Vec<WeatherSample>,
}

impl Replay {
    /// Start of lap 1 (the earliest lap start).
    pub fn start(&self) -> Option<Timestamp> {
        self.cars.iter().filter_map(|c| c.laps.first()?.start).min()
    }

    /// When the last lap ended.
    pub fn end(&self) -> Option<Timestamp> {
        self.cars
            .iter()
            .flat_map(|c| c.ends.iter().flatten())
            .max()
            .copied()
    }

    pub fn total_laps(&self) -> u32 {
        self.cars
            .iter()
            .flat_map(|c| c.laps.last())
            .map(|l| l.lap)
            .max()
            .unwrap_or(0)
    }

    /// The moment just before the leader finishes lap `lap + 1`, when every car on the
    /// lead lap has completed `lap`. The end of the session for the last lap.
    pub fn time_after_lap(&self, lap: u32) -> Option<Timestamp> {
        self.cars
            .iter()
            .filter_map(|c| c.end_of(lap + 1))
            .min()
            .map(|t| t - SignedDuration::from_millis(1))
            .or_else(|| (lap >= self.total_laps()).then(|| self.end()).flatten())
    }

    pub fn frame(&self, t: Timestamp, method: bool) -> ReplayFrame {
        let done: Vec<usize> = self.cars.iter().map(|c| c.completed(t)).collect();
        // Leader: most laps completed, then earliest crossing.
        let leader = (0..self.cars.len()).max_by_key(|&i| {
            let end = done[i]
                .checked_sub(1)
                .and_then(|k| self.cars[i].ends[k])
                .map(std::cmp::Reverse);
            (done[i], end)
        });
        let mut cars: Vec<ReplayCar> = self
            .cars
            .iter()
            .zip(&done)
            .map(|(c, &n)| {
                let last = n.checked_sub(1).map(|k| &c.laps[k]);
                let crossing = n.checked_sub(1).and_then(|k| c.ends[k]);
                let (gap, down) = match (last, crossing, leader.map(|i| &self.cars[i])) {
                    (Some(l), Some(at), Some(lead)) => {
                        let gap = lead
                            .end_of(l.lap)
                            .map(|x| (at - x).as_millis().max(0) as u64);
                        // Leader crossings after this lap but before this car crossed.
                        let down = lead
                            .laps
                            .iter()
                            .zip(&lead.ends)
                            .filter(|(x, e)| x.lap > l.lap && e.is_some_and(|e| e < at))
                            .count() as u32;
                        if down > 0 {
                            (None, Some(down))
                        } else {
                            (gap, None)
                        }
                    }
                    _ => (None, None),
                };
                // Tyre of the lap in progress, else of the last lap.
                let now = c.laps.get(n).or(last);
                ReplayCar {
                    position: self
                        .positions
                        .iter()
                        .take_while(|p| p.0 <= t)
                        .filter(|p| p.1 == c.number)
                        .last()
                        .map(|p| p.2),
                    car_number: c.number,
                    driver: c.driver.clone(),
                    laps_completed: n as u32,
                    gap_to_leader_ms: gap,
                    laps_down: down,
                    interval_ms: None,
                    last_lap_ms: last.and_then(|l| l.time_ms),
                    best_lap_ms: c.laps[..n].iter().filter_map(|l| l.time_ms).min(),
                    compound: now.and_then(|l| l.compound.clone()),
                    tyre_age: now.and_then(|l| l.tyre_age),
                    pit_stops: c
                        .laps
                        .iter()
                        .take(n + 1)
                        .filter(|l| l.lap > 1 && l.pit_out_lap == Some(true))
                        .filter(|l| l.start.is_some_and(|s| s <= t))
                        .count() as u32,
                }
            })
            .collect();
        cars.sort_by_key(|c| {
            (
                c.position.unwrap_or(u32::MAX),
                std::cmp::Reverse(c.laps_completed),
                c.gap_to_leader_ms,
                c.car_number,
            )
        });
        for i in 1..cars.len() {
            let ahead = cars[i - 1].gap_to_leader_ms;
            cars[i].interval_ms = cars[i]
                .gap_to_leader_ms
                .zip(ahead)
                .and_then(|(a, b)| a.checked_sub(b));
        }
        let lap = leader
            .map_or(0, |i| done[i] as u32 + 1)
            .clamp(1, self.total_laps().max(1));
        let rc: Vec<_> = self
            .race_control
            .iter()
            .take_while(|m| m.time <= t)
            .collect();
        ReplayFrame {
            event: self.event.clone(),
            session: self.session,
            time: t,
            lap,
            total_laps: self.total_laps(),
            cars,
            race_control: rc[rc.len().saturating_sub(RC_LINES)..]
                .iter()
                .map(|m| (*m).clone())
                .collect(),
            weather: self
                .weather
                .iter()
                .take_while(|w| w.time <= t)
                .last()
                .cloned(),
            method: if method {
                METHOD.iter().map(|s| s.to_string()).collect()
            } else {
                Vec::new()
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::EventRef;

    fn ts(s: i64) -> Timestamp {
        Timestamp::from_second(1_000_000 + s).unwrap()
    }

    /// A car whose laps start at the given seconds and take `lap_s` each.
    fn car(number: u32, starts: &[i64], lap_s: u64) -> CarLaps {
        let laps = starts
            .iter()
            .enumerate()
            .map(|(i, &s)| Lap {
                start: Some(ts(s)),
                pit_out_lap: Some(i == 2),
                ..Lap::basic(i as u32 + 1, None, Some(lap_s * 1000))
            })
            .collect();
        CarLaps::new(number, None, laps)
    }

    fn replay() -> Replay {
        Replay {
            event: EventRef {
                season: 2099,
                round: 1,
                name: "Fake Grand Prix".into(),
                circuit_id: "fake".into(),
                date: jiff::civil::date(2099, 1, 1),
            },
            session: SessionKind::Race,
            // Car 1: 100 s laps. Car 2: 2 s behind after lap 1, then 110 s laps.
            // Car 3: 290 s laps; car 1 finishes lap 2 before car 3 finishes lap 1.
            cars: vec![
                car(1, &[0, 100, 200, 300], 100),
                car(2, &[0, 102, 212, 322], 110),
                car(3, &[0], 290),
            ],
            positions: vec![(ts(0), 1, 1), (ts(0), 2, 2), (ts(0), 3, 3)],
            race_control: Vec::new(),
            weather: Vec::new(),
        }
    }

    #[test]
    fn frame_gaps_and_laps_down() {
        let r = replay();
        assert_eq!(
            (r.start(), r.end(), r.total_laps()),
            (Some(ts(0)), Some(ts(432)), 4)
        );
        // Just before the leader ends lap 3: everyone on the lead lap has done lap 2.
        let t = r.time_after_lap(2).unwrap();
        assert_eq!(t, ts(300) - SignedDuration::from_millis(1));
        let f = r.frame(t, false);
        assert_eq!(f.lap, 3);
        let [a, b, c] = &f.cars[..] else { panic!() };
        assert_eq!(
            (a.car_number, a.laps_completed, a.gap_to_leader_ms),
            (1, 2, Some(0))
        );
        // Car 2 crossed lap 2 at 212 s, car 1 at 200 s.
        assert_eq!(
            (b.gap_to_leader_ms, b.interval_ms),
            (Some(12_000), Some(12_000))
        );
        // Car 3 finished lap 1 at 290 s, after the leader's lap 2 (200 s): one lap down.
        assert_eq!(
            (c.laps_completed, c.gap_to_leader_ms, c.laps_down),
            (1, None, Some(1))
        );
        // Lap 3 is a pit-out lap; cars 1 and 2 have started it, car 3 has not.
        assert_eq!((a.pit_stops, b.pit_stops, c.pit_stops), (1, 1, 0));
        // Before car 3 crosses the line it has no gap.
        let f = r.frame(ts(250), false);
        let c = f.cars.iter().find(|c| c.car_number == 3).unwrap();
        assert_eq!(
            (c.laps_completed, c.gap_to_leader_ms, c.laps_down),
            (0, None, None)
        );
        // The final lap: frame at the end.
        assert_eq!(r.time_after_lap(4), r.end());
        assert_eq!(r.frame(r.end().unwrap(), false).lap, 4);
    }
}
