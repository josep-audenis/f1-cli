//! Lap analysis: clean-lap filter, pace statistics and stint degradation slope.
//! Pure functions over model types; the engine fetches, this module computes.

use jiff::Timestamp;

use crate::model::{
    Backtest, BacktestDriver, BacktestSummary, Driver, DriverPace, DriverSectors, EventRef, Lap,
    RaceControlMessage, SafetyCars, SectorTime, SessionKind, SimCompound, SimModel,
    SimNeutralisation, SimSafetyCars, SimSpread, SimStrategy, Simulation, StintPace,
    StrategyCandidate, StrategyOptimization, TelemetrySample,
};
use crate::replay::CarLaps;
use crate::{Error, Result};
use f1_cli_sim::Flag;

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
    spans(&neutralisations(msgs))
}

/// [`neutralised_laps`] with the kind of each: `Sc` or `Vsc`.
// shortcut: a red flag counts as a safety car (a stop under it is not free); fine while
// red flags are this rare.
pub fn neutralisations(msgs: &[RaceControlMessage]) -> Vec<(u32, u32, Flag)> {
    let mut out = Vec::new();
    let mut open: Option<(u32, Flag)> = None;
    for m in msgs {
        let Some(lap) = m.lap else { continue };
        let text = m.message.to_uppercase();
        let kind = if text.contains("VIRTUAL") {
            Flag::Vsc
        } else {
            Flag::Sc
        };
        if m.category == "SafetyCar" && text.contains("DEPLOYED") {
            let o = open.get_or_insert((lap, kind));
            if kind == Flag::Sc {
                o.1 = Flag::Sc; // a VSC turned into a safety car
            }
        } else if m.category == "SafetyCar"
            && (text.contains("IN THIS LAP") || text.contains("ENDING"))
        {
            let (start, kind) = open.take().unwrap_or((lap, kind));
            out.push((start, lap, kind));
        }
        if m.flag.as_deref() == Some("RED") {
            out.push((lap, lap + 1, Flag::Sc)); // the stopped lap and the restart lap
        }
    }
    if let Some((start, kind)) = open {
        out.push((start, u32::MAX, kind)); // never withdrawn: neutralised to the end
    }
    out
}

fn spans(neutral: &[(u32, u32, Flag)]) -> Vec<(u32, u32)> {
    neutral.iter().map(|&(a, b, _)| (a, b)).collect()
}

/// The flag on each lap, 1-based, over `laps` laps; an SC wins over an overlapping VSC.
fn race_flags(neutral: &[(u32, u32, Flag)], laps: u32) -> Vec<Flag> {
    let mut f = vec![Flag::Green; laps as usize + 1];
    for &(a, b, kind) in neutral {
        for l in a.max(1)..=b.min(laps) {
            if f[l as usize] != Flag::Sc {
                f[l as usize] = kind;
            }
        }
    }
    f
}

fn neutral_model(
    mode: SafetyCars,
    neutral: &[(u32, u32, Flag)],
    laps: u32,
) -> Option<f1_cli_sim::Neutral> {
    match mode {
        SafetyCars::Off => None,
        SafetyCars::Random => Some(safety_car_model()),
        SafetyCars::Actual => Some(f1_cli_sim::Neutral {
            actual: Some(race_flags(neutral, laps)),
            ..safety_car_model()
        }),
    }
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

pub const SIM_METHOD: &[&str] = &[
    "One lap-time model is fitted to this race by least squares over every driver's clean laps (see pace): a base pace per driver, an offset and a wear rate per compound, and a fuel effect per lap of race progress. Stints starting at different points in the race separate fuel from wear.",
    "Pit loss is the median, over green-flag stops in this race, of in-lap plus out-lap time minus the model's two laps; its spread is the interquartile range / 1.349.",
    "Each run draws the model's coefficients from their fitted uncertainty, one noise value per lap and one pit loss per stop. Both strategies share the draws, so their difference is sharper than either time.",
    "Safety cars and virtual safety cars (see `model.safety_cars`, and the README's Validation section): a neutralised lap is run at the field's pace whatever the tyres, and a stop under one costs less. By default each run draws them at random, at rates fitted on 2023 and 2024 races and the same for every circuit. With random ones, a strategy reacts: at the start of an SC it pits if its next stop was due within 16 laps, and of a VSC within 4 (calibrated on 2024 and 2025 races, where 75% and 25% of drivers with a stop to come pitted under one). With --safety-cars actual every run replays the race's own (red flags count as a safety car) and pit laps are kept as given; with --safety-cars off every lap is green.",
    "Not modelled: traffic and overtaking, track position, rivals' reactions, tyre sets already used before the race, and cliffs in tyre wear beyond the laps observed. Times exclude lap 1.",
    "Fitted on the race it simulates, so it explains rather than predicts.",
    "Each run also draws a pace drift per lap (standard deviation 490 ms) for what the model cannot see: pace management, traffic, track changes. It is calibrated on 2024 races so that 80% of real times fall within P10 to P90. On 2025 races, held out, 84% did (`f1 backtest`; see the README's Validation section). The drift is the same for both strategies, so it widens their times but not their difference.",
];

/// What to simulate, besides the race.
pub struct SimInput<'a> {
    pub pit_laps: &'a [u32],
    pub compounds: Option<&'a [String]>,
    pub runs: u32,
    pub seed: u64,
    pub safety_cars: SafetyCars,
}

