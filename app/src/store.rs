//! App state: the root search, the running spell session, and what each key and action does.
//! Everything here runs on the UI thread, in Rune handlers and `AppHandle::update`s.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rune::{
    Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode, Shortcut, ShortcutError, TextEdit, Tx,
};

use crate::catalog::AppEntry;
use crate::fuzzy;
use crate::icons::Icon;
use crate::learn::Learned;
use crate::protocol::*;
use crate::services::Services;
use crate::views::book::Book;
use crate::views::oracle::{Familiar, Oracle};
use crate::views::scribe::Scribe;
use crate::views::theme::Theme;
use crate::views::wand::{Gesture, Signals, Wand};

/// Set while a shown panel waits for its first drawn frame to start the intro.
pub static AWAITING_FRAME: AtomicBool = AtomicBool::new(false);
/// Play the intro anyway if no frame or keyboard arrives by then (another app kept focus).
pub const REVEAL_FALLBACK: Duration = Duration::from_millis(600);

/// The results list's scroll position: offset, visible height and furthest offset, in points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollWatch {
    pub offset: f32,
    pub viewport: f32,
    pub max: f32,
}

/// A glide asked for this recently may still be under way.
const GLIDE_RECENT: Duration = Duration::from_millis(600);

/// Reopening the bar after this long starts fresh at the root search (like Raycast).
pub const FRESH_AFTER: Duration = Duration::from_secs(90);

/// One row in a list, from the root search or from a spell.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub icon: Icon,
    pub accessories: Vec<String>,
    pub actions: Vec<ActionItem>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ActionItem {
    pub id: String,
    pub title: String,
    pub icon: Option<String>,
    pub kind: ActionKindItem,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ActionKindItem {
    Wire(WireAction),
    RunSpell(WireCommand),
    LaunchApp(AppEntry),
    RevealInFinder(String),
    CopyText(String),
    Builtin(Builtin),
    DaemonMenu {
        daemon: String,
        item: WireMenuItem,
    },
    /// Turn a grimoire entry on or off (`views::book`).
    SetEnabled {
        entry: String,
        title: String,
        enabled: bool,
    },
    /// A row of the settings (`Settings`).
    Setting(Setting),
    /// Start a conversation with the agent (`!` in the root search).
    AskAgent(String),
    /// Leave the conversation and summon the oracle afresh.
    NewConversation,
    /// One of the agent's settings, chosen in ⌘K (`AgentPage`).
    AgentPage(AgentPage),
    /// Set the agent's model, by id.
    SetModel(String),
    /// Set the agent's effort (`low` … `max`).
    SetEffort(String),
}

/// What the ⌘K panel lists while the oracle is here: the actions, or one of the agent's
/// settings to choose from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AgentPage {
    #[default]
    Actions,
    Model,
    Effort,
}

/// What the agent is set to and could be, as the host last said (`HostMessage::Agent`).
#[derive(Clone, Debug, PartialEq)]
pub struct AgentInfo {
    pub model: WireModel,
    /// The effort it's asked for; none when its model takes none.
    pub effort: Option<String>,
    pub models: Vec<WireModel>,
}

/// An effort as it's shown: "High".
pub fn effort_label(effort: &str) -> &str {
    match effort {
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "xhigh" => "Extra High",
        "max" => "Max",
        other => other,
    }
}

/// What the settings' rows do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    /// Listen for a new hotkey (`Recording`).
    RecordHotkey,
    /// Back to ⌥Space.
    ResetHotkey,
    /// The theme picker, which comes back to the settings.
    ChooseTheme,
    ToggleLogin,
}

impl ActionItem {
    fn wire(action: &WireAction) -> Self {
        ActionItem {
            id: action.id.clone(),
            title: action.title.clone(),
            icon: action.icon.clone(),
            kind: ActionKindItem::Wire(action.clone()),
        }
    }
    pub fn new(id: &str, title: &str, icon: &str, kind: ActionKindItem) -> Self {
        ActionItem {
            id: id.into(),
            title: title.into(),
            icon: Some(icon.into()),
            kind,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builtin {
    ReloadGrimoire,
    RestartHost,
    /// Open the grimoire as a book over the root search (`views::book`).
    OpenGrimoire,
    /// The grimoire's folder, in Finder.
    RevealGrimoire,
    OpenJournal,
    Quit,
    /// Open the theme picker (`ThemePicker`).
    ChooseTheme,
    /// Switch the bar's magic to a theme, as the picker does when one is chosen.
    UseTheme(Theme),
    /// Open the settings (`Settings`).
    OpenSettings,
    /// Take Cantrip's own item out of the menu bar, or put it back. Daemons' items are
    /// their own and stay either way. The root search offers whichever applies.
    HideMenuBarIcon,
    ShowMenuBarIcon,
}

impl Builtin {
    /// The ones the root search offers. (`UseTheme` is the picker's.)
    pub const ALL: [Builtin; 10] = [
        Builtin::ReloadGrimoire,
        Builtin::RestartHost,
        Builtin::OpenGrimoire,
        Builtin::RevealGrimoire,
        Builtin::OpenJournal,
        Builtin::ChooseTheme,
        Builtin::OpenSettings,
        Builtin::HideMenuBarIcon,
        Builtin::ShowMenuBarIcon,
        Builtin::Quit,
    ];

    pub fn raw(self) -> &'static str {
        match self {
            Builtin::ReloadGrimoire => "reloadGrimoire",
            Builtin::RestartHost => "restartHost",
            Builtin::OpenGrimoire => "openGrimoire",
            Builtin::RevealGrimoire => "revealGrimoire",
            Builtin::OpenJournal => "openJournal",
            Builtin::Quit => "quit",
            Builtin::ChooseTheme => "theme",
            Builtin::UseTheme(Theme::Sigil) => "theme:sigil",
            Builtin::UseTheme(Theme::Arcane) => "theme:arcane",
            Builtin::OpenSettings => "settings",
            Builtin::HideMenuBarIcon => "hideMenuBarIcon",
            Builtin::ShowMenuBarIcon => "showMenuBarIcon",
        }
    }

    /// What it actually does, for tooltips and the bar's subtitle.
    pub fn detail(self) -> &'static str {
        match self {
            Builtin::ReloadGrimoire => "Load new and changed spells (saving a file does this too)",
            Builtin::RestartHost => {
                "Restart the background process that runs spells and daemons; stops any running spell"
            }
            Builtin::OpenGrimoire => "Leaf through your spells, bound in a book",
            Builtin::RevealGrimoire => "Your spells folder",
            Builtin::OpenJournal => "The host's log",
            Builtin::Quit => "Close Cantrip",
            Builtin::ChooseTheme => "Preview the bar's magical themes and pick one",
            Builtin::UseTheme(t) => t.describe(),
            Builtin::OpenSettings => {
                "Change the hotkey, the theme, and whether Cantrip opens at login"
            }
            Builtin::HideMenuBarIcon => {
                "Take the wand out of the menu bar; spells' items stay, and the hotkey still opens the bar"
            }
            Builtin::ShowMenuBarIcon => "Put the wand back in the menu bar",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Builtin::ReloadGrimoire => "Reload Grimoire",
            Builtin::RestartHost => "Restart Host",
            Builtin::OpenGrimoire => "Open Grimoire",
            Builtin::RevealGrimoire => "Show Grimoire in Finder",
            Builtin::OpenJournal => "Open Journal",
            Builtin::Quit => "Quit Cantrip",
            Builtin::ChooseTheme => "Change Theme",
            Builtin::UseTheme(Theme::Sigil) => "Sigil Theme",
            Builtin::UseTheme(Theme::Arcane) => "Arcane Theme",
            Builtin::OpenSettings => "Settings",
            Builtin::HideMenuBarIcon => "Hide from Menu Bar",
            Builtin::ShowMenuBarIcon => "Show in Menu Bar",
        }
    }

    /// An SF Symbol name.
    pub fn icon(self) -> &'static str {
        match self {
            Builtin::ReloadGrimoire => "arrow.clockwise",
            Builtin::RestartHost => "arrow.triangle.2.circlepath",
            Builtin::OpenGrimoire => "book.closed",
            Builtin::RevealGrimoire => "folder",
            Builtin::OpenJournal => "scroll",
            Builtin::Quit => "power",
            Builtin::ChooseTheme => "paintpalette",
            Builtin::UseTheme(Theme::Sigil) => "seal",
            Builtin::UseTheme(Theme::Arcane) => "sparkles",
            Builtin::OpenSettings => "gearshape",
            Builtin::HideMenuBarIcon => "eye.slash",
            Builtin::ShowMenuBarIcon => "menubar.rectangle",
        }
    }
}

/// Cantrip's own settings, over the root search: one row each (`settings_rows`), drawn with
/// its control (`views::settings`). ↵ changes the highlighted one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub query: String,
    pub selection: usize,
    /// Listening for a new hotkey: every key goes to it, not the field.
    pub recording: Option<Recording>,
}

/// A hotkey being recorded. The old one is let go meanwhile (so pressing it again reaches the
/// bar), and taken back if this ends without a new one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recording {
    /// The modifiers held so far, shown as they go down.
    pub held: Mods,
    /// Why the last chord was refused.
    pub error: Option<String>,
}

/// The theme picker, over the root search: one row per theme, the highlighted one worn live
/// (palette, wand, spells and all) so scrolling previews it. ↵ keeps it; Esc, or the bar
/// closing, puts back the one it opened on.
#[derive(Clone, Debug, PartialEq)]
pub struct ThemePicker {
    pub query: String,
    pub selection: usize,
    /// The theme in use when it opened.
    pub before: Theme,
    /// Opened from the settings, on this row: it goes back to them.
    pub settings: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub style: ToastStyle,
    pub title: String,
    pub message: Option<String>,
    pub until: Instant,
}

