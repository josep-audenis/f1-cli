//! Lap analysis: clean-lap filter, pace statistics and stint degradation slope.
//! Pure functions over model types; the engine fetches, this module computes.

use crate::model::{Driver, DriverPace, Lap, RaceControlMessage, StintPace};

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

    #[test]
    fn stats_edge_cases() {
        assert_eq!(median(&[]), None);
        assert_eq!(median(&[3, 1, 2, 4]), Some(3)); // (2 + 3) / 2, rounded up
        assert_eq!(stdev(&[5]), None);
        assert_eq!(ols(&[(1.0, 1.0), (1.0, 2.0), (1.0, 3.0)]), None);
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