/// `f1 simulate` from every car's laps (see [`SIM_METHOD`]).
pub fn simulation(
    event: EventRef,
    session: SessionKind,
    driver: Driver,
    number: u32,
    cars: &[CarLaps],
    neutral: &[(u32, u32, Flag)],
    input: &SimInput,
) -> Result<Simulation> {
    use f1_cli_sim::{Race, Strategy, simulate};
    let safety_cars = input.safety_cars;
    let laps = race_laps(cars);
    let spans = spans(neutral);
    let fit = fit_race(cars, &spans, laps)?;
    let mine = cars
        .iter()
        .find(|c| c.number == number)
        .filter(|c| fit.has_driver(c.number))
        .ok_or_else(|| Error::NotAvailable("this driver has no clean laps in this race".into()))?;

    let actual = actual_strategy(mine)
        .ok_or_else(|| Error::NotAvailable("this driver's tyre data is incomplete".into()))?;
    let first_age = actual.first_age;

    // The proposed strategy, checked here so errors name the problem.
    let pit_laps = input.pit_laps.to_vec();
    if pit_laps.windows(2).any(|w| w[0] >= w[1]) || pit_laps.iter().any(|&p| p < 1 || p >= laps) {
        return Err(Error::Usage(format!(
            "pit laps must increase and lie between 1 and {}",
            laps.saturating_sub(1)
        )));
    }
    let compounds: Vec<String> = match input.compounds {
        Some(c) => c
            .iter()
            .map(|x| match x.to_uppercase().as_str() {
                "S" => "SOFT".into(),
                "M" => "MEDIUM".into(),
                "H" => "HARD".into(),
                "I" => "INTERMEDIATE".into(),
                "W" => "WET".into(),
                x => x.to_owned(),
            })
            .collect(),
        None if actual.compounds.len() == pit_laps.len() + 1 => actual.compounds.clone(),
        None => {
            return Err(Error::Usage(format!(
                "{} stops need {} compounds: pass --compounds",
                pit_laps.len(),
                pit_laps.len() + 1
            )));
        }
    };
    if compounds.len() != pit_laps.len() + 1 {
        return Err(Error::Usage(format!(
            "{} stops need {} compounds, got {}",
            pit_laps.len(),
            pit_laps.len() + 1,
            compounds.len()
        )));
    }
    if let Some(c) = compounds.iter().find(|c| fit.offset(c).is_none()) {
        return Err(Error::NotAvailable(format!(
            "no clean laps on {c} in this race to model it; modelled: {}",
            fit.compounds.join(", ")
        )));
    }
    let proposed = Strategy {
        pit_laps,
        compounds,
        first_age,
    };

    let (med, pit_sd, pit_stops_used) = pit_loss(cars, &fit, &spans, laps)?;

    let race = Race {
        fit: &fit,
        driver: number,
        total_laps: laps,
        laps: (2..=laps).collect(),
        pit_loss: (med, pit_sd),
        drift: PACE_DRIFT_MS,
        neutral: neutral_model(safety_cars, neutral, laps),
    };
    let strategies = [actual, proposed];
    let runs = simulate(&race, &strategies, input.runs as usize, input.seed).ok_or_else(|| {
        Error::NotAvailable("the model could not be sampled for this race".into())
    })?;
    let deltas: Vec<f64> = runs[1].iter().zip(&runs[0]).map(|(p, a)| p - a).collect();
    let d = spread(&deltas).ok_or_else(|| Error::NotAvailable("no runs".into()))?;
    let out: Vec<SimStrategy> = strategies
        .iter()
        .zip(&runs)
        .zip(["actual", "proposed"])
        .filter_map(|((s, r), name)| {
            Some(SimStrategy {
                name: name.into(),
                pit_laps: s.pit_laps.clone(),
                compounds: s.compounds.clone(),
                time: ms(spread(r)?),
            })
        })
        .collect();

    let finished = mine.laps.len() as u32 == laps && mine.laps.iter().all(|l| l.time_ms.is_some());
    let actual_ms = finished.then(|| {
        mine.laps
            .iter()
            .filter(|l| l.lap > 1)
            .filter_map(|l| l.time_ms)
            .sum()
    });
    let mut notes = Vec::new();
    let dry = |c: &String| matches!(c.as_str(), "SOFT" | "MEDIUM" | "HARD");
    let mut dry_used: Vec<&String> = strategies[1].compounds.iter().filter(|c| dry(c)).collect();
    dry_used.sort();
    dry_used.dedup();
    if dry_used.len() == 1
        && strategies[1].compounds.iter().all(dry)
        && session == SessionKind::Race
    {
        notes.push(
            "The proposed strategy uses one dry compound; the rules require two in a dry race."
                .into(),
        );
    }
    notes.extend(model_notes(
        &fit,
        &spans,
        safety_cars,
        laps,
        &strategies[1].compounds,
    ));

    Ok(Simulation {
        event,
        session,
        driver,
        laps,
        model: sim_model(
            &fit,
            med,
            pit_sd,
            pit_stops_used,
            laps,
            safety_cars,
            neutral,
        ),
        strategies: out,
        delta: ms_signed(d),
        proposed_faster_share: deltas.iter().filter(|&&x| x < 0.0).count() as f64
            / deltas.len() as f64,
        actual_ms,
        runs: input.runs,
        seed: input.seed,
        method: SIM_METHOD.iter().map(|s| s.to_string()).collect(),
        notes,
    })
}

