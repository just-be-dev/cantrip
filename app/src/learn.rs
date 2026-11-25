//! What the root search has learned from the picks made in it: for each query, which results
//! were chosen, how often and how lately. `Cantrip::root_rows` lifts those results for the same
//! query (and, less, for queries one starts the other), so typing `no` and choosing Notion a few
//! times puts Notion above Notes for `no`.
//!
//! Each pick adds 1 to its (query, result) weight, and weights halve every `HALF_LIFE` without
//! a pick, so recent choices win over old habits. The lift saturates (`MAX_LIFT * w / (w + K)`):
//! one pick moves a result about one match tier, a few beat a strongly used rival, and nothing
//! outranks a far better match forever. It's kept in user defaults (`Services::save_learned`),
//! as JSON; headless runs start with nothing and save nothing.

use serde::{Deserialize, Serialize};

/// Seconds for a pick's weight to halve: a week.
pub const HALF_LIFE: f64 = 7.0 * 24.0 * 3600.0;
/// The most a learned pick can add to a fuzzy score (`fuzzy::score`'s tiers are ~300 apart).
pub const MAX_LIFT: f64 = 800.0;
/// The weight at which the lift is half of `MAX_LIFT`.
const K: f64 = 2.0;
/// Picks for a query the typed one starts, or that start it, count this much.
const PREFIX_SHARE: f64 = 0.5;
/// Weights below this are forgotten when saving.
const FORGET_BELOW: f64 = 0.05;
/// At most this many (query, result) pairs are kept, the heaviest.
const KEEP: usize = 1000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Learned {
    picks: Vec<Pick>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Pick {
    /// The query as typed, trimmed and lowercased.
    query: String,
    /// The result's row id (`app:/Applications/Notion.app`, `spell:…`, `builtin:…`).
    id: String,
    /// Picks, decayed to `at`.
    weight: f64,
    /// When it was last picked, in seconds since the epoch.
    at: f64,
}

fn normalize(query: &str) -> String {
    query.trim().to_lowercase()
}

fn decayed(weight: f64, since: f64) -> f64 {
    weight * 0.5f64.powf(since.max(0.0) / HALF_LIFE)
}

/// Seconds since the epoch, now.
pub fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

impl Learned {
    pub fn parse(text: &str) -> Learned {
        serde_json::from_str(text).unwrap_or_default()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn is_empty(&self) -> bool {
        self.picks.is_empty()
    }

    /// `id` was chosen for `query` at `now`. An empty query teaches nothing (usage covers it).
    pub fn record(&mut self, query: &str, id: &str, now: f64) {
        let query = normalize(query);
        if query.is_empty() {
            return;
        }
        match self
            .picks
            .iter_mut()
            .find(|p| p.query == query && p.id == id)
        {
            Some(p) => {
                p.weight = decayed(p.weight, now - p.at) + 1.0;
                p.at = now;
            }
            None => self.picks.push(Pick {
                query,
                id: id.to_string(),
                weight: 1.0,
                at: now,
            }),
        }
        self.prune(now);
    }

    /// Drop what's faded away, and the lightest beyond `KEEP`.
    fn prune(&mut self, now: f64) {
        self.picks
            .retain(|p| decayed(p.weight, now - p.at) >= FORGET_BELOW);
        if self.picks.len() > KEEP {
            self.picks.sort_by(|a, b| {
                decayed(b.weight, now - b.at).total_cmp(&decayed(a.weight, now - a.at))
            });
            self.picks.truncate(KEEP);
        }
    }

    /// The learned weight of `id` for `query` at `now`: its picks for that very query, plus a
    /// share of those for queries it starts (`no` learns from `not`) or that start it.
    pub fn weight(&self, query: &str, id: &str, now: f64) -> f64 {
        let query = normalize(query);
        if query.is_empty() {
            return 0.0;
        }
        self.picks
            .iter()
            .filter(|p| p.id == id)
            .map(|p| {
                let share = if p.query == query {
                    1.0
                } else if p.query.starts_with(&query) || query.starts_with(&p.query) {
                    PREFIX_SHARE
                } else {
                    0.0
                };
                share * decayed(p.weight, now - p.at)
            })
            .sum()
    }

    /// What to add to `id`'s fuzzy score for `query`; 0 with no history.
    pub fn lift(&self, query: &str, id: &str, now: f64) -> i64 {
        let w = self.weight(query, id, now);
        (MAX_LIFT * w / (w + K)).round() as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: f64 = 24.0 * 3600.0;
    const NOTION: &str = "app:/Applications/Notion.app";
    const NOTES: &str = "app:/System/Applications/Notes.app";

    #[test]
    fn picks_lift_their_result_for_that_query_and_its_prefixes() {
        let mut l = Learned::default();
        assert_eq!(
            l.lift("no", NOTION, 0.0),
            0,
            "nothing learned, nothing lifted"
        );
        l.record(" No ", NOTION, 0.0);
        assert_eq!(
            l.weight("no", NOTION, 0.0),
            1.0,
            "trimmed, case-insensitive"
        );
        assert_eq!(l.weight("NO", NOTES, 0.0), 0.0);
        l.record("not", NOTION, 0.0);
        assert_eq!(
            l.weight("no", NOTION, 0.0),
            1.5,
            "`not` counts half for `no`"
        );
        assert_eq!(l.weight("n", NOTION, 0.0), 1.0);
        assert_eq!(l.weight("x", NOTION, 0.0), 0.0);
        l.record("", NOTION, 0.0);
        assert_eq!(l.picks.len(), 2, "an empty query teaches nothing");
    }

    #[test]
    fn one_pick_is_a_nudge_and_a_few_are_a_habit() {
        let mut l = Learned::default();
        l.record("no", NOTION, 0.0);
        let once = l.lift("no", NOTION, 0.0);
        l.record("no", NOTION, 0.0);
        l.record("no", NOTION, 0.0);
        let thrice = l.lift("no", NOTION, 0.0);
        assert!(once > 0 && once < 300, "{once}");
        assert!(thrice > 300 + 1, "beats the most usage adds ({thrice})");
        assert!(thrice < MAX_LIFT as i64);
    }

    #[test]
    fn recent_picks_win_over_old_habits_and_old_ones_fade() {
        let mut l = Learned::default();
        for _ in 0..5 {
            l.record("no", NOTION, 0.0);
        }
        let month = 30.0 * DAY;
        l.record("no", NOTES, month);
        l.record("no", NOTES, month);
        assert!(l.weight("no", NOTES, month) > l.weight("no", NOTION, month));
        assert!(
            (l.weight("no", NOTION, 7.0 * DAY) - 2.5).abs() < 1e-9,
            "a week halves it"
        );
        // A pick on top of a faded one starts from what's left of it.
        l.record("no", NOTION, month);
        assert!(l.weight("no", NOTION, month) < 2.0);
        // Long forgotten picks are dropped.
        l.record("x", NOTES, 365.0 * DAY);
        assert_eq!(l.picks.len(), 1);
    }

    #[test]
    fn what_is_learned_survives_a_round_trip() {
        let mut l = Learned::default();
        l.record("no", NOTION, 100.0);
        l.record("cal", "app:/System/Applications/Calendar.app", 200.0);
        let back = Learned::parse(&l.to_json());
        assert_eq!(back, l);
        assert_eq!(back.lift("no", NOTION, 100.0), l.lift("no", NOTION, 100.0));
        assert!(
            Learned::parse("not json").is_empty(),
            "a broken value starts afresh"
        );
    }
}
