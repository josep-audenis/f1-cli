//! Race strategy simulation: a lap-time model fitted to one race, and a seeded Monte
//! Carlo over strategies. Pure: no I/O, no dependencies, deterministic for a seed.
//!
//! Model, for driver `d` on lap `k` with compound `c` at tyre age `a`:
//!
//! ```text
//! time = base[d] + offset[c] + wear[c] * a + fuel * k + noise
//! ```
//!
//! `offset` is relative to the first compound (alphabetically). Stints start at different
//! points in the race, which is what separates `fuel` (race progress) from `wear` (tyre
//! age). Fitted by least squares over every driver's clean laps.

/// One clean lap.
#[derive(Debug, Clone)]
pub struct Obs {
    pub driver: u32,
    pub lap: u32,
    pub compound: String,
    pub tyre_age: u32,
    pub time_ms: f64,
}

/// A fitted lap-time model with the covariance of its coefficients.
#[derive(Debug, Clone)]
pub struct Fit {
    drivers: Vec<u32>,
    /// Sorted; the first is the reference for offsets.
    pub compounds: Vec<String>,
    /// Laps per compound, in `compounds` order.
    pub compound_laps: Vec<usize>,
    coef: Vec<f64>,
    cov: Vec<Vec<f64>>,
    pub residual_sd_ms: f64,
    pub laps: usize,
}

/// A coefficient and its standard error.
pub type Est = (f64, f64);

impl Fit {
    /// Least squares; `None` when the data cannot identify every coefficient (e.g. one
    /// stint per driver gives no way to separate fuel from wear).
    ///
    /// `fuel_prior` (mean, standard deviation) adds a Gaussian prior on the fuel effect,
    /// as one extra equation weighted by residual variance over prior variance. When the
    /// laps identify fuel well it barely moves it; when they do not (part of a race, few
    /// stints) it keeps fuel near the prior instead of trading it against wear.
    pub fn new(obs: &[Obs], fuel_prior: Option<Est>) -> Option<Fit> {
        let mut drivers: Vec<u32> = obs.iter().map(|o| o.driver).collect();
        drivers.sort_unstable();
        drivers.dedup();
        let mut compounds: Vec<String> = obs.iter().map(|o| o.compound.clone()).collect();
        compounds.sort();
        compounds.dedup();
        let compound_laps = compounds
            .iter()
            .map(|c| obs.iter().filter(|o| &o.compound == c).count())
            .collect();
        let mut fit = Fit {
            drivers,
            compounds,
            compound_laps,
            coef: Vec::new(),
            cov: Vec::new(),
            residual_sd_ms: 0.0,
            laps: obs.len(),
        };
        let p = fit.width();
        if obs.len() <= p {
            return None;
        }
        let mut xtx = vec![vec![0.0; p]; p];
        let mut xty = vec![0.0; p];
        for o in obs {
            let x = fit.row(o.driver, &o.compound, o.tyre_age, o.lap)?;
            for i in 0..p {
                xty[i] += x[i] * o.time_ms;
                for j in 0..p {
                    xtx[i][j] += x[i] * x[j];
                }
            }
        }
        let solve = |lambda: f64, mu: f64| -> Option<(Vec<f64>, Vec<Vec<f64>>)> {
            let (mut a, mut b) = (xtx.clone(), xty.clone());
            a[p - 1][p - 1] += lambda;
            b[p - 1] += lambda * mu;
            let inv = invert(a)?;
            let coef = (0..p)
                .map(|i| (0..p).map(|j| inv[i][j] * b[j]).sum())
                .collect();
            Some((coef, inv))
        };
        let variance = |fit: &Fit| -> f64 {
            let ss: f64 = obs
                .iter()
                .filter_map(|o| {
                    let e = o.time_ms - fit.predict(o.driver, &o.compound, o.tyre_age, o.lap)?;
                    Some(e * e)
                })
                .sum();
            ss / (obs.len() - p) as f64
        };
        let (lambda, mu) = match fuel_prior {
            None => (0.0, 0.0),
            Some((mu, sd)) => {
                // Residual variance from a first pass: plain least squares, or with the
                // prior at a 400 ms lap scatter when the laps alone cannot be solved.
                let first = solve(0.0, 0.0).or_else(|| solve((400.0 / sd).powi(2), mu))?;
                fit.coef = first.0;
                (variance(&fit) / (sd * sd), mu)
            }
        };
        let (coef, inv) = solve(lambda, mu)?;
        fit.coef = coef;
        let var = variance(&fit);
        fit.residual_sd_ms = var.sqrt();
        fit.cov = inv
            .into_iter()
            .map(|r| r.into_iter().map(|x| x * var).collect())
            .collect();
        Some(fit)
    }

