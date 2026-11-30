//! The bar, drawn with Rune in the theme's look (`theme.rs`, `palette.rs`): search field over an
//! aurora, results or a spell's view, footer, and ⌘K actions.

pub mod book;
pub mod hud;
pub mod intro;
pub mod listening;
pub mod oracle;
pub mod outro;
pub mod palette;
pub mod runes;
pub mod scribe;
pub mod settings;
pub mod theme;
pub mod wand;

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use rune::{
    Color, Cx, Cycle, El, ScrollPos, ScrollSpec, Sequence, Shadow, Shape, Spring, SystemMaterial,
    TextStyle, Transition, Tx, Vec2, canvas, col, el, row, spacer, text, text_input,
};
use rune_kit::markdown::{Markdown, MarkdownStyle};

use crate::icons::{self, Icon};
use crate::protocol::{Activity, ToastStyle, Utterance, Voice, WireMetadata, WireView};
use crate::store::{AgentPage, Cantrip, Row, ScrollWatch, row_key};
use intro::Intro;
use outro::Outro;
use palette::Palette;
use theme::Theme;

pub const PANEL_SIZE: (f32, f32) = (760.0, 480.0);
pub const RADIUS: f32 = 16.0;
/// Clear space around the panel inside its window, for its shadow and glow and for sparks and
/// stardust to fly past its edges.
pub const MARGIN: f32 = 44.0;
/// The window: the panel and its margin.
pub const WINDOW_SIZE: (f32, f32) = (PANEL_SIZE.0 + 2.0 * MARGIN, PANEL_SIZE.1 + 2.0 * MARGIN);

/// The search row: its height, side padding, the wand's (or back button's) slot, and the gap
/// before the field.
const SEARCH_H: f32 = 64.0;
const SEARCH_PAD: f32 = 16.0;
const LEADING: f32 = 34.0;
const SEARCH_GAP: f32 = 14.0;
/// In window points: the middle of the wand's slot, where the field's text starts, and the
/// search row's middle line.
pub const WAND_CENTER: [f32; 2] = [MARGIN + SEARCH_PAD + LEADING / 2.0, MARGIN + SEARCH_H / 2.0];
pub const FIELD_X: f32 = MARGIN + SEARCH_PAD + LEADING + SEARCH_GAP;
pub const ROW_MID: f32 = MARGIN + SEARCH_H / 2.0;

const ROW_H: f32 = 44.0;
const ROW_GAP: f32 = 2.0;
pub const LIST_PAD: f32 = 8.0;
const SECTION_H: f32 = 26.0;
/// The selection glides between rows with a touch of overshoot.
pub const GLIDE: Spring = Spring::new(0.34, 0.16);

/// Everything a piece of the view needs to draw itself.
#[derive(Clone, Copy)]
struct Look {
    p: Palette,
    scale: f32,
    /// The entrance to play, after an opening.
    intro: Option<Intro>,
    /// Reduce Motion is on, as far as the grimoire knows (`book::Leaves::still`).
    still: bool,
}

/// The scroll viewport the results list in.
pub const RESULTS: &str = "results";

/// Where row `index` sits in the results' content, top and bottom, in points.
pub fn row_span(index: usize, header: bool) -> (f32, f32) {
    let top = LIST_PAD
        + if header { SECTION_H + ROW_GAP } else { 0.0 }
        + index as f32 * (ROW_H + ROW_GAP);
    (top, top + ROW_H)
}

fn font(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight)
}

/// Labels: section headers, metadata labels.
fn eyebrow(label: &str, look: Look) -> El {
    let p = look.p;
    text(p.label_text(label))
        .font(p.label_style())
        .color(p.label_color())
}

pub fn view(s: &Cantrip, cx: &mut Cx<Cantrip>) -> El {
    let look = Look {
        p: s.theme.palette(),
        scale: cx.env().scale,
        intro: Intro::new(s.intro).filter(|_| s.revealed),
        still: false,
    };
    let p = look.p;
    let mut root = el()
        .key("root")
        .w_full()
        .h_full()
        .padding(MARGIN)
        .child(panel(s, look));
    if let Some(intro) = look.intro
        && s.theme == Theme::Arcane
    {
        // Thrown from the wand's tip as it casts the bar. (Sigil inscribes a sigil instead:
        // the wand draws it, `hero_view`.)
        let tip = wand::hero_tip();
        root = root.child(intro.burst(tip[0], tip[1], p));
    }
    // The wand flying in, over everything, until it's home in the search row.
    if s.session.is_none()
        && s.revealed
        && let Some(hero) = s.wand.hero_view(look.scale)
    {
        root = root.child(hero);
    }
    if s.wand_in_bar()
        && let Some(spells) = s.wand.spells_view(&s.field.text, &p)
    {
        root = root.child(spells);
    }
    if s.oracle.present()
        && let Some(oracle) = oracle_layer(s, cx, look)
    {
        root = root.child(oracle);
    }
    if s.closing {
        root = root.child(match s.theme {
            Theme::Arcane => Outro::new(s.outro).dust(MARGIN, MARGIN, PANEL_SIZE, p),
            // A sigil closes over the panel as the glass falls into it.
            Theme::Sigil => Outro::new(s.outro).binding(
                MARGIN + PANEL_SIZE.0 / 2.0,
                MARGIN + PANEL_SIZE.1 / 2.0,
                p,
            ),
        });
    }
    root
}