/// A view in a spell's stack. `view == None` means the spell hasn't rendered it yet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub view: Option<WireView>,
    pub query: String,
    pub selection: usize,
    /// The familiar's answer writing itself into this view (`views::scribe`).
    pub scribe: Scribe,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub id: String,
    pub command: WireCommand,
    pub frames: Vec<Frame>,
    pub host_loading: bool,
    pub awaiting_push: bool,
    pub error: Option<(String, String)>,
}

impl Session {
    pub fn new(id: String, command: WireCommand) -> Self {
        Session {
            id,
            command,
            frames: vec![Frame::default()],
            host_loading: false,
            awaiting_push: false,
            error: None,
        }
    }

    pub fn loading(&self) -> bool {
        self.host_loading
            || self.awaiting_push
            || (self.frames.last().is_some_and(|f| f.view.is_none()) && self.error.is_none())
    }
}

pub struct Cantrip {
    pub commands: Vec<WireCommand>,
    /// Every spell in the grimoire, enabled or not (`views::book` lists them all).
    pub entries: Vec<WireEntry>,
    pub load_errors: Vec<String>,
    pub apps: Vec<AppEntry>,
    /// Each running daemon's menu bar item, by daemon id. Its menu actions are searchable too.
    pub daemons: BTreeMap<String, WireStatusItem>,
    pub session: Option<Session>,
    /// Open over the root search when no spell is (`Builtin::ChooseTheme`).
    pub picker: Option<ThemePicker>,
    /// The grimoire as a book, open over the root search when no spell is
    /// (`Builtin::OpenGrimoire`). A spell cast from it opens over it, and Back returns to it.
    pub book: Option<Book>,
    /// Open over the root search when no spell is (`Builtin::OpenSettings`).
    pub settings: Option<Settings>,
    /// `!` woke the wand, which is the agent: at the root search the field is a request for
    /// it (`listening_at_root`). It stays awake through the conversation, so leaving one comes
    /// back to it listening; ⌫ on an empty field or Esc puts it back to sleep.
    pub listening: bool,
    /// Counts the times it woke; each replays the listening view's entrance and brings another
    /// greeting. When it last woke, on the frame clock.
    pub wakes: u64,
    pub woke_at: f64,
    /// The familiar the wand summons for the agent (`views::oracle`), and where the view last
    /// placed it, in window points (it stays there as it fades if its place goes first).
    pub oracle: Oracle,
    pub oracle_at: Cell<Option<[f32; 2]>>,
    /// The frame clock, as of the last frame: when host messages arrive, as far as animations
    /// are concerned.
    pub clock: f64,
    /// The hotkey as config.json spells it ("option+space"), and why it isn't registered when
    /// it isn't.
    pub hotkey: String,
    pub hotkey_error: Option<String>,
    /// Whether Cantrip opens at login, as last asked.
    pub login: bool,
    pub actions_open: bool,
    pub actions_selection: usize,
    /// Which list ⌘K shows (only ever not `Actions` while the oracle is here).
    pub actions_page: AgentPage,
    /// What the agent is set to, once the host has said (asked for on each summoning).
    pub agent: Option<AgentInfo>,
    pub toast: Option<Toast>,
    /// The search field. It shows the query of whatever is on top (the root, or the session's
    /// top frame); `sync_field` puts that query back when the top changes.
    pub field: TextEdit,
    /// Whether the panel is on screen and has the keyboard.
    pub visible: bool,
    pub focused: bool,
    pub hidden_at: Option<Instant>,
    /// Set by Reload Grimoire / Restart Host; the next spell list reports back and clears it.
    pub reload_requested: bool,
    pub usage: HashMap<String, i64>,
    /// What the root search learned from the picks made in it (`learn`).
    pub learned: Learned,
    /// config.json's ranking rules for the root search; they win over what's learned.
    pub boosts: crate::fuzzy::Boosts,
    pub services: Services,
    /// When installed apps were last scanned.
    pub last_scan: Option<Instant>,
    /// Whether the bar shows its open pose. Hiding drops it, so the panel waits invisible until
    /// it's on screen with the keyboard, and the intro then plays from the start.
    pub revealed: bool,
    /// Counts openings; each one replays the intro. 0 means it has never played (launch,
    /// headless scenes, tests), so nothing animates in.
    pub intro: u64,
    /// The rows rise in after an opening, until the first keystroke.
    pub intro_rows: bool,
    /// The exit is playing; the window hides when it ends.
    pub closing: bool,
    /// Counts closings; each one replays the exit.
    pub outro: u64,
    shown_at: Option<Instant>,
    /// The results list's scroll position, as Rune last reported it.
    pub scroll: Rc<Cell<ScrollWatch>>,
    /// The 3D wand in the search bar, drawn on the frame clock (`animate_wand`).
    pub wand: Wand,
    /// How the bar's magic looks (`views::theme`).
    pub theme: Theme,
    /// Cantrip's own menu bar item is hidden (saved in user defaults). Daemons' items aren't.
    pub icon_hidden: bool,
    /// Where the last glide is headed and when it was asked for: key repeat asks again before
    /// the list gets there, so the next step starts from where it's going.
    scroll_target: Option<(f32, Instant)>,

    root_query: String,
    root_selection: usize,
    next_session: u64,
    rows_cache: RefCell<Option<Rc<Vec<Row>>>>,
}

impl Cantrip {
    pub fn new(services: Services) -> Self {
        let mut field = TextEdit::new("");
        field.focused = true;
        let usage = services.load_usage();
        let learned = services.load_learned();
        let theme = services.load_theme().unwrap_or_default();
        let icon_hidden = services.load_icon_hidden();
        Cantrip {
            commands: Vec::new(),
            entries: Vec::new(),
            load_errors: Vec::new(),
            apps: Vec::new(),
            daemons: BTreeMap::new(),
            session: None,
            picker: None,
            book: None,
            settings: None,
            listening: false,
            wakes: 0,
            woke_at: 0.0,
            oracle: Oracle::new(),
            oracle_at: Cell::new(None),
            clock: 0.0,
            hotkey: crate::config::DEFAULT_HOTKEY.into(),
            hotkey_error: None,
            login: false,
            actions_open: false,
            actions_selection: 0,
            actions_page: AgentPage::Actions,
            agent: None,
            toast: None,
            field,
            visible: false,
            focused: false,
            hidden_at: None,
            reload_requested: false,
            usage,
            learned,
            boosts: Default::default(),
            services,
            last_scan: None,
            revealed: true,
            intro: 0,
            intro_rows: false,
            closing: false,
            outro: 0,
            shown_at: None,
            scroll: Rc::default(),
            wand: Wand::new(),
            theme,
            icon_hidden,
            scroll_target: None,
            root_query: String::new(),
            root_selection: 0,
            next_session: 0,
            rows_cache: RefCell::new(None),
        }
    }

    /// Something the rows depend on changed.
    pub fn changed(&self) {
        self.rows_cache.borrow_mut().take();
    }

    // MARK: Query & selection

    pub fn query(&self) -> &str {
        match &self.session {
            Some(s) => s.frames.last().map_or("", |f| f.query.as_str()),
            None => self.root_field_query(),
        }
    }

    /// The query when no spell is open: the picker's, the book's, or the root search's.
    fn root_field_query(&self) -> &str {
        if let Some(p) = &self.picker {
            &p.query
        } else if let Some(s) = &self.settings {
            &s.query
        } else if let Some(b) = &self.book {
            &b.query
        } else {
            &self.root_query
        }
    }

    /// The field's text changed: it becomes the query of whatever is on top.
    pub fn set_query(&mut self, text: String) {
        if text == self.query() {
            return;
        }
        // `!` at the root search wakes the wand: the `!` goes, and what follows is for it.
        let mut text = text;
        let summoned = self.at_root() && !self.listening && text.starts_with('!');
        if summoned {
            text.remove(0);
            self.summon();
        }
        if self.wand_in_bar() {
            // The wand casts what was typed and takes back what was deleted.
            let old = self.query().to_string();
            self.wand.edited(&old, &text, self.theme);
        }
        if self.familiar().is_some() && !text.is_empty() {
            self.oracle.heard();
        }
        self.put_query(text);
        if summoned {
            self.changed();
            self.sync_field();
        }
    }

    /// At the root search, with nothing over it (no spell, picker, settings or book).
    pub fn at_root(&self) -> bool {
        self.session.is_none()
            && self.picker.is_none()
            && self.settings.is_none()
            && self.book.is_none()
    }

    /// The wand is awake as the agent at the root search (`!`): the field is a request for
    /// it, and the results make way for it listening (`views::listening`).
    pub fn listening_at_root(&self) -> bool {
        self.listening && self.at_root()
    }

    /// The wand summons the oracle: the root search makes way for it listening, its entrance
    /// replayed and a new greeting written.
    fn summon(&mut self) {
        self.listening = true;
        self.wakes += 1;
        self.woke_at = self.clock;
        self.wand.cue(Gesture::Summon);
        self.services.send(AppMessage::AgentOptions);
    }

    /// Leaves the conversation (a turn still going stops with it) and summons the oracle
    /// afresh, listening, as if just called: New Conversation in ⌘K.
    pub fn new_conversation(&mut self) {
        self.end_session();
        self.root_query.clear();
        self.root_selection = 0;
        self.summon();
        self.changed();
        self.sync_field();
    }

    /// Puts the wand back to sleep: the root search is a search again.
    pub fn stop_listening(&mut self) {
        if !self.listening {
            return;
        }
        self.listening = false;
        if self.at_root() {
            self.wand.cue(Gesture::Dismiss);
        }
        self.changed();
    }

    /// What the view on top is doing, when it says (`Activity`): a view that does keeps the
    /// wand in the search bar, acting it out.
    pub fn activity(&self) -> Option<Activity> {
        match self.current_view()? {
            WireView::Detail { activity, .. } => *activity,
            WireView::List { .. } => None,
        }
    }