    /// Columns: one base per driver, offsets of the non-reference compounds, wear per
    /// compound, fuel.
    fn width(&self) -> usize {
        self.drivers.len() + 2 * self.compounds.len()
    }

    fn row(&self, driver: u32, compound: &str, age: u32, lap: u32) -> Option<Vec<f64>> {
        let (nd, nc) = (self.drivers.len(), self.compounds.len());
        let d = self.drivers.iter().position(|&x| x == driver)?;
        let c = self.compounds.iter().position(|x| x == compound)?;
        let mut x = vec![0.0; self.width()];
        x[d] = 1.0;
        if c > 0 {
            x[nd + c - 1] = 1.0;
        }
        x[nd + nc - 1 + c] = age as f64;
        x[nd + 2 * nc - 1] = lap as f64;
        Some(x)
    }

    fn est(&self, i: usize) -> Est {
        (self.coef[i], self.cov[i][i].max(0.0).sqrt())
    }

    pub fn predict(&self, driver: u32, compound: &str, age: u32, lap: u32) -> Option<f64> {
        let x = self.row(driver, compound, age, lap)?;
        Some(x.iter().zip(&self.coef).map(|(a, b)| a * b).sum())
    }

    /// Lap time change per lap of race progress (fuel burn; negative is faster).
    pub fn fuel(&self) -> Est {
        self.est(self.width() - 1)
    }

    /// Offset against the reference compound (zero for the reference itself).
    pub fn offset(&self, compound: &str) -> Option<Est> {
        let c = self.compounds.iter().position(|x| x == compound)?;
        Some(if c == 0 {
            (0.0, 0.0)
        } else {
            self.est(self.drivers.len() + c - 1)
        })
    }

    /// Lap time change per lap of tyre age.
    pub fn wear(&self, compound: &str) -> Option<Est> {
        let c = self.compounds.iter().position(|x| x == compound)?;
        Some(self.est(self.drivers.len() + self.compounds.len() - 1 + c))
    }

    pub fn has_driver(&self, driver: u32) -> bool {
        self.drivers.contains(&driver)
    }
}

/// A strategy over a whole race: stop at the end of each lap in `pit_laps`, running
/// `compounds[i]` in stint `i`. The first set starts at `first_age`; later sets are new.
#[derive(Debug, Clone, PartialEq)]
pub struct Strategy {
    pub pit_laps: Vec<u32>,
    pub compounds: Vec<String>,
    pub first_age: u32,
}

impl Strategy {
    /// Compound and tyre age on `lap` (1-based).
    fn tyre(&self, lap: u32) -> (&str, u32) {
        let i = self.pit_laps.iter().filter(|&&p| p < lap).count();
        let start = if i == 0 { 1 } else { self.pit_laps[i - 1] + 1 };
        let age = if i == 0 { self.first_age } else { 0 } + (lap - start);
        (&self.compounds[i], age)
    }
}

/// What to simulate.
pub struct Race<'a> {
    pub fit: &'a Fit,
    pub driver: u32,
    pub total_laps: u32,
    /// Laps to time, increasing: 2 to `total_laps` for a race, fewer for a backtest.
    /// A stop costs `pit_loss` when its out-lap is timed.
    pub laps: Vec<u32>,
    /// Time lost to one stop against staying out: mean and standard deviation.
    pub pit_loss: Est,
    /// Pace drift per lap the model cannot see (pace management, traffic, track
    /// changes): mean and standard deviation. Drawn once per run and added to every timed
    /// lap, so it widens each strategy's spread but cancels in their difference.
    pub drift: Est,
    /// Safety cars and virtual safety cars, random or the race's own; `None` runs every
    /// lap under green.
    pub neutral: Option<Neutral>,
}