/// The familiar, over the panel where it belongs: in the summoning circle while it listens, at
/// the page's corner by its answer in a conversation. It glides between them, and stays where
/// it was as it fades if its place goes first.
fn oracle_layer(s: &Cantrip, cx: &Cx<Cantrip>, look: Look) -> Option<El> {
    let place = if s.listening_at_root() {
        cx.layout("circle")
            .map(|[x, y, w, h]| [x + w / 2.0, y + h / 2.0 - 4.0])
    } else if s.activity().is_some() {
        cx.layout("detail").map(|[x, y, w, h]| {
            [
                x + w - oracle::CANVAS / 2.0 - 6.0,
                y + h - oracle::CANVAS / 2.0 - 4.0,
            ]
        })
    } else {
        None
    };
    if place.is_some() {
        s.oracle_at.set(place);
    }
    let [x, y] = place.or(s.oracle_at.get())?;
    let half = oracle::CANVAS / 2.0;
    Some(
        el().key("oracle")
            .pin(Some(x - half), Some(y - half), None, None)
            .size(oracle::CANVAS, oracle::CANVAS)
            .inert()
            .a11y_hidden()
            .motion(Spring::new(0.55, 0.2))
            .child(s.oracle.view(look.scale)),
    )
}

fn panel(s: &Cantrip, look: Look) -> El {
    let p = look.p;
    let loading = s.session.as_ref().is_some_and(|s| s.loading());
    let mut panel = col()
        .key("panel")
        .w_full()
        .h_full()
        .radius(RADIUS)
        .continuous_corners()
        .clip_rounded(RADIUS)
        .fill(p.bg)
        .border_gradient(1.0, p.edge.0, p.edge.1)
        .box_shadow(Shadow {
            x: 0.0,
            y: 0.0,
            blur: 60.0,
            spread: -10.0,
            color: p.glow.alpha(0.16 * p.radiance),
            inset: true,
        })
        // The search field keeps the keyboard whatever is clicked (rows, actions, back).
        .preserve_focus_on_press(true)
        .child(aurora(look))
        .child(frame(look))
        .child(search_bar(s, look))
        .child(loading_bar(loading, look))
        .child(glow_rule(look))
        .child(content(s, look))
        .child(play(footer(s, look), look.intro.map(Intro::footer)));
    if s.actions_open {
        panel = panel.child(action_panel(s, look));
    }
    // Live and at rest, the desktop behind is blurred (the material replaces the fill) and
    // tinted with ink by the aurora; headless renders draw the fill. The native blur sits under
    // everything Rune draws and doesn't fade with it, so it's only there while the bar is open:
    // closing, and while hidden, the ink glass fades on its own.
    if s.revealed && !s.closing {
        panel = panel.system_material(SystemMaterial::Popover);
    }
    // The shell carries what the panel's rounded clip would cut off (its shadow and glow) and
    // the whole entrance and exit.
    let shell = el()
        .key("shell")
        .w_full()
        .h_full()
        .radius(RADIUS)
        .continuous_corners()
        // The window draws no shadow of its own (it's larger than the panel): this is it.
        .box_shadow(Shadow {
            x: 0.0,
            y: 18.0,
            blur: 48.0,
            spread: -6.0,
            color: Color::BLACK.alpha(0.55),
            inset: false,
        })
        .box_shadow(Shadow {
            x: 0.0,
            y: 0.0,
            blur: 40.0,
            spread: -8.0,
            color: p.glow.alpha(0.3 * p.radiance),
            inset: false,
        })
        // Dispersing, the glass goes soft as it fades.
        .blur(if s.closing { 9.0 } else { 0.0 })
        .child(panel);
    match (s.revealed, look.intro) {
        _ if s.closing => shell.sequence(match s.theme {
            Theme::Arcane => Outro::new(s.outro).glass(),
            // It falls into the binding sigil at its centre.
            Theme::Sigil => Outro::new(s.outro).fall(),
        }),
        (false, _) => shell.sequence(Sequence::new(intro::CLOSED)),
        (true, Some(intro)) => {
            // It swells out of the wand's tip.
            let tip = wand::hero_tip();
            shell
                .origin(
                    (tip[0] - MARGIN) / PANEL_SIZE.0,
                    (tip[1] - MARGIN) / PANEL_SIZE.1,
                )
                .sequence(intro.panel())
        }
        (true, None) => shell,
    }
}

/// `el` with its part of the entrance, if one is playing.
pub(crate) fn play(el: El, sequence: Option<Sequence>) -> El {
    match sequence {
        Some(sequence) => el.sequence(sequence),
        None => el,
    }
}

/// Light behind the glass: violet and magenta pooled at the top, a cool wash at the bottom.
fn aurora(look: Look) -> El {
    let p = look.p;
    let pool = |i: usize, center: [f32; 2], radius: [f32; 2], color: Color, strength: f32| {
        // Each pool blooms out from its own centre.
        let pool = el()
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .origin(center[0], center[1]);
        play(pool, look.intro.map(|intro| intro.bloom(i)))
            .a11y_hidden()
            .radial_gradient(
                center,
                radius,
                [
                    (0.0, color.alpha(strength)),
                    (0.45, color.alpha(strength * 0.35)),
                    (1.0, color.alpha(0.0)),
                ],
            )
    };
    // Arcane pools violet and magenta at the top and a cool wash at the bottom; Sigil, only a
    // breath of dusk violet over the search.
    let pools = match p.theme {
        Theme::Arcane => [(p.glow, 0.34), (p.glow2, 0.20), (p.cool, 0.09)],
        Theme::Sigil => [(p.glow2, 0.14), (p.glow, 0.05), (p.cool, 0.05)],
    };
    el().key("aurora")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .a11y_hidden()
        // Ink over the blur, so what's behind reads as light, not as text.
        .fill(p.bg.alpha(0.84))
        .child(pool(
            0,
            [0.12, -0.05],
            [460.0, 210.0],
            pools[0].0,
            pools[0].1,
        ))
        .child(pool(
            1,
            [0.78, -0.10],
            [420.0, 170.0],
            pools[1].0,
            pools[1].1,
        ))
        .child(pool(
            2,
            [0.55, 1.08],
            [520.0, 160.0],
            pools[2].0,
            pools[2].1,
        ))
}