    /// The wand is in the search bar (not a spell's back button).
    pub fn wand_in_bar(&self) -> bool {
        self.session.is_none() || self.activity().is_some()
    }

    /// What the wand is doing as the agent, if it's being it.
    pub fn familiar(&self) -> Option<Familiar> {
        if self.session.is_none() {
            return self.listening_at_root().then_some(Familiar::Listening);
        }
        Some(match self.activity()? {
            Activity::Idle => Familiar::Listening,
            Activity::Thinking => Familiar::Thinking,
            Activity::Working => Familiar::Working,
            Activity::Speaking => Familiar::Speaking,
            Activity::Failed => Familiar::Failed,
        })
    }

    /// Make `text` the query of whatever is on top, without the wand's spells.
    fn put_query(&mut self, text: String) {
        if text == self.query() {
            return;
        }
        self.intro_rows = false;
        self.actions_open = false;
        if let Some(session) = &mut self.session {
            let depth = session.frames.len() - 1;
            let frame = &mut session.frames[depth];
            frame.query = text.clone();
            frame.selection = 0;
            if let Some(WireView::List {
                filtering: false, ..
            }) = frame.view
            {
                let id = session.id.clone();
                self.services.send(AppMessage::Query {
                    session: id,
                    depth,
                    text,
                });
            }
        } else if let Some(picker) = &mut self.picker {
            picker.query = text;
            picker.selection = 0;
            self.changed();
            self.preview_theme();
        } else if let Some(settings) = &mut self.settings {
            settings.query = text;
            settings.selection = 0;
        } else if let Some(book) = &mut self.book {
            book.query = text;
            book.selection = 0;
        } else {
            self.root_query = text;
            self.root_selection = 0;
        }
        self.changed();
    }

    /// Type into the field as a person would: the field and the query change together.
    pub fn type_query(&mut self, text: &str) {
        self.field.replace_text(text);
        self.field.set_caret(text.len());
        self.set_query(text.to_string());
    }

    /// Put the top's query in the field, for when the top changes (push, pop, a new session).
    fn sync_field(&mut self) {
        let query = self.query().to_string();
        if self.field.text != query {
            self.field.replace_text(query.clone());
            self.field.set_caret(query.len());
        }
        self.field.focused = true;
    }

    pub fn selection(&self) -> usize {
        match &self.session {
            Some(s) => s.frames.last().map_or(0, |f| f.selection),
            None => match (&self.picker, &self.settings, &self.book) {
                (Some(p), _, _) => p.selection,
                (_, Some(s), _) => s.selection,
                (_, _, Some(b)) => b.selection,
                _ => self.root_selection,
            },
        }
    }

    pub fn set_selection(&mut self, index: usize) {
        match &mut self.session {
            Some(s) => {
                if let Some(f) = s.frames.last_mut() {
                    f.selection = index
                }
            }
            None => match &mut self.picker {
                Some(p) => {
                    p.selection = index;
                    self.preview_theme();
                }
                None => match (&mut self.settings, &mut self.book) {
                    (Some(s), _) => s.selection = index,
                    // A leaf turns toward it.
                    (_, Some(b)) => b.select(index),
                    _ => self.root_selection = index,
                },
            },
        }
    }

