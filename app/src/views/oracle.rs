//! The familiar the wand summons for the agent (`!`): an oracle, a small flame of a creature with
//! two ink-dark eyes. It rises out of the summoning circle while it listens (`listening.rs`),
//! then keeps the conversation company from the corner of the answer, acting out its turn:
//! it looks up and turns things over while thinking, narrows its eyes and spins sparks while
//! a tool runs, hops along as its answer arrives, beams when it's done, and gutters when it
//! fails. It blinks, glances about, and perks up when you type to it.
//!
//! Like the wand it's drawn on the CPU into `Pixels` on the frame clock, so it moves without
//! rebuilding the view. It's drawn from signed distances: a flame-shaped body (an uneven
//! capsule whose tip wavers), a glow around it, eyes cut into it, and motes round it. A frame
//! depends only on the frame clock and what it was told, so headless renders repeat. Reduce
//! Motion holds it still. Nothing draws while it's away.

use std::cell::Cell;
use std::f32::consts::TAU;
use std::time::Duration;

use rune::{Color, El, Pixels, Transition, Tx, el};

use super::palette::Palette;
use super::theme::Theme;

/// Its square, in points.
pub const CANVAS: f32 = 92.0;
/// Seconds to rise out of the circle, and to fade back into nothing.
const ENTER: f32 = 0.7;
const EXIT: f32 = 0.4;
/// It comes a beat after the wand casts the circle.
const ENTER_DELAY: f32 = 0.28;
/// Seconds to blend from one mood into the next.
const BLEND: f32 = 0.4;
const IDLE_FPS: f64 = 30.0;

/// What the familiar is doing for the user, as the conversation's view reports it
/// (`Activity`), or listening for a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Familiar {
    /// Waiting for a word (or a reply).
    Listening,
    Thinking,
    /// Running a tool.
    Working,
    /// Its answer is arriving.
    Speaking,
    Failed,
}

impl Familiar {
    fn busy(self) -> bool {
        matches!(
            self,
            Familiar::Thinking | Familiar::Working | Familiar::Speaking
        )
    }
}

/// How it looks in a mood, at a moment; moods blend into each other through these.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Look {
    /// Where its eyes point, -1…1 each way (y up).
    gaze: [f32; 2],
    /// How open its eyes are (1 round, 0 shut), before blinking.
    open: f32,
    /// How brightly it burns, 1 at rest.
    glow: f32,
    /// How grey it's gone (failing).
    pale: f32,
    /// How far its tip leans, and how fast its flame flickers.
    lean: f32,
    flicker: f32,
    /// Motes: thinking's slow ring above its head, working's fast sparks round it.
    ponder: f32,
    conjure: f32,
}

impl Look {
    fn of(mood: Familiar, t: f32) -> Look {
        let pulse = 0.5 + 0.5 * (t * 3.0).sin();
        match mood {
            Familiar::Listening => Look {
                gaze: [-0.7, 0.55],
                open: 1.0,
                glow: 1.0,
                lean: -0.05,
                flicker: 1.0,
                ..Look::default()
            },
            Familiar::Thinking => Look {
                gaze: [0.6, 0.85],
                open: 0.7,
                glow: 0.9 + 0.3 * pulse,
                lean: 0.08 * (t * 1.3).sin(),
                flicker: 1.2,
                ponder: 1.0,
                ..Look::default()
            },
            Familiar::Working => Look {
                gaze: [-0.45, -0.8],
                open: 0.45,
                glow: 1.3 + 0.15 * (t * 17.0).sin() * (t * 7.0).sin(),
                lean: -0.1,
                flicker: 2.2,
                conjure: 1.0,
                ..Look::default()
            },
            Familiar::Speaking => Look {
                gaze: [-0.85, -0.35],
                open: 0.95,
                glow: 1.12,
                lean: -0.12,
                flicker: 1.4,
                ..Look::default()
            },
            Familiar::Failed => Look {
                gaze: [0.0, -0.9],
                open: 0.55,
                glow: 0.55,
                pale: 0.7,
                lean: 0.18,
                flicker: 0.5,
                ..Look::default()
            },
        }
    }

