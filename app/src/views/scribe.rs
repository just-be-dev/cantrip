//! The familiar's answer writing itself. As its text arrives, each character comes into being
//! as an arcane mark where it will stand (Sigil: a rune that flickers through others before it
//! settles on the letter's own; Arcane: a star that twinkles and shrinks into it), then melts
//! into the letter, which glows and cools to ink. The pen keeps its own pace: a burst of text
//! is written out a character at a time, quicker when it falls behind.
//!
//! The letters stay in the Markdown the view draws: highlights hide and colour them
//! (`Markdown::highlights`), and the marks are drawn over them in one `Shape` layer inside the
//! scrolling page. Where a mark goes is read back from layout (`rune::memo::layout`) a word at a
//! time, and once per word: a highlight's rect costs a pass over every highlight in its text
//! (and another layout pass when it's new), so reading each character's every frame made
//! streaming crawl at 20 fps. A word's rect is kept (`Scribe::places`) for the moment its marks
//! show, and its marks are spaced along it. Like the wand's spells, all of it is a function of
//! the frame clock.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;

use rune::{Color, El, Shape, canvas, el};
use rune_kit::markdown::Highlight;

use super::palette::Palette;
use super::runes;
use super::theme::Theme;

/// Seconds a character spends as a mark, melting into the letter, and cooling.
const MARK: f32 = 0.26;
const MELT: f32 = 0.16;
const COOL: f32 = 0.6;
const LIFE: f32 = MARK + MELT + COOL;
/// Seconds between characters, at the pen's easiest pace and when it's catching up.
const PACE: f32 = 0.02;
const HURRY: f32 = 0.004;
/// The pen never falls further behind than this many seconds: past it, what's waiting shows.
const LAG: f32 = 1.0;
/// Text that comes in a heap this big (a conversation opened again, say) just shows.
const HEAP: usize = 400;

/// Text that arrived together: bytes `start..end` of one of the view's Markdown sources (its
/// `markdown`, or an utterance of its transcript, by index), written from `at`, a character
/// every `pace` seconds.
#[derive(Clone, Debug, PartialEq)]
struct Arrival {
    source: usize,
    start: usize,
    end: usize,
    at: f64,
    pace: f32,
}

/// What's being written into one view.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scribe {
    arrivals: Vec<Arrival>,
    /// When the pen is free for what arrives next.
    pen: f64,
    /// Where each word with marks showing was laid out, by source and start: read back once
    /// (see the module's notes), by the view as it draws.
    places: RefCell<HashMap<(usize, usize), [f32; 4]>>,
}

/// A character on the page and where it is in coming into being.
pub struct Mark {
    /// Which source it's in.
    pub source: usize,
    /// The key its highlight goes by.
    pub key: String,
    /// The word it's in (bytes of its source), which of the word's letters it is, and how many
    /// letters the word shows (Markdown's markers don't).
    pub word: Range<usize>,
    pub letter: usize,
    pub letters: usize,
    pub ch: char,
    /// The byte it starts at (seeds its flicker).
    pub at: usize,
    /// Seconds since the pen reached it.
    pub age: f32,
}