fn spread(v: &[f64]) -> Option<SimSpread<f64>> {
    use f1_cli_sim::quantile;
    Some(SimSpread {
        p10: quantile(v, 0.1)?,
        p50: quantile(v, 0.5)?,
        p90: quantile(v, 0.9)?,
    })
}

fn ms(s: SimSpread<f64>) -> SimSpread<u64> {
    SimSpread {
        p10: s.p10.round() as u64,
        p50: s.p50.round() as u64,
        p90: s.p90.round() as u64,
    }
}

fn ms_signed(s: SimSpread<f64>) -> SimSpread<i64> {
    SimSpread {
        p10: s.p10.round() as i64,
        p50: s.p50.round() as i64,
        p90: s.p90.round() as i64,
    }
}

/// Safety cars (SC) and virtual safety cars (VSC), from OpenF1 race control: 45 races of
/// 2023 and 2024 (SC from lap 1 in 7; 0.00823 SC and 0.00561 VSC deployments per green
/// lap after it). Checked on 2025, held out: 48% of races predicted to have an SC, 50%
/// did. Pit loss and lap time against the field under each, from 2024 and 2025 laps.
/// Per-circuit rates were tried and predicted 2025 no better (see the README).
/// Reaction windows: in 2024 and 2025 dry races, 75% of drivers with a stop to come
/// pitted under a mid-race SC and 25% under a VSC; on green races of those seasons, a
/// stop falls within 16 laps (SC) / 4 laps (VSC) of a given lap at those shares.
// shortcut: one set of rates for every circuit; revisit with more seasons per circuit.
pub fn safety_car_model() -> f1_cli_sim::Neutral {
    f1_cli_sim::Neutral {
        sc_start: 0.156,
        sc_per_lap: 0.00823,
        vsc_per_lap: 0.00561,
        sc_laps: vec![
            2, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 5, 5, 5, 5, 5, 5, 5, 6, 6, 6,
        ],
        vsc_laps: vec![1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 3],
        sc_pit_factor: 0.53,
        vsc_pit_factor: 0.82,
        sc_lap_factor: 1.48,
        vsc_lap_factor: 1.11,
        sc_react_laps: 16,
        vsc_react_laps: 4,
        actual: None,
    }
}