/// How often the race is neutralised, and what that does to lap times and stops.
#[derive(Debug, Clone, PartialEq)]
pub struct Neutral {
    /// Chance of a safety car from lap 1 (start incidents).
    pub sc_start: f64,
    /// Chance per green lap, from lap 2, that a safety car / virtual safety car starts.
    pub sc_per_lap: f64,
    pub vsc_per_lap: f64,
    /// Observed lengths in laps; each deployment draws one.
    pub sc_laps: Vec<u32>,
    pub vsc_laps: Vec<u32>,
    /// Pit loss under a safety car / virtual safety car, as a share of the green-flag loss.
    pub sc_pit_factor: f64,
    pub vsc_pit_factor: f64,
    /// Lap time under a safety car / virtual safety car, as a multiple of a green lap.
    pub sc_lap_factor: f64,
    pub vsc_lap_factor: f64,
    /// Random draws only: a strategy moves its next stop to the first lap of a safety
    /// car / VSC when that stop was due within this many laps. With `actual`, pit laps
    /// are kept as given: they are the question asked.
    pub sc_react_laps: u32,
    pub vsc_react_laps: u32,
    /// The race's own flag on each lap, 1-based (index 0 unused; missing laps are
    /// green). When set, every run uses it instead of drawing at the rates above.
    pub actual: Option<Vec<Flag>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Flag {
    Green,
    Sc,
    Vsc,
}

impl Neutral {
    /// The flag on each lap, 1-based (index 0 unused), for one run.
    fn draw(&self, total_laps: u32, rng: &mut Rng) -> Vec<Flag> {
        if let Some(f) = &self.actual {
            return f.clone();
        }
        let n = total_laps as usize;
        let mut flags = vec![Flag::Green; n + 1];
        let pick = |v: &[u32], rng: &mut Rng| {
            let i = (rng.uniform() * v.len() as f64) as usize;
            v.get(i.min(v.len().saturating_sub(1)))
                .copied()
                .unwrap_or(1)
                .max(1) as usize
        };
        let mut lap = 1;
        if rng.uniform() < self.sc_start {
            let len = pick(&self.sc_laps, rng);
            flags[1..=n.min(len)].fill(Flag::Sc);
            lap = len + 1;
        }
        lap = lap.max(2);
        while lap <= n {
            let u = rng.uniform();
            let (flag, len) = if u < self.sc_per_lap {
                (Flag::Sc, pick(&self.sc_laps, rng))
            } else if u < self.sc_per_lap + self.vsc_per_lap {
                (Flag::Vsc, pick(&self.vsc_laps, rng))
            } else {
                (Flag::Green, 1)
            };
            let end = n.min(lap + len - 1);
            flags[lap..=end].fill(flag);
            lap = end + 1;
        }
        flags
    }

    /// Lap time under `flag` as a multiple of a green lap; `None` when green.
    fn lap_factor(&self, flag: Flag) -> Option<f64> {
        match flag {
            Flag::Green => None,
            Flag::Sc => Some(self.sc_lap_factor),
            Flag::Vsc => Some(self.vsc_lap_factor),
        }
    }

