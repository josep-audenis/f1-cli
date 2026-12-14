//! Lap analysis: clean-lap filter, pace statistics and stint degradation slope.
//! Pure functions over model types; the engine fetches, this module computes.

use jiff::Timestamp;

use crate::model::{
    Driver, DriverPace, DriverSectors, Lap, RaceControlMessage, SectorTime, StintPace,
    TelemetrySample,
};

/// What sector numbers mean. Shipped with every `Sectors` output.
pub const SECTORS_METHOD: &[&str] = &[
    "Best sectors are the minimum over every lap with that sector timed, including pit-out laps, laps under safety car and laps later deleted for track limits.",
    "The ideal lap is the sum of the three best sectors, which may come from different laps.",
];

/// What gap numbers mean. Shipped with every `Gaps` output.
pub const GAPS_METHOD: &[&str] = &[
    "Gaps are OpenF1 intervals, published about every 4 s. Each lap shows the last published value at or before the lap's end (lap start plus lap time), so a value can be a few seconds old.",
    "A lapped car's gap is published in laps (laps_down), not seconds.",
];

/// What overtake numbers mean. Shipped with every `Overtakes` output.
pub const OVERTAKES_METHOD: &[&str] = &[
    "OpenF1 counts every position exchange between two cars: on-track passes, and changes from pit stops or post-race penalties. Its data may be incomplete.",
    "Overtakes are published for race and sprint sessions only.",
];

/// Best sectors, best lap and ideal lap of one driver.
pub fn driver_sectors(driver: Driver, laps: &[Lap]) -> DriverSectors {
    let best = |f: fn(&Lap) -> Option<u64>| {
        laps.iter()
            .filter_map(|l| {
                Some(SectorTime {
                    ms: f(l)?,
                    lap: l.lap,
                })
            })
            .min_by_key(|s| s.ms)
    };
    let (s1, s2, s3) = (
        best(|l| l.sector1_ms),
        best(|l| l.sector2_ms),
        best(|l| l.sector3_ms),
    );
    let lap = best(|l| l.time_ms);
    DriverSectors {
        driver,
        laps: laps.len() as u32,
        best_lap_ms: lap.map(|x| x.ms),
        best_lap: lap.map(|x| x.lap),
        sector1: s1,
        sector2: s2,
        sector3: s3,
        ideal_lap_ms: s1.zip(s2).zip(s3).map(|((a, b), c)| a.ms + b.ms + c.ms),
        top_speed_trap_kph: laps.iter().filter_map(|l| l.speed_trap_kph).max(),
    }
}

/// What telemetry values mean. Shipped with every `LapTelemetry` output.
pub const TELEMETRY_METHOD: &[&str] = &[
    "Samples are OpenF1 car_data at about 3.7 Hz, as published; values between samples are not interpolated.",
    "distance_m is integrated from speed (trapezoid rule) from the lap start. It drifts by about 1% over a lap, so two laps' distances differ slightly.",
    "delta_ms compares elapsed time at equal distance, interpolating the compared lap linearly between its samples. The compared lap's distances are scaled so both laps have the same length at the line.",
    "brake is on/off as published; drs_open means DRS codes 10, 12 or 14.",
];

/// Fills `elapsed_ms` and `distance_m`. The gap between the lap start and the first sample
/// is covered at the first sample's speed; a missing speed keeps the previous one.
pub fn integrate_distance(start: Timestamp, samples: &mut [TelemetrySample]) {
    let mut d = 0.0;
    let mut prev: Option<(Timestamp, f64)> = None;
    for x in samples.iter_mut() {
        let v = x
            .speed_kph
            .map(|k| k / 3.6)
            .or(prev.map(|p| p.1))
            .unwrap_or(0.0);
        let (t0, v0) = prev.unwrap_or((start, v));
        d += (v0 + v) / 2.0 * x.time.duration_since(t0).as_secs_f64().max(0.0);
        x.distance_m = d;
        x.elapsed_ms = x.time.duration_since(start).as_millis().max(0) as u64;
        prev = Some((x.time, v));
    }
}

/// Distance covered by the lap end: the last sample's distance plus its speed held to the line.
fn lap_length(s: &[TelemetrySample], lap_time_ms: u64) -> Option<f64> {
    let last = s.last()?;
    let rest = lap_time_ms.saturating_sub(last.elapsed_ms) as f64 / 1000.0;
    Some(last.distance_m + last.speed_kph.unwrap_or(0.0) / 3.6 * rest)
}