    fn lerp(self, o: Look, k: f32) -> Look {
        let m = |a: f32, b: f32| a + (b - a) * k;
        Look {
            gaze: [m(self.gaze[0], o.gaze[0]), m(self.gaze[1], o.gaze[1])],
            open: m(self.open, o.open),
            glow: m(self.glow, o.glow),
            pale: m(self.pale, o.pale),
            lean: m(self.lean, o.lean),
            flicker: m(self.flicker, o.flicker),
            ponder: m(self.ponder, o.ponder),
            conjure: m(self.conjure, o.conjure),
        }
    }
}

/// The familiar's state, and the image it last drew. Lives in the store;
/// `Cantrip::animate_oracle` calls `frame` at the start of every frame.
pub struct Oracle {
    pixels: Pixels,
    scale: Cell<f32>,
    theme: Theme,
    now: f64,
    drawn: Option<(f64, f32)>,
    still: bool,
    /// When it was summoned, and when it was sent away (it fades, then it's gone).
    summoned: Option<f64>,
    dismissed: Option<f64>,
    mood: Familiar,
    mood_since: f64,
    look_from: Look,
    /// When it last heard a keystroke, last had words arrive, and finished an answer.
    heard: f64,
    murmured: f64,
    finished: f64,
}

impl Default for Oracle {
    fn default() -> Self {
        Self::new()
    }
}

impl Oracle {
    pub fn new() -> Oracle {
        let never = f64::NEG_INFINITY;
        Oracle {
            pixels: Pixels::new(),
            scale: Cell::new(2.0),
            theme: Theme::default(),
            now: 0.0,
            drawn: None,
            still: false,
            summoned: None,
            dismissed: None,
            mood: Familiar::Listening,
            mood_since: never,
            look_from: Look::of(Familiar::Listening, 0.0),
            heard: never,
            murmured: never,
            finished: never,
        }
    }

    /// It's here (or on its way in or out), so the view gives it a place.
    pub fn present(&self) -> bool {
        self.summoned.is_some()
    }

    /// Someone typed to it: it perks up.
    pub fn heard(&mut self) {
        self.heard = self.now;
    }

    /// Words of its answer arrived: a little hop.
    pub fn murmur(&mut self) {
        if self.now - self.murmured > 0.22 {
            self.murmured = self.now;
        }
    }

    /// The familiar, `size` points square, at its frame's image.
    pub fn view(&self, scale: f32) -> El {
        self.scale.set(scale);
        el().size(CANVAS, CANVAS)
            .pixels(&self.pixels)
            .transition(Transition::none())
            .inert()
            .a11y_hidden()
    }

    /// Advances to `t`: summons it when `doing` names something and it's away, sends it away
    /// when `doing` is `None`, and follows its moods. Draws a frame if one is due. True when the
    /// view must rebuild (it came or went).
    pub fn frame(
        &mut self,
        t: f64,
        doing: Option<Familiar>,
        theme: Theme,
        shown: bool,
        still: impl FnOnce() -> bool,
        tx: &mut Tx,
    ) -> bool {
        let dirty = self.step(t, doing, theme, still);
        if !self.present() || !shown {
            self.drawn = None;
            return dirty;
        }
        let scale = self.scale.get();
        let busy = self.mood.busy()
            || self.age(t) < (ENTER_DELAY + ENTER + 0.3)
            || self.dismissed.is_some()
            || t - self.finished < 1.4;
        let due = match self.drawn {
            None => true,
            Some((_, at)) if at != scale => true,
            Some(_) if self.still => false,
            Some((last, _)) => busy || t - last >= 1.0 / IDLE_FPS - 0.002,
        };
        if !self.still {
            tx.wake_after(Duration::from_secs_f64(if busy {
                0.0
            } else {
                1.0 / IDLE_FPS
            }));
        }
        if due {
            let (side, rgba) = self.render(t, scale, &theme.palette());
            self.pixels.set(side, side, rgba);
            self.drawn = Some((t, scale));
        }
        dirty
    }

