//! The bar while the oracle listens (`!`): the results make way for a summoning circle, a ring
//! of the theme's marks (Sigil's runes, Arcane's sparkles) lit one after another round it like
//! a slow chant, over a glow that breathes. The circle loops on Rune's clock (`Cycle`), so it
//! costs no rebuilds. Once the oracle has risen out of it, its greeting writes itself in
//! beneath, letter by letter, each an arcane mark melting into glowing ink, as its answers do
//! (`scribe`); the field says nothing. The greeting is one line, so each letter's place is
//! measured from the text, with no layout read; it rebuilds each frame only while it's being
//! written (`writing`).

use std::f32::consts::TAU;

use rune::{
    Beat, Color, Cycle, Easing, El, Sequence, Shadow, Shape, Span, TextStyle, canvas, col, el, text,
};

use super::theme::Theme;
use super::{Look, font, runes, scribe};

/// The circle's diameter, in points, and how many marks are on it.
const RING: f32 = 132.0;
const MARKS: usize = 12;
/// Seconds for the light to go once round.
const CHANT: f32 = 3.6;
/// Each mark flares as the light passes, then dims to an ember.
const PASS: &[(f32, f32)] = &[(0.0, 1.0), (0.18, 0.35), (0.8, 0.18), (1.0, 1.0)];
const BREATH: &[(f32, f32)] = &[(0.0, 0.55), (0.5, 1.0), (1.0, 0.55)];

/// It's conjured as the wand wakes: the circle swells out of a speck past its size and
/// settles, and the words rise in after it.
const SWELL: &[Beat] = &[
    Beat::new(0.0).opacity(0.0).scale(0.2),
    Beat::new(0.12).opacity(0.0).scale(0.2),
    Beat::new(0.42)
        .opacity(1.0)
        .scale(1.08)
        .easing(Easing::OVERSHOOT),
    Beat::new(0.62).scale(1.0),
];

/// The greeting starts once the oracle has risen, and the pen goes slower than for answers:
/// it's being said.
const GREET_AT: f32 = 0.95;
const GREET_PACE: f32 = 0.055;

/// What the oracle says on its `wakes`th summoning (`Theme::greetings`).
pub fn greeting(theme: Theme, wakes: u64) -> &'static str {
    let lines = theme.greetings();
    lines[(wakes.wrapping_mul(5).wrapping_add(2) as usize) % lines.len()]
}

/// The greeting is still being written `since` seconds into a summoning.
pub fn writing(theme: Theme, wakes: u64, since: f32) -> bool {
    let letters = greeting(theme, wakes)
        .chars()
        .filter(|c| !c.is_whitespace())
        .count();
    since < GREET_AT + letters as f32 * GREET_PACE + scribe::WRITTEN
}

/// A wake's steps; each wake (`wakes`, counting them) replays them, as `Intro` does.
fn at(beats: &'static [Beat], delay: f64, wakes: u64) -> Sequence {
    Sequence::new(beats).delay(delay + (wakes % 2) as f64 * 0.001)
}

pub(super) fn view(theme: Theme, wakes: u64, since: f32, look: Look) -> El {
    let p = look.p;
    let mut circle = el().key("circle").size(RING, RING).a11y_hidden().inert();
    // The glow it's gathered round.
    let core = RING * 0.5;
    circle = circle.child(
        el().absolute((RING - core) / 2.0, (RING - core) / 2.0)
            .size(core, core)
            .radius(core / 2.0)
            .radial_gradient(
                [0.5, 0.5],
                core * 0.5,
                [
                    (0.0, p.glow.alpha(0.5 * p.radiance.sqrt())),
                    (0.6, p.glow2.alpha(0.16 * p.radiance.sqrt())),
                    (1.0, p.glow2.alpha(0.0)),
                ],
            )
            .cycle(Cycle {
                period: 2.2,
                phase: 0.0,
                stops: BREATH,
                still: 0.8,
                fps: 60.0,
            }),
    );
    // A hairline ring the marks stand on.
    let ring_inset = 14.0;
    circle = circle.child(
        el().absolute(ring_inset, ring_inset)
            .size(RING - 2.0 * ring_inset, RING - 2.0 * ring_inset)
            .radius(RING / 2.0)
            .border(1.0, p.glow.alpha(0.22))
            .box_shadow(Shadow {
                x: 0.0,
                y: 0.0,
                blur: 18.0,
                spread: 0.0,
                color: p.glow.alpha(0.18 * p.radiance),
                inset: false,
            }),
    );
    for i in 0..MARKS {
        let a = i as f32 / MARKS as f32 * TAU - TAU / 4.0;
        let r = RING / 2.0 - ring_inset;
        let (x, y) = (RING / 2.0 + r * a.cos(), RING / 2.0 + r * a.sin());
        let (mark, w, h) = mark(theme, i, look);
        circle = circle.child(mark.absolute(x - w / 2.0, y - h / 2.0).cycle(Cycle {
            period: CHANT,
            // Clockwise, one after another.
            phase: i as f32 / MARKS as f32,
            stops: PASS,
            still: 0.6,
            fps: 60.0,
        }));
    }
    col()
        .key("listening")
        .w_full()
        .h_full()
        .center()
        .gap(22.0)
        .child(circle.sequence(at(SWELL, 0.0, wakes)))
        .child(greeting_view(theme, wakes, since, look))
}