fn sim_model(
    fit: &f1_cli_sim::Fit,
    pit_loss: f64,
    pit_sd: f64,
    stops: u32,
    laps: u32,
    mode: SafetyCars,
    neutral: &[(u32, u32, Flag)],
) -> SimModel {
    let fuel = fit.fuel();
    let n = safety_car_model();
    let random = (mode == SafetyCars::Random).then_some(());
    let green = laps.saturating_sub(1) as f64;
    let sc = (mode != SafetyCars::Off).then(|| SimSafetyCars {
        mode,
        sc_pit_loss_share: n.sc_pit_factor,
        vsc_pit_loss_share: n.vsc_pit_factor,
        sc_start_chance: random.map(|_| n.sc_start),
        sc_per_lap: random.map(|_| n.sc_per_lap),
        sc_react_laps: random.map(|_| n.sc_react_laps),
        vsc_react_laps: random.map(|_| n.vsc_react_laps),
        vsc_per_lap: random.map(|_| n.vsc_per_lap),
        race_sc_chance: random.map(|_| 1.0 - (1.0 - n.sc_start) * (-n.sc_per_lap * green).exp()),
        race_sc_or_vsc_chance: random
            .map(|_| 1.0 - (1.0 - n.sc_start) * (-(n.sc_per_lap + n.vsc_per_lap) * green).exp()),
        actual: match mode {
            SafetyCars::Actual => neutral
                .iter()
                .filter(|&&(a, _, _)| a <= laps)
                .map(|&(a, b, kind)| SimNeutralisation {
                    kind: if kind == Flag::Vsc { "vsc" } else { "sc" }.into(),
                    from_lap: a,
                    to_lap: b.min(laps),
                })
                .collect(),
            _ => Vec::new(),
        },
    });
    SimModel {
        safety_cars: sc,
        laps_used: fit.laps as u32,
        residual_sd_ms: fit.residual_sd_ms,
        fuel_ms_per_lap: fuel.0,
        fuel_stderr_ms: fuel.1,
        pit_loss_ms: pit_loss,
        pit_loss_sd_ms: pit_sd,
        pit_stops_used: stops,
        reference_compound: fit.compounds[0].clone(),
        compounds: fit
            .compounds
            .iter()
            .zip(&fit.compound_laps)
            .filter_map(|(c, &n)| {
                let (o, w) = (fit.offset(c)?, fit.wear(c)?);
                Some(SimCompound {
                    compound: c.clone(),
                    laps: n as u32,
                    offset_ms: o.0,
                    offset_stderr_ms: o.1,
                    wear_ms_per_lap: w.0,
                    wear_stderr_ms: w.1,
                })
            })
            .collect(),
    }
}

/// Warnings shared by simulate and optimize: neutralised laps, thinly modelled compounds.
fn model_notes(
    fit: &f1_cli_sim::Fit,
    neutral: &[(u32, u32)],
    mode: SafetyCars,
    laps: u32,
    compounds: &[String],
) -> Vec<String> {
    let mut notes = Vec::new();
    if neutral.iter().any(|&(a, _)| a <= laps) && mode != SafetyCars::Actual {
        notes.push("This race had safety car, virtual safety car or red flag laps; they are left out of the fit and not replayed, so actual_ms can be slower than every run. --safety-cars actual replays them.".into());
    }
    for c in compounds {
        if let Some(i) = fit.compounds.iter().position(|x| x == c)
            && fit.compound_laps[i] < 30
            && !notes.iter().any(|n: &String| n.contains(c.as_str()))
        {
            notes.push(format!(
                "Only {} clean laps on {c} in this race: its offset and wear are uncertain, which widens the spread.",
                fit.compound_laps[i]
            ));
        }
    }
    notes
}

pub const OPTIMIZE_METHOD: &[&str] = &[
    "Uses the simulate model, fitted on this race (see simulate's method notes), so it finds what would have been fastest, not what a team could have known.",
    "Screens every strategy of up to 2 stops by the model's expected time: each stint at least 5 laps, the first on the tyres the driver started on, later ones on any dry compound the model covers, and two different dry compounds in a race, as the rules require. The best pit laps for each tyre sequence are kept, and the 10 best sequences are simulated with the driver's actual strategy, all sharing each run's draws.",
    "Ranked by the median of candidate minus actual. Candidates whose delta P10 to P90 ranges overlap are not meaningfully different.",
    "Screening ignores safety cars; the simulated shortlist includes them (unless --no-safety-cars), so a strategy that gains from a likely safety car can rank above one that is faster under green. Strategies do not react to a safety car.",
    "Not modelled: traffic and track position, rivals' reactions, and how many sets of each compound the driver had. The model favours whatever is fastest in clean air.",
];

/// Strategies screened, then simulated, for `f1 optimize strategy`.
pub const OPTIMIZE_MAX_STOPS: usize = 2;
const OPTIMIZE_MIN_STINT: u32 = 5;
const OPTIMIZE_SIMULATED: usize = 10;