    /// Runs its state to `t`; true when it came or went.
    fn step(
        &mut self,
        t: f64,
        doing: Option<Familiar>,
        theme: Theme,
        still: impl FnOnce() -> bool,
    ) -> bool {
        self.now = t;
        let was = self.present();
        match (doing, self.summoned, self.dismissed) {
            (Some(_), None, _) => {
                self.summoned = Some(t);
                self.dismissed = None;
                self.still = still();
                self.drawn = None;
            }
            (Some(_), Some(_), Some(_)) => {
                // Called back before it had gone: it comes straight back.
                self.summoned = Some(t - ENTER as f64 - ENTER_DELAY as f64);
                self.dismissed = None;
            }
            (None, Some(_), None) => self.dismissed = Some(t),
            (None, Some(_), Some(gone)) if t - gone > EXIT as f64 => {
                self.summoned = None;
                self.dismissed = None;
            }
            _ => {}
        }
        if let Some(mood) = doing
            && mood != self.mood
        {
            if self.mood.busy() && mood == Familiar::Listening {
                self.finished = t;
            }
            self.look_from = self.look(t);
            self.mood = mood;
            self.mood_since = t;
        }
        if theme != self.theme {
            self.theme = theme;
            self.drawn = None;
        }
        was != self.present()
    }

    /// Draws a frame at `t`, for benchmarks.
    #[cfg(test)]
    pub fn bench_render(&mut self, t: f64) {
        self.summoned = Some(-10.0);
        self.mood = Familiar::Working;
        let (side, rgba) = self.render(t, 2.0, &Theme::Sigil.palette());
        self.pixels.set(side, side, rgba);
    }

    fn age(&self, t: f64) -> f32 {
        self.summoned.map_or(f32::INFINITY, |s| (t - s) as f32)
    }

    /// Its look now: the mood blended in from where the last left off.
    fn look(&self, t: f64) -> Look {
        let k = smoothstep(0.0, 1.0, ((t - self.mood_since) as f32) / BLEND);
        self.look_from.lerp(Look::of(self.mood, t as f32), k)
    }

    // MARK: Drawing

    fn render(&self, t: f64, scale: f32, p: &Palette) -> (u32, Vec<u8>) {
        let side = ((CANVAS * scale).round() as usize).max(1);
        let tf = if self.still { 1.0 } else { t as f32 };
        let mut look = if self.still {
            Look::of(self.mood, 1.0)
        } else {
            self.look(t)
        };
        // Perked up by typing: eyes wide, on the field.
        let heard = if self.still {
            0.0
        } else {
            1.0 - smoothstep(0.6, 1.2, (t - self.heard) as f32)
        };
        look.gaze = mix2(look.gaze, [-0.85, 0.75], heard);
        look.open += 0.2 * heard;
        look.glow += 0.15 * heard;

        // Coming and going: it rises out of the circle, swelling past its size, and fades up
        // and away when it goes.
        let (mut k, mut rise, mut flash) = (1.0, 0.0, -1.0);
        if !self.still {
            let a = self.age(t) - ENTER_DELAY;
            if a < 0.0 {
                k = 0.0;
            } else if a < ENTER {
                let u = a / ENTER;
                k = overshoot(u);
                rise = -0.45 * (1.0 - ease_out(u));
                flash = a;
            }
            if let Some(gone) = self.dismissed {
                let d = ((t - gone) as f32 / EXIT).clamp(0.0, 1.0);
                k *= 1.0 - ease_in(d);
                rise += 0.35 * d;
            }
        }

        // Bobbing and breathing, a hop when words arrive, a bounce when it's done.
        let bob = 0.045 * (tf * 2.1).sin();
        let hop = 0.07 * kick((t - self.murmured) as f32, 18.0, 9.0).max(0.0);
        let done = (t - self.finished) as f32;
        let bounce = 0.12 * kick(done, 11.0, 5.0).max(0.0);
        let breathe = 1.0 + 0.025 * (tf * 2.6).sin();
        let happy = !self.still && done < 1.3;

        // Blinks: every few seconds, quickly; not while beaming.
        let blink = if self.still || happy {
            1.0
        } else {
            let period = 3.6;
            let n = (tf / period).floor();
            let at = n * period + hash(n as u32, 7) * 2.0;
            let b = ((tf - at) / 0.13).clamp(0.0, 1.0);
            if (0.0..1.0).contains(&b) && tf >= at {
                (1.0 - (std::f32::consts::PI * b).sin()).max(0.08)
            } else {
                1.0
            }
        };
        // Its eyes wander a little around where they're looking.
        let glance = {
            let n = (tf / 2.3).floor() as u32;
            [0.25 * (hash(n, 3) - 0.5), 0.2 * (hash(n, 5) - 0.5)]
        };
        let gaze = [
            (look.gaze[0] + glance[0]).clamp(-1.0, 1.0),
            (look.gaze[1] + glance[1]).clamp(-1.0, 1.0),
        ];

        let colors = Colors::of(p, look.pale);
        let shape = Shape {
            t: tf,
            k: (k * breathe).max(0.0),
            y: bob + hop + bounce + rise,
            lean: look.lean,
            flicker: look.flicker,
            gaze,
            open: (look.open * blink).max(0.0),
            happy,
            sad: look.pale,
        };
        let px = 2.0 / side as f32;
        let motes = motes(tf, &look, self.theme);
        let mut out = Vec::with_capacity(side * side * 4);
        for j in 0..side {
            for i in 0..side {
                let u = (i as f32 + 0.5) * px - 1.0;
                let v = 1.0 - (j as f32 + 0.5) * px;
                let mut c = shade([u, v], px, &shape, &look, &colors, &motes, flash);
                // Its light fades out before the canvas's edge, so no square shows.
                let edge = 1.0 - smoothstep(0.82, 0.98, u.abs().max(v.abs()));
                for v in &mut c {
                    *v *= edge;
                }
                out.extend_from_slice(&encode(c));
            }
        }
        (side as u32, out)
    }
}

