//! Small fuzzy matcher: prefix > word-start > substring > acronym > subsequence, and the
//! ranking rules (`Boosts`) config.json can lay over it.

use serde::Deserialize;

/// Higher is better; `None` means no match. An empty query matches everything with 0.
pub fn score(query: &str, text: &str) -> Option<i64> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Some(0);
    }
    let hay = text.to_lowercase();
    let len = hay.chars().count() as i64;
    if hay == needle {
        return Some(2000);
    }
    if hay.starts_with(&needle) {
        return Some(1500 - len);
    }
    if let Some(at) = hay.find(&needle) {
        let at_word_start = at == 0
            || !hay[..at]
                .chars()
                .next_back()
                .is_some_and(char::is_alphabetic);
        return Some(if at_word_start { 1200 } else { 900 } - len);
    }
    if let Some(acronym) = acronym_score(&needle, &hay) {
        return Some(acronym);
    }
    subsequence_score(&needle, &hay, len)
}

/// Best score across several fields; later fields count for less.
pub fn score_fields<S: AsRef<str>>(query: &str, fields: &[S]) -> Option<i64> {
    fields
        .iter()
        .enumerate()
        .filter_map(|(i, field)| score(query, field.as_ref()).map(|s| s - i as i64 * 300))
        .max()
}

/// "vsc" → "Visual Studio Code"
fn acronym_score(needle: &str, hay: &str) -> Option<i64> {
    let initials: String = hay
        .split(|c: char| !c.is_alphanumeric())
        .filter_map(|w| w.chars().next())
        .collect();
    initials.starts_with(needle).then_some(1000)
}

fn subsequence_score(needle: &str, hay: &str, len: i64) -> Option<i64> {
    let hay: Vec<char> = hay.chars().collect();
    let (mut score, mut streak, mut at) = (0i64, 0i64, 0usize);
    for c in needle.chars() {
        let found = at + hay[at..].iter().position(|&h| h == c)?;
        streak = if found == at { streak + 1 } else { 0 };
        score += 10 + streak * 5;
        at = found + 1;
    }
    Some(score - len)
}

/// config.json's `boosts`: a query to the result (or results, in order) that should come
/// first for it. `{ "no": "Notion", "c": ["Calendar", "Calculator"] }`.
///
/// A rule applies while the typed query starts with its key, so `no` still puts Notion first
/// as you go on to `not` or `notion`; when several keys fit, the longest wins. Everything is
/// case-insensitive and trimmed. A name is a result's title or its id (`app:/Applications/
/// Notion.app`). Boosted results go above the rest only while they still match the query, so
/// typing on to `notes` gives Notes; names that match nothing are ignored.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(from = "std::collections::BTreeMap<String, OneOrMany>")]
pub struct Boosts(Vec<(String, Vec<String>)>);

#[derive(Deserialize)]
#[serde(untagged)]
pub enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

impl From<std::collections::BTreeMap<String, OneOrMany>> for Boosts {
    fn from(map: std::collections::BTreeMap<String, OneOrMany>) -> Self {
        let norm = |s: &str| s.trim().to_lowercase();
        Boosts(
            map.into_iter()
                .map(|(key, names)| {
                    let names = match names {
                        OneOrMany::One(name) => vec![name],
                        OneOrMany::Many(names) => names,
                    };
                    (
                        norm(&key),
                        names.iter().map(|n| norm(n)).collect::<Vec<_>>(),
                    )
                })
                .filter(|(key, names)| !key.is_empty() && !names.is_empty())
                .collect(),
        )
    }
}

impl Boosts {
    /// The names the rule for `query` puts first, in order; empty when no rule applies.
    pub fn for_query(&self, query: &str) -> &[String] {
        let query = query.trim().to_lowercase();
        self.0
            .iter()
            .filter(|(key, _)| query.starts_with(key.as_str()))
            .max_by_key(|(key, _)| key.len())
            .map_or(&[], |(_, names)| names.as_slice())
    }

    /// Where a result (`title`, `id`) stands among `names` (from `for_query`), if it's there.
    pub fn rank(names: &[String], title: &str, id: &str) -> Option<usize> {
        if names.is_empty() {
            return None;
        }
        let (title, id) = (title.to_lowercase(), id.to_lowercase());
        names.iter().position(|n| *n == title || *n == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boosts(json: &str) -> Boosts {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn boosts_apply_while_the_query_starts_with_the_longest_key() {
        let b = boosts(r#"{ "No": "Notion", "n": ["Numbers", "Notes"], " ": "x" }"#);
        assert_eq!(b.for_query("no"), ["notion"]);
        assert_eq!(
            b.for_query(" NOT "),
            ["notion"],
            "case-insensitive, trimmed"
        );
        assert_eq!(b.for_query("n"), ["numbers", "notes"]);
        assert!(b.for_query("x").is_empty());
        assert!(b.for_query("").is_empty(), "blank keys are dropped");
        let names = b.for_query("n");
        assert_eq!(Boosts::rank(names, "Notes", "app:/Notes.app"), Some(1));
        assert_eq!(Boosts::rank(names, "Safari", "app:/Safari.app"), None);
        assert_eq!(
            Boosts::rank(&["app:/x.app".into()], "X", "app:/X.app"),
            Some(0)
        );
    }

    #[test]
    fn ranks_exact_then_prefix_then_word_then_substring() {
        let exact = score("safari", "Safari").unwrap();
        let prefix = score("saf", "Safari").unwrap();
        let word = score("studio", "Visual Studio Code").unwrap();
        let inner = score("tudio", "Visual Studio Code").unwrap();
        assert!(
            exact > prefix && prefix > word && word > inner,
            "{exact} {prefix} {word} {inner}"
        );
    }

    #[test]
    fn matches_acronyms_and_subsequences_and_rejects_the_rest() {
        assert_eq!(score("vsc", "Visual Studio Code"), Some(1000));
        assert!(score("sfri", "Safari").is_some());
        assert_eq!(score("xyz", "Safari"), None);
        assert_eq!(score("  ", "anything"), Some(0));
    }

    #[test]
    fn later_fields_weigh_less() {
        let title = score_fields("uuid", &["UUID", "Generate"]).unwrap();
        let keyword = score_fields("uuid", &["Generate", "uuid"]).unwrap();
        assert!(title > keyword);
    }
}