/// `f1 optimize strategy` from every car's laps (see [`OPTIMIZE_METHOD`]).
#[allow(clippy::too_many_arguments)]
pub fn optimization(
    event: EventRef,
    session: SessionKind,
    driver: Driver,
    number: u32,
    cars: &[CarLaps],
    neutral: &[(u32, u32, Flag)],
    runs: u32,
    seed: u64,
    safety_cars: SafetyCars,
) -> Result<StrategyOptimization> {
    use f1_cli_sim::{Race, expected, simulate, strategies};
    let laps = race_laps(cars);
    let spans = spans(neutral);
    let fit = fit_race(cars, &spans, laps)?;
    let mine = cars
        .iter()
        .find(|c| c.number == number)
        .filter(|c| fit.has_driver(c.number))
        .ok_or_else(|| Error::NotAvailable("this driver has no clean laps in this race".into()))?;
    let actual = actual_strategy(mine)
        .ok_or_else(|| Error::NotAvailable("this driver's tyre data is incomplete".into()))?;
    let dry: Vec<String> = fit
        .compounds
        .iter()
        .filter(|c| matches!(c.as_str(), "SOFT" | "MEDIUM" | "HARD"))
        .cloned()
        .collect();
    let start = &actual.compounds[0];
    if !dry.contains(start) {
        return Err(Error::NotAvailable(format!(
            "optimize searches dry strategies; this driver started on {start}"
        )));
    }
    let (med, pit_sd, pit_stops_used) = pit_loss(cars, &fit, &spans, laps)?;
    let race = Race {
        fit: &fit,
        driver: number,
        total_laps: laps,
        laps: (2..=laps).collect(),
        pit_loss: (med, pit_sd),
        drift: PACE_DRIFT_MS,
        neutral: neutral_model(safety_cars, neutral, laps),
    };

    let min_distinct = if session == SessionKind::Race { 2 } else { 1 };
    let all = strategies(
        &dry,
        start,
        actual.first_age,
        laps,
        OPTIMIZE_MAX_STOPS,
        OPTIMIZE_MIN_STINT,
        min_distinct,
    );
    let mut scored: Vec<(f64, f1_cli_sim::Strategy)> = all
        .into_iter()
        .filter_map(|s| Some((expected(&race, &s)?, s)))
        .collect();
    let screened = scored.len() as u32;
    scored.sort_by(|a, b| a.0.total_cmp(&b.0));
    // The best pit laps for each tyre sequence, so the candidates are different plans
    // rather than one plan with the stop a lap earlier or later.
    let mut set = vec![actual];
    for (_, s) in scored {
        if set.len() > OPTIMIZE_SIMULATED {
            break;
        }
        if !set[1..].iter().any(|x| x.compounds == s.compounds) {
            set.push(s);
        }
    }
    if set.len() == 1 {
        return Err(Error::NotAvailable(
            "no strategy fits this race's dry compounds and stint lengths".into(),
        ));
    }

    let out = simulate(&race, &set, runs as usize, seed).ok_or_else(|| {
        Error::NotAvailable("the model could not be sampled for this race".into())
    })?;
    let none = || Error::NotAvailable("no runs".into());
    let mut candidates = Vec::new();
    for (s, r) in set.iter().zip(&out).skip(1) {
        let d: Vec<f64> = r.iter().zip(&out[0]).map(|(c, a)| c - a).collect();
        candidates.push(StrategyCandidate {
            pit_laps: s.pit_laps.clone(),
            compounds: s.compounds.clone(),
            time: ms(spread(r).ok_or_else(none)?),
            delta: ms_signed(spread(&d).ok_or_else(none)?),
            faster_share: d.iter().filter(|&&x| x < 0.0).count() as f64 / d.len() as f64,
        });
    }
    candidates.sort_by_key(|c| c.delta.p50);
    let used: Vec<String> = set.iter().flat_map(|s| s.compounds.clone()).collect();

    Ok(StrategyOptimization {
        event,
        session,
        driver,
        laps,
        model: sim_model(
            &fit,
            med,
            pit_sd,
            pit_stops_used,
            laps,
            safety_cars,
            neutral,
        ),
        actual: SimStrategy {
            name: "actual".into(),
            pit_laps: set[0].pit_laps.clone(),
            compounds: set[0].compounds.clone(),
            time: ms(spread(&out[0]).ok_or_else(none)?),
        },
        candidates,
        screened,
        runs,
        seed,
        method: OPTIMIZE_METHOD.iter().map(|s| s.to_string()).collect(),
        notes: model_notes(&fit, &spans, safety_cars, laps, &used),
    })
}

/// Prior on the fuel effect, ms per lap of race progress: about 0.03 s per kg of fuel
/// times about 1.8 kg burned per lap. A modelling assumption, not measured data; it only
/// matters when the laps cannot separate fuel from tyre wear (see `f1 backtest`).
// shortcut: one prior for every circuit, calibrate per circuit once backtests cover more races.
pub const FUEL_PRIOR_MS: (f64, f64) = (-60.0, 15.0);