/// Where the body is and how it's set, for one frame.
struct Shape {
    t: f32,
    /// Its size, 0 (gone) to 1.
    k: f32,
    /// Lifted by this much.
    y: f32,
    lean: f32,
    flicker: f32,
    gaze: [f32; 2],
    open: f32,
    happy: bool,
    sad: f32,
}

struct Colors {
    body: [f32; 3],
    tip: [f32; 3],
    core: [f32; 3],
    glow: [f32; 3],
    eye: [f32; 3],
    mote: [f32; 3],
}

impl Colors {
    fn of(p: &Palette, pale: f32) -> Colors {
        let rgb = |c: Color| [c.r, c.g, c.b];
        let grey = |c: [f32; 3]| {
            let l = 0.3 * c[0] + 0.55 * c[1] + 0.15 * c[2];
            mix3(c, [l * 0.7; 3], pale)
        };
        let (body, tip, core, eye) = match p.theme {
            Theme::Sigil => (
                rgb(p.glow),
                rgb(p.glow.mix(p.glow2, 0.35)),
                [1.0, 0.92, 0.74],
                [0.012, 0.01, 0.016],
            ),
            Theme::Arcane => (
                rgb(p.glow),
                rgb(p.glow2),
                [0.92, 0.86, 1.0],
                [0.02, 0.008, 0.05],
            ),
        };
        Colors {
            body: grey(body),
            tip: grey(tip),
            core: grey(core),
            glow: grey(mix3(body, tip, 0.4)),
            eye,
            mote: grey(mix3(core, tip, 0.3)),
        }
    }
}

/// A glowing point.
struct Mote {
    at: [f32; 2],
    radius: f32,
    strength: f32,
}