impl Scribe {
    /// Source `source` of the view went from `before` to `after` at `now`: whatever's new is
    /// written.
    pub fn arrived(&mut self, source: usize, before: &str, after: &str, now: f64) {
        let mut same = before
            .bytes()
            .zip(after.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        while !after.is_char_boundary(same) {
            same -= 1;
        }
        // Anything rewritten is written again, and its words found afresh.
        self.arrivals
            .retain(|a| a.source != source || a.end <= same);
        self.places
            .get_mut()
            .retain(|&(s, start), _| s != source || start < same);
        if same >= after.len() {
            return;
        }
        let count = after[same..].chars().filter(|c| !c.is_whitespace()).count();
        if count > HEAP {
            return;
        }
        // Too far behind, it catches up at once: what's waiting is written now.
        let late = (self.pen - now) as f32 - LAG;
        if late > 0.0 {
            for a in &mut self.arrivals {
                a.at -= late as f64;
            }
            self.pen -= late as f64;
        }
        let at = self.pen.max(now);
        // Behind, it hurries.
        let behind = (at - now) as f32;
        let pace = (PACE - behind * 0.03).clamp(HURRY, PACE);
        self.pen = at + (count as f32 * pace) as f64;
        self.arrivals.push(Arrival {
            source,
            start: same,
            end: after.len(),
            at,
            pace,
        });
    }

    /// Something is still being written or cooling at `t`.
    pub fn active(&self, t: f64) -> bool {
        self.pen + LIFE as f64 > t && !self.arrivals.is_empty()
    }

    /// Forgets what's long written.
    pub fn settle(&mut self, t: f64) {
        if !self.active(t) {
            self.arrivals.clear();
            self.places.get_mut().clear();
        }
    }

    /// The characters of `sources` still coming into being at `t`.
    pub fn marks(&self, sources: &[&str], t: f64) -> Vec<Mark> {
        let mut marks = Vec::new();
        for a in &self.arrivals {
            let Some(src) = sources.get(a.source) else {
                continue;
            };
            let Some(text) = src.get(a.start..a.end.min(src.len())) else {
                continue;
            };
            let mut k = 0;
            for (i, ch) in text.char_indices() {
                if ch.is_whitespace() {
                    continue;
                }
                let age = (t - a.at) as f32 - k as f32 * a.pace;
                k += 1;
                if age < LIFE {
                    let at = a.start + i;
                    let word = word_at(src, at);
                    let shown = |c: &char| !c.is_whitespace() && !is_marker(*c);
                    marks.push(Mark {
                        source: a.source,
                        key: format!("scribe-{}-{at}", a.source),
                        letter: src[word.start..at].chars().filter(shown).count(),
                        letters: src[word.clone()].chars().filter(shown).count(),
                        word,
                        ch,
                        at,
                        age,
                    });
                }
            }
        }
        marks
    }
}

/// The whitespace-separated word of `src` around byte `at`.
fn word_at(src: &str, at: usize) -> Range<usize> {
    let start = src[..at]
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map_or(0, |(i, c)| i + c.len_utf8());
    let end = src[at..]
        .char_indices()
        .find(|(_, c)| c.is_whitespace())
        .map_or(src.len(), |(i, _)| at + i);
    start..end
}

/// Markdown's markers, which don't show as letters.
fn is_marker(c: char) -> bool {
    matches!(c, '*' | '_' | '`' | '#' | '>' | '|' | '~')
}

/// The key a word's rect is read back under.
fn word_key(source: usize, word: &Range<usize>) -> String {
    format!("scribe-word-{source}-{}", word.start)
}

/// How the letters of source `source` show: hidden until their marks melt, then glowing,
/// cooling to `ink`. `glow`: for the soft copy under the oracle's words, which only follows
/// along (its highlights aren't read back).
pub fn highlights(
    marks: &[Mark],
    source: usize,
    theme: Theme,
    ink: Color,
    glow: bool,
) -> Vec<(Range<usize>, Highlight)> {
    let hot = if glow { ink } else { hot(theme) };
    // A key on each word with marks showing, for `overlay` to find it by. They paint nothing,
    // and come first so the letters' colours lie over them.
    let mut words: Vec<(Range<usize>, Highlight)> = Vec::new();
    if !glow {
        for m in marks
            .iter()
            .filter(|m| m.source == source && m.age < MARK + MELT)
        {
            if words.last().is_none_or(|(w, _)| *w != m.word) {
                let key = word_key(source, &m.word);
                words.push((
                    m.word.clone(),
                    Highlight::new().bg(Color::TRANSPARENT).key(key),
                ));
            }
        }
    }
    // The letters' colours, a range to each run of letters that look alike: one highlight per
    // letter made every highlight's rect cost as much as all of them (see the module's notes),
    // and what's not written yet is a single hidden run. Colours cooling are taken in steps.
    let mut runs: Vec<(Range<usize>, Color)> = Vec::new();
    for m in marks.iter().filter(|m| m.source == source) {
        let color = if m.age < MARK {
            Color::TRANSPARENT
        } else if m.age < MARK + MELT {
            hot.alpha(step((m.age - MARK) / MELT))
        } else {
            hot.mix(ink, step((m.age - MARK - MELT) / COOL))
        };
        let end = m.at + m.ch.len_utf8();
        match runs.last_mut() {
            // Only whitespace lies between marks next to each other in a source.
            Some((range, last)) if *last == color && range.end <= m.at => range.end = end,
            _ => runs.push((m.at..end, color)),
        }
    }
    let prefix = if glow { "glow" } else { "ink" };
    let letters = runs.into_iter().map(|(range, color)| {
        let key = format!("scribe-{prefix}-{source}-{}", range.start);
        (
            range,
            Highlight::new().bg(Color::TRANSPARENT).fg(color).key(key),
        )
    });
    words.extend(letters);
    words
}

/// `k` (0…1) in sixteen steps, so letters a moment apart share a colour.
fn step(k: f32) -> f32 {
    (k.clamp(0.0, 1.0) * 16.0).round() / 16.0
}

/// The glow a letter is born in.
fn hot(theme: Theme) -> Color {
    let p = theme.palette();
    match theme {
        Theme::Sigil => p.glow.mix(Color::WHITE, 0.35),
        Theme::Arcane => p.glow2.mix(Color::WHITE, 0.4),
    }
}

/// The marks over their letters, in a layer laid over the page at `origin` (window points)
/// and `size`: their rects are read from the last layout, so a mark shows from the frame after
/// its letter is laid out.
pub fn overlay(
    scribe: &Scribe,
    marks: &[Mark],
    origin: [f32; 2],
    size: [f32; 2],
    p: &Palette,
) -> Option<El> {
    let mut places = scribe.places.borrow_mut();
    let mut shape = Shape::new();
    let mut any = false;
    // One read per word (see the module's notes).
    let mut word: Option<(usize, usize, Option<[f32; 4]>)> = None;
    for m in marks.iter().filter(|m| m.age < MARK + MELT) {
        if word.is_none_or(|(s, start, _)| s != m.source || start != m.word.start) {
            let place = (m.source, m.word.start);
            let rect = places.get(&place).copied().or_else(|| {
                let rect = rune::memo::layout(&word_key(m.source, &m.word))?;
                places.insert(place, rect);
                Some(rect)
            });
            word = Some((m.source, m.word.start, rect));
        }
        let Some((_, _, Some([wx, y, ww, h]))) = word else {
            continue;
        };
        if m.age < 0.0 || is_marker(m.ch) {
            continue;
        }
        // Its place along the word.
        let w = ww / m.letters.max(1) as f32;
        let x = wx + w * m.letter as f32;
        // It flares in, holds (flickering), and melts as the letter shows.
        let alpha = if m.age < 0.05 {
            m.age / 0.05
        } else if m.age < MARK {
            1.0
        } else {
            1.0 - (m.age - MARK) / MELT
        };
        let center = [x - origin[0] + w / 2.0, y - origin[1] + h / 2.0];
        shape = mark(shape, m, center, h, alpha, p);
        any = true;
    }
    any.then(|| {
        el().key("scribe")
            .absolute(0.0, 0.0)
            .size(size[0], size[1])
            .inert()
            .a11y_hidden()
            .child(canvas(shape).size(size[0], size[1]))
    })
}

/// One character's mark, in the theme's magic, `height` the line's.
fn mark(shape: Shape, m: &Mark, at: [f32; 2], height: f32, alpha: f32, p: &Palette) -> Shape {
    glyph(shape, m.ch, m.at, m.age, at, height, alpha, p)
}

// A single letter's coming into being, for writing outside the page (the oracle's greeting,
// `listening.rs`), where its place is known without reading layout.

/// Seconds a letter takes from the pen's touch to cooled ink.
pub(super) const WRITTEN: f32 = LIFE;

/// How letter-in-being `age` seconds old shows: hidden, then glowing, cooling to `ink`.
pub(super) fn letter_color(theme: Theme, ink: Color, age: f32) -> Color {
    let hot = hot(theme);
    if age < MARK {
        Color::TRANSPARENT
    } else if age < MARK + MELT {
        hot.alpha(((age - MARK) / MELT).clamp(0.0, 1.0))
    } else {
        hot.mix(ink, ((age - MARK - MELT) / COOL).clamp(0.0, 1.0))
    }
}

/// Its mark over its place `at`, if it shows one yet (or still).
#[allow(clippy::too_many_arguments)]
pub(super) fn letter_mark(
    shape: Shape,
    ch: char,
    seed: usize,
    age: f32,
    at: [f32; 2],
    height: f32,
    p: &Palette,
) -> Shape {
    if !(0.0..MARK + MELT).contains(&age) {
        return shape;
    }
    let alpha = if age < 0.05 {
        age / 0.05
    } else if age < MARK {
        1.0
    } else {
        1.0 - (age - MARK) / MELT
    };
    glyph(shape, ch, seed, age, at, height, alpha, p)
}

#[allow(clippy::too_many_arguments)]
fn glyph(
    shape: Shape,
    ch: char,
    seed: usize,
    age: f32,
    at: [f32; 2],
    height: f32,
    alpha: f32,
    p: &Palette,
) -> Shape {
    let m = Mark {
        source: 0,
        key: String::new(),
        word: 0..0,
        letter: 0,
        letters: 1,
        ch,
        at: seed,
        age,
    };
    let m = &m;
    match p.theme {
        Theme::Sigil => {
            // Runes flicker by until it settles on the letter's own.
            let settle = MARK * 0.55;
            let index = if m.age < settle {
                let step = (m.age / 0.06) as usize;
                (m.at * 7 + step * 5) % runes::GLYPHS.len()
            } else {
                runes::of(m.ch)
            };
            let rise = 2.0 * (1.0 - (m.age / MARK).min(1.0));
            let lines = runes::strokes(index, [at[0], at[1] - rise], height * 0.62, 0.0);
            let mut shape = shape;
            for line in &lines {
                shape = shape.stroke(line.clone(), 3.4, p.glow.alpha(0.28 * alpha));
            }
            for line in lines {
                shape = shape.stroke(line, 1.2, p.glow.mix(Color::WHITE, 0.25).alpha(alpha));
            }
            shape
        }
        Theme::Arcane => {
            // A star that twinkles, turns and shrinks into the letter.
            let shrink = if m.age < MARK {
                1.0
            } else {
                1.0 - 0.7 * ((m.age - MARK) / MELT)
            };
            let twinkle = 0.85 + 0.15 * (m.age * 40.0 + m.at as f32).sin();
            let r = height * 0.34 * shrink * twinkle;
            let turn = m.age * 3.0 + m.at as f32 * 0.7;
            let color = p.glow2.mix(Color::WHITE, 0.35);
            let shape = shape.fill(disc(at, r * 0.9), p.glow.alpha(0.22 * alpha));
            shape.fill(star(at, r, turn), color.alpha(alpha))
        }
    }
}

fn disc(at: [f32; 2], r: f32) -> Vec<[f32; 2]> {
    (0..16)
        .map(|i| {
            let a = i as f32 / 16.0 * std::f32::consts::TAU;
            [at[0] + r * a.cos(), at[1] + r * a.sin()]
        })
        .collect()
}

/// A four-pointed star.
fn star(at: [f32; 2], r: f32, turn: f32) -> Vec<[f32; 2]> {
    (0..8)
        .map(|i| {
            let a = turn + i as f32 / 8.0 * std::f32::consts::TAU;
            let r = if i % 2 == 0 { r } else { r * 0.28 };
            [at[0] + r * a.cos(), at[1] + r * a.sin()]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{LIFE, MARK, Scribe};

    #[test]
    fn new_text_is_written_a_character_at_a_time() {
        let mut scribe = Scribe::default();
        scribe.arrived(0, "> hi\n\n", "> hi\n\nHello there", 10.0);
        let marks = scribe.marks(&["> hi\n\nHello there"], 10.0);
        assert_eq!(marks.len(), 10, "every new character but the space");
        assert_eq!(marks[0].ch, 'H');
        assert!(
            marks[0].age >= 0.0 && marks[9].age < 0.0,
            "the pen goes along them"
        );
        // More arrives while it writes: it waits its turn.
        scribe.arrived(
            0,
            "> hi\n\nHello there",
            "> hi\n\nHello there, friend",
            10.05,
        );
        let later = scribe.marks(&["> hi\n\nHello there, friend"], 10.05);
        let comma = later.iter().find(|m| m.ch == ',').unwrap();
        assert!(comma.age < -0.1, "after the rest: {}", comma.age);
        assert!(scribe.active(10.5));
        assert!(!scribe.active(10.0 + 30.0 * 0.02 + LIFE as f64 + 0.1));
    }

    #[test]
    fn each_utterance_is_written_where_it_is() {
        let mut scribe = Scribe::default();
        scribe.arrived(1, "", "Hi", 0.0);
        scribe.arrived(2, "", "ok", 0.0);
        let marks = scribe.marks(&["you", "Hi", "ok"], 2.0 * MARK as f64);
        let keys: Vec<_> = marks.iter().map(|m| m.key.as_str()).collect();
        assert_eq!(
            keys,
            ["scribe-1-0", "scribe-1-1", "scribe-2-0", "scribe-2-1"]
        );
    }

    #[test]
    fn rewritten_text_is_written_again() {
        let mut scribe = Scribe::default();
        scribe.arrived(0, "", "abc", 0.0);
        scribe.arrived(0, "abc", "abX", 5.0);
        let marks = scribe.marks(&["abX"], 5.0 + MARK as f64);
        assert_eq!(marks.len(), 1, "only the changed part");
        assert_eq!(marks[0].ch, 'X');
    }
}