/// Pace drift per lap the model cannot see (pace management, traffic, track changes):
/// mean and standard deviation, ms per lap. Calibrated on the 2024 backtests (16 races,
/// 163 drivers) so that 80% of real times fall within P10 to P90; checked on 2025, which
/// the calibration never saw. The mean is zero: the bias changed sign between seasons.
// shortcut: one value for every circuit and stint length; per-circuit drift needs more seasons.
pub const PACE_DRIFT_MS: (f64, f64) = (0.0, 490.0);

/// Race distance: the most laps any car ran.
fn race_laps(cars: &[CarLaps]) -> u32 {
    cars.iter()
        .filter_map(|c| c.laps.iter().map(|l| l.lap).max())
        .max()
        .unwrap_or(0)
}

/// The lap-time model fitted to every driver's clean laps up to lap `upto`.
fn fit_race(cars: &[CarLaps], neutral: &[(u32, u32)], upto: u32) -> Result<f1_cli_sim::Fit> {
    let obs: Vec<f1_cli_sim::Obs> = cars
        .iter()
        .flat_map(|c| {
            clean_laps(&c.laps, neutral)
                .into_iter()
                .filter(|l| l.lap <= upto)
                .filter_map(|l| {
                    Some(f1_cli_sim::Obs {
                        driver: c.number,
                        lap: l.lap,
                        compound: l.compound.clone()?,
                        tyre_age: l.tyre_age?,
                        time_ms: l.time_ms? as f64,
                    })
                })
        })
        .collect();
    // A compound with very few laps or ages cannot separate its offset from its wear,
    // which would make the whole fit singular: leave it out.
    let usable = |c: &str| {
        let mut ages: Vec<u32> = obs
            .iter()
            .filter(|o| o.compound == c)
            .map(|o| o.tyre_age)
            .collect();
        let n = ages.len();
        ages.sort_unstable();
        ages.dedup();
        n >= 5 && ages.len() >= 3
    };
    let obs: Vec<f1_cli_sim::Obs> = obs
        .iter()
        .filter(|o| usable(&o.compound))
        .cloned()
        .collect();
    // A compound's offset is only comparable to another's through drivers who ran both.
    // Keep the compounds linked to the most-run one; the rest would make the fit singular.
    let mut keep: Vec<String> = most_run(&obs).into_iter().collect();
    let mut grew = true;
    while grew {
        grew = false;
        for c in cars {
            let ran: Vec<&String> = obs
                .iter()
                .filter(|o| o.driver == c.number)
                .map(|o| &o.compound)
                .collect();
            if ran.iter().any(|x| keep.contains(x)) {
                for x in ran {
                    if !keep.contains(x) {
                        keep.push(x.clone());
                        grew = true;
                    }
                }
            }
        }
    }
    let obs: Vec<f1_cli_sim::Obs> = obs
        .into_iter()
        .filter(|o| keep.contains(&o.compound))
        .collect();
    f1_cli_sim::Fit::new(&obs, Some(FUEL_PRIOR_MS)).ok_or_else(|| {
        Error::NotAvailable("too few clean laps in this race to fit a lap-time model".into())
    })
}

/// The compound with the most laps.
fn most_run(obs: &[f1_cli_sim::Obs]) -> Option<String> {
    let mut names: Vec<&String> = obs.iter().map(|o| &o.compound).collect();
    names.sort();
    names.dedup();
    names
        .into_iter()
        .max_by_key(|c| obs.iter().filter(|o| &&o.compound == c).count())
        .cloned()
}

/// A car's actual strategy: a stop before each pit-out lap, the compound of each stint,
/// and the age of its first set. `None` when tyre data is missing.
fn actual_strategy(car: &CarLaps) -> Option<f1_cli_sim::Strategy> {
    let stops: Vec<u32> = car
        .laps
        .iter()
        .filter(|l| l.pit_out_lap == Some(true) && l.lap > 1)
        .map(|l| l.lap - 1)
        .collect();
    let compound_on = |lap: u32| {
        car.laps
            .iter()
            .find(|l| l.lap == lap)
            .and_then(|l| l.compound.clone())
    };
    let compounds = std::iter::once(1)
        .chain(stops.iter().map(|p| p + 1))
        .map(compound_on)
        .collect::<Option<Vec<String>>>()?;
    let first_age = car
        .laps
        .iter()
        .find(|l| l.lap == 1)
        .and_then(|l| l.tyre_age)
        .unwrap_or(0);
    Some(f1_cli_sim::Strategy {
        pit_laps: stops,
        compounds,
        first_age,
    })
}