fn motes(t: f32, look: &Look, theme: Theme) -> Vec<Mote> {
    let mut motes = Vec::new();
    // Embers drifting up off it (Sigil's sparser and slower, like its dust).
    let (embers, speed) = match theme {
        Theme::Sigil => (4, 0.28),
        Theme::Arcane => (6, 0.4),
    };
    for i in 0..embers {
        let h = hash(i, 11);
        let f = (t * speed + h).fract();
        motes.push(Mote {
            at: [
                0.42 * (h - 0.5) + 0.07 * (t * 2.0 + h * TAU).sin(),
                -0.1 + 1.0 * f,
            ],
            radius: 0.022 + 0.012 * hash(i, 13),
            strength: 0.8 * (1.0 - f) * smoothstep(0.0, 0.15, f),
        });
    }
    // Thinking: three slow lights circling above its head.
    for i in 0..3 {
        let a = t * 2.2 + i as f32 * TAU / 3.0;
        motes.push(Mote {
            at: [0.36 * a.cos(), 0.7 + 0.08 * a.sin()],
            radius: 0.035,
            strength: look.ponder * (0.6 + 0.4 * a.sin()),
        });
    }
    // Working: sparks spinning fast round it.
    for i in 0..7 {
        let a = -t * 5.5 + i as f32 * TAU / 7.0;
        let r = 0.6 + 0.06 * (t * 9.0 + i as f32).sin();
        motes.push(Mote {
            at: [r * a.cos(), 0.08 + 0.75 * r * a.sin()],
            radius: 0.026,
            strength: look.conjure * (0.55 + 0.45 * (t * 13.0 + i as f32 * 1.7).sin()),
        });
    }
    motes
}

/// One pixel at `q` (canvas units, -1…1, y up), premultiplied linear RGBA.
fn shade(
    q: [f32; 2],
    px: f32,
    s: &Shape,
    look: &Look,
    c: &Colors,
    motes: &[Mote],
    flash: f32,
) -> [f32; 4] {
    let mut out = [0.0f32; 4];
    let add = |out: &mut [f32; 4], color: [f32; 3], a: f32| {
        let a = a.clamp(0.0, 1.0);
        out[0] += color[0] * a;
        out[1] += color[1] * a;
        out[2] += color[2] * a;
        out[3] = (out[3] + a).min(1.0);
    };
    // The circle's flash as it arrives.
    if (0.0..0.55).contains(&flash) {
        let r = 0.15 + 0.6 * ease_out(flash / 0.55);
        let d = ((q[0] * q[0] + (q[1] + 0.05) * (q[1] + 0.05)).sqrt() - r).abs();
        add(
            &mut out,
            c.glow,
            (1.0 - flash / 0.55) * (-d * d / 0.0025).exp() * 0.8,
        );
    }
    if s.k > 0.002 {
        // Into the body's own frame: centred, unscaled.
        let mut p = [q[0] / s.k, (q[1] - s.y) / s.k];
        let pxk = px / s.k;
        // The flame flickers, more toward its tip.
        let rise = smoothstep(-0.15, 0.6, p[1]);
        p[0] += rise
            * s.flicker
            * (0.03 * (9.0 * p[1] - 8.0 * s.t).sin() + 0.018 * (5.0 * p[1] + 3.0 * s.t).sin());
        let tip = [
            s.lean + 0.07 * (1.7 * s.t).sin() * s.flicker.min(1.5),
            0.6 + 0.04 * (3.1 * s.t).sin(),
        ];
        let d = uneven_capsule(p, [0.0, -0.12], 0.36, tip, 0.03);
        // Glow round it (gone by a canvas-width away).
        if d < 1.3 {
            let g = (-d.max(0.0) * 6.5).exp() * 0.5 * look.glow;
            add(&mut out, c.glow, g * 0.85);
        }
        // The body, its colour rising from body to tip, a hot core inside.
        let cover = (0.5 - d / pxk).clamp(0.0, 1.0);
        if cover > 0.0 {
            let depth = (-d / 0.26).clamp(0.0, 1.0);
            let shade = mix3(c.body, c.tip, smoothstep(-0.1, 0.55, p[1]));
            let hot = smoothstep(0.1, 0.95, depth) * (0.75 + 0.25 * look.glow.min(1.3));
            let mut color = mix3(shade, c.core, hot);
            let mut alpha = cover * (1.0 - 0.45 * smoothstep(0.2, 0.62, p[1]));
            // Eyes, cut into the face in ink.
            let eye = eyes(p, s, pxk);
            if eye.0 > 0.0 {
                color = mix3(color, c.eye, eye.0);
                alpha = alpha.max(eye.0 * cover);
            }
            if eye.1 > 0.0 {
                color = mix3(color, [1.0, 1.0, 1.0], eye.1);
            }
            for i in 0..3 {
                out[i] = color[i] * alpha + out[i] * (1.0 - alpha);
            }
            out[3] = alpha + out[3] * (1.0 - alpha);
        }
        for m in motes {
            if m.strength <= 0.0 {
                continue;
            }
            let dx = p[0] - m.at[0];
            let dy = p[1] - m.at[1];
            let r2 = m.radius * m.radius;
            let d2 = dx * dx + dy * dy;
            // Past nine radii its halo is gone.
            if d2 > r2 * 81.0 {
                continue;
            }
            let w = (-d2 / r2).exp();
            let halo = (-d2 / (r2 * 9.0)).exp() * 0.35;
            add(&mut out, c.mote, (w + halo) * m.strength);
        }
    }
    out
}