/// The greeting, written in: hidden letters (colour spans) under their marks (one canvas),
/// over a blurred copy that gives off the oracle's glow as each letter settles.
fn greeting_view(theme: Theme, wakes: u64, since: f32, look: Look) -> El {
    let p = look.p;
    let words = greeting(theme, wakes);
    let (voice, light) = theme.oracle_voice();
    let style = TextStyle {
        size: 21.0,
        line_height: 30.0,
        ..voice
    };
    let width = rune::text::advance(words, style).ceil() + 2.0;
    let height = style.line_height;
    let mut ink = Vec::new();
    let mut glow = Vec::new();
    let mut marks = Shape::new();
    let mut k = 0;
    for (i, ch) in words.char_indices() {
        if ch.is_whitespace() {
            continue;
        }
        let age = since - GREET_AT - k as f32 * GREET_PACE;
        k += 1;
        let end = i + ch.len_utf8();
        let color = scribe::letter_color(theme, p.text, age);
        ink.push(Span {
            color: Some(color),
            ..Span::new(i, end)
        });
        glow.push(Span {
            color: Some(if color.a < 0.01 {
                Color::TRANSPARENT
            } else {
                light
            }),
            ..Span::new(i, end)
        });
        let left = rune::text::advance(&words[..i], style);
        let wide = rune::text::advance(&words[i..end], style);
        marks = scribe::letter_mark(
            marks,
            ch,
            i + wakes as usize,
            age,
            [left + wide / 2.0, height / 2.0],
            height * 0.75,
            &p,
        );
    }
    el().key("greeting")
        .size(width, height)
        .a11y_hidden()
        .inert()
        .child(
            el().absolute(0.0, 0.0)
                .size(width, height)
                .blur(2.6)
                .opacity(0.6)
                .child(text(words).font(style).spans(glow)),
        )
        .child(
            el().absolute(0.0, 0.0)
                .size(width, height)
                .child(text(words).font(style).spans(ink)),
        )
        .child(canvas(marks).absolute(0.0, 0.0).size(width, height))
}

/// Mark `i` of the circle, and its size.
fn mark(theme: Theme, i: usize, look: Look) -> (El, f32, f32) {
    let p = look.p;
    match theme {
        Theme::Sigil => {
            let height = 11.0;
            let (w, h) = runes::view_size(height);
            (
                runes::view(i * 5 % runes::GLYPHS.len(), height, p.glow),
                w,
                h,
            )
        }
        Theme::Arcane => {
            let size = if i.is_multiple_of(3) { 15.0 } else { 10.0 };
            let color = p.glow.mix(p.glow2, (i % 4) as f32 / 3.0);
            let star = text("✦").font(font(size, 600.0)).color(color);
            (el().size(size, size).center().child(star), size, size)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{greeting, writing};
    use crate::views::theme::Theme;

    #[test]
    fn each_summoning_brings_another_greeting() {
        for theme in Theme::ALL {
            let said: std::collections::HashSet<_> = (1..8).map(|w| greeting(theme, w)).collect();
            assert!(said.len() > 3, "{theme:?} varies: {said:?}");
            assert_eq!(
                greeting(theme, 3),
                greeting(theme, 3),
                "and repeats for the same one"
            );
        }
        assert!(writing(Theme::Sigil, 1, 1.0));
        assert!(
            !writing(Theme::Sigil, 1, 10.0),
            "and it's written in a few seconds"
        );
    }
}