/// Sigil's hairline frame, inset in the glass like a manuscript's.
fn frame(look: Look) -> El {
    match look.p.frame {
        Some(color) => el()
            .key("frame")
            .a11y_hidden()
            .inert()
            .pin(Some(5.0), Some(5.0), Some(5.0), Some(5.0))
            .radius(RADIUS - 4.0)
            .continuous_corners()
            .border(1.0, color),
        None => el().key("frame").size(0.0, 0.0),
    }
}

/// A hairline that glows in the middle.
fn glow_rule(look: Look) -> El {
    // It draws itself across from the leading edge.
    let rule = el().key("rule").origin(0.0, 0.5);
    play(rule, look.intro.map(Intro::rule))
        .h(1.0)
        .w_full()
        .linear_gradient(FRAC_PI_2, look.p.rule())
}

// MARK: Search bar

/// The back button's glowing orb (and the empty state's).
fn orb(size: f32, look: Look) -> El {
    let p = look.p;
    el().size(size, size)
        .radius(size / 2.0)
        .center()
        .radial_gradient(
            [0.35, 0.3],
            size * 0.9,
            [
                (0.0, p.glow.alpha(0.55 * p.radiance.sqrt())),
                (0.7, p.glow2.alpha(0.18 * p.radiance.sqrt())),
                (1.0, p.glow2.alpha(0.06)),
            ],
        )
        .border_gradient(1.0, p.edge.0.alpha(p.edge.0.a * 1.3), p.edge.1)
        .box_shadow(Shadow {
            x: 0.0,
            y: 0.0,
            blur: 22.0,
            spread: 0.0,
            color: p.glow.alpha(0.45 * p.radiance),
            inset: false,
        })
}

fn search_bar(s: &Cantrip, look: Look) -> El {
    let p = look.p;
    // Mid-cast, the wand holds its place a moment before the spell's back button takes it.
    // The wand stays when the view acts through it (the agent's conversation is the wand's).
    let leading = if !s.wand_in_bar() && !s.wand.casting() {
        orb(LEADING, look)
            .key("back")
            .role("button")
            .label("Back")
            .hover(Color::WHITE.alpha(0.08))
            .on_press(|s: &mut Cantrip| s.pop_frame())
            .child(icons::view(
                &Icon::Symbol("chevron.left".into()),
                16.0,
                p.text,
                look.scale,
            ))
    } else {
        // The wand stands on its own, in the orb's place, and pops in as the orb would.
        // Click it and it twirls; point at it and it perks up.
        let wand = el()
            .key("wand")
            .size(LEADING, LEADING)
            .a11y_hidden()
            .on_press(|s: &mut Cantrip| s.wand.cue(wand::Gesture::Poke))
            .on_hover_change(|s: &mut Cantrip, inside, _| s.wand.hover(inside));
        // Flying in, it draws over the window (`hero_view`) until it lands here.
        if s.wand.flying() {
            wand
        } else {
            wand.child(s.wand.view(LEADING, look.scale))
        }
    };
    // The wand writes the query: characters are hidden until its spark lands, then glow.
    let spans = if s.wand_in_bar() {
        s.wand.spans(&s.field.text, &p)
    } else {
        Vec::new()
    };
    let field = text_input(&s.field, p.query_style())
        .key("query")
        .single_line()
        .grow(1.0)
        .color(p.text)
        .spans(spans)
        .caret(
            if p.theme == Theme::Sigil {
                p.glow
            } else {
                p.glow2
            },
            p.glow.alpha(0.45 * p.radiance.sqrt()),
        )
        // When deleting empties the query, the placeholder waits for the text to fade.
        .placeholder(
            s.placeholder(),
            if s.wand_in_bar() {
                p.faint.alpha(p.faint.a * s.wand.placeholder_alpha())
            } else {
                p.faint
            },
        )
        .on_edit(|s: &mut Cantrip| &mut s.field)
        .on_input_change(|s: &mut Cantrip, tx| {
            let text = s.field.text.clone();
            s.set_query(text);
            // The selection went back to the first row: glide the list up to it.
            s.reveal_selection(tx);
        })
        .on_input_key(|s: &mut Cantrip, ev, tx| s.handle_key(ev, tx))
        // Recording a hotkey, every key is the hotkey's before it's the field's.
        .on_physical_input(|s: &mut Cantrip, ev, tx| s.record_input(ev, tx))
        // Real ↵ is taken by the key handler; this covers accessibility (AXConfirm).
        .on_submit(|s: &mut Cantrip, tx: &mut Tx| s.submit(false, tx));
    row()
        .key("search")
        .h(SEARCH_H)
        .px(SEARCH_PAD)
        .gap(SEARCH_GAP)
        .center_y()
        .child(leading)
        .child(field)
}

/// A comet that runs under the search field while a spell is working, from per-segment
/// opacity loops on Rune's clock (no view rebuilds).
fn loading_bar(active: bool, look: Look) -> El {
    const SEGMENTS: usize = 32;
    const STOPS: &[(f32, f32)] = &[(0.0, 0.0), (0.1, 1.0), (0.32, 0.0), (1.0, 0.0)];
    let mut bar = row().key("loading").h(2.0).w_full();
    if active {
        for i in 0..SEGMENTS {
            let t = i as f32 / (SEGMENTS - 1) as f32;
            let phase = -t * 0.75;
            bar = bar.child(
                el().grow(1.0)
                    .h_full()
                    .fill(look.p.glow.mix(look.p.glow2, t))
                    .cycle(Cycle {
                        period: 1.1,
                        phase,
                        stops: STOPS,
                        still: 0.4,
                        fps: 60.0,
                    }),
            );
        }
    }
    bar
}

// MARK: Content

