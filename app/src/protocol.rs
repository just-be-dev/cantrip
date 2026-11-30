//! The wire protocol with the bun spell host: one JSON object per line.
//! Keep in sync with runtime/src/host/Protocol.ts.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WireCommand {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    pub mode: CommandMode,
}

/// A file or directory spell in the grimoire, enabled or not. Spells are disabled until
/// enabled in the Grimoire; a disabled one isn't loaded, so it has no commands.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct WireEntry {
    pub id: String,
    pub title: String,
    pub enabled: bool,
    #[serde(default)]
    pub summary: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
pub enum CommandMode {
    #[serde(rename = "view")]
    View,
    #[serde(rename = "no-view")]
    NoView,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ActionKind {
    Callback,
    Push,
    Copy,
    Open,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct WireAction {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub icon: Option<String>,
    pub kind: ActionKind,
    #[serde(default)]
    pub value: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct WireListItem {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub accessories: Vec<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub actions: Vec<WireAction>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct WireMetadata {
    pub label: String,
    pub value: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum WireView {
    #[serde(rename_all = "camelCase")]
    List {
        #[serde(default)]
        placeholder: Option<String>,
        filtering: bool,
        #[serde(default)]
        empty_text: Option<String>,
        items: Vec<WireListItem>,
    },
    Detail {
        markdown: String,
        #[serde(default)]
        metadata: Vec<WireMetadata>,
        #[serde(default)]
        actions: Vec<WireAction>,
        /// The field is this view's input (a chat's reply box): ↵ with text in it sends
        /// `AppMessage::Submit`, and the view keeps to its bottom as it grows.
        #[serde(default)]
        input: Option<WireInput>,
        /// What its work is doing. A view with one has the wand summon its oracle, which acts it
        /// out (`views::oracle`), and what it says while speaking writes itself in.
        #[serde(default)]
        activity: Option<Activity>,
        /// A conversation, drawn in place of `markdown` (which stays what copying gets).
        #[serde(default)]
        transcript: Vec<Utterance>,
    },
}

/// One turn of a conversation (`WireView::Detail::transcript`).
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Utterance {
    pub voice: Voice,
    pub markdown: String,
}

/// Who's speaking: the user, the oracle (in its own voice and glow), or a note of what it did.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Voice {
    User,
    Oracle,
    Note,
}

/// What a view's work is doing, for the oracle the wand summons to act out.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Activity {
    Idle,
    Thinking,
    Working,
    Speaking,
    Failed,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct WireInput {
    #[serde(default)]
    pub placeholder: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ToastStyle {
    Success,
    Failure,
    Info,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum WireTone {
    #[default]
    Normal,
    Warning,
    Critical,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum WireBarIcon {
    /// An icon string: SF Symbol, emoji, or file path.
    Image { value: String },
    /// `value` is 0–1, or `None` for "no data yet".
    Ring {
        #[serde(default)]
        value: Option<f64>,
        #[serde(default)]
        tone: WireTone,
        #[serde(default)]
        busy: bool,
        #[serde(default)]
        pulse: bool,
        #[serde(default)]
        badge: bool,
    },
}

impl WireBarIcon {
    pub fn image_name(&self) -> Option<&str> {
        match self {
            WireBarIcon::Image { value } => Some(value),
            WireBarIcon::Ring { .. } => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum MenuAction {
    #[default]
    None,
    Callback,
    Copy,
    Open,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct WireMenuItem {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub accessory: Option<String>,
    /// 0–1: the row is a gauge.
    #[serde(default)]
    pub progress: Option<f64>,
    #[serde(default)]
    pub tone: WireTone,
    #[serde(default)]
    pub checked: bool,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub action: MenuAction,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default)]
    pub submenu: Vec<WireMenuEntry>,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum WireMenuEntry {
    Separator,
    Header { title: String },
    Item(WireMenuItem),
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WireStatusItem {
    pub title: String,
    #[serde(default)]
    pub daemon_icon: Option<String>,
    pub icon: WireBarIcon,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub tooltip: Option<String>,
    #[serde(default)]
    pub menu: Vec<WireMenuEntry>,
    /// Set when clicking runs something instead of opening the menu (which a right-click
    /// opens): sent back as `AppMessage::Menu`'s item.
    #[serde(default)]
    pub click: Option<String>,
    /// Hide other apps' menu bar items left of this one (macOS 27+).
    #[serde(default)]
    pub hide_left: bool,
}

/// A model the agent can be set to.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WireModel {
    /// The provider's id for it, which `setAgent` takes.
    pub id: String,
    /// For showing: "Sonnet 5.5".
    pub name: String,
    /// The efforts it takes (`low` … `max`), weakest first; none when it has no such setting.
    #[serde(default)]
    pub efforts: Vec<String>,
}

/// Host → app.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum HostMessage {
    Commands {
        commands: Vec<WireCommand>,
        /// Every grimoire entry, enabled or not.
        #[serde(default)]
        entries: Vec<WireEntry>,
        errors: Vec<String>,
    },
    Render {
        session: String,
        depth: usize,
        view: WireView,
    },
    Pop {
        session: String,
        depth: usize,
    },
    Closed {
        session: String,
    },
    Loading {
        session: String,
        loading: bool,
    },
    Toast {
        #[serde(default)]
        session: String,
        style: ToastStyle,
        title: String,
        #[serde(default)]
        message: Option<String>,
    },
    Hud {
        message: String,
    },
    Hide,
    Clipboard {
        text: String,
    },
    Open {
        target: String,
    },
    Done {
        session: String,
        rendered: bool,
    },
    Error {
        session: String,
        title: String,
        message: String,
    },
    Status {
        daemon: String,
        item: WireStatusItem,
    },
    StatusRemoved {
        daemon: String,
    },
    /// What the agent is set to and could be (answering `agentOptions` and `setAgent`): its
    /// model, the effort it's asked for (none when the model takes none), and the models to
    /// choose from.
    Agent {
        model: WireModel,
        #[serde(default)]
        effort: Option<String>,
        #[serde(default)]
        models: Vec<WireModel>,
    },
}

/// App → host.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AppMessage {
    Run {
        session: String,
        command: String,
    },
    Query {
        session: String,
        depth: usize,
        text: String,
    },
    Action {
        session: String,
        depth: usize,
        action: String,
    },
    Pop {
        session: String,
        depth: usize,
    },
    Close {
        session: String,
    },
    Reload,
    Menu {
        daemon: String,
        item: String,
    },
    MenuOpened {
        daemon: String,
    },
    Handoff,
    /// Turn a grimoire entry on or off.
    SetEnabled {
        entry: String,
        enabled: bool,
    },
    /// `!` and a request in the root search: a conversation with the agent, as `session`.
    Ask {
        session: String,
        prompt: String,
    },
    /// ↵ with `text` in the field, over a detail view that takes input.
    Submit {
        session: String,
        depth: usize,
        text: String,
    },
    /// The oracle was summoned: what's the agent set to, and what could it be? (`Agent`)
    AgentOptions,
    /// Set the agent's model or effort (⌘K): saved, and taken up from the next message.
    SetAgent {
        #[serde(skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        effort: Option<String>,
    },
}

impl AppMessage {
    pub fn line(&self) -> String {
        let mut line = serde_json::to_string(self).expect("app messages always serialize");
        line.push('\n');
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(line: &str) -> HostMessage {
        serde_json::from_str(line).unwrap_or_else(|e| panic!("{line}: {e}"))
    }

    #[test]
    fn decodes_a_list_render_with_optional_fields_left_out() {
        let msg = decode(
            r#"{"type":"render","session":"s1","depth":0,"view":{"kind":"list","filtering":true,"items":[
              {"id":"a","title":"Alpha","accessories":[],"keywords":["first"],"actions":[{"id":"c","title":"Copy","kind":"copy","value":"A"}]}]}}"#,
        );
        let HostMessage::Render {
            session,
            depth,
            view:
                WireView::List {
                    placeholder,
                    filtering,
                    empty_text,
                    items,
                },
        } = msg
        else {
            panic!("not a list render")
        };
        assert_eq!(
            (session.as_str(), depth, placeholder, filtering, empty_text),
            ("s1", 0, None, true, None)
        );
        assert_eq!(items[0].actions[0].kind, ActionKind::Copy);
        assert_eq!(items[0].actions[0].value.as_deref(), Some("A"));
    }

    #[test]
    fn decodes_detail_commands_and_no_view_mode() {
        let msg = decode(
            r#"{"type":"commands","commands":[{"id":"x:uuid","title":"UUID","keywords":[],"mode":"no-view"}],"errors":[]}"#,
        );
        let HostMessage::Commands { commands, .. } = msg else {
            panic!()
        };
        assert_eq!(commands[0].mode, CommandMode::NoView);
        let msg = decode(
            r##"{"type":"render","session":"s","depth":1,"view":{"kind":"detail","markdown":"# Hi","metadata":[{"label":"L","value":"V"}],"actions":[]}}"##,
        );
        assert!(matches!(
            msg,
            HostMessage::Render {
                view: WireView::Detail { .. },
                ..
            }
        ));
    }

    #[test]
    fn decodes_a_status_item_with_a_ring_and_nested_menu() {
        let msg = decode(
            r#"{"type":"status","daemon":"insomnia","item":{"title":"Insomnia","icon":{"kind":"ring","value":null,"tone":"warning","busy":true,"pulse":false,"badge":true},
              "menu":[{"kind":"header","title":"Session"},{"kind":"separator"},
                {"kind":"item","id":"m","title":"More","tone":"normal","checked":false,"enabled":true,"action":"none","submenu":[
                  {"kind":"item","id":"c","title":"Copy","tone":"critical","checked":true,"enabled":true,"action":"copy","value":"v","submenu":[],"progress":0.4}]}]}}"#,
        );
        let HostMessage::Status { item, .. } = msg else {
            panic!()
        };
        assert_eq!(
            item.icon,
            WireBarIcon::Ring {
                value: None,
                tone: WireTone::Warning,
                busy: true,
                pulse: false,
                badge: true
            }
        );
        let WireMenuEntry::Item(more) = &item.menu[2] else {
            panic!()
        };
        let WireMenuEntry::Item(copy) = &more.submenu[0] else {
            panic!()
        };
        assert_eq!(
            (copy.action, copy.progress, copy.tone),
            (MenuAction::Copy, Some(0.4), WireTone::Critical)
        );
        assert_eq!((item.click, item.hide_left), (None, false));
    }

    #[test]
    fn decodes_a_status_item_that_acts_on_click_and_hides_left() {
        let msg = decode(
            r#"{"type":"status","daemon":"barkeep","item":{"title":"Barkeep","icon":{"kind":"image","value":"chevron.left"},
              "menu":[],"click":"click","hideLeft":true}}"#,
        );
        let HostMessage::Status { item, .. } = msg else {
            panic!()
        };
        assert_eq!(
            (item.click.as_deref(), item.hide_left),
            (Some("click"), true)
        );
    }

    #[test]
    fn decodes_what_the_agent_is_set_to() {
        let message = decode(
            r#"{"type":"agent","model":{"id":"claude-sonnet-5-5","name":"Sonnet 5.5","efforts":["low","high"]},"effort":"high","models":[{"id":"gpt-5","name":"gpt-5","efforts":[]}]}"#,
        );
        let HostMessage::Agent {
            model,
            effort,
            models,
        } = message
        else {
            panic!("{message:?}")
        };
        assert_eq!(model.name, "Sonnet 5.5");
        assert_eq!(model.efforts, ["low", "high"]);
        assert_eq!(effort.as_deref(), Some("high"));
        assert_eq!(models[0].id, "gpt-5");
        // No effort: the model takes none.
        let message =
            decode(r#"{"type":"agent","model":{"id":"m","name":"m","efforts":[]},"models":[]}"#);
        assert!(matches!(message, HostMessage::Agent { effort: None, .. }));
        assert_eq!(
            AppMessage::AgentOptions.line(),
            "{\"type\":\"agentOptions\"}\n"
        );
    }

    #[test]
    fn decodes_the_small_messages() {
        assert_eq!(decode(r#"{"type":"hide"}"#), HostMessage::Hide);
        assert_eq!(
            decode(r#"{"type":"statusRemoved","daemon":"d"}"#),
            HostMessage::StatusRemoved { daemon: "d".into() }
        );
        assert_eq!(
            decode(r#"{"type":"done","session":"s","rendered":false}"#),
            HostMessage::Done {
                session: "s".into(),
                rendered: false
            }
        );
    }

    #[test]
    fn encodes_app_messages_as_the_host_reads_them() {
        assert_eq!(AppMessage::Reload.line(), "{\"type\":\"reload\"}\n");
        assert_eq!(
            AppMessage::Ask {
                session: "s1".into(),
                prompt: "hi".into()
            }
            .line(),
            "{\"type\":\"ask\",\"session\":\"s1\",\"prompt\":\"hi\"}\n"
        );
        assert_eq!(
            AppMessage::Submit {
                session: "s1".into(),
                depth: 0,
                text: "more".into()
            }
            .line(),
            "{\"type\":\"submit\",\"session\":\"s1\",\"depth\":0,\"text\":\"more\"}\n"
        );
        assert_eq!(
            AppMessage::MenuOpened { daemon: "d".into() }.line(),
            "{\"type\":\"menuOpened\",\"daemon\":\"d\"}\n"
        );
        assert_eq!(
            AppMessage::Query {
                session: "s1".into(),
                depth: 2,
                text: "hi".into()
            }
            .line(),
            "{\"type\":\"query\",\"session\":\"s1\",\"depth\":2,\"text\":\"hi\"}\n"
        );
    }
}