/// Sets `delta_ms` on each sample of `lap`: `other`'s elapsed time at the same distance
/// minus `lap`'s. With both lap times, `other`'s distances are first scaled to `lap`'s
/// length at the line, so the delta at the line equals the lap-time gap.
pub fn fill_delta(
    lap: &mut [TelemetrySample],
    lap_time_ms: Option<u64>,
    other: &[TelemetrySample],
    other_time_ms: Option<u64>,
) {
    let len = |s: &[TelemetrySample], t: Option<u64>| t.and_then(|t| lap_length(s, t));
    let other_len = len(other, other_time_ms);
    let scale = match (len(lap, lap_time_ms), other_len) {
        (Some(a), Some(b)) if b > 0.0 => a / b,
        _ => 1.0,
    };
    let mut points: Vec<(f64, f64)> = vec![(0.0, 0.0)];
    points.extend(
        other
            .iter()
            .map(|p| (p.distance_m * scale, p.elapsed_ms as f64)),
    );
    if let (Some(t), Some(l)) = (other_time_ms, other_len) {
        points.push((l * scale, t as f64)); // the line
    }
    for x in lap.iter_mut() {
        x.delta_ms =
            time_at(&points, x.distance_m).map(|t| (t - x.elapsed_ms as f64).round() as i64);
    }
}

/// Elapsed ms at distance `d`, linear between (distance, elapsed) points.
fn time_at(points: &[(f64, f64)], d: f64) -> Option<f64> {
    let mut prev: Option<(f64, f64)> = None;
    for &(dd, tt) in points {
        if dd >= d {
            return Some(match prev {
                Some((d0, t0)) if dd > d0 => t0 + (tt - t0) * (d - d0) / (dd - d0),
                _ => tt,
            });
        }
        prev = Some((dd, tt));
    }
    None
}

/// What the pace numbers mean and do not account for. Shipped with every `Pace` output.
pub const METHOD: &[&str] = &[
    "Clean laps exclude lap 1, pit-out and pit-in laps, laps under safety car, virtual safety car or red flag (from race control messages), and laps slower than 107% of the driver's fastest remaining lap.",
    "Lap times are not fuel-corrected. Fuel burn makes laps faster through a stint, so degradation slopes understate tyre wear.",
    "Traffic, blue flags, team orders and track evolution are not accounted for.",
    "Few clean laps mean wide uncertainty: read laps_clean, stdev_ms and slope_stderr_ms.",
];

/// Lap ranges (inclusive) run under safety car, virtual safety car or red flag.
pub fn neutralised_laps(msgs: &[RaceControlMessage]) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    let mut open: Option<u32> = None;
    for m in msgs {
        let Some(lap) = m.lap else { continue };
        let text = m.message.to_uppercase();
        if m.category == "SafetyCar" && text.contains("DEPLOYED") {
            open.get_or_insert(lap);
        } else if m.category == "SafetyCar"
            && (text.contains("IN THIS LAP") || text.contains("ENDING"))
        {
            out.push((open.take().unwrap_or(lap), lap));
        }
        if m.flag.as_deref() == Some("RED") {
            out.push((lap, lap + 1)); // the stopped lap and the restart lap
        }
    }
    if let Some(start) = open {
        out.push((start, u32::MAX)); // never withdrawn: neutralised to the end
    }
    out
}

/// Laps fit for pace comparison (see [`METHOD`]).
pub fn clean_laps<'a>(laps: &'a [Lap], neutral: &[(u32, u32)]) -> Vec<&'a Lap> {
    let pit_in = |l: &Lap| {
        laps.iter()
            .any(|n| n.lap == l.lap + 1 && n.pit_out_lap == Some(true))
    };
    let mut v: Vec<&Lap> = laps
        .iter()
        .filter(|l| {
            l.time_ms.is_some()
                && l.lap > 1
                && l.pit_out_lap != Some(true)
                && !pit_in(l)
                && !neutral.iter().any(|&(a, b)| (a..=b).contains(&l.lap))
        })
        .collect();
    if let Some(best) = v.iter().filter_map(|l| l.time_ms).min() {
        let cut = best * 107 / 100;
        v.retain(|l| l.time_ms.is_some_and(|t| t <= cut));
    }
    v
}