fn content(s: &Cantrip, look: Look) -> El {
    let body = if let Some((title, message)) = s.session.as_ref().and_then(|s| s.error.as_ref()) {
        error_view(title, message, look)
    } else if let Some(WireView::Detail {
        markdown,
        metadata,
        input,
        transcript,
        ..
    }) = s.current_view()
    {
        detail_view(s, markdown, transcript, metadata, input.is_some(), look)
    } else if s.session.is_some() && s.current_view().is_none() {
        el()
    } else if s.listening_at_root() {
        listening::view(s.theme, s.wakes, (s.clock - s.woke_at) as f32, look)
    } else if s.session.is_none() && s.picker.is_none() && s.settings.is_none() && s.book.is_some()
    {
        book::view(s, look)
    } else {
        results(s, look)
    };
    col()
        .key("content")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(body.grow(1.0).min_h(0.0))
}

fn results(s: &Cantrip, look: Look) -> El {
    let p = look.p;
    let rows = s.rows();
    if rows.is_empty() {
        let message = match s.current_view() {
            Some(WireView::List {
                empty_text: Some(t),
                ..
            }) if s.query().is_empty() => t.clone(),
            _ if s.query().is_empty() => "Nothing here".into(),
            _ => format!("No spell answers to “{}”", s.query()),
        };
        return col()
            .key("empty")
            .w_full()
            .center()
            .gap(16.0)
            .child(orb(64.0, look).child(icons::view(
                &Icon::Symbol("sparkle.magnifyingglass".into()),
                30.0,
                p.text.alpha(0.85),
                look.scale,
            )))
            .child(text(message).font(font(13.5, 500.0)).color(p.muted));
    }
    let selection = s.selection();
    let section = s.section();
    let header = section.is_some();
    let mut list = col().key("rows").w_full().gap(ROW_GAP).instant_changes();
    if let Some(section) = section {
        list = list.child(
            row()
                .key("section")
                .h(SECTION_H)
                .px(12.0)
                .center_y()
                .child(eyebrow(section, look))
                .child(spacer())
                .child(
                    text(rows.len().to_string())
                        .font(p.count_style())
                        .color(p.faint),
                ),
        );
    }
    let settings = s.session.is_none() && s.picker.is_none() && s.settings.is_some();
    for (i, r) in rows.iter().enumerate() {
        let rise = look
            .intro
            .filter(|_| s.intro_rows && i < intro::STAGGERED_ROWS)
            .map(|intro| intro.row(i));
        let end = if settings {
            settings::control(s, r, look)
        } else {
            (None, None)
        };
        list = list.child(play(row_view(r, i, i == selection, look, end), rise));
    }
    // The selection is one element that glides from row to row, under them and outside the
    // list's instant changes, so filtering snaps while moving the selection springs.
    let top = LIST_PAD
        + if header { SECTION_H + ROW_GAP } else { 0.0 }
        + selection as f32 * (ROW_H + ROW_GAP);
    let highlight = el()
        .key("selection")
        .a11y_hidden()
        .pin(Some(LIST_PAD), Some(top), Some(LIST_PAD), None)
        .h(ROW_H)
        .radius(11.0)
        .continuous_corners()
        .linear_gradient(FRAC_PI_2, p.sweep(1.0))
        .border_gradient(
            1.0,
            Color::WHITE.alpha(0.16 * p.radiance),
            Color::WHITE.alpha(0.03 * p.radiance),
        )
        .box_shadow(Shadow {
            x: 0.0,
            y: 4.0,
            blur: 22.0,
            spread: -4.0,
            color: p.glow.alpha(0.35 * p.radiance),
            inset: false,
        })
        .motion(GLIDE)
        .child(
            el().pin(Some(0.0), Some(12.0), None, None)
                .size(
                    if p.theme == Theme::Sigil { 2.0 } else { 3.0 },
                    ROW_H - 24.0,
                )
                .radius(1.5)
                .linear_gradient(
                    PI,
                    if p.theme == Theme::Sigil {
                        [(0.0, p.glow), (1.0, p.glow)]
                    } else {
                        [(0.0, p.glow), (1.0, p.glow2)]
                    },
                )
                .box_shadow(Shadow {
                    x: 0.0,
                    y: 0.0,
                    blur: 10.0,
                    spread: 0.0,
                    color: p.glow2.alpha(0.8 * p.radiance),
                    inset: false,
                }),
        );
    let watch = s.scroll.clone();
    col()
        .key(RESULTS)
        // Where the list is scrolled, for keeping the selection in view (`reveal_selection`).
        .on_scroll_offset(move |at: ScrollPos| {
            watch.set(ScrollWatch {
                offset: at.offset[1],
                viewport: at.viewport[1],
                max: at.max[1],
            })
        })
        .w_full()
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(
            col()
                .w_full()
                .padding(LIST_PAD)
                .child(play(
                    highlight,
                    look.intro.filter(|_| s.intro_rows).map(Intro::highlight),
                ))
                .child(list),
        )
}

/// A coloured tag at the end of a row.
fn chip(label: &str, selected: bool, look: Look) -> El {
    let p = look.p;
    let c = p.kind(label);
    if p.theme == Theme::Sigil {
        // A gloss in the margin: a fading hairline and the kind in lowercase italics, quieter
        // off the selection.
        let c = c.alpha(c.a * if selected { 0.9 } else { 0.64 });
        return row()
            .h(20.0)
            .gap(8.0)
            .center_y()
            .child(
                el().w(14.0)
                    .h(1.0)
                    .linear_gradient(FRAC_PI_2, [(0.0, c.alpha(0.0)), (1.0, c.alpha(c.a * 0.55))]),
            )
            .child(text(label.to_lowercase()).font(p.label_style()).color(c));
    }
    row()
        .h(20.0)
        .px(8.0)
        .center()
        .radius(6.0)
        .fill(c.alpha(0.12))
        .border(1.0, c.alpha(0.22))
        .child(text(label.to_string()).font(font(11.0, 600.0)).color(c))
}

