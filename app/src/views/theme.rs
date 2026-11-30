//! Magical themes: how the bar's magic looks. A theme picks the palette and type (`palette.rs`),
//! the wand's materials, what orbits it and what it sheds (`wand.rs`), how typed letters arrive
//! and deleted ones leave (`wand/spells.rs`), and the flourish as the bar opens and closes. The
//! wand's motion is the same in every theme.
//!
//! To add one: a variant here, its `Palette` in `palette.rs`, and an arm wherever a `match` on
//! `Theme` asks for its look.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    /// Occult geometry and ink: tarnished gold on ink, serif labels. Letters arrive as orbs of
    /// energy that bloom into runes and dissolve into the letter; deleted letters turn back into
    /// runes and the wand draws them in. Closing, the bar falls into a binding sigil.
    #[default]
    Sigil,
    /// Violet and magenta glass and starlight: sparkles, sparks that write the letters, and
    /// stardust.
    Arcane,
}

impl Theme {
    pub const ALL: [Theme; 2] = [Theme::Sigil, Theme::Arcane];

    /// As written in config.json and user defaults.
    pub fn id(self) -> &'static str {
        match self {
            Theme::Sigil => "sigil",
            Theme::Arcane => "arcane",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Theme::Sigil => "Sigil",
            Theme::Arcane => "Arcane",
        }
    }

    pub fn describe(self) -> &'static str {
        match self {
            Theme::Sigil => "Ink and tarnished gold: runes, sigils and orbs of energy",
            Theme::Arcane => "Violet glass and starlight: sparkles, sparks and stardust",
        }
    }

    pub fn parse(id: &str) -> Option<Theme> {
        Theme::ALL
            .into_iter()
            .find(|t| t.id().eq_ignore_ascii_case(id.trim()))
    }

    pub fn palette(self) -> super::palette::Palette {
        super::palette::of(self)
    }

    /// The oracle's voice: the face its words are set in, and the light that stays on them.
    /// Both themes speak in Luminari, an old-world face that ships with macOS; Sigil's words
    /// glow gold, Arcane's violet.
    pub fn oracle_voice(self) -> (rune::TextStyle, rune::Color) {
        let face = rune::Family::Named("Luminari, Iowan Old Style, Palatino, Georgia");
        let p = self.palette();
        match self {
            Theme::Sigil => (
                rune::TextStyle::new(16.5, 400.0).family(face).lh(25.0),
                p.glow,
            ),
            Theme::Arcane => (
                rune::TextStyle::new(16.5, 400.0).family(face).lh(25.0),
                p.glow.mix(p.glow2, 0.35),
            ),
        }
    }

    /// What the oracle says as it rises (`!`), written out under it: one of these, a different
    /// one each time it's summoned (`listening::greeting`).
    pub fn greetings(self) -> &'static [&'static str] {
        match self {
            Theme::Sigil => &[
                "How may I serve?",
                "What would you know?",
                "Speak, and I shall answer.",
                "What do you seek?",
                "What is your will?",
                "I am listening.",
                "Ask, and it shall be told.",
            ],
            Theme::Arcane => &[
                "How may I serve?",
                "The stars are listening.",
                "What would you know?",
                "Ask, and the stars shall answer.",
                "What do you seek?",
                "I am here. Ask.",
                "What shall we find?",
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Theme;

    #[test]
    fn themes_round_trip_by_id() {
        for t in Theme::ALL {
            assert_eq!(Theme::parse(t.id()), Some(t));
        }
        assert_eq!(Theme::parse(" SIGIL "), Some(Theme::Sigil));
        assert_eq!(Theme::parse("nope"), None);
        assert_eq!(Theme::default(), Theme::Sigil);
    }
}