pub fn driver_pace(driver: Driver, laps: &[Lap], neutral: &[(u32, u32)]) -> DriverPace {
    let clean = clean_laps(laps, neutral);
    let times: Vec<u64> = clean.iter().filter_map(|l| l.time_ms).collect();
    let mut stint_ids: Vec<u32> = clean.iter().filter_map(|l| l.stint).collect();
    stint_ids.dedup();
    let stints = stint_ids
        .into_iter()
        .map(|id| {
            let laps: Vec<&&Lap> = clean.iter().filter(|l| l.stint == Some(id)).collect();
            let t: Vec<u64> = laps.iter().filter_map(|l| l.time_ms).collect();
            let xy: Vec<(f64, f64)> = laps
                .iter()
                .filter_map(|l| Some((l.tyre_age? as f64, l.time_ms? as f64)))
                .collect();
            let fit = ols(&xy);
            StintPace {
                stint: id,
                compound: laps.first().and_then(|l| l.compound.clone()),
                laps: t.len() as u32,
                median_ms: median(&t).unwrap_or_default(),
                slope_ms_per_lap: fit.map(|f| f.0),
                slope_stderr_ms: fit.map(|f| f.1),
            }
        })
        .collect();
    DriverPace {
        driver,
        laps_total: laps.len() as u32,
        laps_clean: times.len() as u32,
        best_ms: times.iter().min().copied(),
        median_ms: median(&times),
        mean_ms: (!times.is_empty())
            .then(|| (times.iter().sum::<u64>() as f64 / times.len() as f64).round() as u64),
        stdev_ms: stdev(&times),
        stints,
    }
}

fn median(v: &[u64]) -> Option<u64> {
    let mut v = v.to_vec();
    v.sort_unstable();
    let n = v.len();
    match n {
        0 => None,
        _ if n % 2 == 1 => Some(v[n / 2]),
        _ => Some((v[n / 2 - 1] + v[n / 2]).div_ceil(2)),
    }
}

fn stdev(v: &[u64]) -> Option<f64> {
    if v.len() < 2 {
        return None;
    }
    let n = v.len() as f64;
    let mean = v.iter().sum::<u64>() as f64 / n;
    let ss: f64 = v.iter().map(|&x| (x as f64 - mean).powi(2)).sum();
    Some((ss / (n - 1.0)).sqrt())
}