/// A row of the results. A setting's ends in its control (in place of accessories), and may
/// tint its subtitle (`settings::control`).
fn row_view(
    r: &Row,
    index: usize,
    selected: bool,
    look: Look,
    (control, subtitle_color): (Option<El>, Option<Color>),
) -> El {
    let p = look.p;
    let icon = match &r.icon {
        // App icons bring their own tile.
        Icon::File(_) => icons::view(&r.icon, 28.0, p.text, look.scale),
        other => el()
            .size(28.0, 28.0)
            .radius(8.0)
            .center()
            .fill(Color::WHITE.alpha(if selected { 0.10 } else { 0.05 }))
            .border(1.0, Color::WHITE.alpha(0.06))
            .child(icons::view(
                other,
                18.0,
                if selected { p.text } else { p.muted.alpha(0.9) },
                look.scale,
            )),
    };
    let mut line = row()
        .key(row_key(index))
        .role("option")
        .label(r.title.clone())
        .checked(selected)
        .w_full()
        .h(ROW_H)
        .pl(12.0)
        .pr(10.0)
        .gap(12.0)
        .center_y()
        .radius(11.0)
        .continuous_corners()
        .hover(Color::WHITE.alpha(0.035))
        .on_press_tx(move |s: &mut Cantrip, tx: &mut Tx| {
            s.set_selection(index);
            if let Some(first) = s.rows().get(index).and_then(|r| r.actions.first().cloned()) {
                s.perform(first, tx);
            }
        })
        .child(icon)
        .child(
            text(r.title.clone())
                .font(font(14.5, if selected { 600.0 } else { 500.0 }))
                .color(if selected { p.text } else { p.text.alpha(0.86) })
                .truncate()
                .max_w(440.0),
        );
    // The subtitle takes what the title leaves, and gives way first.
    line = match r.subtitle.as_ref().filter(|s| !s.is_empty()) {
        Some(subtitle) => line.child(
            text(subtitle.clone())
                .font(font(13.0, 400.0))
                .color(subtitle_color.unwrap_or(p.muted))
                .truncate()
                .grow(1.0)
                .min_w(0.0)
                .mr(8.0),
        ),
        None => line.child(spacer().min_w(8.0)),
    };
    for accessory in &r.accessories {
        line = line.child(chip(accessory, selected, look));
    }
    match control {
        Some(control) => line.child(control),
        None => line,
    }
}

/// Markdown as the bar sets it.
fn markdown_style(p: Palette) -> MarkdownStyle {
    MarkdownStyle::neutral(true)
        .text(p.text)
        .inline_code_bg(p.glow.alpha(0.16))
        .code_block(Color::BLACK.alpha(0.28), Color::WHITE.alpha(0.07))
}

/// Utterance `i` of a conversation, in its voice. The user's words stand under a rule (after
/// the first, the exchange before them closes with a hairline), set plainly. A note of what the
/// oracle did is small and quiet. The oracle's own words are set in its face (`oracle_voice`)
/// over a soft copy of themselves, blurred, that gives off a steady glow.
fn utterance(i: usize, u: &Utterance, marks: &[scribe::Mark], look: Look) -> El {
    let p = look.p;
    let theme = p.theme;
    let key = format!("utterance-{i}");
    match u.voice {
        Voice::User => {
            // What you said, as you wrote it in the bar: in the field's face, a little smaller
            // and quieter. An exchange before it closes with a glowing hairline.
            let face = TextStyle {
                size: p.query_style().size - 4.0,
                line_height: 24.0,
                ..p.query_style()
            };
            let words = Markdown::new(u.markdown.as_str())
                .selectable(true)
                .render(&markdown_style(p).text(p.text.alpha(0.72)).body_font(face));
            let mut block = col().key(key).w_full().gap(16.0);
            if i > 0 {
                block = block.child(
                    el().w_full()
                        .h(1.0)
                        .mt(10.0)
                        .opacity(0.6)
                        .linear_gradient(FRAC_PI_2, p.rule()),
                );
            }
            block.child(words)
        }
        Voice::Note => {
            let muted = p.muted;
            let style = markdown_style(p).text(muted).body_font(font(12.5, 450.0));
            col().key(key).w_full().child(
                Markdown::new(u.markdown.as_str())
                    .selectable(true)
                    .highlights(scribe::highlights(marks, i, theme, muted, false))
                    .render(&style),
            )
        }
        Voice::Oracle => {
            let (face, light) = theme.oracle_voice();
            let style = markdown_style(p).body_font(face);
            let glow_style = markdown_style(p)
                .body_font(face)
                .text(light)
                .inline_code_bg(Color::TRANSPARENT);
            let glow = Markdown::new(u.markdown.as_str())
                .highlights(scribe::highlights(marks, i, theme, light, true))
                .render(&glow_style);
            el().key(key)
                .w_full()
                .child(
                    // Blurred once and kept (`cache`): drawn again only when its words change, not
                    // on every frame something else on screen moves.
                    el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                        .inert()
                        .a11y_hidden()
                        .cache()
                        .child(el().w_full().blur(2.6).opacity(GLOW).child(glow)),
                )
                .child(
                    Markdown::new(u.markdown.as_str())
                        .selectable(true)
                        .highlights(scribe::highlights(marks, i, theme, p.text, false))
                        .render(&style),
                )
        }
    }
}