    /// The label over the list, when it has one: the root's results, the picker's themes.
    pub fn section(&self) -> Option<&'static str> {
        if self.session.is_some()
            || self.book.is_some()
            || self.listening_at_root()
            || !self.query().is_empty()
        {
            None
        } else if self.picker.is_some() {
            Some("Themes")
        } else if self.settings.is_some() {
            Some("Settings")
        } else {
            Some("Results")
        }
    }

    pub fn placeholder(&self) -> String {
        let Some(session) = &self.session else {
            if self.picker.is_some() {
                return "Choose a theme…".into();
            }
            if let Some(settings) = &self.settings {
                return if settings.recording.is_some() {
                    "Press the new hotkey…".into()
                } else {
                    "Search settings…".into()
                };
            }
            if self.book.is_some() {
                return "Search the grimoire…".into();
            }
            if self.listening {
                // The oracle's greeting says it, under it (`views::listening`).
                return String::new();
            }
            return "Cast a spell or open an app…".into();
        };
        match session.frames.last().map(|f| &f.view) {
            Some(Some(WireView::List {
                placeholder: Some(p),
                ..
            })) => return p.clone(),
            // With the oracle here, the field says nothing: you're talking to it.
            Some(Some(WireView::Detail {
                activity: Some(_), ..
            })) => return String::new(),
            Some(Some(WireView::Detail {
                input: Some(input), ..
            })) => return input.placeholder.clone().unwrap_or_else(|| "Reply…".into()),
            _ => {}
        }
        format!("Search {}…", session.command.title)
    }

    // MARK: What's on screen

    pub fn current_view(&self) -> Option<&WireView> {
        self.session.as_ref()?.frames.last()?.view.as_ref()
    }

    pub fn rows(&self) -> Rc<Vec<Row>> {
        if let Some(rows) = self.rows_cache.borrow().as_ref() {
            return rows.clone();
        }
        let rows = Rc::new(self.compute_rows());
        *self.rows_cache.borrow_mut() = Some(rows.clone());
        rows
    }

    fn compute_rows(&self) -> Vec<Row> {
        let Some(session) = &self.session else {
            if let Some(picker) = &self.picker {
                return theme_rows(&picker.query, picker.before);
            }
            if let Some(settings) = &self.settings {
                return self.settings_rows(&settings.query);
            }
            if let Some(book) = &self.book {
                return crate::views::book::rows(&self.commands, &self.entries, &book.query);
            }
            return self.root_rows();
        };
        let Some(Some(WireView::List {
            filtering, items, ..
        })) = session.frames.last().map(|f| &f.view)
        else {
            return Vec::new();
        };
        let row = |item: &WireListItem| Row {
            id: item.id.clone(),
            title: item.title.clone(),
            subtitle: item.subtitle.clone(),
            icon: Icon::parse(item.icon.as_deref()),
            accessories: item.accessories.clone(),
            actions: item.actions.iter().map(ActionItem::wire).collect(),
        };
        let query = self.query();
        if !*filtering || query.is_empty() {
            return items.iter().map(row).collect();
        }
        let mut scored: Vec<(Row, i64)> = items
            .iter()
            .filter_map(|item| {
                let mut fields = vec![item.title.as_str(), item.subtitle.as_deref().unwrap_or("")];
                fields.extend(item.keywords.iter().map(String::as_str));
                fuzzy::score_fields(query, &fields).map(|s| (row(item), s))
            })
            .collect();
        scored.sort_by_key(|s| std::cmp::Reverse(s.1));
        scored.into_iter().map(|(r, _)| r).collect()
    }

    fn root_rows(&self) -> Vec<Row> {
        // `!` hands the rest of the query to the agent instead of searching.
        if self.listening {
            return Vec::new();
        }
        let mut candidates: Vec<(Row, Vec<String>, i64)> = Vec::new();
        let used = |id: &str| self.usage.get(id).copied().unwrap_or(0);
        for command in &self.commands {
            let id = format!("spell:{}", command.id);
            let mut fields = vec![
                command.title.clone(),
                command.subtitle.clone().unwrap_or_default(),
            ];
            fields.extend(command.keywords.iter().cloned());
            let row = Row {
                title: command.title.clone(),
                subtitle: command.subtitle.clone(),
                icon: Icon::parse(Some(command.icon.as_deref().unwrap_or("sparkles"))),
                accessories: vec!["Spell".into()],
                actions: vec![
                    ActionItem::new(
                        "run",
                        "Cast Spell",
                        "sparkles",
                        ActionKindItem::RunSpell(command.clone()),
                    ),
                    ActionItem::new(
                        "copy-id",
                        "Copy Spell ID",
                        "doc.on.doc",
                        ActionKindItem::CopyText(command.id.clone()),
                    ),
                ],
                id,
            };
            let u = used(&row.id);
            candidates.push((row, fields, u));
        }
        for app in &self.apps {
            let row = Row {
                id: format!("app:{}", app.path),
                title: app.name.clone(),
                subtitle: None,
                icon: Icon::File(app.path.clone()),
                accessories: vec!["Application".into()],
                actions: vec![
                    ActionItem::new(
                        "open",
                        "Open Application",
                        "arrow.up.forward.app",
                        ActionKindItem::LaunchApp(app.clone()),
                    ),
                    ActionItem::new(
                        "reveal",
                        "Show in Finder",
                        "folder",
                        ActionKindItem::RevealInFinder(app.path.clone()),
                    ),
                    ActionItem::new(
                        "copy-path",
                        "Copy Path",
                        "doc.on.doc",
                        ActionKindItem::CopyText(app.path.clone()),
                    ),
                ],
            };
            let u = used(&row.id);
            candidates.push((row, vec![app.name.clone()], u));
        }
        for (daemon, status) in &self.daemons {
            for (path, item) in menu_actions(&status.menu, &[]) {
                let title = path.join(" › ");
                let icon = item
                    .icon
                    .clone()
                    .or_else(|| status.daemon_icon.clone())
                    .or_else(|| status.icon.image_name().map(str::to_string));
                let mut accessories = if item.checked {
                    vec!["✓".to_string()]
                } else {
                    Vec::new()
                };
                accessories.push(status.title.clone());
                let row = Row {
                    id: format!("daemon:{daemon}:{title}"),
                    title: title.clone(),
                    subtitle: item.subtitle.clone(),
                    icon: Icon::parse(Some(icon.as_deref().unwrap_or("sparkle"))),
                    accessories,
                    actions: vec![ActionItem {
                        id: "choose".into(),
                        title: item.title.clone(),
                        icon: item.icon.clone(),
                        kind: ActionKindItem::DaemonMenu {
                            daemon: daemon.clone(),
                            item: item.clone(),
                        },
                    }],
                };
                let u = used(&row.id);
                candidates.push((
                    row,
                    vec![
                        title,
                        status.title.clone(),
                        item.subtitle.clone().unwrap_or_default(),
                    ],
                    u,
                ));
            }
        }
        for builtin in Builtin::ALL {
            let moot = if self.icon_hidden {
                Builtin::HideMenuBarIcon
            } else {
                Builtin::ShowMenuBarIcon
            };
            if builtin == moot {
                continue;
            }
            let row = Row {
                id: format!("builtin:{}", builtin.raw()),
                title: builtin.title().into(),
                subtitle: Some(builtin.detail().into()),
                icon: Icon::parse(Some(builtin.icon())),
                accessories: vec!["Cantrip".into()],
                actions: vec![ActionItem::new(
                    "run",
                    builtin.title(),
                    builtin.icon(),
                    ActionKindItem::Builtin(builtin),
                )],
            };
            let u = used(&row.id);
            candidates.push((
                row,
                vec![builtin.title().into(), builtin.detail().into()],
                u,
            ));
        }

        if self.root_query.is_empty() {
            // Most used first; spells before apps when tied (a stable sort keeps their order).
            candidates.sort_by_key(|c| std::cmp::Reverse(c.2));
            return candidates.into_iter().map(|c| c.0).collect();
        }
        // config.json's boosts first, in their order; then the fuzzy order, nudged by use and
        // lifted by what was picked for this query before.
        let boosted = self.boosts.for_query(&self.root_query);
        let now = crate::learn::now();
        let mut scored: Vec<(Row, Option<usize>, i64)> = candidates
            .into_iter()
            .filter_map(|(row, fields, u)| {
                let score = fuzzy::score_fields(&self.root_query, &fields)?;
                let rank = fuzzy::Boosts::rank(boosted, &row.title, &row.id);
                let lift = self.learned.lift(&self.root_query, &row.id, now);
                Some((row, rank, score + (u * 15).min(300) + lift))
            })
            .collect();
        scored.sort_by_key(|s| (s.1.unwrap_or(usize::MAX), std::cmp::Reverse(s.2)));
        scored.into_iter().map(|(r, ..)| r).collect()
    }

    pub fn selected_row(&self) -> Option<Row> {
        self.rows().get(self.selection()).cloned()
    }

    /// ⌘K's list: the view's actions and, while the oracle is here, its own (a new
    /// conversation, its model and effort); or, on one of those settings' pages, its choices.
    pub fn current_actions(&self) -> Vec<ActionItem> {
        if self.familiar().is_none() {
            return self.view_actions();
        }
        let Some(agent) = &self.agent else {
            return self.view_actions();
        };
        let tick = |on: bool| if on { "checkmark" } else { "" };
        match self.actions_page {
            AgentPage::Model if self.actions_open => agent
                .models
                .iter()
                .map(|m| {
                    ActionItem::new(
                        &format!("model-{}", m.id),
                        &m.name,
                        tick(m.id == agent.model.id),
                        ActionKindItem::SetModel(m.id.clone()),
                    )
                })
                .collect(),
            AgentPage::Effort if self.actions_open => agent
                .model
                .efforts
                .iter()
                .map(|e| {
                    ActionItem::new(
                        &format!("effort-{e}"),
                        effort_label(e),
                        tick(agent.effort.as_deref() == Some(e.as_str())),
                        ActionKindItem::SetEffort(e.clone()),
                    )
                })
                .collect(),
            _ => {
                let mut actions = self.view_actions();
                if self.session.is_some() {
                    actions.push(ActionItem::new(
                        "new-conversation",
                        "New Conversation",
                        "plus.bubble",
                        ActionKindItem::NewConversation,
                    ));
                }
                actions.push(ActionItem::new(
                    "model",
                    &format!("Model: {}", agent.model.name),
                    "cpu",
                    ActionKindItem::AgentPage(AgentPage::Model),
                ));
                if let Some(effort) = &agent.effort {
                    actions.push(ActionItem::new(
                        "effort",
                        &format!("Effort: {}", effort_label(effort)),
                        "gauge.with.dots.needle.67percent",
                        ActionKindItem::AgentPage(AgentPage::Effort),
                    ));
                }
                actions
            }
        }
    }

    /// Opens ⌘K on one of the agent's settings, its current choice highlighted.
    pub fn open_agent_page(&mut self, page: AgentPage) {
        self.actions_open = true;
        self.actions_page = page;
        self.actions_selection = self
            .current_actions()
            .iter()
            .position(|a| a.icon.as_deref() == Some("checkmark"))
            .unwrap_or(0);
    }

    /// The view's own actions (or the request's, while the oracle listens).
    fn view_actions(&self) -> Vec<ActionItem> {
        if self.listening_at_root() {
            let request = self.root_query.trim();
            if request.is_empty() {
                return Vec::new();
            }
            return vec![ActionItem::new(
                "ask",
                "Ask the Wand",
                "wand.and.stars",
                ActionKindItem::AskAgent(request.into()),
            )];
        }
        if let Some(WireView::Detail { actions, .. }) = self.current_view() {
            return actions.iter().map(ActionItem::wire).collect();
        }
        self.selected_row().map(|r| r.actions).unwrap_or_default()
    }

    // MARK: Actions

    pub fn perform(&mut self, action: ActionItem, tx: &mut Tx) {
        self.actions_open = false;
        self.actions_page = AgentPage::Actions;
        if action.kind != ActionKindItem::Setting(Setting::RecordHotkey) {
            self.stop_recording();
        }
        if self.session.is_none() {
            self.wand.cue(Gesture::Cast);
        }
        match action.kind {
            ActionKindItem::RunSpell(command) => {
                self.bump_usage(&format!("spell:{}", command.id));
                self.run(command);
            }
            ActionKindItem::LaunchApp(app) => {
                self.bump_usage(&format!("app:{}", app.path));
                self.services.open(&app.path);
                self.hide_panel();
            }
            ActionKindItem::RevealInFinder(path) => {
                self.services.reveal(&path);
                self.hide_panel();
            }
            ActionKindItem::CopyText(text) => self.copy(text, tx),
            ActionKindItem::Builtin(builtin) => {
                self.learn(&format!("builtin:{}", builtin.raw()));
                self.perform_builtin(builtin, tx)
            }
            ActionKindItem::Wire(wire) => self.perform_wire(wire, tx),
            ActionKindItem::DaemonMenu { daemon, item } => {
                if let Some(row) = self.selected_row() {
                    self.bump_usage(&row.id);
                }
                self.choose_menu_item(&daemon, &item, tx);
            }
            ActionKindItem::SetEnabled {
                entry,
                title,
                enabled,
            } => {
                // Shown at once; the host's next spell list confirms it.
                if let Some(e) = self.entries.iter_mut().find(|e| e.id == entry) {
                    e.enabled = enabled;
                }
                self.changed();
                self.services
                    .send(AppMessage::SetEnabled { entry, enabled });
                let title = if enabled {
                    format!("{title} enabled")
                } else {
                    format!("{title} disabled")
                };
                self.show_toast(ToastStyle::Success, &title, None, tx);
            }
            ActionKindItem::Setting(setting) => self.perform_setting(setting, tx),
            ActionKindItem::AskAgent(prompt) => self.ask(prompt),
            ActionKindItem::NewConversation => self.new_conversation(),
            ActionKindItem::AgentPage(page) => self.open_agent_page(page),
            ActionKindItem::SetModel(model) => {
                if let Some(agent) = &mut self.agent
                    && let Some(chosen) = agent.models.iter().find(|m| m.id == model)
                {
                    // Until the host says, the effort stays if the new model takes it.
                    if !agent
                        .effort
                        .as_ref()
                        .is_some_and(|e| chosen.efforts.contains(e))
                    {
                        agent.effort = None;
                    }
                    agent.model = chosen.clone();
                }
                self.services.send(AppMessage::SetAgent {
                    model: Some(model),
                    effort: None,
                });
                self.changed();
            }
            ActionKindItem::SetEffort(effort) => {
                if let Some(agent) = &mut self.agent {
                    agent.effort = Some(effort.clone());
                }
                self.services.send(AppMessage::SetAgent {
                    model: None,
                    effort: Some(effort),
                });
                self.changed();
            }
        }
    }

    /// A daemon's menu item chosen from the bar's search or from its menu bar item.
    pub fn choose_menu_item(&mut self, daemon: &str, item: &WireMenuItem, tx: &mut Tx) {
        match item.action {
            MenuAction::Callback => {
                self.services.send(AppMessage::Menu {
                    daemon: daemon.into(),
                    item: item.id.clone(),
                });
                self.hide_panel();
            }
            MenuAction::Copy => self.copy(item.value.clone().unwrap_or_default(), tx),
            MenuAction::Open => {
                self.services.open(item.value.as_deref().unwrap_or(""));
                self.hide_panel();
            }
            MenuAction::None => {}
        }
    }

    fn perform_wire(&mut self, action: WireAction, tx: &mut Tx) {
        let Some(session) = &mut self.session else {
            return;
        };
        let depth = session.frames.len() - 1;
        let id = session.id.clone();
        match action.kind {
            ActionKind::Copy => self.copy(action.value.unwrap_or_default(), tx),
            ActionKind::Open => {
                self.services.open(action.value.as_deref().unwrap_or(""));
                self.hide_panel();
            }
            ActionKind::Callback => self.services.send(AppMessage::Action {
                session: id,
                depth,
                action: action.id,
            }),
            ActionKind::Push => {
                session.awaiting_push = true;
                self.services.send(AppMessage::Action {
                    session: id,
                    depth,
                    action: action.id,
                });
            }
        }
    }

    pub fn perform_builtin(&mut self, builtin: Builtin, tx: &mut Tx) {
        match builtin {
            Builtin::ReloadGrimoire => {
                self.reload_requested = true;
                self.services.send(AppMessage::Reload);
                self.show_toast(ToastStyle::Info, "Reloading grimoire…", None, tx);
            }
            Builtin::RestartHost => {
                self.end_session();
                self.reload_requested = true;
                self.services.restart_host();
                self.show_toast(ToastStyle::Info, "Restarting host…", None, tx);
            }
            Builtin::OpenGrimoire => self.open_book(),
            Builtin::RevealGrimoire => {
                self.services
                    .open(&crate::config::Config::grimoire_directory().to_string_lossy());
                self.hide_panel();
            }
            Builtin::OpenJournal => {
                self.services
                    .open(&crate::host::log_path().to_string_lossy());
                self.hide_panel();
            }
            Builtin::Quit => tx.quit(),
            Builtin::ChooseTheme => self.open_theme_picker(),
            Builtin::OpenSettings => self.open_settings(),
            Builtin::UseTheme(theme) => {
                if let Some(picker) = self.picker.take() {
                    // Back to the settings it came from, or a fresh root search, wearing it.
                    self.wand.edited(&picker.query, "", theme);
                    match picker.settings {
                        Some(row) => self.settings = Some(Settings::at(row)),
                        None => {
                            self.root_query.clear();
                            self.root_selection = 0;
                        }
                    }
                    self.changed();
                    self.sync_field();
                }
                self.set_theme(theme);
                self.services.save_theme(theme);
                let title = format!("{} theme", theme.title());
                self.show_toast(ToastStyle::Success, &title, None, tx);
            }
            Builtin::HideMenuBarIcon => {
                self.set_icon_hidden(true);
                let message = self.icon_hidden_hint();
                self.show_toast(
                    ToastStyle::Success,
                    "Hidden from the menu bar",
                    Some(message),
                    tx,
                );
            }
            Builtin::ShowMenuBarIcon => {
                self.set_icon_hidden(false);
                self.show_toast(ToastStyle::Success, "Back in the menu bar", None, tx);
            }
        }
    }

    /// Show or hide Cantrip's own menu bar item, and remember it. Daemons' items stay put.
    pub fn set_icon_hidden(&mut self, hidden: bool) {
        self.icon_hidden = hidden;
        self.services.show_main_item(!hidden);
        self.services.save_icon_hidden(hidden);
        self.changed();
    }

    /// How to get the wand back once it's gone from the menu bar.
    pub fn icon_hidden_hint(&self) -> String {
        // The hotkey as it is now: Settings can change it, and one that didn't register
        // can't open the bar, so point at opening Cantrip again instead.
        match &self.hotkey_error {
            None => format!(
                "{} → Show in Menu Bar brings it back",
                crate::config::hotkey_label(&self.hotkey)
            ),
            Some(_) => "Open Cantrip again, then choose Show in Menu Bar to bring it back".into(),
        }
    }

    /// The bar's magic. The wand draws afresh in it on its next frame.
    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
        self.changed();
    }

    /// Opens the grimoire as a book, on its first page; its cover swings open. The root query
    /// goes back into the wand.
    pub fn open_book(&mut self) {
        self.end_session();
        self.cancel_theme_picker();
        self.close_settings();
        let was = self.root_field_query().to_string();
        self.wand.edited(&was, "", self.theme);
        self.book = Some(Book::new());
        self.actions_open = false;
        self.changed();
        self.sync_field();
    }

    /// Closes the book, back to the root search and its query.
    pub fn close_book(&mut self) {
        let Some(book) = self.book.take() else {
            return;
        };
        self.wand.edited(&book.query, &self.root_query, self.theme);
        self.actions_open = false;
        self.changed();
        self.sync_field();
    }

    /// Opens the theme picker on the theme in use. The query under it (the root's, or the
    /// settings' when it's opened from them) goes back into the wand.
    pub fn open_theme_picker(&mut self) {
        self.end_session();
        self.close_book();
        self.stop_recording();
        let from = self.settings.take();
        let before = self.theme;
        let under = from.as_ref().map_or(&self.root_query, |s| &s.query);
        self.wand.edited(under, "", before);
        self.picker = Some(ThemePicker {
            query: String::new(),
            selection: Theme::ALL.iter().position(|t| *t == before).unwrap_or(0),
            before,
            settings: from.map(|s| s.selection),
        });
        self.actions_open = false;
        self.changed();
        self.sync_field();
    }

    /// Closes the theme picker without choosing: the theme it opened on comes back, and so
    /// does the root query.
    pub fn cancel_theme_picker(&mut self) {
        let Some(picker) = self.picker.take() else {
            return;
        };
        self.set_theme(picker.before);
        match picker.settings {
            Some(row) => {
                self.wand.edited(&picker.query, "", picker.before);
                self.settings = Some(Settings::at(row));
            }
            None => self
                .wand
                .edited(&picker.query, &self.root_query, picker.before),
        }
        self.actions_open = false;
        self.changed();
        self.sync_field();
    }

    // MARK: Settings

    /// Opens the settings. The root query goes back into the wand.
    pub fn open_settings(&mut self) {
        self.end_session();
        self.listening = false;
        self.close_book();
        self.cancel_theme_picker();
        self.login = self.services.login_enabled();
        if self.settings.is_none() {
            self.wand.edited(&self.root_query, "", self.theme);
            self.settings = Some(Settings::default());
        }
        self.actions_open = false;
        self.changed();
        self.sync_field();
    }

    /// Closes the settings, back to the root search and its query.
    pub fn close_settings(&mut self) {
        self.stop_recording();
        let Some(settings) = self.settings.take() else {
            return;
        };
        self.wand
            .edited(&settings.query, &self.root_query, self.theme);
        self.actions_open = false;
        self.changed();
        self.sync_field();
    }

    fn perform_setting(&mut self, setting: Setting, tx: &mut Tx) {
        match setting {
            Setting::RecordHotkey => self.begin_recording(),
            Setting::ResetHotkey => {
                let default: Shortcut = crate::config::DEFAULT_HOTKEY
                    .parse()
                    .expect("the default hotkey is a shortcut");
                if let Err(why) = self.change_hotkey(&default, true, tx) {
                    self.show_toast(ToastStyle::Failure, "Hotkey unchanged", Some(why), tx);
                }
            }
            Setting::ChooseTheme => self.open_theme_picker(),
            Setting::ToggleLogin => {
                self.services.toggle_login();
                self.login = if self.services.live {
                    self.services.login_enabled()
                } else {
                    !self.login
                };
                self.changed();
                let title = if self.login {
                    "Cantrip opens at login"
                } else {
                    "Cantrip won't open at login"
                };
                self.show_toast(ToastStyle::Success, title, None, tx);
            }
        }
    }

    /// The settings' rows matching `query`. Each one's control is drawn from the state
    /// (`views::settings`); their accessories stay empty.
    fn settings_rows(&self, query: &str) -> Vec<Row> {
        let recording = self.settings.as_ref().and_then(|s| s.recording.as_ref());
        let default_keys = crate::config::hotkey_keycaps(crate::config::DEFAULT_HOTKEY).join("");
        let hotkey_note = match recording {
            Some(Recording { error: Some(e), .. }) => e.clone(),
            Some(_) => "Press it with ⌘, ⌃ or ⌥ · Esc cancels".into(),
            None => match &self.hotkey_error {
                Some(e) => e.clone(),
                None => "Opens and closes the bar from anywhere".into(),
            },
        };
        let setting = |id: &str, title: &str, subtitle: String, icon: &str, actions| Row {
            id: format!("setting:{id}"),
            title: title.into(),
            subtitle: Some(subtitle),
            icon: Icon::parse(Some(icon)),
            accessories: Vec::new(),
            actions,
        };
        let action = |id: &str, title: &str, icon: &str, setting: Setting| {
            ActionItem::new(id, title, icon, ActionKindItem::Setting(setting))
        };
        let rows = [
            (
                setting(
                    "hotkey",
                    "Hotkey",
                    hotkey_note,
                    "keyboard",
                    vec![
                        action(
                            "record",
                            "Record Hotkey",
                            "record.circle",
                            Setting::RecordHotkey,
                        ),
                        action(
                            "reset",
                            &format!("Reset Hotkey to {default_keys}"),
                            "arrow.counterclockwise",
                            Setting::ResetHotkey,
                        ),
                    ],
                ),
                "shortcut keyboard key",
            ),
            (
                setting(
                    "theme",
                    "Theme",
                    self.theme.describe().into(),
                    Builtin::ChooseTheme.icon(),
                    vec![action(
                        "theme",
                        "Change Theme",
                        "paintpalette",
                        Setting::ChooseTheme,
                    )],
                ),
                "magic look appearance",
            ),
            (
                setting(
                    "login",
                    "Open at Login",
                    "Start Cantrip when you log in, so the hotkey always works".into(),
                    "sunrise",
                    vec![action(
                        "login",
                        if self.login { "Turn Off" } else { "Turn On" },
                        "power",
                        Setting::ToggleLogin,
                    )],
                ),
                "launch startup boot",
            ),
        ];
        rows.into_iter()
            .filter(|(row, words)| {
                query.is_empty()
                    || fuzzy::score_fields(
                        query,
                        &[&row.title, row.subtitle.as_deref().unwrap_or(""), words],
                    )
                    .is_some()
            })
            .map(|(row, _)| row)
            .collect()
    }

    /// Whether a new hotkey is being recorded.
    pub fn recording(&self) -> Option<&Recording> {
        self.settings.as_ref()?.recording.as_ref()
    }

    /// Listen for a new hotkey. The old one is let go meanwhile, so pressing it reaches us.
    fn begin_recording(&mut self) {
        let Some(settings) = &mut self.settings else {
            return;
        };
        if settings.recording.is_some() {
            return;
        }
        settings.recording = Some(Recording::default());
        self.services.suspend_hotkey();
        self.changed();
    }

    /// Stop listening without a new hotkey: the old one comes back.
    pub fn stop_recording(&mut self) {
        let Some(settings) = &mut self.settings else {
            return;
        };
        if settings.recording.take().is_none() {
            return;
        }
        self.register_hotkey();
        self.changed();
    }

    /// Registers `hotkey` system-wide, noting why when it can't be (`hotkey_error`).
    pub fn register_hotkey(&mut self) {
        self.hotkey_error = match self.hotkey.parse::<Shortcut>() {
            Ok(shortcut) => match self.services.register_hotkey(&shortcut) {
                Ok(()) => None,
                Err(e) => Some(self.refusal(&e, &shortcut)),
            },
            Err(_) => Some(format!("“{}” isn't a shortcut: record one", self.hotkey)),
        };
        if let Some(why) = &self.hotkey_error {
            eprintln!("Cantrip: hotkey {}: {why}", self.hotkey);
        }
    }

    /// The hotkey was pressed, anywhere.
    pub fn hotkey_pressed(&mut self, tx: &mut Tx) {
        self.toggle_panel();
        // The intro starts when the panel has the keyboard; this wakes the fallback in `tick`.
        tx.wake_after(REVEAL_FALLBACK + Duration::from_millis(50));
    }

    /// Why `shortcut` can't be the hotkey, in a sentence: who has it, when that's known.
    fn refusal(&self, error: &ShortcutError, shortcut: &Shortcut) -> String {
        let keys = shortcut.keycaps().join("");
        match (error, self.services.hotkey_owner(shortcut)) {
            (ShortcutError::Conflict, Some(owner)) => format!("{keys} is taken by {owner}"),
            _ => rune_kit::shortcut_error_message(error, Some(shortcut))
                .trim_end_matches('.')
                .to_string(),
        }
    }

    /// Make `shortcut` the hotkey: registered, saved to config.json (`reset` takes it out of
    /// the file instead, so the default applies) and shown. On Err, why it was refused; the
    /// old one stays.
    fn change_hotkey(
        &mut self,
        shortcut: &Shortcut,
        reset: bool,
        tx: &mut Tx,
    ) -> Result<(), String> {
        if let Err(e) = self.services.register_hotkey(shortcut) {
            return Err(self.refusal(&e, shortcut));
        }
        self.hotkey = crate::config::hotkey_name(shortcut);
        self.hotkey_error = None;
        if let Some(settings) = &mut self.settings {
            settings.recording = None;
        }
        self.changed();
        let keys = shortcut.keycaps().join("");
        let saved = self.hotkey.clone();
        match self
            .services
            .save_hotkey((!reset).then_some(saved.as_str()))
        {
            Ok(()) => {
                self.wand.cue(Gesture::Recharge);
                self.show_toast(ToastStyle::Success, &format!("Hotkey is {keys}"), None, tx);
            }
            Err(why) => self.show_toast(
                ToastStyle::Failure,
                &format!("{keys} works until Cantrip quits"),
                Some(why),
                tx,
            ),
        }
        Ok(())
    }

    /// Keys while a hotkey is recorded, before the field or anything else hears them: held
    /// modifiers show as they go down, a chord with ⌘, ⌃ or ⌥ becomes the hotkey, and Esc
    /// gives up. True when it took the key (always, while recording).
    pub fn record_input(&mut self, event: &PhysicalInput, tx: &mut Tx) -> bool {
        let Some(recording) = self.settings.as_mut().and_then(|s| s.recording.as_mut()) else {
            return false;
        };
        let (key, mods) = match *event {
            PhysicalInput::FocusLost => {
                self.stop_recording();
                return false;
            }
            PhysicalInput::Modifiers(mods) => {
                recording.held = mods;
                return true;
            }
            PhysicalInput::Key {
                key,
                mods,
                pressed,
                repeat,
            } => {
                recording.held = mods;
                if !pressed || repeat || is_modifier(key) {
                    return true;
                }
                (key, mods)
            }
        };
        if key == PhysicalKeyCode::Escape && !(mods.cmd || mods.ctrl || mods.alt) {
            self.stop_recording();
            return true;
        }
        let chord =
            Shortcut::from_physical_key(key, mods).and_then(|s| s.require_modifier().map(|()| s));
        let refused = match chord {
            Ok(shortcut) => self.change_hotkey(&shortcut, false, tx).err(),
            Err(e) => Some(match Shortcut::from_physical_key(key, mods) {
                Ok(shortcut) => self.refusal(&e, &shortcut),
                Err(_) => "That key can't be part of a hotkey".into(),
            }),
        };
        if let Some(why) = refused {
            self.wand.cue(Gesture::Bump { up: false });
            if let Some(recording) = self.settings.as_mut().and_then(|s| s.recording.as_mut()) {
                recording.error = Some(why);
            }
            self.changed();
        }
        true
    }

    /// Wear the picker's highlighted theme.
    fn preview_theme(&mut self) {
        if self.picker.is_none() {
            return;
        }
        let theme = self.selected_row().and_then(|r| {
            r.actions.iter().find_map(|a| match a.kind {
                ActionKindItem::Builtin(Builtin::UseTheme(t)) => Some(t),
                _ => None,
            })
        });
        if let Some(theme) = theme.filter(|t| *t != self.theme) {
            self.set_theme(theme);
        }
    }

    fn run(&mut self, command: WireCommand) {
        self.next_session += 1;
        let id = format!("s{}", self.next_session);
        if command.mode == CommandMode::NoView {
            self.hide_panel();
            self.services.send(AppMessage::Run {
                session: id,
                command: command.id,
            });
            return;
        }
        self.end_session();
        let command_id = command.id.clone();
        self.session = Some(Session::new(id.clone(), command));
        self.services.send(AppMessage::Run {
            session: id,
            command: command_id,
        });
        self.changed();
        self.sync_field();
    }

    /// A conversation with the agent: a session like a spell's, whose view the host renders.
    fn ask(&mut self, prompt: String) {
        self.next_session += 1;
        let id = format!("s{}", self.next_session);
        self.end_session();
        self.session = Some(Session::new(id.clone(), agent_command()));
        self.services.send(AppMessage::Ask {
            session: id,
            prompt,
        });
        self.changed();
        self.sync_field();
    }

    /// The field's text, when it's the input of the view on top (a reply to the agent) and
    /// there's something in it.
    fn input_text(&self) -> Option<String> {
        let Some(WireView::Detail { input: Some(_), .. }) = self.current_view() else {
            return None;
        };
        let text = self.query().trim();
        (!text.is_empty()).then(|| text.to_string())
    }

    /// Whether ↵ would send what's typed, as a reply to the view on top.
    pub fn replying(&self) -> bool {
        !self.actions_open && self.input_text().is_some()
    }

    /// Sends what's in the field to the view on top, which takes input, and empties it.
    fn submit_input(&mut self, text: String) {
        let Some(session) = &self.session else {
            return;
        };
        let id = session.id.clone();
        let depth = session.frames.len() - 1;
        self.services.send(AppMessage::Submit {
            session: id,
            depth,
            text,
        });
        self.put_query(String::new());
        self.sync_field();
    }

    pub fn pop_frame(&mut self) {
        let Some(session) = &mut self.session else {
            return;
        };
        let depth = session.frames.len() - 1;
        if depth == 0 {
            self.end_session();
            return;
        }
        session.frames.pop();
        session.awaiting_push = false;
        let id = session.id.clone();
        self.services.send(AppMessage::Pop { session: id, depth });
        self.changed();
        self.sync_field();
    }

    pub fn end_session(&mut self) {
        let Some(session) = self.session.take() else {
            return;
        };
        self.services.send(AppMessage::Close {
            session: session.id,
        });
        self.actions_open = false;
        self.changed();
        self.sync_field();
    }

    /// Back to the root search with an empty query.
    pub fn reset(&mut self) {
        self.end_session();
        self.stop_recording();
        self.book = None;
        self.settings = None;
        self.listening = false;
        self.root_query.clear();
        self.root_selection = 0;
        self.changed();
        self.sync_field();
    }

    pub fn copy(&mut self, text: String, tx: &mut Tx) {
        tx.copy(text);
        self.hide_panel();
        self.services.hud("Copied to clipboard", self.theme);
    }

    fn bump_usage(&mut self, key: &str) {
        *self.usage.entry(key.to_string()).or_insert(0) += 1;
        self.services.save_usage(&self.usage);
        self.learn(key);
        self.changed();
    }

    /// `id` was picked: if from the root search with something typed, remember it for that
    /// query.
    fn learn(&mut self, id: &str) {
        let root_showing = self.session.is_none()
            && self.picker.is_none()
            && self.settings.is_none()
            && self.book.is_none();
        if !root_showing || self.root_query.trim().is_empty() {
            return;
        }
        let query = self.root_query.clone();
        self.learned.record(&query, id, crate::learn::now());
        self.services.save_learned(&self.learned);
        self.changed();
    }

    pub fn show_toast(
        &mut self,
        style: ToastStyle,
        title: &str,
        message: Option<String>,
        tx: &mut Tx,
    ) {
        let life = Duration::from_secs(if style == ToastStyle::Failure { 6 } else { 3 });
        self.toast = Some(Toast {
            style,
            title: title.into(),
            message,
            until: Instant::now() + life,
        });
        tx.wake_after(life);
    }

    // MARK: The panel

    pub fn hide_panel(&mut self) {
        self.actions_open = false;
        if !self.visible {
            return;
        }
        // Leaving without choosing is choosing nothing.
        self.cancel_theme_picker();
        self.stop_recording();
        self.visible = false;
        self.focused = false;
        self.revealed = false;
        self.hidden_at = Some(Instant::now());
        AWAITING_FRAME.store(false, Ordering::Relaxed);
        if self.services.live {
            // Disperse first; the window hides when that's done (`finish_close`). The wand
            // spins away with it, unless it's in the middle of casting what closed the bar.
            if !self.wand.casting() {
                self.wand.cue(Gesture::Vanish);
            }
            self.closing = true;
            self.outro += 1;
            self.services
                .hide_panel_after(crate::views::outro::OUTRO, self.outro);
        } else {
            self.services.hide_panel();
        }
    }

    /// The exit `outro` has played: hide the window, unless the bar was reopened meanwhile.
    pub fn finish_close(&mut self, outro: u64) {
        if self.closing && self.outro == outro {
            self.closing = false;
            self.services.hide_panel();
        }
    }

    pub fn show_panel(&mut self) {
        if self.hidden_at.is_some_and(|at| at.elapsed() > FRESH_AFTER) {
            self.reset();
        }
        if !self.visible {
            // Whatever was typed went with the bar: it opens on an empty field, and the wand
            // that was listening to it went back to sleep (unless it's mid-conversation).
            if self.session.is_none() {
                self.listening = false;
            }
            self.put_query(String::new());
            self.sync_field();
        }
        if self.closing {
            // Reopened mid-exit: the window is still up, so the intro plays straight away.
            self.closing = false;
            self.visible = true;
            self.sync_field();
            self.reveal();
            self.services.show_panel();
            return;
        }
        if !(self.visible && self.revealed) {
            self.revealed = false;
            self.shown_at = Some(Instant::now());
        }
        self.visible = true;
        self.sync_field();
        self.opening();
        self.services.show_panel();
    }

    /// The panel gained or lost the keyboard.
    pub fn focus_changed(&mut self, focused: bool) {
        self.focused = focused;
        if focused && self.visible && !self.revealed {
            if self.services.live {
                // The window's first visible frame comes a few hundred ms after the keyboard
                // does; `main` reveals on it, so the intro isn't spent while nobody can see it.
                AWAITING_FRAME.store(true, Ordering::Relaxed);
            } else {
                self.reveal();
            }
        } else if !focused && self.visible && !self.services.keep_open {
            self.hide_panel();
        }
    }

    /// Play the intro.
    pub fn reveal(&mut self) {
        AWAITING_FRAME.store(false, Ordering::Relaxed);
        self.revealed = true;
        self.intro += 1;
        self.intro_rows = true;
        self.shown_at = None;
    }

    /// The hotkey: show the bar, or hide it if it's up and has the keyboard.
    pub fn toggle_panel(&mut self) {
        if self.visible && self.focused {
            self.hide_panel()
        } else {
            self.show_panel()
        }
    }

    /// Draws the wand's next frame, `t` seconds into the frame clock. It's in the search bar
    /// while no spell is open (or one is opening as it casts), and up whenever the panel is
    /// open or dispersing. True when the view must rebuild for it.
    pub fn animate_wand(&mut self, t: f64, tx: &mut Tx) -> bool {
        let in_bar = self.wand_in_bar() || self.wand.casting();
        let shown = in_bar && (self.visible && self.revealed || self.closing);
        let fizzled = self.session.is_none()
            && !self.listening_at_root()
            && !self.query().is_empty()
            && self.rows().is_empty();
        // Field by field, so the wand can be borrowed beside it.
        let query = match (&self.session, &self.picker, &self.settings, &self.book) {
            (Some(s), ..) => s.frames.last().map_or("", |f| f.query.as_str()),
            (_, Some(p), _, _) => &p.query,
            (_, _, Some(s), _) => &s.query,
            (_, _, _, Some(b)) => &b.query,
            _ => &self.root_query,
        };
        let signals = Signals {
            theme: self.theme,
            shown,
            intro: self.intro,
            query,
            fizzled,
            scroll: self.scroll.get().offset,
            channeling: self.oracle.present(),
        };
        let live = self.services.live;
        self.wand
            .frame(t, signals, || live && crate::platform::reduce_motion(), tx)
    }

    /// Brings the familiar on, moves it and sends it off on the frame clock, and writes its
    /// answer (`views::scribe`). True when the view must rebuild: it came or went, or letters
    /// are coming into being.
    pub fn animate_oracle(&mut self, t: f64, tx: &mut Tx) -> bool {
        self.clock = t;
        let shown = self.visible && self.revealed || self.closing;
        let live = self.services.live;
        let doing = self.familiar();
        let came_or_went = self.oracle.frame(
            t,
            doing,
            self.theme,
            shown,
            || live && crate::platform::reduce_motion(),
            tx,
        );
        let mut writing = false;
        if let Some(frame) = self.session.as_mut().and_then(|s| s.frames.last_mut()) {
            writing = frame.scribe.active(t);
            frame.scribe.settle(t);
        }
        // The rune turning while it thinks.
        writing |= self.activity() == Some(Activity::Thinking);
        // The oracle's greeting writing itself in while it listens.
        writing |= self.listening_at_root()
            && crate::views::listening::writing(self.theme, self.wakes, (t - self.woke_at) as f32);
        if writing && shown {
            tx.wake_after(Duration::ZERO);
        }
        came_or_went || writing
    }

    /// Turns the book's leaves to `t` on the frame clock, while it's on screen. True when the
    /// view must rebuild for them.
    pub fn animate_book(&mut self, t: f64, tx: &mut Tx) -> bool {
        let shown = self.session.is_none() && (self.visible && self.revealed || self.closing);
        let live = self.services.live;
        match &mut self.book {
            Some(book) if shown => {
                book.leaves
                    .frame(t, || live && crate::platform::reduce_motion(), tx)
            }
            _ => false,
        }
    }

    /// Timers: toasts and the HUD go away by themselves. True when something visible changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        // Shown but the keyboard never arrived (another app kept it): play the intro anyway.
        if self.visible
            && !self.revealed
            && self
                .shown_at
                .is_some_and(|at| now.duration_since(at) > REVEAL_FALLBACK)
        {
            self.reveal();
            return true;
        }
        if self.toast.as_ref().is_some_and(|t| t.until <= now) {
            self.toast = None;
            return true;
        }
        false
    }

    // MARK: Keys

    /// Returns true when the key was handled.
    pub fn handle_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let m = ev.mods;
        let ctrl_letter = |c: char| {
            m.ctrl
                && !m.cmd
                && matches!(&ev.key, Key::Text(t) if t.eq_ignore_ascii_case(&c.to_string()))
        };
        match &ev.key {
            Key::Down => self.move_selection(1, tx),
            Key::Up => self.move_selection(-1, tx),
            _ if ctrl_letter('n') => self.move_selection(1, tx),
            _ if ctrl_letter('p') => self.move_selection(-1, tx),
            Key::Enter => self.submit(m.cmd, tx),
            Key::Command('k') if !m.shift => {
                self.actions_open = !self.actions_open;
                self.actions_page = AgentPage::Actions;
                self.actions_selection = 0;
            }
            Key::Command('r') if !m.shift && self.session.is_none() => {
                self.perform_builtin(Builtin::ReloadGrimoire, tx)
            }
            Key::Command(',') if !m.shift && self.session.is_none() => self.open_settings(),
            // ⌫ on an empty field puts the listening wand back to sleep.
            Key::Backspace if self.listening_at_root() && self.root_query.is_empty() => {
                self.stop_listening()
            }
            Key::Escape => self.escape(),
            _ => return false,
        }
        true
    }

    /// ↵ runs the first action, ⌘↵ the second; with ⌘K open, the highlighted one.
    pub fn submit(&mut self, secondary: bool, tx: &mut Tx) {
        // Listening with nothing asked, ↵ has nothing to do (⌘K has the oracle's settings).
        if !self.actions_open && self.listening_at_root() && self.root_query.trim().is_empty() {
            return;
        }
        // Over a view that takes input, ↵ sends what's typed; on an empty field it acts.
        if !self.actions_open
            && !secondary
            && let Some(text) = self.input_text()
        {
            self.submit_input(text);
            return;
        }
        let actions = self.current_actions();
        let index = if self.actions_open {
            self.actions_selection
        } else if secondary {
            1
        } else {
            0
        };
        if let Some(action) = actions.into_iter().nth(index) {
            self.perform(action, tx);
        }
    }

    fn move_selection(&mut self, delta: i64, tx: &mut Tx) {
        if self.actions_open {
            let count = self.current_actions().len() as i64;
            if count > 0 {
                self.actions_selection =
                    ((self.actions_selection as i64 + delta).rem_euclid(count)) as usize;
            }
        } else {
            let count = self.rows().len() as i64;
            if count > 0 {
                let next = (self.selection() as i64 + delta).clamp(0, count - 1) as usize;
                // The wand flicks with the selection, or shakes its head at the list's end.
                let up = delta < 0;
                self.wand.cue(if next == self.selection() {
                    Gesture::Bump { up }
                } else {
                    Gesture::Flick { up }
                });
                self.set_selection(next);
                self.reveal_selection(tx);
            }
        }
    }

    /// Keep the selected row in view, gliding the list just far enough on the spring the
    /// highlight moves on, so the two travel together and the highlight holds still at the
    /// list's edge instead of jumping a row and springing back.
    pub fn reveal_selection(&mut self, tx: &mut Tx) {
        let at = self.scroll.get();
        if at.viewport <= 0.0 {
            // Not laid out yet: no glide to match.
            tx.scroll_into_view(row_key(self.selection()));
            return;
        }
        let header = self.section().is_some();
        let (top, bottom) = if self.session.is_none()
            && self.picker.is_none()
            && self.settings.is_none()
            && self.book.is_some()
        {
            crate::views::book::index_span(self.selection())
        } else {
            crate::views::row_span(self.selection(), header)
        };
        let from = match self.scroll_target {
            Some((target, asked)) if asked.elapsed() < GLIDE_RECENT => target,
            _ => at.offset,
        };
        let pad = crate::views::LIST_PAD;
        let to = if self.selection() == 0 {
            0.0
        } else if top - pad < from {
            top - pad
        } else if bottom + pad > from + at.viewport {
            bottom + pad - at.viewport
        } else {
            return;
        };
        let to = to.clamp(0.0, at.max.max(0.0));
        if (to - from).abs() < 0.5 && (to - at.offset).abs() < 0.5 {
            return;
        }
        self.scroll_target = Some((to, Instant::now()));
        tx.scroll_to_with(crate::views::RESULTS, 0.0, to, crate::views::GLIDE);
    }

    fn escape(&mut self) {
        if self.actions_open && self.actions_page != AgentPage::Actions {
            // From a setting's choices back to the actions.
            self.actions_page = AgentPage::Actions;
            self.actions_selection = 0;
        } else if self.actions_open {
            self.actions_open = false;
        } else if self.recording().is_some() {
            self.stop_recording();
        } else if self.input_text().is_some() {
            // A half-written reply goes first; the view stays.
            self.put_query(String::new());
            self.sync_field();
        } else if self.session.is_some() {
            self.pop_frame();
        } else if !self.query().is_empty() {
            self.set_query(String::new());
            self.sync_field();
        } else if self.listening_at_root() {
            self.stop_listening();
        } else if self.picker.is_some() {
            self.cancel_theme_picker();
        } else if self.settings.is_some() {
            self.close_settings();
        } else if self.book.is_some() {
            self.close_book();
        } else {
            self.hide_panel();
        }
    }

    // MARK: Host messages

    pub fn receive(&mut self, message: HostMessage, tx: &mut Tx) {
        match message {
            HostMessage::Commands {
                commands,
                entries,
                errors,
            } => {
                let count = commands.len();
                self.commands = commands;
                self.entries = entries;
                self.load_errors = errors.clone();
                // Spells were saved: the book reads their incantations afresh.
                if let Some(book) = &self.book {
                    book.forget_sources();
                }
                self.changed();
                if !errors.is_empty() {
                    let title = format!("{} spell(s) failed to load", errors.len());
                    self.show_toast(ToastStyle::Failure, &title, Some(errors.join("\n")), tx);
                } else if self.reload_requested {
                    self.wand.cue(Gesture::Recharge);
                    self.show_toast(
                        ToastStyle::Success,
                        &format!("{count} spells loaded"),
                        None,
                        tx,
                    );
                }
                self.reload_requested = false;
            }
            HostMessage::Render {
                session,
                depth,
                view,
            } => {
                let Some(s) = self.session.as_mut().filter(|s| s.id == session) else {
                    return;
                };
                // The oracle's words write themselves in as they arrive, and it hops along.
                if let (Some(frame), WireView::Detail { activity, .. }) =
                    (s.frames.get_mut(depth), &view)
                    && matches!(activity, Some(Activity::Speaking | Activity::Working))
                {
                    let grew = write_in(frame, &view, self.clock);
                    if grew && *activity == Some(Activity::Speaking) {
                        self.oracle.murmur();
                    }
                }
                if depth < s.frames.len() {
                    s.frames[depth].view = Some(view);
                } else if depth == s.frames.len() {
                    s.frames.push(Frame {
                        view: Some(view),
                        ..Frame::default()
                    });
                    s.awaiting_push = false;
                    self.actions_open = false;
                    self.changed();
                    self.sync_field();
                }
                self.changed();
                let count = self.rows().len();
                if self.selection() >= count {
                    self.set_selection(count.saturating_sub(1));
                }
            }
            HostMessage::Pop { session, depth } => {
                let Some(s) = self.session.as_mut().filter(|s| s.id == session) else {
                    return;
                };
                s.frames.truncate(depth);
                if s.frames.is_empty() {
                    self.end_session();
                } else {
                    self.changed();
                    self.sync_field();
                }
            }
            HostMessage::Closed { session } => {
                if self.session.as_ref().is_some_and(|s| s.id == session) {
                    self.session = None;
                    self.changed();
                    self.sync_field();
                }
            }
            HostMessage::Loading { session, loading } => {
                if let Some(s) = self.session.as_mut().filter(|s| s.id == session) {
                    s.host_loading = loading;
                }
            }
            HostMessage::Toast {
                style,
                title,
                message,
                ..
            } => self.show_toast(style, &title, message, tx),
            HostMessage::Hud { message } => {
                self.hide_panel();
                self.services.hud(&message, self.theme);
            }
            HostMessage::Hide => self.hide_panel(),
            HostMessage::Clipboard { text } => tx.copy(text),
            HostMessage::Open { target } => self.services.open(&target),
            HostMessage::Done { session, .. } => {
                if self.session.as_ref().is_some_and(|s| s.id == session) {
                    self.session = None;
                    self.changed();
                    self.sync_field();
                    self.hide_panel();
                }
            }
            HostMessage::Status { daemon, item } => {
                self.services.status(&daemon, &item);
                self.daemons.insert(daemon, item);
                self.changed();
            }
            HostMessage::StatusRemoved { daemon } => {
                self.services.status_removed(&daemon);
                self.daemons.remove(&daemon);
                self.changed();
            }
            HostMessage::Agent {
                model,
                effort,
                models,
            } => {
                self.agent = Some(AgentInfo {
                    model,
                    effort,
                    models,
                });
                self.changed();
            }
            HostMessage::Error {
                session,
                title,
                message,
            } => {
                if let Some(s) = self.session.as_mut().filter(|s| s.id == session) {
                    s.error = Some((title, message));
                    s.awaiting_push = false;
                } else {
                    eprintln!("Cantrip: {title}\n{message}");
                    self.services.hud(&format!("⚠︎ {title}"), self.theme);
                }
            }
        }
    }

    /// The host restarted: every session it knew about is gone.
    pub fn host_restarted(&mut self, tx: &mut Tx) {
        self.daemons.clear();
        self.services.remove_all_status();
        self.changed();
        if self.session.is_some() && !self.reload_requested {
            self.session = None;
            self.sync_field();
            self.show_toast(
                ToastStyle::Failure,
                "Host restarted",
                Some("The running spell stopped.".into()),
                tx,
            );
        }
    }
}