/// Pit loss over green-flag stops with the out-lap up to `upto`: in-lap + out-lap minus
/// the model's two laps. Median, spread (IQR / 1.349) and stops used.
fn pit_loss(
    cars: &[CarLaps],
    fit: &f1_cli_sim::Fit,
    neutral: &[(u32, u32)],
    upto: u32,
) -> Result<(f64, f64, u32)> {
    use f1_cli_sim::quantile;
    let neutralised = |lap: u32| neutral.iter().any(|&(a, b)| (a..=b).contains(&lap));
    let losses: Vec<f64> = cars
        .iter()
        .filter(|c| fit.has_driver(c.number))
        .flat_map(|c| {
            c.laps.iter().filter_map(|out| {
                let inl = c.laps.iter().find(|l| l.lap + 1 == out.lap)?;
                if out.pit_out_lap != Some(true)
                    || out.lap > upto
                    || neutralised(inl.lap)
                    || neutralised(out.lap)
                    || inl.lap < 2
                {
                    return None;
                }
                let model =
                    |l: &Lap| fit.predict(c.number, l.compound.as_deref()?, l.tyre_age?, l.lap);
                Some(inl.time_ms? as f64 + out.time_ms? as f64 - model(inl)? - model(out)?)
            })
        })
        .collect();
    match (
        quantile(&losses, 0.25),
        quantile(&losses, 0.5),
        quantile(&losses, 0.75),
    ) {
        (Some(q1), Some(med), Some(q3)) => Ok((med, (q3 - q1) / 1.349, losses.len() as u32)),
        _ => Err(Error::NotAvailable(
            "no green-flag pit stops in this race to measure pit loss".into(),
        )),
    }
}

pub const BACKTEST_METHOD: &[&str] = &[
    "The lap-time model of `simulate` is fitted only to laps up to fit_laps (and pit loss to stops before it). For each driver, the rest of the race is then simulated with the strategy they actually ran, and compared with their real time over the same laps.",
    "Laps under safety car, virtual safety car or red flag are left out of both the prediction and the real time.",
    "Drivers are skipped if they did not run every lap (lapped or retired), stopped on the last fitted lap, stopped under a neutralisation, or ran a compound the fitted laps do not cover (see skipped).",
    "If the model is calibrated, about 80% of drivers land within P10 to P90. Errors in one race are correlated (one track, one day), so pool races before judging.",
];