/// A rune turning slowly in a faint ring, a light going round it, where the oracle's words will
/// come while it thinks (Arcane: a star). Drawn from the frame clock, so the view rebuilds each
/// frame it shows (`Cantrip::animate_oracle`).
fn pondering(t: f64, look: Look) -> El {
    let p = look.p;
    let size = 34.0;
    let c = [size / 2.0, size / 2.0];
    let t = t as f32;
    let pulse = 0.7 + 0.3 * (t * 2.6).sin();
    let circle = |r: f32, n: usize| -> Vec<[f32; 2]> {
        (0..=n)
            .map(|i| {
                let a = i as f32 / n as f32 * TAU;
                [c[0] + r * a.cos(), c[1] + r * a.sin()]
            })
            .collect()
    };
    let mut shape = Shape::new().stroke(circle(14.0, 48), 1.0, p.glow.alpha(0.2));
    let orbit = -t * 2.4;
    let dot = [c[0] + 14.0 * orbit.cos(), c[1] + 14.0 * orbit.sin()];
    shape = shape.fill(
        (0..12)
            .map(|i| {
                let a = i as f32 / 12.0 * TAU;
                [dot[0] + 1.8 * a.cos(), dot[1] + 1.8 * a.sin()]
            })
            .collect::<Vec<_>>(),
        p.glow.mix(Color::WHITE, 0.4).alpha(0.9),
    );
    let angle = t * 1.4;
    match p.theme {
        Theme::Sigil => {
            // Turning, and every so often becoming another rune.
            let index = ((t / 1.1) as usize * 5 + 3) % runes::GLYPHS.len();
            let lines = runes::strokes(index, c, 15.0, angle);
            for line in &lines {
                shape = shape.stroke(line.clone(), 3.6, p.glow.alpha(0.3 * pulse));
            }
            for line in lines {
                shape = shape.stroke(line, 1.3, p.glow.mix(Color::WHITE, 0.25).alpha(pulse));
            }
        }
        Theme::Arcane => {
            let star: Vec<[f32; 2]> = (0..8)
                .map(|i| {
                    let a = angle + i as f32 / 8.0 * TAU;
                    let r = if i % 2 == 0 { 9.0 } else { 2.6 };
                    [c[0] + r * a.cos(), c[1] + r * a.sin()]
                })
                .collect();
            shape = shape
                .fill(circle(7.0, 24), p.glow.alpha(0.22 * pulse))
                .fill(star, p.glow2.mix(Color::WHITE, 0.35).alpha(pulse));
        }
    }
    el().key("pondering")
        .size(size, size)
        .a11y_hidden()
        .inert()
        .child(canvas(shape).size(size, size))
}

/// How strong the light on the oracle's words is: there, never strong.
const GLOW: f32 = 0.55;