/// Has `frame`'s scribe write in what `view` adds to what it shows: each oracle or note
/// utterance of a transcript, or the Markdown of a view without one. True when it grew.
fn write_in(frame: &mut Frame, view: &WireView, clock: f64) -> bool {
    let WireView::Detail {
        markdown: after,
        transcript,
        ..
    } = view
    else {
        return false;
    };
    let (old_markdown, old_transcript): (&str, &[Utterance]) = match &frame.view {
        Some(WireView::Detail {
            markdown,
            transcript,
            ..
        }) => (markdown, transcript),
        _ => ("", &[]),
    };
    let mut grew = false;
    if transcript.is_empty() {
        grew = after.len() > old_markdown.len();
        let before = old_markdown.to_string();
        frame.scribe.arrived(0, &before, after, clock);
        return grew;
    }
    let olds: Vec<String> = transcript
        .iter()
        .enumerate()
        .map(|(i, u)| match old_transcript.get(i) {
            Some(old) if old.voice == u.voice => old.markdown.clone(),
            _ => String::new(),
        })
        .collect();
    for (i, (u, before)) in transcript.iter().zip(&olds).enumerate() {
        if u.voice == Voice::User || before == &u.markdown {
            continue;
        }
        grew |= u.markdown.len() > before.len();
        frame.scribe.arrived(i, before, &u.markdown, clock);
    }
    grew
}