/// How much of the eyes' ink and their glints cover `p` (body frame).
fn eyes(p: [f32; 2], s: &Shape, px: f32) -> (f32, f32) {
    let mut ink = 0.0f32;
    let mut glint = 0.0f32;
    for side in [-1.0f32, 1.0] {
        let center = [
            side * 0.13 + 0.05 * s.gaze[0],
            -0.08 + 0.045 * s.gaze[1] - 0.03 * s.sad,
        ];
        let d = if s.happy {
            // Beaming: upturned arcs.
            let c = [center[0], center[1] - 0.025];
            let dx = p[0] - c[0];
            let dy = p[1] - c[1];
            let ring = ((dx * dx + dy * dy).sqrt() - 0.05).abs() - 0.016;
            if dy > -0.006 { ring } else { 1.0 }
        } else {
            let (rx, ry) = (0.052, (0.075 * s.open).max(0.008));
            let dx = (p[0] - center[0]) / rx;
            let dy = (p[1] - center[1]) / ry;
            ((dx * dx + dy * dy).sqrt() - 1.0) * rx.min(ry)
        };
        ink = ink.max((0.5 - d / px).clamp(0.0, 1.0));
        if !s.happy && s.open > 0.5 {
            let g = [center[0] + 0.016, center[1] + 0.028 * s.open];
            let dg = ((p[0] - g[0]).powi(2) + (p[1] - g[1]).powi(2)).sqrt() - 0.014;
            glint = glint.max((0.5 - dg / px).clamp(0.0, 1.0) * 0.9);
        }
    }
    (ink, glint)
}

/// Distance to a capsule from `a` (radius `ra`) to `b` (radius `rb`), tapering between them.
fn uneven_capsule(p: [f32; 2], a: [f32; 2], ra: f32, b: [f32; 2], rb: f32) -> f32 {
    let axis = [b[0] - a[0], b[1] - a[1]];
    let h = (axis[0] * axis[0] + axis[1] * axis[1]).sqrt().max(1e-4);
    let dir = [axis[0] / h, axis[1] / h];
    let rel = [p[0] - a[0], p[1] - a[1]];
    // Into the capsule's frame: y along it, x across it (mirrored).
    let x = (rel[0] * dir[1] - rel[1] * dir[0]).abs();
    let y = rel[0] * dir[0] + rel[1] * dir[1];
    let sb = (ra - rb) / h;
    let ca = (1.0 - sb * sb).max(0.0).sqrt();
    let k = -sb * x + ca * y;
    if k < 0.0 {
        return (x * x + y * y).sqrt() - ra;
    }
    if k > ca * h {
        return (x * x + (y - h) * (y - h)).sqrt() - rb;
    }
    ca * x + sb * y - ra
}

/// A repeatable pseudo-random 0…1 for `i`, varied by `salt`.
fn hash(i: u32, salt: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9E37_79B9) ^ salt.wrapping_mul(0x85EB_CA6B).rotate_left(13);
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    (x >> 8) as f32 / (1u32 << 24) as f32
}