/// A spell's markdown. One that takes input (a conversation) keeps to its bottom as it grows.
/// With the familiar here, its answer writes itself in (`scribe`), and the page leaves room at
/// its side for the familiar.
fn detail_view(
    s: &Cantrip,
    markdown: &str,
    transcript: &[Utterance],
    metadata: &[WireMetadata],
    chat: bool,
    look: Look,
) -> El {
    let p = look.p;
    let style = markdown_style(p);
    let sources: Vec<&str> = if transcript.is_empty() {
        vec![markdown]
    } else {
        transcript.iter().map(|u| u.markdown.as_str()).collect()
    };
    let marks = match s.session.as_ref().and_then(|s| s.frames.last()) {
        Some(frame) => frame.scribe.marks(&sources, s.clock),
        None => Vec::new(),
    };
    let familiar = s.activity().is_some();
    let mut page = col()
        .key("detail-body")
        .w_full()
        .pl(24.0)
        .pr(if familiar {
            oracle::CANVAS + 12.0
        } else {
            24.0
        })
        .py(20.0);
    page = if transcript.is_empty() {
        page.child(
            Markdown::new(markdown)
                .selectable(true)
                .highlights(scribe::highlights(&marks, 0, p.theme, p.text, false))
                .render(&style),
        )
    } else {
        // Each utterance is built again only when it changes or is being written in: a long
        // conversation costs a frame no more than its latest words do.
        let thinking = s.activity() == Some(Activity::Thinking);
        page.gap(14.0)
            .children(transcript.iter().enumerate().map(|(i, u)| {
                let writing: Vec<_> = marks.iter().filter(|m| m.source == i).collect();
                let version = (
                    u.voice as u8,
                    &u.markdown,
                    p.theme.id(),
                    // While it's being written, every frame differs.
                    (!writing.is_empty()).then_some(s.clock.to_bits()),
                );
                rune::memo(format!("utterance-{i}"), version, || {
                    utterance(i, u, &marks, look)
                })
            }))
            // While it thinks, a rune turns where its words will come.
            .children(thinking.then(|| pondering(s.clock, look)))
    };
    if !marks.is_empty()
        && let Some(frame) = s.session.as_ref().and_then(|s| s.frames.last())
        && let Some([x, y, w, h]) = rune::memo::layout("detail-body")
        && let Some(overlay) = scribe::overlay(&frame.scribe, &marks, [x, y], [w, h], &p)
    {
        page = page.child(overlay);
    }
    let body = col()
        .key("detail-scroll")
        .grow(1.0)
        .h_full()
        .scroll(ScrollSpec { stick_bottom: chat })
        .child(page);
    let mut detail = row().key("detail").w_full().h_full().child(body);
    if !metadata.is_empty() {
        let mut items = col().w_full().padding(18.0).gap(16.0);
        for item in metadata {
            items = items.child(
                col().gap(4.0).child(eyebrow(&item.label, look)).child(
                    text(item.value.clone())
                        .font(font(13.5, 500.0))
                        .color(p.text)
                        .wrap()
                        .selectable(true),
                ),
            );
        }
        detail = detail
            .child(el().w(1.0).h_full().linear_gradient(
                PI,
                [
                    (0.0, Color::TRANSPARENT),
                    (0.3, p.glow.alpha(0.35)),
                    (1.0, Color::TRANSPARENT),
                ],
            ))
            .child(
                col()
                    .key("metadata")
                    .w(230.0)
                    .h_full()
                    .fill(Color::WHITE.alpha(0.02))
                    .scroll(ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(items),
            );
    }
    detail
}

fn error_view(title: &str, message: &str, look: Look) -> El {
    let p = look.p;
    col()
        .key("error")
        .w_full()
        .h_full()
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(
            col().w_full().padding(18.0).child(
                col()
                    .w_full()
                    .padding(18.0)
                    .gap(12.0)
                    .radius(12.0)
                    .continuous_corners()
                    .linear_gradient(PI, [(0.0, p.red.alpha(0.14)), (1.0, p.red.alpha(0.03))])
                    .border_gradient(1.0, p.red.alpha(0.4), p.red.alpha(0.08))
                    .child(
                        row()
                            .gap(10.0)
                            .center_y()
                            .child(icons::view(
                                &Icon::Symbol("exclamationmark.triangle.fill".into()),
                                18.0,
                                p.red,
                                look.scale,
                            ))
                            .child(text(title.to_string()).font(font(15.0, 650.0)).color(p.red)),
                    )
                    .child(
                        text(message.to_string())
                            .font(
                                font(12.0, 400.0)
                                    .family(rune::tok::Family::SystemMono)
                                    .lh(18.0),
                            )
                            .color(p.text.alpha(0.72))
                            .wrap()
                            .selectable(true),
                    ),
            ),
        )
}

// MARK: Footer and actions

/// What's open, at the footer's start: a spell, or the theme picker.
fn footer_title(key: &str, icon: &Icon, title: &str, look: Look) -> El {
    row()
        .key(key)
        .gap(7.0)
        .center_y()
        .child(icons::view(icon, 15.0, look.p.muted, look.scale))
        .child(
            text(title.to_string())
                .font(font(12.0, 600.0))
                .color(look.p.muted),
        )
}

/// While the oracle is here, what it's set to (where a spell's name would be): its model, and
/// the effort it's asked for. A click opens ⌘K on its models.
fn agent_footer(agent: &crate::store::AgentInfo, look: Look) -> El {
    let p = look.p;
    let mut line = row()
        .key("agent")
        .role("button")
        .label(format!("Model: {}", agent.model.name))
        .h(24.0)
        .px(6.0)
        .gap(7.0)
        .center_y()
        .radius(6.0)
        .hover(Color::WHITE.alpha(0.05))
        .on_press(|s: &mut Cantrip| s.open_agent_page(AgentPage::Model))
        .child(
            text(agent.model.name.clone())
                .font(font(12.0, 600.0))
                .color(p.muted),
        );
    if let Some(effort) = &agent.effort {
        line = line.child(
            text(format!("·  {} effort", crate::store::effort_label(effort)))
                .font(font(12.0, 450.0))
                .color(p.faint),
        );
    }
    line
}

fn footer(s: &Cantrip, look: Look) -> El {
    let p = look.p;
    let leading = if let Some(toast) = &s.toast {
        let (symbol, color) = match toast.style {
            ToastStyle::Success => ("checkmark.circle.fill", p.green),
            ToastStyle::Failure => ("xmark.octagon.fill", p.red),
            ToastStyle::Info => ("sparkles", p.glow.mix(Color::WHITE, 0.3)),
        };
        let mut line = row()
            .key("toast")
            .h(24.0)
            .pl(6.0)
            .pr(10.0)
            .gap(6.0)
            .center_y()
            .radius(12.0)
            .shrink()
            .min_w(0.0)
            .fill(color.alpha(0.12))
            .border(1.0, color.alpha(0.25))
            .help(toast.message.clone().unwrap_or_else(|| toast.title.clone()))
            .transition(Transition::opacity().combined(Transition::offset(-8.0, 0.0)))
            .child(icons::view(
                &Icon::Symbol(symbol.into()),
                15.0,
                color,
                look.scale,
            ))
            .child(
                text(toast.title.clone())
                    .font(font(12.0, 600.0))
                    .color(p.text),
            );
        if let Some(message) = &toast.message {
            line = line.child(
                text(message.replace('\n', " · "))
                    .font(font(12.0, 400.0))
                    .color(p.muted)
                    .truncate()
                    .shrink(),
            );
        }
        line
    } else if let Some(agent) = s.agent.as_ref().filter(|_| s.familiar().is_some()) {
        agent_footer(agent, look)
    } else if s.listening_at_root() {
        footer_title("spell", &Icon::parse(Some("flame")), "Oracle", look)
    } else if let Some(session) = &s.session {
        footer_title(
            "spell",
            &Icon::parse(session.command.icon.as_deref()),
            &session.command.title,
            look,
        )
    } else if s.book.is_some() {
        let open = crate::store::Builtin::OpenGrimoire;
        footer_title("book", &Icon::parse(Some(open.icon())), "Grimoire", look)
    } else if s.picker.is_some() {
        let choose = crate::store::Builtin::ChooseTheme;
        footer_title("picker", &Icon::parse(Some(choose.icon())), "Themes", look)
    } else if s.settings.is_some() {
        let open = crate::store::Builtin::OpenSettings;
        footer_title(
            "settings",
            &Icon::parse(Some(open.icon())),
            "Settings",
            look,
        )
    } else {
        match p.theme {
            Theme::Arcane => row()
                .key("brand")
                .gap(6.0)
                .center_y()
                .child(text("✦").font(font(12.0, 600.0)).color(p.glow2))
                .child(
                    text("cantrip")
                        .font(font(12.0, 650.0).tracking(0.6))
                        .color(p.muted),
                ),
            Theme::Sigil => row().key("brand").center_y().child(
                text("cantrip")
                    .font(TextStyle::new(13.0, 400.0).italic().family(p.display))
                    .color(p.faint),
            ),
        }
    };
    let mut bar = row()
        .key("footer")
        .h(42.0)
        .px(14.0)
        .gap(12.0)
        .center_y()
        .fill(Color::BLACK.alpha(0.22))
        .child(leading)
        .child(spacer().min_w(12.0));
    let rule = el().h(1.0).w_full().fill(Color::WHITE.alpha(0.06));
    if s.recording().is_some() {
        // Every key is the hotkey's now; only Esc means anything else.
        return col().w_full().child(rule).child(bar.child(key_hint(
            "cancel-hint",
            "Cancel",
            &["esc"],
            look,
        )));
    }
    // With a reply typed into a conversation, ↵ sends it (`Cantrip::submit`).
    // Listening, ⌫ on the empty field puts the wand back to sleep.
    let primary = if s.replying() {
        Some(("Send Reply".to_string(), "↵"))
    } else if s.listening_at_root() && s.query().is_empty() {
        Some(("Back to Spells".to_string(), "⌫"))
    } else {
        // With ⌘K open, ↵ runs the highlighted one.
        let at = if s.actions_open {
            s.actions_selection
        } else {
            0
        };
        s.current_actions().get(at).map(|a| (a.title.clone(), "↵"))
    };
    if let Some((primary, key)) = primary {
        bar = bar
            .child(key_hint("primary-hint", &primary, &[key], look))
            .child(el().w(1.0).h(16.0).fill(Color::WHITE.alpha(0.08)));
    }
    col().w_full().child(rule).child(bar.child(key_hint(
        "actions-hint",
        "Actions",
        &["⌘", "K"],
        look,
    )))
}

fn keycap(label: &str, look: Look) -> El {
    el().h(20.0)
        .min_w(20.0)
        .px(5.0)
        .center()
        .radius(5.0)
        .fill(Color::WHITE.alpha(0.07))
        .border_gradient(1.0, Color::WHITE.alpha(0.16), Color::WHITE.alpha(0.03))
        .box_shadow(Shadow {
            x: 0.0,
            y: 1.0,
            blur: 0.0,
            spread: 0.0,
            color: Color::BLACK.alpha(0.4),
            inset: false,
        })
        .child(
            text(label.to_string())
                .font(font(11.0, 600.0))
                .color(look.p.text.alpha(0.8)),
        )
}

fn key_hint(key: &str, title: &str, keys: &[&str], look: Look) -> El {
    let mut hint = row().key(key.to_string()).gap(4.0).center_y().child(
        text(title.to_string())
            .font(font(12.0, 600.0))
            .color(look.p.text.alpha(0.88))
            .mr(4.0),
    );
    for k in keys {
        hint = hint.child(keycap(k, look));
    }
    hint
}

fn action_panel(s: &Cantrip, look: Look) -> El {
    let p = look.p;
    let actions = s.current_actions();
    let page = s.actions_page;
    let heading = match page {
        AgentPage::Actions => "Actions",
        AgentPage::Model => "Model",
        AgentPage::Effort => "Effort",
    };
    let mut list = col().gap(2.0).child(
        row()
            .h(24.0)
            .px(8.0)
            .center_y()
            .child(eyebrow(heading, look)),
    );
    if actions.is_empty() {
        list = list.child(
            text("No actions")
                .font(font(13.0, 400.0))
                .color(p.muted)
                .padding(10.0),
        );
    }
    for (i, action) in actions.iter().enumerate() {
        let selected = i == s.actions_selection;
        // A setting's choices: ↵ picks the highlighted one.
        let keys: &[&str] = match (page, i) {
            (AgentPage::Actions, 0) => &["↵"],
            (AgentPage::Actions, 1) => &["⌘", "↵"],
            (AgentPage::Actions, _) => &[],
            _ if selected => &["↵"],
            _ => &[],
        };
        let chosen = action.clone();
        let mut item = row()
            .key(format!("action-{i}"))
            .role("menuitem")
            .label(action.title.clone())
            .h(34.0)
            .px(8.0)
            .gap(10.0)
            .center_y()
            .radius(8.0)
            .continuous_corners()
            .hover(Color::WHITE.alpha(0.04))
            .on_press_tx(move |s: &mut Cantrip, tx: &mut Tx| s.perform(chosen.clone(), tx))
            // An empty icon keeps its place: a setting's choices other than the one ticked.
            .child(match action.icon.as_deref() {
                Some("") => el().size(16.0, 16.0),
                icon => icons::view(
                    &Icon::parse(Some(icon.unwrap_or("circle"))),
                    16.0,
                    if selected { p.text } else { p.muted },
                    look.scale,
                ),
            })
            .child(
                text(action.title.clone())
                    .font(font(13.0, if selected { 600.0 } else { 500.0 }))
                    .color(p.text),
            )
            .child(spacer().min_w(16.0));
        if selected {
            item = item
                .linear_gradient(FRAC_PI_2, p.sweep(1.0))
                .border_gradient(1.0, Color::WHITE.alpha(0.14), Color::WHITE.alpha(0.03));
        }
        for k in keys {
            item = item.child(keycap(k, look));
        }
        list = list.child(item);
    }
    col()
        .key("actions")
        .pin(None, None, Some(12.0), Some(50.0))
        .w(290.0)
        .padding(6.0)
        .radius(14.0)
        .continuous_corners()
        .fill(p.raised)
        .radial_gradient(
            [0.1, 0.0],
            [260.0, 120.0],
            [
                (0.0, p.glow.alpha(0.22 * p.radiance)),
                (1.0, p.glow.alpha(0.0)),
            ],
        )
        .border_gradient(1.0, p.edge.0, p.edge.1)
        .box_shadow(Shadow {
            x: 0.0,
            y: 14.0,
            blur: 40.0,
            spread: 0.0,
            color: Color::BLACK.alpha(0.55),
            inset: false,
        })
        .box_shadow(Shadow {
            x: 0.0,
            y: 0.0,
            blur: 30.0,
            spread: 0.0,
            color: p.glow.alpha(0.22 * p.radiance),
            inset: false,
        })
        .transition(
            Transition::opacity().combined(Transition::scale_anchor(0.94, Vec2 { x: 1.0, y: 1.0 })),
        )
        .raise()
        .child(list)
}