    /// Pit loss under `flag`, as a share of the green-flag loss.
    fn pit_factor(&self, flag: Flag) -> f64 {
        match flag {
            Flag::Green => 1.0,
            Flag::Sc => self.sc_pit_factor,
            Flag::Vsc => self.vsc_pit_factor,
        }
    }
}

impl Strategy {
    /// This strategy after reacting to `flags`: at the first lap of each neutralisation,
    /// the next stop moves there if it was due within the reaction window.
    fn react(&self, n: &Neutral, flags: &[Flag], total_laps: u32) -> Strategy {
        let mut pit_laps = self.pit_laps.clone();
        for lap in 1..total_laps {
            let f = flag_at(flags, lap);
            if f == flag_at(flags, lap - 1) {
                continue; // not the first lap of a deployment
            }
            let window = match f {
                Flag::Green => continue,
                Flag::Sc => n.sc_react_laps,
                Flag::Vsc => n.vsc_react_laps,
            };
            if let Some(p) = pit_laps.iter_mut().find(|p| **p >= lap)
                && *p - lap <= window
            {
                *p = lap;
            }
        }
        Strategy {
            pit_laps,
            ..self.clone()
        }
    }
}

fn flag_at(flags: &[Flag], lap: u32) -> Flag {
    flags.get(lap as usize).copied().unwrap_or(Flag::Green)
}

/// Time over `race.laps`, plus pit losses, for each strategy in each run:
/// `out[strategy][run]`. Every run draws one set of model coefficients (from their
/// fitted uncertainty) and one noise value per lap and per stop, shared by all
/// strategies, so differences between strategies are not swamped by noise.
pub fn simulate(
    race: &Race,
    strategies: &[Strategy],
    runs: usize,
    seed: u64,
) -> Option<Vec<Vec<f64>>> {
    let fit = race.fit;
    if !fit.has_driver(race.driver) {
        return None;
    }
    for s in strategies {
        if s.compounds.len() != s.pit_laps.len() + 1
            || s.compounds.iter().any(|c| fit.offset(c).is_none())
            || s.pit_laps.windows(2).any(|w| w[0] >= w[1])
            || s.pit_laps.iter().any(|&p| p < 1 || p >= race.total_laps)
        {
            return None;
        }
    }
    let chol = cholesky(&fit.cov)?;
    let max_stops = strategies
        .iter()
        .map(|s| s.pit_laps.len())
        .max()
        .unwrap_or(0);
    let mut rng = Rng(seed);
    let mut out = vec![Vec::with_capacity(runs); strategies.len()];
    for _ in 0..runs {
        let z: Vec<f64> = (0..fit.coef.len()).map(|_| rng.normal()).collect();
        let coef: Vec<f64> = (0..fit.coef.len())
            .map(|i| fit.coef[i] + (0..=i).map(|j| chol[i][j] * z[j]).sum::<f64>())
            .collect();
        let noise: Vec<f64> = race
            .laps
            .iter()
            .map(|_| rng.normal() * fit.residual_sd_ms)
            .collect();
        let stops: Vec<f64> = (0..max_stops)
            .map(|_| race.pit_loss.0 + rng.normal() * race.pit_loss.1)
            .collect();
        let drift = (race.drift.0 + rng.normal() * race.drift.1) * race.laps.len() as f64;
        let flags = race
            .neutral
            .as_ref()
            .map(|n| (n, n.draw(race.total_laps, &mut rng)));
        // A neutralised lap is run at the field's pace, whatever the tyres: the model's
        // lap on the reference compound, new, scaled; the same for every strategy.
        let slow = |lap: u32| -> Option<f64> {
            let (n, f) = flags.as_ref()?;
            let k = n.lap_factor(flag_at(f, lap))?;
            let x = fit.row(race.driver, &fit.compounds[0], 0, lap)?;
            Some(k * x.iter().zip(&coef).map(|(a, b)| a * b).sum::<f64>())
        };
        let stop_factor = |p: u32| {
            flags
                .as_ref()
                .map_or(1.0, |(n, f)| n.pit_factor(flag_at(f, p)))
        };
        for (s, total) in strategies.iter().zip(out.iter_mut()) {
            let reacted = match &flags {
                Some((n, f)) if n.actual.is_none() => Some(s.react(n, f, race.total_laps)),
                _ => None,
            };
            let s = reacted.as_ref().unwrap_or(s);
            let mut t: f64 = s
                .pit_laps
                .iter()
                .zip(&stops)
                .filter(|(p, _)| race.laps.contains(&(**p + 1)))
                .map(|(p, l)| l * stop_factor(*p))
                .sum::<f64>()
                + drift;
            for (&lap, n) in race.laps.iter().zip(&noise) {
                if let Some(x) = slow(lap) {
                    t += x;
                    continue;
                }
                let (c, age) = s.tyre(lap);
                let x = fit.row(race.driver, c, age, lap)?;
                t += x.iter().zip(&coef).map(|(a, b)| a * b).sum::<f64>() + n;
            }
            total.push(t);
        }
    }
    Some(out)
}

/// Mean time of `strategy` over `race.laps`, plus pit losses: the model's expected value,
/// with no sampling. Cheap enough to screen thousands of strategies. Applies the race's
/// own neutralisations (`Neutral::actual`) when set.
// shortcut: ignores random safety cars (cheaper stops under one shift every strategy
// about equally); screening only, the shortlist is simulated with them.
pub fn expected(race: &Race, strategy: &Strategy) -> Option<f64> {
    let actual = race
        .neutral
        .as_ref()
        .and_then(|n| Some((n, n.actual.as_deref()?)));
    let stops: f64 = strategy
        .pit_laps
        .iter()
        .filter(|p| race.laps.contains(&(**p + 1)))
        .map(|&p| actual.map_or(1.0, |(n, f)| n.pit_factor(flag_at(f, p))))
        .sum();
    let mut t = stops * race.pit_loss.0 + race.drift.0 * race.laps.len() as f64;
    for &lap in &race.laps {
        let slow = actual.and_then(|(n, f)| n.lap_factor(flag_at(f, lap)));
        t += match slow {
            Some(k) => {
                k * race
                    .fit
                    .predict(race.driver, &race.fit.compounds[0], 0, lap)?
            }
            None => {
                let (c, age) = strategy.tyre(lap);
                race.fit.predict(race.driver, c, age, lap)?
            }
        };
    }
    Some(t)
}

/// Every strategy of up to `max_stops` stops over `total_laps`: each stint at least
/// `min_stint` laps, the first on `first` (at `first_age`), later ones on any of
/// `compounds`, and at least `min_distinct` different compounds over the race.
pub fn strategies(
    compounds: &[String],
    first: &str,
    first_age: u32,
    total_laps: u32,
    max_stops: usize,
    min_stint: u32,
    min_distinct: usize,
) -> Vec<Strategy> {
    let mut out = Vec::new();
    // Pit-lap sets, built stop by stop; every stint, the last included, keeps `min_stint`.
    let mut pits: Vec<Vec<u32>> = vec![Vec::new()];
    for stops in 0..=max_stops {
        if stops > 0 {
            pits = pits
                .iter()
                .filter(|p| p.len() == stops - 1)
                .flat_map(|p| {
                    let from = p.last().map_or(0, |&l| l) + min_stint;
                    (from..=total_laps.saturating_sub(min_stint)).map(move |l| {
                        let mut q = p.clone();
                        q.push(l);
                        q
                    })
                })
                .collect();
        }
        for p in pits.iter().filter(|p| p.len() == stops) {
            let mut sets: Vec<Vec<String>> = vec![vec![first.to_owned()]];
            for _ in 0..stops {
                sets = sets
                    .into_iter()
                    .flat_map(|s| {
                        compounds.iter().map(move |c| {
                            let mut t = s.clone();
                            t.push(c.clone());
                            t
                        })
                    })
                    .collect();
            }
            for c in sets {
                let mut d = c.clone();
                d.sort();
                d.dedup();
                if d.len() >= min_distinct {
                    out.push(Strategy {
                        pit_laps: p.clone(),
                        compounds: c,
                        first_age,
                    });
                }
            }
        }
    }
    out
}

/// The `q` quantile (0..=1) of `v`, by nearest rank.
pub fn quantile(v: &[f64], q: f64) -> Option<f64> {
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let i = ((s.len() as f64 - 1.0) * q).round() as usize;
    s.get(i).copied()
}

/// Gauss-Jordan inverse with partial pivoting; `None` if singular.
fn invert(mut a: Vec<Vec<f64>>) -> Option<Vec<Vec<f64>>> {
    let n = a.len();
    let mut inv: Vec<Vec<f64>> = (0..n)
        .map(|i| (0..n).map(|j| if i == j { 1.0 } else { 0.0 }).collect())
        .collect();
    let scale = a
        .iter()
        .flatten()
        .fold(0.0_f64, |m, x| m.max(x.abs()))
        .max(1.0);
    for c in 0..n {
        let p = (c..n).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))?;
        if a[p][c].abs() < scale * 1e-12 {
            return None;
        }
        a.swap(c, p);
        inv.swap(c, p);
        let d = a[c][c];
        for j in 0..n {
            a[c][j] /= d;
            inv[c][j] /= d;
        }
        for r in 0..n {
            if r != c && a[r][c] != 0.0 {
                let f = a[r][c];
                for j in 0..n {
                    a[r][j] -= f * a[c][j];
                    inv[r][j] -= f * inv[c][j];
                }
            }
        }
    }
    Some(inv)
}