/// `f1 backtest`: hold out the end of a race and check the model's predictions.
pub fn backtest(
    event: EventRef,
    session: SessionKind,
    cars: &[CarLaps],
    neutral: &[(u32, u32)],
    fit_share: f64,
    runs: u32,
    seed: u64,
) -> Result<Backtest> {
    use f1_cli_sim::{Race, quantile, simulate};
    let neutralised = |lap: u32| neutral.iter().any(|&(a, b)| (a..=b).contains(&lap));
    let laps = race_laps(cars);
    let fit_laps = (laps as f64 * fit_share).round() as u32;
    if fit_laps < 5 || fit_laps + 3 > laps {
        return Err(Error::Usage(format!(
            "--fit-share leaves {fit_laps} of {laps} laps to fit; it needs at least 5 and 3 to predict"
        )));
    }
    let fit = fit_race(cars, neutral, fit_laps)?;
    let (loss, loss_sd, _) = pit_loss(cars, &fit, neutral, fit_laps)?;
    let window: Vec<u32> = (fit_laps + 1..=laps).filter(|&l| !neutralised(l)).collect();
    let mut drivers = Vec::new();
    let mut skipped = Vec::new();
    for c in cars {
        let name = c
            .driver
            .as_ref()
            .and_then(|d| d.code.clone())
            .unwrap_or_else(|| format!("#{}", c.number));
        let finished = c.laps.len() as u32 == laps && c.laps.iter().all(|l| l.time_ms.is_some());
        let s = actual_strategy(c);
        let reason = match &s {
            _ if !finished => Some("did not run every lap (lapped or retired)"),
            None => Some("tyre data incomplete"),
            _ if !fit.has_driver(c.number) => Some("no clean laps before the split"),
            Some(s) if s.pit_laps.contains(&fit_laps) => Some("stopped on the last fitted lap"),
            Some(s)
                if s.pit_laps
                    .iter()
                    .any(|&p| p > fit_laps && (neutralised(p) || neutralised(p + 1))) =>
            {
                Some("stopped under a neutralisation")
            }
            Some(s) if s.compounds.iter().any(|x| fit.offset(x).is_none()) => {
                Some("ran a compound the fitted laps do not cover")
            }
            _ => None,
        };
        if let Some(r) = reason {
            skipped.push(format!("{name}: {r}"));
            continue;
        }
        let Some(s) = s else { continue };
        let race = Race {
            fit: &fit,
            driver: c.number,
            total_laps: laps,
            laps: window.clone(),
            pit_loss: (loss, loss_sd),
            drift: PACE_DRIFT_MS,
            neutral: None,
        };
        let Some(r) = simulate(&race, std::slice::from_ref(&s), runs as usize, seed) else {
            skipped.push(format!("{name}: the model could not be sampled"));
            continue;
        };
        let (Some(p10), Some(p50), Some(p90)) = (
            quantile(&r[0], 0.1),
            quantile(&r[0], 0.5),
            quantile(&r[0], 0.9),
        ) else {
            continue;
        };
        let actual: u64 = c
            .laps
            .iter()
            .filter(|l| window.contains(&l.lap))
            .filter_map(|l| l.time_ms)
            .sum();
        drivers.push(BacktestDriver {
            driver: c.driver.clone(),
            car_number: c.number,
            stops_predicted: s.pit_laps.iter().filter(|&&p| p > fit_laps).count() as u32,
            actual_ms: actual,
            predicted: SimSpread {
                p10: p10.round() as u64,
                p50: p50.round() as u64,
                p90: p90.round() as u64,
            },
            error_ms: actual as i64 - p50.round() as i64,
            within_p10_p90: p10 <= actual as f64 && actual as f64 <= p90,
        });
    }
    if drivers.is_empty() {
        return Err(Error::NotAvailable(
            "no driver in this race can be backtested".into(),
        ));
    }
    let n = drivers.len() as f64;
    let mut abs: Vec<u64> = drivers.iter().map(|d| d.error_ms.unsigned_abs()).collect();
    abs.sort_unstable();
    Ok(Backtest {
        event,
        session,
        laps,
        fit_laps,
        laps_predicted: window.len() as u32,
        summary: BacktestSummary {
            drivers: drivers.len() as u32,
            within_p10_p90_share: drivers.iter().filter(|d| d.within_p10_p90).count() as f64 / n,
            median_abs_error_ms: median(&abs).unwrap_or_default(),
            mean_error_ms: drivers.iter().map(|d| d.error_ms as f64).sum::<f64>() / n,
        },
        drivers,
        skipped,
        runs,
        seed,
        method: BACKTEST_METHOD.iter().map(|s| s.to_string()).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_keeps_only_linked_compounds() {
        // Fake race: car 1 runs A then B, car 2 runs A, car 3 runs only C. C's offset
        // cannot be told from car 3's base pace, so C (and car 3) are left out.
        let car = |n: u32, plan: &[(&str, u32)]| {
            let mut laps = Vec::new();
            let mut lap_no = 1;
            for (stint, &(c, len)) in plan.iter().enumerate() {
                for age in 0..len {
                    let jitter = ((lap_no * 7 + n) % 5) as u64 * 10;
                    laps.push(Lap {
                        pit_out_lap: Some(stint > 0 && age == 0),
                        stint: Some(stint as u32 + 1),
                        compound: Some(c.into()),
                        tyre_age: Some(age),
                        ..Lap::basic(
                            lap_no,
                            None,
                            Some(90_000 + 30 * age as u64 - 20 * lap_no as u64 + jitter),
                        )
                    });
                    lap_no += 1;
                }
            }
            CarLaps::new(n, None, laps)
        };
        let cars = [
            car(1, &[("A", 15), ("B", 15)]),
            car(2, &[("A", 30)]),
            car(3, &[("C", 30)]),
        ];
        let fit = fit_race(&cars, &[], 30).unwrap();
        assert_eq!(fit.compounds, ["A", "B"]);
        assert!(fit.has_driver(1) && fit.has_driver(2) && !fit.has_driver(3));
    }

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
        let n = neutralisations(&msgs);
        let kinds: Vec<Flag> = n.iter().map(|x| x.2).collect();
        assert_eq!(kinds, [Flag::Sc, Flag::Vsc, Flag::Sc, Flag::Sc]);
        let f = race_flags(&n, 42);
        assert_eq!(f.len(), 43);
        assert_eq!(
            &f[4..9],
            [Flag::Green, Flag::Sc, Flag::Sc, Flag::Sc, Flag::Green]
        );
        assert_eq!(&f[20..22], [Flag::Vsc, Flag::Vsc]);
        assert_eq!(&f[40..], [Flag::Sc, Flag::Sc, Flag::Sc]);
        // A VSC that turns into a safety car is one safety car.
        let turned = [
            rc(3, "SafetyCar", None, "VIRTUAL SAFETY CAR DEPLOYED"),
            rc(4, "SafetyCar", None, "SAFETY CAR DEPLOYED"),
            rc(6, "SafetyCar", None, "SAFETY CAR IN THIS LAP"),
        ];
        assert_eq!(neutralisations(&turned), [(3, 6, Flag::Sc)]);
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