/// Straight-alpha sRGB bytes from a premultiplied linear pixel.
fn encode(c: [f32; 4]) -> [u8; 4] {
    let a = c[3].clamp(0.0, 1.0);
    if a <= 0.001 {
        return [0; 4];
    }
    let lut = srgb_lut();
    let enc = |v: f32| lut[((v / a).clamp(0.0, 1.0) * (LUT - 1) as f32 + 0.5) as usize];
    [enc(c[0]), enc(c[1]), enc(c[2]), (a * 255.0 + 0.5) as u8]
}

const LUT: usize = 4096;

/// Linear 0…1 to sRGB bytes, looked up: a `powf` a channel per pixel was a third of a frame.
fn srgb_lut() -> &'static [u8; LUT] {
    static TABLE: std::sync::OnceLock<[u8; LUT]> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = [0u8; LUT];
        for (i, out) in table.iter_mut().enumerate() {
            let v = i as f32 / (LUT - 1) as f32;
            let s = if v <= 0.003_130_8 {
                v * 12.92
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            };
            *out = (s * 255.0 + 0.5) as u8;
        }
        table
    })
}

fn mix3(a: [f32; 3], b: [f32; 3], k: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * k,
        a[1] + (b[1] - a[1]) * k,
        a[2] + (b[2] - a[2]) * k,
    ]
}

fn mix2(a: [f32; 2], b: [f32; 2], k: f32) -> [f32; 2] {
    [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k]
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

fn ease_in(t: f32) -> f32 {
    t.clamp(0.0, 1.0).powi(3)
}

/// 0 → past 1 → 1, like a spring let go.
fn overshoot(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let c = 1.9;
    1.0 + (c + 1.0) * (t - 1.0).powi(3) + c * (t - 1.0).powi(2)
}

/// A damped spring's answer to a tap: 0 before it, out, back past rest, settling.
fn kick(a: f32, freq: f32, damp: f32) -> f32 {
    if a <= 0.0 || !a.is_finite() {
        return 0.0;
    }
    (-damp * a).exp() * (freq * a).sin()
}

#[cfg(test)]
mod tests {
    use super::{CANVAS, Familiar, Oracle};
    use crate::views::theme::Theme;

    fn run(oracle: &mut Oracle, from: f64, to: f64, doing: Option<Familiar>) {
        let mut t = from;
        while t <= to {
            oracle.step(t, doing, Theme::Arcane, || false);
            t += 1.0 / 60.0;
        }
    }

    #[test]
    fn it_comes_when_called_and_goes_when_dismissed() {
        let mut oracle = Oracle::new();
        run(&mut oracle, 0.0, 0.5, None);
        assert!(!oracle.present());
        run(&mut oracle, 0.5, 2.0, Some(Familiar::Listening));
        assert!(oracle.present());
        run(&mut oracle, 2.0, 2.2, None);
        assert!(oracle.present(), "fading");
        run(&mut oracle, 2.2, 3.0, None);
        assert!(!oracle.present(), "and gone");
    }

    #[test]
    fn it_draws_a_body_with_eyes() {
        let oracle = Oracle {
            summoned: Some(-10.0),
            ..Oracle::new()
        };
        let (side, rgba) = oracle.render(0.0, 1.0, &Theme::Sigil.palette());
        assert_eq!(side, CANVAS as u32);
        let at = |x: f32, y: f32| {
            let i = ((y * side as f32) as usize * side as usize + (x * side as f32) as usize) * 4;
            [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
        };
        assert_eq!(at(0.02, 0.02)[3], 0, "a corner is clear");
        let body = at(0.5, 0.62);
        assert!(body[3] > 200, "its middle is solid: {body:?}");
        // Its eyes: ink, somewhere in its face.
        let mut dark = false;
        for y in 0..20 {
            for x in 0..40 {
                let px = at(0.3 + x as f32 * 0.01, 0.48 + y as f32 * 0.01);
                dark |= px[0] < 40 && px[3] > 200;
            }
        }
        assert!(dark, "its eyes are ink");
    }

    #[test]
    fn finishing_an_answer_makes_it_beam() {
        let mut oracle = Oracle::new();
        run(&mut oracle, 0.0, 1.5, Some(Familiar::Speaking));
        run(&mut oracle, 1.5, 1.6, Some(Familiar::Listening));
        assert!((oracle.now - oracle.finished) < 0.2);
    }
}