/// Lower-triangular `l` with `l * l^T = a`; `None` if `a` is not positive definite.
fn cholesky(a: &[Vec<f64>]) -> Option<Vec<Vec<f64>>> {
    let n = a.len();
    let mut l = vec![vec![0.0; n]; n];
    for i in 0..n {
        for j in 0..=i {
            let s: f64 = (0..j).map(|k| l[i][k] * l[j][k]).sum();
            if i == j {
                let d = a[i][i] - s;
                if d <= 0.0 {
                    return None;
                }
                l[i][j] = d.sqrt();
            } else {
                l[i][j] = (a[i][j] - s) / l[j][j];
            }
        }
    }
    Some(l)
}

/// SplitMix64 with Box-Muller normals: small, seedable, the same on every platform.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in (0, 1].
    fn uniform(&mut self) -> f64 {
        ((self.next() >> 11) + 1) as f64 / (1u64 << 53) as f64
    }

    fn normal(&mut self) -> f64 {
        let (u, v) = (self.uniform(), self.uniform());
        (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fake race: drivers 1 and 2 (driver 2 is 500 ms slower), compounds "A" and "B" (B
    /// 300 ms faster, wears 50 ms per lap against A's 20), fuel -60 ms per lap, small
    /// deterministic jitter. Each driver runs A then B, stopping on different laps.
    fn obs() -> Vec<Obs> {
        let mut v = Vec::new();
        for (d, base, stop) in [(1, 90_000.0, 20), (2, 90_500.0, 30)] {
            for lap in 2..=50u32 {
                let (c, age, off, wear) = if lap <= stop {
                    ("A", lap - 1, 0.0, 20.0)
                } else {
                    ("B", lap - stop - 1, -300.0, 50.0)
                };
                let jitter = ((lap * 7 + d) % 5) as f64 * 10.0 - 20.0;
                v.push(Obs {
                    driver: d,
                    lap,
                    compound: c.into(),
                    tyre_age: age,
                    time_ms: base + off + wear * age as f64 - 60.0 * lap as f64 + jitter,
                });
            }
        }
        v
    }

    #[test]
    fn fit_recovers_the_model() {
        let f = Fit::new(&obs(), None).unwrap();
        let near = |e: Est, x: f64| (e.0 - x).abs() < 5.0;
        assert!(near(f.fuel(), -60.0), "{:?}", f.fuel());
        assert!(near(f.wear("A").unwrap(), 20.0));
        assert!(near(f.wear("B").unwrap(), 50.0));
        assert!(near(f.offset("B").unwrap(), -300.0));
        assert_eq!(f.offset("A"), Some((0.0, 0.0)));
        assert!(f.residual_sd_ms < 20.0);
        assert_eq!(f.compound_laps, [48, 50]);
        // One stint per driver on one compound: fuel and wear are the same column.
        let one: Vec<Obs> = obs().into_iter().filter(|o| o.compound == "A").collect();
        assert!(Fit::new(&one, None).is_none());
        // A fuel prior makes it solvable, and pins fuel near the prior.
        let pinned = Fit::new(&one, Some((-60.0, 5.0))).unwrap();
        assert!((pinned.fuel().0 + 60.0).abs() < 10.0, "{:?}", pinned.fuel());
        // With data that identify fuel, a wrong prior barely moves it.
        let firm = Fit::new(&obs(), Some((-100.0, 15.0))).unwrap();
        assert!((firm.fuel().0 + 60.0).abs() < 5.0, "{:?}", firm.fuel());
    }

    #[test]
    fn simulate_is_seeded_and_ranks_strategies() {
        let f = Fit::new(&obs(), None).unwrap();
        let race = Race {
            fit: &f,
            driver: 1,
            total_laps: 50,
            laps: (2..=50).collect(),
            pit_loss: (20_000.0, 1_000.0),
            drift: (0.0, 0.0),
            neutral: None,
        };
        let s = |p: Vec<u32>, c: &[&str]| Strategy {
            pit_laps: p,
            compounds: c.iter().map(|x| x.to_string()).collect(),
            first_age: 0,
        };
        let strategies = [
            s(vec![20], &["A", "B"]),
            s(vec![], &["A"]),
            s(vec![10, 30], &["A", "B", "B"]),
        ];
        let a = simulate(&race, &strategies, 200, 7).unwrap();
        assert_eq!(a, simulate(&race, &strategies, 200, 7).unwrap());
        assert_ne!(a, simulate(&race, &strategies, 200, 8).unwrap());
        // No stop saves 20 s of pit loss and more than B's pace gain over 30 laps.
        let p50 = |i: usize| quantile(&a[i], 0.5).unwrap();
        assert!(p50(1) < p50(0));
        // The one-stop matches the model's own arithmetic, to within noise.
        let exact: f64 = 20_000.0
            + (2..=50)
                .map(|lap| {
                    let (c, age) = strategies[0].tyre(lap);
                    f.predict(1, c, age, lap).unwrap()
                })
                .sum::<f64>();
        assert!((p50(0) - exact).abs() < 2_000.0, "{} vs {exact}", p50(0));
        // Invalid strategies are refused.
        assert!(simulate(&race, &[s(vec![20], &["A"])], 1, 1).is_none());
        assert!(simulate(&race, &[s(vec![20], &["A", "C"])], 1, 1).is_none());
        assert!(simulate(&race, &[s(vec![30, 20], &["A", "B", "A"])], 1, 1).is_none());
        assert!(simulate(&race, &[s(vec![50], &["A", "B"])], 1, 1).is_none());
    }

    #[test]
    fn drift_widens_each_strategy_but_cancels_in_the_difference() {
        let f = Fit::new(&obs(), None).unwrap();
        let s = |p: Vec<u32>, c: &[&str]| Strategy {
            pit_laps: p,
            compounds: c.iter().map(|x| x.to_string()).collect(),
            first_age: 0,
        };
        let strategies = [s(vec![20], &["A", "B"]), s(vec![30], &["A", "B"])];
        let run = |drift| {
            let race = Race {
                fit: &f,
                driver: 1,
                total_laps: 50,
                laps: (2..=50).collect(),
                pit_loss: (20_000.0, 1_000.0),
                drift,
                neutral: None,
            };
            simulate(&race, &strategies, 300, 3).unwrap()
        };
        let (calm, wide) = (run((0.0, 0.0)), run((0.0, 500.0)));
        let width = |v: &[f64]| quantile(v, 0.9).unwrap() - quantile(v, 0.1).unwrap();
        assert!(width(&wide[0]) > 3.0 * width(&calm[0]));
        for i in 0..300 {
            let d = |r: &Vec<Vec<f64>>| r[1][i] - r[0][i];
            assert!((d(&calm) - d(&wide)).abs() < 1e-6);
        }
    }

    #[test]
    fn strategies_respect_stints_and_compounds() {
        let c = ["A".to_string(), "B".to_string()];
        let all = strategies(&c, "A", 2, 20, 2, 5, 2);
        // One stop: laps 5..=15, second stint on B (A would be one compound): 11.
        // Two stops: pairs with gaps of 5 and a last stint of 5 (21 pairs), three
        // compound pairs each (AA is one compound): 63.
        assert_eq!(all.len(), 11 + 63);
        for s in &all {
            assert_eq!(s.compounds[0], "A");
            assert_eq!(s.first_age, 2);
            let mut bounds = vec![0];
            bounds.extend(&s.pit_laps);
            bounds.push(20);
            assert!(bounds.windows(2).all(|w| w[1] - w[0] >= 5));
        }
        assert_eq!(strategies(&c, "A", 0, 20, 0, 5, 1).len(), 1);
        assert!(strategies(&c, "A", 0, 20, 0, 5, 2).is_empty());
    }

    #[test]
    fn expected_is_the_mean_of_the_runs() {
        let f = Fit::new(&obs(), None).unwrap();
        let race = Race {
            fit: &f,
            driver: 1,
            total_laps: 50,
            laps: (2..=50).collect(),
            pit_loss: (20_000.0, 1_000.0),
            drift: (10.0, 100.0),
            neutral: None,
        };
        let s = Strategy {
            pit_laps: vec![25],
            compounds: vec!["A".into(), "B".into()],
            first_age: 0,
        };
        let e = expected(&race, &s).unwrap();
        let runs = &simulate(&race, std::slice::from_ref(&s), 4000, 9).unwrap()[0];
        let mean = runs.iter().sum::<f64>() / runs.len() as f64;
        // Run sd is about 100 ms x 49 laps = 4.9 s; 4000 runs give a mean within ~0.3 s.
        assert!((mean - e).abs() < 400.0, "mean {mean} expected {e}");
    }

    fn neutral(sc_start: f64, sc_per_lap: f64, sc_laps: Vec<u32>) -> Neutral {
        Neutral {
            sc_start,
            sc_per_lap,
            vsc_per_lap: 0.0,
            sc_laps,
            vsc_laps: vec![2],
            sc_pit_factor: 0.5,
            vsc_pit_factor: 0.8,
            sc_lap_factor: 1.5,
            vsc_lap_factor: 1.1,
            sc_react_laps: 0,
            vsc_react_laps: 0,
            actual: None,
        }
    }

    #[test]
    fn strategies_pit_under_a_nearby_safety_car() {
        let n = Neutral {
            sc_react_laps: 10,
            vsc_react_laps: 2,
            ..neutral(0.0, 0.0, vec![1])
        };
        let mut f = vec![Flag::Green; 61];
        f[20..=23].fill(Flag::Sc);
        f[40..=41].fill(Flag::Vsc);
        let s = |p: Vec<u32>| Strategy {
            pit_laps: p,
            compounds: vec!["A".into(); 3],
            first_age: 0,
        };
        let r = |p: Vec<u32>| s(p).react(&n, &f, 60).pit_laps;
        assert_eq!(r(vec![28, 42]), [20, 40]); // both within their windows
        assert_eq!(r(vec![31, 45]), [31, 45]); // both too far off
        assert_eq!(r(vec![15, 25]), [15, 20]); // the first is done; the next moves
        assert_eq!(r(vec![21, 50]), [20, 50]);
    }

    #[test]
    fn safety_cars_are_drawn_at_their_rate() {
        let n = neutral(0.0, 0.01, vec![4]);
        let mut rng = Rng(5);
        let runs = 20_000;
        let mut starts = 0;
        for _ in 0..runs {
            let f = n.draw(60, &mut rng);
            assert_eq!(f[1], Flag::Green);
            starts += (2..=60)
                .filter(|&l| f[l] == Flag::Sc && f[l - 1] != Flag::Sc)
                .count();
        }
        // About 0.01 per green lap over ~57 green laps: ~0.55 per race.
        let per_race = starts as f64 / runs as f64;
        assert!((0.5..0.6).contains(&per_race), "{per_race}");
        let f = neutral(1.0, 0.0, vec![3]).draw(10, &mut rng);
        assert_eq!(&f[1..5], [Flag::Sc, Flag::Sc, Flag::Sc, Flag::Green]);
    }

    #[test]
    fn a_stop_under_a_safety_car_costs_less() {
        let f = Fit::new(&obs(), None).unwrap();
        let s = |p: u32| Strategy {
            pit_laps: vec![p],
            compounds: vec!["A".into(), "B".into()],
            first_age: 0,
        };
        let strategies = [s(8), s(20)];
        let run = |n: Option<Neutral>| {
            let race = Race {
                fit: &f,
                driver: 1,
                total_laps: 50,
                laps: (2..=50).collect(),
                pit_loss: (20_000.0, 0.0),
                drift: (0.0, 0.0),
                neutral: n,
            };
            simulate(&race, &strategies, 50, 3).unwrap()
        };
        // A safety car on laps 1 to 10, every run: the lap-8 stop costs half.
        let (green, sc) = (run(None), run(Some(neutral(1.0, 0.0, vec![10]))));
        let d = |r: &Vec<Vec<f64>>, i: usize| r[0][i] - r[1][i];
        for i in 0..50 {
            // The stop saves 10 s; laps 2 to 10 under the safety car also stop counting
            // tyre differences, which moves the delta a little more.
            let saved = d(&green, i) - d(&sc, i);
            assert!((7_000.0..13_000.0).contains(&saved), "{saved}");
        }
    }

    #[test]
    fn actual_neutralisations_are_replayed() {
        let f = Fit::new(&obs(), None).unwrap();
        let mut flags = vec![Flag::Green; 51];
        flags[20..=22].fill(Flag::Sc);
        let race = |actual: Option<Vec<Flag>>| Race {
            fit: &f,
            driver: 1,
            total_laps: 50,
            laps: (2..=50).collect(),
            pit_loss: (20_000.0, 0.0),
            drift: (0.0, 0.0),
            neutral: actual.map(|a| Neutral {
                actual: Some(a),
                ..neutral(0.0, 0.0, vec![1])
            }),
        };
        let s = |p: u32| Strategy {
            pit_laps: vec![p],
            compounds: vec!["A".into(), "B".into()],
            first_age: 0,
        };
        let (green, sc) = (race(None), race(Some(flags)));
        // A stop on lap 21, under the safety car, saves about half of the 20 s pit loss
        // against a stop on lap 30; laps 20 to 22 stop counting tyre differences.
        let d = |r: &Race| expected(r, &s(21)).unwrap() - expected(r, &s(30)).unwrap();
        let saved = d(&green) - d(&sc);
        assert!((7_000.0..13_000.0).contains(&saved), "{saved}");
        // Every run replays the same flags, so the runs average to `expected`.
        let runs = &simulate(&sc, &[s(21)], 4000, 9).unwrap()[0];
        let mean = runs.iter().sum::<f64>() / runs.len() as f64;
        let e = expected(&sc, &s(21)).unwrap();
        assert!((mean - e).abs() < 400.0, "mean {mean} expected {e}");
    }

    #[test]
    fn tyre_age_by_lap() {
        let s = Strategy {
            pit_laps: vec![10],
            compounds: vec!["A".into(), "B".into()],
            first_age: 3,
        };
        assert_eq!(s.tyre(1), ("A", 3));
        assert_eq!(s.tyre(10), ("A", 12));
        assert_eq!(s.tyre(11), ("B", 0));
        assert_eq!(s.tyre(15), ("B", 4));
    }

    #[test]
    fn quantiles() {
        let v: Vec<f64> = (1..=11).map(f64::from).collect();
        assert_eq!(quantile(&v, 0.0), Some(1.0));
        assert_eq!(quantile(&v, 0.5), Some(6.0));
        assert_eq!(quantile(&v, 1.0), Some(11.0));
        assert_eq!(quantile(&[], 0.5), None);
    }
}