/// What a conversation with the agent (the wand) runs as, in place of a spell's command.
pub fn agent_command() -> WireCommand {
    WireCommand {
        id: "agent".into(),
        title: "Oracle".into(),
        subtitle: None,
        icon: Some("flame".into()),
        keywords: Vec::new(),
        mode: CommandMode::View,
    }
}

/// The picker's rows: every theme matching `query`, the one in use (`current`) ticked.
fn theme_rows(query: &str, current: Theme) -> Vec<Row> {
    Theme::ALL
        .into_iter()
        .filter(|t| {
            query.is_empty() || fuzzy::score_fields(query, &[t.title(), t.describe()]).is_some()
        })
        .map(|t| Row {
            id: format!("theme:{}", t.id()),
            title: t.title().into(),
            subtitle: Some(t.describe().into()),
            icon: Icon::parse(Some(Builtin::UseTheme(t).icon())),
            accessories: if t == current {
                vec!["✓".into()]
            } else {
                Vec::new()
            },
            actions: vec![ActionItem::new(
                "use",
                "Use Theme",
                "checkmark",
                ActionKindItem::Builtin(Builtin::UseTheme(t)),
            )],
        })
        .collect()
}

impl Settings {
    /// Open on row `selection`.
    pub fn at(selection: usize) -> Self {
        Settings {
            selection,
            ..Settings::default()
        }
    }
}

fn is_modifier(key: PhysicalKeyCode) -> bool {
    use PhysicalKeyCode::*;
    matches!(
        key,
        ShiftLeft
            | ShiftRight
            | ControlLeft
            | ControlRight
            | AltLeft
            | AltRight
            | SuperLeft
            | SuperRight
            | CapsLock
            | Fn
            | FnLock
    )
}

/// The element key of the row at `index` in the results list.
pub fn row_key(index: usize) -> String {
    format!("row-{index}")
}

/// Every enabled, choosable item in a daemon's menu, with its path of titles.
pub fn menu_actions(
    entries: &[WireMenuEntry],
    path: &[String],
) -> Vec<(Vec<String>, WireMenuItem)> {
    let mut out = Vec::new();
    for entry in entries {
        let WireMenuEntry::Item(item) = entry else {
            continue;
        };
        if !item.enabled {
            continue;
        }
        let mut here = path.to_vec();
        here.push(item.title.clone());
        if item.action != MenuAction::None {
            out.push((here.clone(), item.clone()));
        }
        out.extend(menu_actions(&item.submenu, &here));
    }
    out
}