/// Least-squares slope and its standard error; needs 3+ points with varying x.
fn ols(xy: &[(f64, f64)]) -> Option<(f64, f64)> {
    let n = xy.len() as f64;
    if xy.len() < 3 {
        return None;
    }
    let (mx, my) = (
        xy.iter().map(|p| p.0).sum::<f64>() / n,
        xy.iter().map(|p| p.1).sum::<f64>() / n,
    );
    let sxx: f64 = xy.iter().map(|p| (p.0 - mx).powi(2)).sum();
    if sxx == 0.0 {
        return None;
    }
    let slope = xy.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum::<f64>() / sxx;
    let sse: f64 = xy
        .iter()
        .map(|p| (p.1 - my - slope * (p.0 - mx)).powi(2))
        .sum();
    Some((slope, (sse / (n - 2.0) / sxx).sqrt()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lap(n: u32, ms: u64, stint: u32, age: u32, pit_out: bool) -> Lap {
        Lap {
            pit_out_lap: Some(pit_out),
            stint: Some(stint),
            compound: Some("FAKE".into()),
            tyre_age: Some(age),
            ..Lap::basic(n, None, Some(ms))
        }
    }

    fn rc(lap: u32, category: &str, flag: Option<&str>, message: &str) -> RaceControlMessage {
        RaceControlMessage {
            time: jiff::Timestamp::UNIX_EPOCH,
            lap: Some(lap),
            category: category.into(),
            flag: flag.map(Into::into),
            scope: None,
            sector: None,
            car_number: None,
            message: message.into(),
        }
    }

    #[test]
    fn neutralised_ranges() {
        let msgs = [
            rc(5, "SafetyCar", None, "SAFETY CAR DEPLOYED"),
            rc(7, "SafetyCar", None, "SAFETY CAR IN THIS LAP"),
            rc(20, "SafetyCar", None, "VIRTUAL SAFETY CAR DEPLOYED"),
            rc(21, "SafetyCar", None, "VIRTUAL SAFETY CAR ENDING"),
            rc(30, "Flag", Some("RED"), "RED FLAG"),
            rc(40, "SafetyCar", None, "SAFETY CAR DEPLOYED"),
        ];
        assert_eq!(
            neutralised_laps(&msgs),
            [(5, 7), (20, 21), (30, 31), (40, u32::MAX)]
        );
    }

    #[test]
    fn clean_filter_and_stint_slope() {
        // Fake stint: lap 1 (excluded), laps 2-6 at +100 ms per lap, in-lap 7, out-lap 8,
        // a 115% lap 9 (excluded by 107%), lap 10 under safety car.
        let mut laps: Vec<Lap> = vec![lap(1, 95_000, 1, 0, false)];
        for n in 2..=6 {
            laps.push(lap(n, 80_000 + 100 * u64::from(n), 1, n - 1, false));
        }
        laps.extend([
            lap(7, 99_000, 1, 6, false),
            lap(8, 99_000, 2, 0, true),
            lap(9, 92_000, 2, 1, false),
            lap(10, 80_100, 2, 2, false),
        ]);
        let clean: Vec<u32> = clean_laps(&laps, &[(10, 10)])
            .iter()
            .map(|l| l.lap)
            .collect();
        assert_eq!(clean, [2, 3, 4, 5, 6]);

        let d = driver_pace(fake_driver(), &laps, &[(10, 10)]);
        assert_eq!((d.laps_total, d.laps_clean), (10, 5));
        assert_eq!(
            (d.best_ms, d.median_ms, d.mean_ms),
            (Some(80_200), Some(80_400), Some(80_400))
        );
        let s = &d.stints[0];
        assert_eq!((s.stint, s.laps), (1, 5));
        assert!((s.slope_ms_per_lap.unwrap() - 100.0).abs() < 1e-9);
        assert!(s.slope_stderr_ms.unwrap() < 1e-6);
    }

    fn sample(t_ms: i64, kph: f64) -> TelemetrySample {
        TelemetrySample {
            time: Timestamp::UNIX_EPOCH + jiff::SignedDuration::from_millis(t_ms),
            elapsed_ms: 0,
            distance_m: 0.0,
            speed_kph: Some(kph),
            rpm: None,
            gear: None,
            throttle_pct: None,
            brake: None,
            drs_open: None,
            delta_ms: None,
        }
    }

    #[test]
    fn distance_and_delta() {
        // Fake laps: A at 36 km/h (10 m/s), B at 18 km/h (5 m/s), sampled every second from 0.5 s.
        let mut a: Vec<_> = (0..10).map(|i| sample(500 + 1000 * i, 36.0)).collect();
        let mut b: Vec<_> = (0..20).map(|i| sample(500 + 1000 * i, 18.0)).collect();
        integrate_distance(Timestamp::UNIX_EPOCH, &mut a);
        integrate_distance(Timestamp::UNIX_EPOCH, &mut b);
        assert_eq!((a[0].elapsed_ms, a[0].distance_m), (500, 5.0));
        assert!((a[9].distance_m - 95.0).abs() < 1e-9);
        fill_delta(&mut a, None, &b, None);
        // At 95 m, A took 9.5 s and B 19 s.
        assert_eq!(a[9].delta_ms, Some(9_500));
        // Past the compared lap's distance there is no delta.
        fill_delta(&mut b, None, &a, None);
        assert_eq!(b[19].delta_ms, None);
        // With lap times, B (200 m in 40 s) is scaled to A's length (100 m in 10 s):
        // A's 95 m sample (9.5 s) meets B at 190 m unscaled, i.e. 38 s.
        fill_delta(&mut a, Some(10_000), &b, Some(40_000));
        assert_eq!(a[9].delta_ms, Some(28_500));
    }

    #[test]
    fn stats_edge_cases() {
        assert_eq!(median(&[]), None);
        assert_eq!(median(&[3, 1, 2, 4]), Some(3)); // (2 + 3) / 2, rounded up
        assert_eq!(stdev(&[5]), None);
        assert_eq!(ols(&[(1.0, 1.0), (1.0, 2.0), (1.0, 3.0)]), None);
    }

    #[test]
    fn best_sectors_and_ideal_lap() {
        let l = |n, t: Option<u64>, s: [Option<u64>; 3], trap| Lap {
            sector1_ms: s[0],
            sector2_ms: s[1],
            sector3_ms: s[2],
            speed_trap_kph: trap,
            ..Lap::basic(n, None, t)
        };
        let laps = [
            l(
                1,
                Some(9_000),
                [Some(3_000), Some(3_000), Some(3_000)],
                Some(300),
            ),
            l(
                2,
                Some(8_900),
                [Some(2_900), Some(3_100), Some(2_900)],
                Some(310),
            ),
            l(3, None, [Some(3_100), Some(2_800), None], None),
        ];
        let s = driver_sectors(fake_driver(), &laps);
        assert_eq!(
            (s.best_lap, s.best_lap_ms, s.laps),
            (Some(2), Some(8_900), 3)
        );
        assert_eq!(s.sector2, Some(SectorTime { ms: 2_800, lap: 3 }));
        assert_eq!(s.ideal_lap_ms, Some(2_900 + 2_800 + 2_900));
        assert_eq!(s.top_speed_trap_kph, Some(310));
        // A sector never timed leaves no ideal lap.
        let s = driver_sectors(fake_driver(), &laps[2..]);
        assert_eq!((s.sector3, s.ideal_lap_ms, s.best_lap), (None, None, None));
    }

    fn fake_driver() -> Driver {
        Driver {
            id: "fake".into(),
            code: None,
            permanent_number: None,
            given_name: "Test".into(),
            family_name: "Driver".into(),
            date_of_birth: None,
            nationality: None,
            url: None,
        }
    }
}
