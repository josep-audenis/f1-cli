//! Selector resolution: turns user input ("monza", "VER", "red bull") into one item.
//!
//! Two tiers: exact key match beats substring match. Within the winning tier, exactly one
//! match resolves; several are an `Ambiguous` error listing them. Never guesses.

use crate::{Error, Result};

/// Lowercase, accent-folded, with `_`/`-` treated as spaces.
pub fn normalize(s: &str) -> String {
    let folded: String = s
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'Á' | 'À' | 'Â' | 'Ä' | 'Ã' | 'Å' => {
                'a'
            }
            'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' | 'Í' | 'Ì' | 'Î' | 'Ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' | 'Ó' | 'Ò' | 'Ô' | 'Ö' | 'Õ' | 'Ø' => {
                'o'
            }
            'ú' | 'ù' | 'û' | 'ü' | 'Ú' | 'Ù' | 'Û' | 'Ü' => 'u',
            'ç' | 'Ç' => 'c',
            'ñ' | 'Ñ' => 'n',
            '_' | '-' => ' ',
            c => c.to_ascii_lowercase(),
        })
        .collect();
    folded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// One selectable item with the keys it can be matched by.
pub struct Candidate<'a, T> {
    pub item: &'a T,
    /// Shown in ambiguity errors, e.g. "monaco (Monaco Grand Prix)".
    pub label: String,
    /// Keys that must match exactly (ids, codes, numbers).
    pub exact: Vec<String>,
    /// Keys that may also match by substring (names, places).
    pub fuzzy: Vec<String>,
}

pub fn pick<'a, T>(
    what: &'static str,
    query: &str,
    candidates: impl IntoIterator<Item = Candidate<'a, T>>,
) -> Result<&'a T> {
    let q = normalize(query);
    if q.is_empty() {
        return Err(Error::Usage(format!("empty {what} selector")));
    }
    let candidates: Vec<_> = candidates.into_iter().collect();
    let exact: Vec<_> = candidates
        .iter()
        .filter(|c| c.exact.iter().chain(&c.fuzzy).any(|k| normalize(k) == q))
        .collect();
    let tier = if exact.is_empty() {
        candidates
            .iter()
            .filter(|c| c.fuzzy.iter().any(|k| normalize(k).contains(&q)))
            .collect()
    } else {
        exact
    };
    match tier.as_slice() {
        [one] => Ok(one.item),
        [] => Err(Error::NotFound {
            what,
            query: query.to_owned(),
        }),
        many => Err(Error::Ambiguous {
            what,
            query: query.to_owned(),
            candidates: many.iter().map(|c| c.label.clone()).collect(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cands<'a>(items: &'a [(&'static str, &'static str)]) -> Vec<Candidate<'a, &'static str>> {
        items
            .iter()
            .map(|(id, name)| Candidate {
                item: id,
                label: (*id).to_owned(),
                exact: vec![(*id).to_owned()],
                fuzzy: vec![(*name).to_owned()],
            })
            .collect()
    }

    #[test]
    fn exact_beats_substring() {
        let c = cands(&[("red_bull", "Red Bull"), ("rb", "RB F1 Team")]);
        assert_eq!(*pick("team", "RB", c).unwrap(), "rb");
    }

    #[test]
    fn substring_unique() {
        let c = cands(&[
            ("monaco", "Circuit de Monaco"),
            ("monza", "Autodromo Nazionale di Monza"),
        ]);
        assert_eq!(*pick("circuit", "nazionale", c).unwrap(), "monza");
    }

    #[test]
    fn ambiguous_lists_candidates() {
        let c = cands(&[
            ("americas", "Circuit of the Americas"),
            ("miami", "Miami International Autodrome"),
            ("vegas", "Las Vegas Strip Circuit"),
        ]);
        match pick("circuit", "circuit", c) {
            Err(Error::Ambiguous { candidates, .. }) => {
                assert_eq!(candidates, ["americas", "vegas"])
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn accents_and_separators() {
        let c = cands(&[("interlagos", "Autódromo José Carlos Pace")]);
        assert_eq!(*pick("circuit", "autodromo jose", c).unwrap(), "interlagos");
        assert_eq!(normalize("Red_Bull  Racing"), "red bull racing");
    }

    #[test]
    fn not_found_and_empty() {
        assert!(matches!(
            pick("team", "zzz", cands(&[("a", "A")])),
            Err(Error::NotFound { .. })
        ));
        assert!(matches!(
            pick("team", "  ", cands(&[("a", "A")])),
            Err(Error::Usage(_))
        ));
    }
}
