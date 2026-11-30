//! The bar driven headlessly through Rune's `Runtime`: keys and clicks in, host messages and
//! effects out (`Services::log` records what a live app would send or do).

use rune::{Env, Key, KeyEvent, Mods, Runtime};

use crate::fixtures;
use crate::protocol::*;
use crate::services::Services;
use crate::store::Cantrip;
use crate::views;

fn runtime(scene: fn(&mut Cantrip)) -> Runtime<Cantrip> {
    let mut state = Cantrip::new(Services::default());
    scene(&mut state);
    let mut rt = Runtime::new(
        state,
        views::view,
        views::WINDOW_SIZE,
        Env {
            system_dark: true,
            scale: 2.0,
        },
    );
    rt.frame(0.0);
    rt
}

fn settle(rt: &mut Runtime<Cantrip>) {
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
}

fn press(rt: &mut Runtime<Cantrip>, key: Key) {
    rt.key(key.into());
    settle(rt);
}

fn press_with(rt: &mut Runtime<Cantrip>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    settle(rt);
}

fn type_text(rt: &mut Runtime<Cantrip>, text: &str) {
    for c in text.chars() {
        rt.key(Key::Text(c.to_string()).into());
    }
    settle(rt);
}

fn click(rt: &mut Runtime<Cantrip>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

fn titles(rt: &Runtime<Cantrip>) -> Vec<String> {
    rt.state.rows().iter().map(|r| r.title.clone()).collect()
}

fn log(rt: &mut Runtime<Cantrip>) -> Vec<String> {
    std::mem::take(&mut rt.state.services.log)
}

fn render(rt: &mut Runtime<Cantrip>, depth: usize, view: WireView) {
    let message = HostMessage::Render {
        session: "s1".into(),
        depth,
        view,
    };
    // A host message lands as an update does: through a handler with a Tx.
    rt.state.services.log.clear();
    rt.update(move |s, tx| s.receive(message, tx));
    settle(rt);
}

#[test]
fn typing_filters_the_root_search_and_arrows_move_the_selection() {
    let mut rt = runtime(fixtures::root);
    assert!(
        rt.state.field.focused,
        "the field has the keyboard from the start"
    );
    type_text(&mut rt, "cal");
    assert_eq!(rt.state.query(), "cal");
    assert_eq!(&titles(&rt)[..2], ["Calendar", "Calculator"]);
    press(&mut rt, Key::Down);
    assert_eq!(rt.state.selection(), 1);
    press_with(
        &mut rt,
        Key::Text("p".into()),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    );
    assert_eq!(rt.state.selection(), 0, "⌃P moves up");
    press(&mut rt, Key::Up);
    assert_eq!(rt.state.selection(), 0, "the top stays the top");
    assert!(rt.find("row-1").is_some());
}

#[test]
fn a_bang_wakes_the_wand_to_listen_instead_of_searching() {
    let mut rt = runtime(fixtures::root);
    type_text(&mut rt, "!");
    assert!(rt.state.listening_at_root(), "the wand is awake");
    assert_eq!(rt.state.field.text, "", "and the ! is gone");
    assert_eq!(rt.state.placeholder(), "", "the oracle's greeting says it");
    let greeting = crate::views::listening::greeting(rt.state.theme, rt.state.wakes);
    assert!(!greeting.is_empty());
    assert!(
        rt.find("listening").is_some(),
        "the results make way for it"
    );
    assert!(rt.state.rows().is_empty());
    log(&mut rt);
    press(&mut rt, Key::Enter);
    assert!(log(&mut rt).is_empty(), "there's nothing to ask yet");
    assert!(rt.state.session.is_none());

    type_text(&mut rt, "what's on my calendar?");
    assert!(
        rt.state.rows().is_empty(),
        "no spell or app answers, even though `cal` would match some"
    );
    assert_eq!(rt.state.current_actions()[0].title, "Ask the Wand");
    press(&mut rt, Key::Enter);
    assert_eq!(
        log(&mut rt),
        [r#"{"type":"ask","session":"s1","prompt":"what's on my calendar?"}"#]
    );
    let session = rt
        .state
        .session
        .as_ref()
        .expect("a conversation is a session");
    assert_eq!(session.command.id, "agent");
    assert_eq!(
        rt.state.field.text, "",
        "its view starts with an empty field"
    );

    render(&mut rt, 0, fixtures::agent_chat_view());
    assert!(rt.find("detail").is_some());
    assert!(
        rt.find("wand").is_some() && rt.find("back").is_none(),
        "the wand stays in the bar: the conversation is with it"
    );
    press(&mut rt, Key::Escape);
    assert_eq!(log(&mut rt), [r#"{"type":"close","session":"s1"}"#]);
    assert!(rt.state.listening_at_root(), "back to the wand listening…");
    assert_eq!(
        rt.state.field.text, "what's on my calendar?",
        "…with the question there to ask again"
    );

    press(&mut rt, Key::Escape);
    assert_eq!(rt.state.field.text, "");
    assert!(rt.state.listening_at_root(), "Esc empties the field first");
    press(&mut rt, Key::Backspace);
    assert!(
        !rt.state.listening_at_root(),
        "⌫ on it puts the wand to sleep"
    );
    assert_eq!(rt.state.placeholder(), "Cast a spell or open an app…");
    assert!(!rt.state.rows().is_empty(), "and the search is back");
}

#[test]
fn the_familiar_acts_out_its_conversation() {
    use crate::views::oracle::Familiar;
    let mut rt = runtime(fixtures::agent_chat);
    assert_eq!(rt.state.familiar(), Some(Familiar::Working));
    let view = |activity| match fixtures::agent_chat_view() {
        WireView::Detail {
            markdown,
            metadata,
            actions,
            input,
            ..
        } => WireView::Detail {
            markdown,
            metadata,
            actions,
            input,
            activity: Some(activity),
            transcript: Vec::new(),
        },
        other => other,
    };
    // The app's poll drives the familiar; headless, it's driven here.
    for i in 0..30 {
        let t = i as f64 / 60.0;
        rt.update(move |s, tx| {
            s.animate_oracle(t, tx);
        });
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.state.oracle.present(), "the oracle came");
    assert!(
        rt.find("oracle").is_some(),
        "by its answer, at the page's corner"
    );
    let WireView::Detail { markdown, .. } = fixtures::agent_chat_view() else {
        unreachable!()
    };
    let speaking = |text: &str| match view(Activity::Speaking) {
        WireView::Detail {
            metadata,
            actions,
            input,
            activity,
            ..
        } => WireView::Detail {
            markdown: format!("{markdown}\n\n{text}"),
            metadata,
            actions,
            input,
            activity,
            transcript: Vec::new(),
        },
        other => other,
    };
    render(&mut rt, 0, speaking("Three"));
    assert_eq!(rt.state.familiar(), Some(Familiar::Speaking));
    let clock = rt.state.clock;
    let marks = |rt: &Runtime<Cantrip>| {
        let frame = rt.state.session.as_ref().unwrap().frames.last().unwrap();
        let Some(WireView::Detail { markdown, .. }) = &frame.view else {
            unreachable!()
        };
        frame
            .scribe
            .marks(&[markdown.as_str()], clock)
            .iter()
            .map(|m| m.ch)
            .collect::<String>()
    };
    assert_eq!(marks(&rt), "Three", "what it says writes itself in");
    render(&mut rt, 0, speaking("Three simulators"));
    assert_eq!(marks(&rt), "Threesimulators", "and what follows after it");
    render(&mut rt, 0, view(Activity::Idle));
    assert_eq!(
        rt.state.familiar(),
        Some(Familiar::Listening),
        "done, it listens for a reply"
    );
}

#[test]
fn the_footer_shows_the_model_and_cmd_k_sets_it() {
    use crate::store::AgentPage;
    let titles = |rt: &Runtime<Cantrip>| -> Vec<String> {
        rt.state
            .current_actions()
            .into_iter()
            .map(|a| a.title)
            .collect()
    };
    let mut rt = runtime(fixtures::agent_chat);
    assert!(rt.find("agent").is_some(), "the footer names the model");

    press(&mut rt, Key::Command('k'));
    assert_eq!(
        titles(&rt)[titles(&rt).len() - 3..],
        ["New Conversation", "Model: Sonnet 5.5", "Effort: High"],
        "the oracle's own actions follow the view's"
    );
    // Model: its choices, the one in use highlighted.
    let model = titles(&rt).len() - 2;
    for _ in 0..model {
        press(&mut rt, Key::Down);
    }
    press(&mut rt, Key::Enter);
    assert!(rt.state.actions_open && rt.state.actions_page == AgentPage::Model);
    assert_eq!(titles(&rt)[rt.state.actions_selection], "Sonnet 5.5");
    press(&mut rt, Key::Escape);
    assert!(
        rt.state.actions_open && rt.state.actions_page == AgentPage::Actions,
        "Esc goes back to the actions"
    );

    rt.update(|s, _| s.open_agent_page(AgentPage::Model));
    press(&mut rt, Key::Up);
    assert_eq!(titles(&rt)[rt.state.actions_selection], "Haiku 5.5");
    log(&mut rt);
    press(&mut rt, Key::Enter);
    assert_eq!(
        log(&mut rt),
        [r#"{"type":"setAgent","model":"claude-haiku-5-5"}"#]
    );
    assert!(!rt.state.actions_open);
    assert_eq!(rt.state.agent.as_ref().unwrap().model.name, "Haiku 5.5");
    assert_eq!(
        rt.state.agent.as_ref().unwrap().effort.as_deref(),
        Some("high"),
        "it takes the same effort, so that stays"
    );

    rt.update(|s, _| s.open_agent_page(AgentPage::Effort));
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    assert_eq!(log(&mut rt), [r#"{"type":"setAgent","effort":"xhigh"}"#]);

    // The host's word is final.
    rt.update(|s, tx| {
        s.receive(
            HostMessage::Agent {
                model: WireModel {
                    id: "claude-sonnet-4-5-20250929".into(),
                    name: "Sonnet 4.5".into(),
                    efforts: Vec::new(),
                },
                effort: None,
                models: Vec::new(),
            },
            tx,
        )
    });
    press(&mut rt, Key::Command('k'));
    assert!(
        !titles(&rt).iter().any(|t| t.starts_with("Effort")),
        "a model that takes no effort has no Effort"
    );
}

#[test]
fn new_conversation_summons_the_oracle_afresh() {
    let mut rt = runtime(fixtures::agent_chat);
    let wakes = rt.state.wakes;
    press(&mut rt, Key::Command('k'));
    let at = rt
        .state
        .current_actions()
        .iter()
        .position(|a| a.title == "New Conversation")
        .unwrap();
    for _ in 0..at {
        press(&mut rt, Key::Down);
    }
    log(&mut rt);
    press(&mut rt, Key::Enter);
    assert_eq!(
        log(&mut rt),
        [
            r#"{"type":"close","session":"s1"}"#,
            r#"{"type":"agentOptions"}"#
        ],
        "the conversation ends, and the oracle asks what it's set to"
    );
    assert!(rt.state.session.is_none() && rt.state.listening_at_root());
    assert_eq!(rt.state.wakes, wakes + 1, "with a new greeting");

    log(&mut rt);
    press(&mut rt, Key::Enter);
    assert!(
        log(&mut rt).is_empty() && !rt.state.actions_open,
        "↵ on the empty field asks nothing"
    );
}

#[test]
fn the_field_is_the_reply_box_of_a_conversation() {
    let mut rt = runtime(fixtures::agent_chat);
    assert_eq!(rt.state.placeholder(), "", "you're talking to the oracle");
    type_text(&mut rt, "thanks ");
    log(&mut rt);
    press(&mut rt, Key::Enter);
    assert_eq!(
        log(&mut rt),
        [r#"{"type":"submit","session":"s1","depth":0,"text":"thanks"}"#]
    );
    assert_eq!(rt.state.field.text, "", "a sent reply leaves the field");
    assert!(rt.state.session.is_some());

    type_text(&mut rt, "never mind");
    press(&mut rt, Key::Escape);
    assert_eq!(
        rt.state.field.text, "",
        "Esc takes back a half-written reply…"
    );
    assert!(
        rt.state.session.is_some(),
        "…and leaves the conversation open"
    );
    assert!(log(&mut rt).is_empty());

    // With nothing typed, ↵ is the first action again: Copy Answer.
    press(&mut rt, Key::Enter);
    assert!(
        log(&mut rt).iter().all(|line| !line.contains("submit")),
        "an empty field sends nothing"
    );
}

#[test]
fn enter_casts_a_spell_and_escape_walks_back_out() {
    let mut rt = runtime(fixtures::root);
    type_text(&mut rt, "hello");
    log(&mut rt);
    press(&mut rt, Key::Enter);
    assert_eq!(
        log(&mut rt),
        [r#"{"type":"run","session":"s1","command":"hello.ts:hello"}"#]
    );
    assert!(rt.state.session.is_some());
    assert_eq!(
        rt.state.field.text, "",
        "a new view starts with an empty field"
    );
    assert_eq!(rt.state.usage.get("spell:hello.ts:hello"), Some(&4));

    render(&mut rt, 0, fixtures::hello_list());
    assert_eq!(rt.state.placeholder(), "Filter greetings…");
    type_text(&mut rt, "bon");
    assert_eq!(titles(&rt), ["Bonjour"], "a filtering list filters here");
    assert!(log(&mut rt).is_empty(), "and doesn't ask the host");

    press(&mut rt, Key::Escape);
    assert_eq!(log(&mut rt), [r#"{"type":"close","session":"s1"}"#]);
    assert!(rt.state.session.is_none());
    assert_eq!(rt.state.field.text, "hello", "the root's query comes back");
    press(&mut rt, Key::Escape);
    assert_eq!(rt.state.query(), "", "escape clears the search");
    press(&mut rt, Key::Escape);
    assert_eq!(log(&mut rt), ["hide-panel"], "then hides the bar");
}

#[test]
fn the_selection_glides_from_row_to_row() {
    let mut rt = runtime(fixtures::root);
    let y = |rt: &Runtime<Cantrip>| rt.presented("selection").unwrap().0[1];
    let row_y =
        |rt: &Runtime<Cantrip>, i: usize| rt.presented(&crate::store::row_key(i)).unwrap().0[1];
    let start = y(&rt);
    assert!(
        (start - row_y(&rt, 0)).abs() < 0.5,
        "it starts under the first row"
    );
    rt.key(Key::Down.into());
    rt.key(Key::Down.into());
    for _ in 0..6 {
        rt.frame(1.0 / 60.0);
    }
    let mid = y(&rt);
    for _ in 0..90 {
        rt.frame(1.0 / 60.0);
    }
    let end = y(&rt);
    assert!(
        start < mid && mid < end,
        "it travels: {start} → {mid} → {end}"
    );
    assert!(
        (end - row_y(&rt, 2)).abs() < 0.5,
        "and lands under the third row"
    );
}

#[test]
fn opening_plays_the_intro_from_a_closed_pose() {
    let mut rt = runtime(fixtures::root);
    let opacity = |rt: &Runtime<Cantrip>| rt.presented("panel").map_or(0.0, |p| p.1);
    assert!(
        (opacity(&rt) - 1.0).abs() < 0.01,
        "a fresh launch shows at rest"
    );
    rt.update(|s, _| s.hide_panel());
    settle(&mut rt);
    assert!(opacity(&rt) < 0.01, "hidden, it holds its closed pose");
    rt.update(|s, _| s.show_panel());
    settle(&mut rt);
    assert!(opacity(&rt) < 0.01, "and waits for the keyboard");
    rt.update(|s, _| s.focus_changed(true));
    assert_eq!(rt.state.intro, 1);
    // The wand comes first; the bar swells out of it at `intro::GROW`.
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    assert!(opacity(&rt) < 0.01, "the bar waits for the wand to cast it");
    for _ in 0..6 {
        rt.frame(1.0 / 60.0);
    }
    let rising = opacity(&rt);
    for _ in 0..90 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rising > 0.05 && rising < 0.95, "it fades in: {rising}");
    assert!((opacity(&rt) - 1.0).abs() < 0.01, "and lands open");
    assert!(
        rt.find("burst-1").is_none(),
        "Sigil inscribes a sigil instead of a burst"
    );
    rt.update(|s, _| s.set_theme(crate::views::theme::Theme::Arcane));
    settle(&mut rt);
    assert!(rt.find("burst-1").is_some(), "Arcane's burst");

    // The next opening replays it.
    rt.update(|s, _| s.hide_panel());
    rt.update(|s, _| s.show_panel());
    rt.update(|s, _| s.focus_changed(true));
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    assert!(
        opacity(&rt) < 0.95,
        "a second opening plays again: {}",
        opacity(&rt)
    );
}

#[test]
fn reopening_the_bar_starts_with_an_empty_field() {
    let mut rt = runtime(fixtures::root);
    type_text(&mut rt, "uuid");
    assert_eq!(titles(&rt)[0], "Generate UUID");
    press(&mut rt, Key::Enter);
    assert!(!rt.state.visible, "casting closes the bar");
    rt.update(|s, _| s.show_panel());
    settle(&mut rt);
    assert_eq!(rt.state.query(), "", "what was typed went with it");
    assert_eq!(rt.state.field.text, "");
    assert_eq!(rt.state.selection(), 0);

    // Closed some other way (clicking away), and reopened mid-exit: still empty.
    rt.state.services.live = true;
    type_text(&mut rt, "theme");
    rt.update(|s, _| s.hide_panel());
    assert!(rt.state.closing);
    rt.update(|s, _| s.show_panel());
    settle(&mut rt);
    assert_eq!(rt.state.query(), "");
    assert_eq!(rt.state.field.text, "");
}

#[test]
fn closing_disperses_before_the_window_hides_and_reopening_mid_way_plays_the_intro() {
    let mut rt = runtime(fixtures::root);
    // As the live app does; with no panel handle the delayed hide lands at once in the log.
    rt.state.services.live = true;
    rt.update(|s, _| s.hide_panel());
    settle(&mut rt);
    assert!(rt.state.closing, "the exit plays");
    assert_eq!(rt.state.outro, 1);
    assert!(
        rt.find("binding-1").is_some(),
        "Sigil binds the bar in a sigil"
    );
    rt.update(|s, _| s.set_theme(crate::views::theme::Theme::Arcane));
    rt.frame(1.0 / 60.0);
    assert!(
        rt.find("dust-1").is_some(),
        "Arcane disperses into stardust"
    );
    rt.update(|s, _| s.set_theme(crate::views::theme::Theme::Sigil));
    assert_eq!(log(&mut rt), ["hide-panel"]);
    rt.update(|s, _| s.finish_close(1));
    assert!(!rt.state.closing);
    assert_eq!(log(&mut rt), ["hide-panel"], "then the window hides");

    rt.update(|s, _| s.show_panel());
    rt.update(|s, _| s.focus_changed(true));
    rt.update(|s, _| s.reveal());
    rt.update(|s, _| s.hide_panel());
    assert!(rt.state.closing);
    rt.update(|s, _| s.show_panel());
    assert!(
        !rt.state.closing && rt.state.visible && rt.state.revealed,
        "reopened mid-exit, it's back"
    );
    let intro = rt.state.intro;
    rt.update(|s, _| s.finish_close(2));
    assert!(rt.state.visible, "and the late hide does nothing");
    assert_eq!(rt.state.intro, intro);
}

#[test]
fn the_selection_still_glides_after_an_opening() {
    let mut rt = runtime(fixtures::root);
    rt.update(|s, _| s.hide_panel());
    rt.update(|s, _| s.show_panel());
    rt.update(|s, _| s.focus_changed(true));
    for _ in 0..90 {
        rt.frame(1.0 / 60.0);
    }
    let pill = |rt: &Runtime<Cantrip>| rt.presented("selection").unwrap();
    let start = pill(&rt).0[1];
    rt.key(Key::Down.into());
    for _ in 0..5 {
        rt.frame(1.0 / 60.0);
    }
    let (mid, opacity) = (pill(&rt).0[1], pill(&rt).1);
    assert!(
        opacity > 0.99,
        "the highlight stays lit while it moves, not replaying its entrance: {opacity}"
    );
    for _ in 0..90 {
        rt.frame(1.0 / 60.0);
    }
    let end = pill(&rt).0[1];
    assert!(
        start < mid && mid < end,
        "it glides: {start} → {mid} → {end}"
    );
}

#[test]
fn moving_past_the_bottom_scrolls_smoothly_with_the_selection() {
    let mut rt = runtime(fixtures::root);
    let y = |rt: &Runtime<Cantrip>, key: &str| rt.presented(key).map(|p| p.0[1]);
    let viewport_bottom =
        |rt: &Runtime<Cantrip>| rt.presented("results").map(|p| p.0[1] + p.0[3]).unwrap();
    let mut scrolled = false;
    for _ in 0..12 {
        let before = rt.state.scroll.get().offset;
        rt.key(Key::Down.into());
        let row = crate::store::row_key(rt.state.selection());
        let (mut last_pill, mut last_row, mut worst) =
            (y(&rt, "selection").unwrap(), y(&rt, &row), 0.0f32);
        for _ in 0..60 {
            rt.frame(1.0 / 60.0);
            let (pill, now_row) = (y(&rt, "selection").unwrap(), y(&rt, &row));
            worst = worst.max((pill - last_pill).abs());
            if let (Some(a), Some(b)) = (last_row, now_row) {
                worst = worst.max((b - a).abs());
            }
            (last_pill, last_row) = (pill, now_row);
        }
        assert!(
            worst < 14.0,
            "row {} moved {worst} pt in one frame: a pop",
            rt.state.selection()
        );
        let pill = rt.presented("selection").unwrap().0;
        assert!(
            pill[1] + pill[3] <= viewport_bottom(&rt) + 0.5,
            "the selection stays in view"
        );
        scrolled |= rt.state.scroll.get().offset > before + 1.0;
    }
    assert!(scrolled, "the list scrolled to follow the selection");
}

#[test]
fn a_list_that_filters_in_the_spell_gets_each_query() {
    let mut rt = runtime(fixtures::list);
    let WireView::List {
        items,
        placeholder,
        empty_text,
        ..
    } = fixtures::hello_list()
    else {
        unreachable!()
    };
    render(
        &mut rt,
        0,
        WireView::List {
            placeholder,
            filtering: false,
            empty_text,
            items,
        },
    );
    type_text(&mut rt, "ab");
    let sent = log(&mut rt);
    assert_eq!(
        sent.last().map(String::as_str),
        Some(r#"{"type":"query","session":"s1","depth":0,"text":"ab"}"#)
    );
    assert_eq!(titles(&rt).len(), 4, "the host decides what matches");
}

#[test]
fn push_actions_wait_for_the_next_view_and_escape_pops_it() {
    let mut rt = runtime(fixtures::list);
    press(&mut rt, Key::Command('k'));
    assert!(rt.state.actions_open);
    assert!(rt.find("actions").is_some());
    press(&mut rt, Key::Down);
    log(&mut rt);
    press(&mut rt, Key::Enter);
    assert_eq!(
        log(&mut rt),
        [r#"{"type":"action","session":"s1","depth":0,"action":"details"}"#]
    );
    assert!(!rt.state.actions_open);
    assert!(
        rt.state.session.as_ref().unwrap().loading(),
        "loading while the push is on its way"
    );

    render(
        &mut rt,
        1,
        WireView::Detail {
            markdown: "# Bonjour".into(),
            metadata: Vec::new(),
            actions: Vec::new(),
            input: None,
            activity: None,
            transcript: Vec::new(),
        },
    );
    assert_eq!(rt.state.session.as_ref().unwrap().frames.len(), 2);
    assert!(rt.find("detail").is_some());
    press(&mut rt, Key::Escape);
    assert_eq!(log(&mut rt), [r#"{"type":"pop","session":"s1","depth":1}"#]);
    assert_eq!(rt.state.session.as_ref().unwrap().frames.len(), 1);
}

#[test]
fn command_enter_runs_the_second_action_and_copy_hides_with_a_hud() {
    let mut rt = runtime(fixtures::root);
    type_text(&mut rt, "calendar");
    log(&mut rt);
    press_with(
        &mut rt,
        Key::Enter,
        Mods {
            cmd: true,
            ..Mods::default()
        },
    );
    assert_eq!(
        log(&mut rt),
        ["reveal /System/Applications/Calendar.app", "hide-panel"]
    );

    let mut rt = runtime(fixtures::list);
    press(&mut rt, Key::Enter);
    assert_eq!(log(&mut rt), ["hide-panel", "hud Copied to clipboard"]);
}

#[test]
fn clicking_a_row_performs_it_and_the_field_keeps_the_keyboard() {
    let mut rt = runtime(fixtures::root);
    type_text(&mut rt, "cal");
    log(&mut rt);
    click(&mut rt, "row-1");
    assert_eq!(
        log(&mut rt),
        ["open /System/Applications/Calculator.app", "hide-panel"]
    );
    type_text(&mut rt, "x");
    assert_eq!(rt.state.query(), "calx");
}

#[test]
fn daemon_menu_items_are_searchable() {
    let mut rt = runtime(fixtures::root);
    type_text(&mut rt, "keep awake");
    assert_eq!(titles(&rt)[0], "Keep Awake");
    log(&mut rt);
    press(&mut rt, Key::Enter);
    assert_eq!(
        log(&mut rt),
        [
            r#"{"type":"menu","daemon":"insomnia","item":"stay-awake"}"#,
            "hide-panel"
        ]
    );
}

#[test]
fn reload_reports_back_when_the_spells_arrive() {
    let mut rt = runtime(fixtures::root);
    press(&mut rt, Key::Command('r'));
    assert_eq!(log(&mut rt), [r#"{"type":"reload"}"#]);
    assert_eq!(
        rt.state.toast.as_ref().map(|t| t.title.as_str()),
        Some("Reloading grimoire…")
    );
    let message = HostMessage::Commands {
        commands: fixtures::commands(),
        entries: Vec::new(),
        errors: Vec::new(),
    };
    rt.update(move |s, tx| s.receive(message, tx));
    settle(&mut rt);
    assert_eq!(
        rt.state.toast.as_ref().map(|t| t.title.as_str()),
        Some("4 spells loaded")
    );
    assert!(rt.find("toast").is_some());
}

#[test]
fn new_spells_show_up_in_the_search_as_they_load() {
    let mut rt = runtime(|_| {});
    type_text(&mut rt, "hel");
    assert!(!titles(&rt).contains(&"Hello".to_string()));
    let message = HostMessage::Commands {
        commands: fixtures::commands(),
        entries: Vec::new(),
        errors: vec!["broken.ts: nope".into()],
    };
    rt.update(move |s, tx| s.receive(message, tx));
    settle(&mut rt);
    assert_eq!(titles(&rt)[0], "Hello");
    assert_eq!(
        rt.state.toast.as_ref().map(|t| t.title.as_str()),
        Some("1 spell(s) failed to load")
    );
}

#[test]
fn the_wand_answers_the_bar() {
    use crate::views::wand::Gesture;
    let mut rt = runtime(fixtures::root);
    press(&mut rt, Key::Up);
    press(&mut rt, Key::Down);
    assert_eq!(
        rt.state.wand.cued(),
        [Gesture::Bump { up: true }, Gesture::Flick { up: false }],
        "it shakes its head at the top of the list, then flicks down with the selection"
    );

    type_text(&mut rt, "hello");
    let spans = rt
        .state
        .wand
        .spans("hello", &crate::views::theme::Theme::Arcane.palette());
    assert_eq!(
        spans.len(),
        5,
        "every typed character is the wand's to write"
    );
    assert!(
        spans.iter().all(|s| s.color.unwrap().a > 0.9),
        "and shows the moment it's typed, before its spark lands: typing never waits"
    );

    press(&mut rt, Key::Enter);
    assert!(rt.state.session.is_some() && rt.state.wand.casting());
    assert!(
        rt.find("wand").is_some() && rt.find("back").is_none(),
        "mid-cast, the wand keeps its place over the spell"
    );
}

/// A live window draws only when something asks for a frame. While the wand writes the query,
/// every frame must ask for the next, or the bar freezes with the characters still hidden.
#[test]
fn typing_keeps_frames_coming_until_the_text_is_written() {
    let mut rt = runtime(fixtures::root);
    rt.poll = crate::spec().poll;
    settle(&mut rt);
    let p = crate::views::theme::Theme::Arcane.palette();
    let hidden = |rt: &Runtime<Cantrip>| {
        let query = rt.state.field.text.clone();
        rt.state
            .wand
            .spans(&query, &p)
            .iter()
            .any(|s| s.color.unwrap().a < 0.01)
    };
    for c in ["t", "e", "s"] {
        rt.key(Key::Text(c.into()).into());
        rt.frame(1.0 / 60.0);
        assert!(
            !hidden(&rt),
            "a key shows on the next frame, its magic after it"
        );
        // 150 ms apart, as a person types.
        for _ in 0..8 {
            rt.frame(1.0 / 60.0);
            assert!(
                rt.animating || rt.wake_deadline().is_some(),
                "a frame asks for the next while sparks fly"
            );
        }
    }
    // Only frames that were asked for: stop as soon as nothing asks.
    let mut frames = 0;
    while rt.animating || rt.wake_deadline().is_some() {
        rt.frame(1.0 / 60.0);
        frames += 1;
        if !hidden(&rt) && frames > 120 {
            break;
        }
        assert!(frames < 600, "the wand settles");
    }
    assert_eq!(rt.state.field.text, "tes");
    assert!(!hidden(&rt), "every character was written");
}

#[test]
fn opening_the_wand_comes_first_and_casts_the_bar() {
    let mut rt = runtime(fixtures::opening);
    rt.poll = crate::spec().poll;
    rt.update(|s, _| s.focus_changed(true));
    let panel = |rt: &Runtime<Cantrip>| rt.presented("shell").map(|p| (p.0, p.1));
    for _ in 0..5 {
        rt.frame(1.0 / 60.0);
    }
    assert!(
        rt.find("hero").is_some(),
        "the wand is up first, over the window"
    );
    let (rect, _) = panel(&rt).unwrap();
    assert!(rect[2] < 40.0, "the bar is still a speck: {rect:?}");
    for _ in 0..20 {
        rt.frame(1.0 / 60.0);
    }
    let (rect, opacity) = panel(&rt).unwrap();
    assert!(
        opacity > 0.9 && rect[2] > 600.0,
        "the bar has swelled out: {rect:?}"
    );
    for _ in 0..12 {
        rt.frame(1.0 / 60.0);
    }
    assert!(
        !rt.state.wand.flying(),
        "the wand is home in the search row by 0.6 s"
    );
    for _ in 0..12 {
        rt.frame(1.0 / 60.0);
    }
    assert!(
        rt.find("hero").is_none(),
        "and the sigil has faded by 0.8 s"
    );
}

/// Deleting the last of the query, its ghost fades where it stood; the placeholder waits for it
/// instead of showing through, then fades in.
#[test]
fn the_placeholder_waits_for_deleted_text_to_fade() {
    let mut rt = runtime(fixtures::root);
    rt.poll = crate::spec().poll;
    settle(&mut rt);
    type_text(&mut rt, "hi");
    for _ in 0..90 {
        rt.frame(1.0 / 60.0);
    }
    let alpha = |rt: &Runtime<Cantrip>| rt.state.wand.placeholder_alpha();
    assert_eq!(alpha(&rt), 1.0);
    for _ in 0..2 {
        rt.key(Key::Backspace.into());
    }
    // The edits land in the next frame, after its poll: the ghost hasn't started fading yet.
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.field.text, "");
    assert_eq!(alpha(&rt), 0.0, "not even for the frame the edit lands in");
    for _ in 0..12 {
        rt.frame(1.0 / 60.0);
        assert!(alpha(&rt) < 0.05, "hidden while the ghost fades");
    }
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(alpha(&rt), 1.0, "then it's back");
}

#[test]
fn one_theme_command_previews_each_theme_as_you_scroll() {
    use crate::views::theme::Theme;
    let mut rt = runtime(fixtures::root);
    type_text(&mut rt, "theme");
    assert_eq!(titles(&rt)[0], "Change Theme");
    assert!(
        !titles(&rt)
            .iter()
            .any(|t| t.ends_with(" Theme") && t != "Change Theme"),
        "one command, not one per theme"
    );
    press(&mut rt, Key::Enter);
    assert!(rt.state.picker.is_some());
    assert_eq!(titles(&rt), ["Sigil", "Arcane"]);
    assert_eq!(
        rt.state.query(),
        "",
        "the picker starts with its own empty query"
    );
    assert_eq!(rt.state.selection(), 0, "on the theme in use");
    assert_eq!(rt.state.section(), Some("Themes"));
    assert!(rt.find("picker").is_some());

    // Moving the highlight wears the theme, without saving it.
    press(&mut rt, Key::Down);
    assert_eq!(rt.state.theme, Theme::Arcane);
    press(&mut rt, Key::Up);
    assert_eq!(rt.state.theme, Theme::Sigil);
    press(&mut rt, Key::Down);
    assert!(!log(&mut rt).iter().any(|l| l.starts_with("theme ")));

    // Esc puts the old one back, and the root query.
    press(&mut rt, Key::Escape);
    assert!(rt.state.picker.is_none());
    assert_eq!(rt.state.theme, Theme::Sigil);
    assert_eq!(rt.state.query(), "theme");
    assert_eq!(rt.state.field.text, "theme");

    // ↵ keeps the highlighted one.
    press(&mut rt, Key::Enter);
    type_text(&mut rt, "arc");
    assert_eq!(titles(&rt), ["Arcane"]);
    assert_eq!(
        rt.state.theme,
        Theme::Arcane,
        "filtering previews the first match"
    );
    press(&mut rt, Key::Enter);
    assert!(rt.state.picker.is_none());
    assert_eq!(rt.state.theme, Theme::Arcane);
    assert!(log(&mut rt).contains(&"theme arcane".to_string()));
    assert_eq!(rt.state.query(), "", "back to a fresh search");

    // Reopened, it starts on the theme in use, and closing the bar cancels a preview.
    rt.update(|s, _| s.open_theme_picker());
    assert_eq!(rt.state.selection(), 1);
    press(&mut rt, Key::Up);
    assert_eq!(rt.state.theme, Theme::Sigil);
    rt.update(|s, _| s.hide_panel());
    assert!(rt.state.picker.is_none());
    assert_eq!(rt.state.theme, Theme::Arcane);
}

#[test]
fn the_grimoire_opens_as_a_book_to_leaf_through_and_cast_from() {
    let mut rt = runtime(fixtures::root);
    type_text(&mut rt, "open grimoire");
    assert_eq!(titles(&rt)[0], "Open Grimoire");
    press(&mut rt, Key::Enter);
    assert!(rt.state.book.is_some());
    assert!(rt.find("book").is_some(), "the spread is drawn");
    assert!(
        rt.find("page-curve").is_some(),
        "its pages are redrawn curved"
    );
    assert_eq!(
        rt.state.query(),
        "",
        "the book starts with its own empty query"
    );
    assert_eq!(rt.state.placeholder(), "Search the grimoire…");
    assert_eq!(rt.state.section(), None, "the index heads its own column");
    assert!(rt.find("index-column").is_some(), "beside the book");
    assert_eq!(
        titles(&rt),
        ["Generate UUID", "Git Branches", "Hello", "Party Mode"],
        "every spell, alphabetical, and nothing else"
    );
    assert_eq!(rt.state.rows()[2].accessories, ["3"], "each with its folio");
    assert!(
        rt.find("entry-spell:uuid.ts:uuid").is_some(),
        "its entry on the left"
    );
    assert!(
        rt.find("source-spell:uuid.ts:uuid").is_some(),
        "its incantation on the right"
    );

    // The arrows turn the pages; the spread beneath is the one turned from until they land.
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Down);
    assert_eq!(rt.state.selection(), 2);
    assert!(
        rt.find("entry-spell:uuid.ts:uuid").is_some(),
        "still in the air"
    );
    rt.update(|s, tx| {
        for t in [10.0, 11.0, 11.05] {
            s.animate_book(t, tx);
        }
    });
    settle(&mut rt);
    assert!(rt.find("entry-spell:hello.ts:hello").is_some());
    assert!(rt.find("source-spell:hello.ts:hello").is_some());

    // Typing searches it; folios keep their place in the book.
    type_text(&mut rt, "party");
    assert_eq!(titles(&rt), ["Party Mode"]);
    assert_eq!(rt.state.rows()[0].accessories, ["4"]);
    press(&mut rt, Key::Escape);
    assert_eq!(rt.state.query(), "", "Esc clears the search first");
    assert!(rt.state.book.is_some());

    // ↵ casts the open entry; Back from the spell comes back to the book.
    log(&mut rt);
    press(&mut rt, Key::Enter);
    assert_eq!(
        log(&mut rt),
        [
            "hide-panel",
            r#"{"type":"run","session":"s1","command":"uuid.ts:uuid"}"#
        ],
        "a spell with no view is cast at once"
    );
    rt.update(|s, _| s.show_panel());
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    assert!(rt.state.session.is_some());
    press(&mut rt, Key::Escape);
    assert!(rt.state.session.is_none());
    assert!(rt.state.book.is_some(), "back on the book's page");
    assert_eq!(titles(&rt)[0], "Generate UUID");

    // ⌘↵ shows the spell's file; Esc closes the book, back to the root search's query.
    press_with(
        &mut rt,
        Key::Enter,
        Mods {
            cmd: true,
            ..Mods::default()
        },
    );
    assert!(log(&mut rt).iter().any(|l| l.starts_with("reveal ")));
    rt.update(|s, _| s.show_panel());
    press(&mut rt, Key::Escape);
    assert!(rt.state.book.is_none());
    assert_eq!(rt.state.query(), "open grimoire");
    assert_eq!(rt.state.field.text, "open grimoire");
}

#[test]
fn disabled_spells_are_enabled_from_the_book() {
    let mut rt = runtime(|s| {
        fixtures::root(s);
        s.entries = fixtures::dormant();
    });
    assert!(
        !titles(&rt).contains(&"Insomnia".to_string()),
        "a disabled spell isn't in the root search"
    );
    rt.update(|s, _| s.open_book());
    settle(&mut rt);
    assert_eq!(
        titles(&rt),
        [
            "Claude Usage",
            "Generate UUID",
            "Git Branches",
            "Hello",
            "Insomnia",
            "Party Mode"
        ],
        "the book lists every spell, enabled or not"
    );
    type_text(&mut rt, "insomnia");
    assert_eq!(titles(&rt), ["Insomnia"]);
    assert_eq!(
        crate::views::book::row_state(&rt.state.rows()[0]),
        crate::views::book::RowState::Dormant
    );
    log(&mut rt);
    press(&mut rt, Key::Enter);
    assert_eq!(
        log(&mut rt),
        [r#"{"type":"setEnabled","entry":"insomnia","enabled":true}"#],
        "↵ enables it, and the bar stays on the book"
    );
    assert!(rt.state.book.is_some());
    assert_eq!(
        rt.state.toast.as_ref().map(|t| t.title.as_str()),
        Some("Insomnia enabled")
    );
    assert_eq!(
        crate::views::book::row_state(&rt.state.rows()[0]),
        crate::views::book::RowState::Daemon,
        "a daemon-only spell, once enabled, keeps watch"
    );
    // The last action disables it again.
    let disable = rt.state.rows()[0].actions.last().cloned().unwrap();
    assert_eq!(disable.title, "Disable Spell");
    rt.update(move |s, tx| s.perform(disable, tx));
    assert_eq!(
        log(&mut rt),
        [r#"{"type":"setEnabled","entry":"insomnia","enabled":false}"#]
    );
}

#[test]
fn cantrips_own_menu_bar_item_hides_apart_from_the_daemons() {
    let mut rt = runtime(fixtures::root);
    type_text(&mut rt, "menu bar");
    let found = titles(&rt);
    assert!(found.contains(&"Hide from Menu Bar".to_string()));
    assert!(
        !found.contains(&"Show in Menu Bar".to_string()),
        "only the one that applies is offered"
    );
    rt.update(|s, tx| s.perform_builtin(crate::store::Builtin::HideMenuBarIcon, tx));
    assert_eq!(log(&mut rt), ["menu-bar-icon false"]);
    assert!(rt.state.icon_hidden);
    assert_eq!(
        rt.state.toast.as_ref().map(|t| t.title.as_str()),
        Some("Hidden from the menu bar")
    );
    assert!(rt.state.visible, "the bar stays open on the toast");
    assert!(!rt.state.daemons.is_empty(), "daemons keep their own items");

    rt.update(|s, _| s.set_query("menu bar".into()));
    let found = titles(&rt);
    assert!(found.contains(&"Show in Menu Bar".to_string()));
    assert!(!found.contains(&"Hide from Menu Bar".to_string()));
    rt.update(|s, _| s.set_query("keep awake".into()));
    assert_eq!(
        titles(&rt)[0],
        "Keep Awake",
        "daemon menus are still in the search"
    );

    rt.update(|s, tx| s.perform_builtin(crate::store::Builtin::ShowMenuBarIcon, tx));
    assert_eq!(log(&mut rt), ["menu-bar-icon true"]);
    assert!(!rt.state.icon_hidden);
}

#[test]
fn the_way_back_names_the_hotkey_as_it_is_now() {
    let mut rt = runtime(fixtures::root);
    let default = crate::config::hotkey_label(crate::config::DEFAULT_HOTKEY);
    assert!(rt.state.icon_hidden_hint().starts_with(&default));

    // Changed in Settings: the hint follows.
    rt.update(|s, _| s.hotkey = "shift+cmd+k".into());
    let changed = crate::config::hotkey_label("shift+cmd+k");
    assert_ne!(changed, default);
    assert!(rt.state.icon_hidden_hint().starts_with(&changed));

    // A hotkey that didn't register can't bring the bar back.
    rt.update(|s, _| s.hotkey_error = Some("taken".into()));
    assert!(
        rt.state
            .icon_hidden_hint()
            .starts_with("Open Cantrip again")
    );
}

#[test]
fn the_grimoire_folder_is_still_a_command_away() {
    let mut rt = runtime(fixtures::root);
    type_text(&mut rt, "grimoire in finder");
    assert_eq!(titles(&rt)[0], "Show Grimoire in Finder");
    log(&mut rt);
    press(&mut rt, Key::Enter);
    let dir = crate::config::Config::grimoire_directory();
    assert_eq!(
        log(&mut rt),
        [
            format!("open {}", dir.to_string_lossy()),
            "hide-panel".into()
        ]
    );
}

#[test]
fn moving_through_the_book_turns_leaves_on_the_frame_clock() {
    let mut book = crate::views::book::Book::new();
    book.select(1);
    book.select(0);
    let mut rt = runtime(fixtures::root);
    rt.update(move |s, tx| {
        let mut book = book;
        assert!(
            book.leaves.frame(0.0, || false, tx),
            "the cover and two leaves in the air"
        );
        assert!(book.leaves.frame(0.3, || false, tx));
        assert!(
            book.leaves.frame(2.0, || false, tx),
            "drawn once lying exactly as they land"
        );
        assert!(
            book.leaves.frame(2.05, || false, tx),
            "then gone, which the view must draw"
        );
        assert!(
            book.leaves.frame(2.4, || false, tx),
            "while the writing seeps into the pages"
        );
        assert!(book.leaves.frame(2.7, || false, tx));
        assert!(!book.leaves.frame(2.75, || false, tx), "then still");
        book.select(1);
        assert!(
            !book.leaves.frame(2.8, || true, tx),
            "Reduce Motion turns none"
        );
        assert!(book.leaves.still);
        s.changed();
    });
}

#[test]
fn an_initial_is_inscribed_as_the_page_bringing_it_turns() {
    let mut rt = runtime(fixtures::root);
    type_text(&mut rt, "open grimoire");
    press(&mut rt, Key::Enter);
    let first = rt.state.rows()[0].id.clone();
    let second = rt.state.rows()[1].id.clone();
    let grown =
        |rt: &rune::Runtime<Cantrip>, id: &str| rt.state.book.as_ref().and_then(|b| b.grown_at(id));
    // The first page's initial starts as the cover lands and the writing seeps in.
    rt.update(|s, tx| {
        s.animate_book(10.0, tx);
        s.animate_book(10.3, tx);
    });
    settle(&mut rt);
    let began = grown(&rt, &first).expect("set to begin");
    assert!(began > 10.5 && began < 10.7, "as the cover lands: {began}");
    rt.update(|s, tx| {
        s.animate_book(10.7, tx);
        s.animate_book(10.75, tx);
    });
    settle(&mut rt);
    rt.update(|s, tx| assert!(s.animate_book(began + 0.5, tx), "still being inscribed"));
    settle(&mut rt);
    rt.update(|s, tx| {
        s.animate_book(began + 2.0, tx);
        assert!(!s.animate_book(began + 2.1, tx), "inscribed, and still");
    });
    // The next spell's starts as the leaf bringing it begins to turn, not once it's landed.
    press(&mut rt, Key::Down);
    rt.update(|s, tx| {
        s.animate_book(20.0, tx);
        s.animate_book(20.05, tx);
    });
    settle(&mut rt);
    assert_eq!(grown(&rt, &second), Some(20.0));
}

#[test]
fn a_turning_leaf_is_captured_with_its_writing_for_the_compositor() {
    let mut rt = runtime(fixtures::root);
    type_text(&mut rt, "open grimoire");
    press(&mut rt, Key::Enter);
    // The book's leaves turn on the frame clock: start one, and catch it mid-air.
    press(&mut rt, Key::Down);
    rt.update(|s, tx| {
        s.animate_book(10.0, tx);
        s.animate_book(10.05, tx);
    });
    settle(&mut rt);
    assert!(
        rt.find("turning").is_some(),
        "lying flat under the capture slot"
    );
    assert!(rt.find("page-capture").is_some());
    assert!(
        rt.find("leaf-source-spell:uuid.ts:uuid").is_some(),
        "its face: the incantation of the spread it closes"
    );
    // Past the spine, its back is up.
    rt.update(|s, tx| {
        s.animate_book(10.35, tx);
    });
    settle(&mut rt);
    assert!(rt.find("page-capture-left").is_some());
    assert!(
        rt.find("leaf-entry-spell:git.ts:branches").is_some(),
        "its back: the entry of the spread it opens"
    );
    rt.update(|s, tx| {
        s.animate_book(11.0, tx);
        s.animate_book(11.05, tx);
    });
    settle(&mut rt);
    assert!(rt.find("turning").is_none(), "gone once it lands");
}

#[test]
fn an_incantation_is_copied_out_from_its_export() {
    use crate::views::book::excerpt;
    let file = "import x from \"y\"\n\nconst helper = 1\n\n// Says hello.\n/** Twice. */\nexport const hello = Spell.make({\n\ttitle: \"Hi\"\n})\n\nexport default Spell.make({})\n";
    assert_eq!(
        excerpt("greet:hello", file)
            .lines()
            .take(4)
            .collect::<Vec<_>>(),
        [
            "// Says hello.",
            "/** Twice. */",
            "export const hello = Spell.make({",
            "  title: \"Hi\""
        ],
        "from the comments over it, tabs as spaces"
    );
    assert_eq!(
        excerpt("greet", file).lines().next(),
        Some("export default Spell.make({})")
    );
    assert_eq!(
        excerpt("greet:missing", file).lines().next(),
        Some("import x from \"y\""),
        "the whole file when the export can't be found"
    );
}

/// A key pressed as the keyboard sends it, physical code and all (what a hotkey is made of).
fn chord(rt: &mut Runtime<Cantrip>, key: rune::PhysicalKeyCode, mods: Mods) {
    rt.physical_input(rune::PhysicalInput::Modifiers(mods));
    for pressed in [true, false] {
        rt.physical_input(rune::PhysicalInput::Key {
            key,
            mods,
            pressed,
            repeat: false,
        });
    }
    settle(rt);
}

#[test]
fn settings_open_from_the_search_the_menu_key_and_close_with_escape() {
    let mut rt = runtime(fixtures::root);
    type_text(&mut rt, "settings");
    assert_eq!(titles(&rt)[0], "Settings");
    press(&mut rt, Key::Enter);
    assert!(rt.state.settings.is_some());
    assert_eq!(titles(&rt), ["Hotkey", "Theme", "Open at Login"]);
    assert_eq!(rt.state.section(), Some("Settings"));
    assert_eq!(rt.state.field.text, "", "the settings have their own query");
    assert!(
        rt.find("hotkey-keys").is_some(),
        "the hotkey shows as keycaps"
    );
    assert!(
        rt.find("settings").is_some(),
        "the footer says where we are"
    );
    type_text(&mut rt, "login");
    assert_eq!(titles(&rt), ["Open at Login"]);
    press(&mut rt, Key::Escape);
    press(&mut rt, Key::Escape);
    assert!(rt.state.settings.is_none());
    assert_eq!(
        rt.state.query(),
        "settings",
        "back to the root search as it was"
    );

    // ⌘, opens them too.
    press_with(
        &mut rt,
        Key::Command(','),
        Mods {
            cmd: true,
            ..Mods::default()
        },
    );
    assert!(rt.state.settings.is_some());
}

#[test]
fn recording_makes_the_next_chord_the_hotkey_and_saves_it() {
    use rune::PhysicalKeyCode as Code;
    let mut rt = runtime(fixtures::root);
    rt.update(|s, _| s.open_settings());
    settle(&mut rt);
    log(&mut rt);
    press(&mut rt, Key::Enter);
    assert!(rt.state.recording().is_some());
    assert_eq!(
        log(&mut rt),
        ["suspend-hotkey"],
        "the old hotkey is let go, so pressing it reaches the bar"
    );
    assert!(rt.find("hotkey-recording").is_some());
    assert!(rt.find("cancel-hint").is_some());

    // Modifiers show as they're held.
    let held = Mods {
        cmd: true,
        shift: true,
        ..Mods::default()
    };
    rt.physical_input(rune::PhysicalInput::Modifiers(held));
    settle(&mut rt);
    assert_eq!(rt.state.recording().unwrap().held, held);

    // The chord becomes the hotkey: registered, saved, and not typed into the field.
    chord(&mut rt, Code::KeyK, held);
    assert!(rt.state.recording().is_none());
    assert_eq!(rt.state.hotkey, "shift+cmd+k");
    assert_eq!(rt.state.field.text, "");
    assert_eq!(
        log(&mut rt),
        ["register-hotkey shift+cmd+k", "save-hotkey shift+cmd+k"]
    );
    assert_eq!(rt.state.toast.as_ref().unwrap().title, "Hotkey is ⇧⌘K");
    assert!(rt.state.settings.is_some(), "still in the settings");

    // ⌘↵ puts the default back, and takes it out of config.json.
    press_with(
        &mut rt,
        Key::Enter,
        Mods {
            cmd: true,
            ..Mods::default()
        },
    );
    assert_eq!(rt.state.hotkey, "option+space");
    assert_eq!(
        log(&mut rt),
        ["register-hotkey option+space", "save-hotkey default"]
    );
}

#[test]
fn a_chord_without_a_modifier_is_refused_and_escape_keeps_the_old_hotkey() {
    use rune::PhysicalKeyCode as Code;
    let mut rt = runtime(fixtures::root);
    rt.update(|s, _| s.open_settings());
    press(&mut rt, Key::Enter);
    log(&mut rt);
    chord(&mut rt, Code::KeyK, Mods::default());
    let recording = rt.state.recording().expect("still listening");
    assert_eq!(recording.error.as_deref(), Some("Add ⌘, ⌃ or ⌥"));
    assert_eq!(rt.state.field.text, "", "k went to the recorder");
    assert!(log(&mut rt).is_empty(), "nothing registered");

    chord(&mut rt, Code::Escape, Mods::default());
    assert!(rt.state.recording().is_none());
    assert!(rt.state.settings.is_some(), "Esc only stops listening");
    assert_eq!(rt.state.hotkey, "option+space");
    assert_eq!(log(&mut rt), ["register-hotkey option+space"]);

    // Closing the bar mid-recording gives the old hotkey back too.
    press(&mut rt, Key::Enter);
    log(&mut rt);
    rt.update(|s, _| s.hide_panel());
    assert!(rt.state.recording().is_none());
    assert!(log(&mut rt).contains(&"register-hotkey option+space".to_string()));
}

#[test]
fn the_theme_and_login_settings() {
    use crate::views::theme::Theme;
    let mut rt = runtime(fixtures::root);
    rt.update(|s, _| s.open_settings());
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    assert!(rt.state.picker.is_some(), "Theme opens the picker");
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.theme, Theme::Arcane);
    assert!(
        rt.state.settings.is_some(),
        "and comes back to the settings"
    );
    assert_eq!(rt.state.selection(), 1, "on the Theme row");
    // Esc from the picker comes back too, wearing the old theme.
    press(&mut rt, Key::Enter);
    press(&mut rt, Key::Up);
    press(&mut rt, Key::Escape);
    assert!(rt.state.settings.is_some());
    assert_eq!(rt.state.theme, Theme::Arcane);

    press(&mut rt, Key::Down);
    log(&mut rt);
    press(&mut rt, Key::Enter);
    assert!(rt.state.login);
    assert_eq!(log(&mut rt), ["toggle-login"]);
    assert_eq!(rt.state.current_actions()[0].title, "Turn Off");
}

/// Close the bar and open it again, empty.
fn press_clear(rt: &mut Runtime<Cantrip>) {
    rt.update(|s, _| s.hide_panel());
    reopen(rt);
}

/// The root search with Notes and Notion installed, Notes a good deal more used.
fn notes_and_notion(s: &mut Cantrip) {
    fixtures::root(s);
    for name in ["Notes", "Notion"] {
        s.apps.push(crate::catalog::AppEntry {
            name: name.into(),
            path: format!("/Applications/{name}.app"),
        });
    }
    s.usage.insert("app:/Applications/Notes.app".into(), 20);
    s.changed();
}

/// Type `query`, pick `title` from the results (it closes the bar), and open the bar again.
fn pick(rt: &mut Runtime<Cantrip>, query: &str, title: &str) {
    type_text(rt, query);
    let at = titles(rt).iter().position(|t| t == title).expect(title);
    for _ in 0..at {
        press(rt, Key::Down);
    }
    press(rt, Key::Enter);
    assert!(!rt.state.visible);
    reopen(rt);
}

fn reopen(rt: &mut Runtime<Cantrip>) {
    rt.update(|s, _| s.show_panel());
    settle(rt);
}

#[test]
fn picks_teach_the_search_what_a_query_means() {
    let mut rt = runtime(notes_and_notion);
    type_text(&mut rt, "no");
    assert_eq!(
        &titles(&rt)[..2],
        ["Notes", "Notion"],
        "nothing learned yet"
    );
    press_clear(&mut rt);
    for _ in 0..3 {
        pick(&mut rt, "no", "Notion");
    }
    assert!(log(&mut rt).contains(&"open /Applications/Notion.app".to_string()));
    type_text(&mut rt, "No");
    assert_eq!(titles(&rt)[0], "Notion", "case-insensitive");
    press_clear(&mut rt);
    type_text(&mut rt, "not");
    assert_eq!(titles(&rt)[0], "Notion", "and as you type on");
    press_clear(&mut rt);
    type_text(&mut rt, "notes");
    assert_eq!(titles(&rt)[0], "Notes", "until it no longer matches");
    press_clear(&mut rt);
    type_text(&mut rt, "cal");
    assert_eq!(
        &titles(&rt)[..2],
        ["Calendar", "Calculator"],
        "other queries as they were"
    );
}

#[test]
fn learned_results_that_are_gone_are_ignored() {
    let mut rt = runtime(notes_and_notion);
    for _ in 0..3 {
        pick(&mut rt, "no", "Notion");
    }
    rt.state.apps.retain(|a| a.name != "Notion");
    rt.state.changed();
    type_text(&mut rt, "no");
    assert_eq!(titles(&rt)[0], "Notes");
}

#[test]
fn config_boosts_put_their_results_first() {
    let mut rt = runtime(notes_and_notion);
    rt.state.boosts =
        serde_json::from_str(r#"{ "no": ["Missing App", "notion"], "ca": "Calculator" }"#).unwrap();
    rt.state.changed();
    type_text(&mut rt, "NO");
    assert_eq!(
        &titles(&rt)[..2],
        ["Notion", "Notes"],
        "the missing name is skipped"
    );
    press_clear(&mut rt);
    type_text(&mut rt, "cal");
    assert_eq!(&titles(&rt)[..2], ["Calculator", "Calendar"]);
    press_clear(&mut rt);
    type_text(&mut rt, "saf");
    assert_eq!(titles(&rt)[0], "Safari", "no rule, as before");
}

/// What streaming costs a frame, run by hand: `cargo test --release streaming_is_cheap --
/// --ignored --nocapture`. Writing an answer in once took 46 ms a frame (a layout read per
/// letter), and opening a long conversation the better part of a second (a highlight per
/// letter waiting to be written); keep a frame well under a millisecond or two.
#[test]
#[ignore]
fn streaming_is_cheap() {
    use std::time::Instant;
    // The oracle's own drawing.
    let mut oracle = crate::views::oracle::Oracle::new();
    let start = Instant::now();
    let n = 60;
    for i in 0..n {
        oracle.bench_render(i as f64 / 60.0);
    }
    eprintln!("oracle render: {:?}/frame", start.elapsed() / n);
    // Whole frames of the writing scene.
    let mut rt = runtime(fixtures::agent_writing);
    let start = Instant::now();
    for i in 0..n {
        let t = 0.4 + i as f64 / 60.0;
        rt.update(move |s, tx| {
            s.animate_oracle(t, tx);
        });
        rt.frame(1.0 / 60.0);
    }
    eprintln!("writing frame: {:?}/frame", start.elapsed() / n);
    // The same page, everything written: what a frame costs at rest.
    let start = Instant::now();
    for i in 0..n {
        let t = 20.0 + i as f64 / 60.0;
        rt.update(move |s, tx| {
            s.animate_oracle(t, tx);
        });
        rt.frame(1.0 / 60.0);
    }
    eprintln!("settled frame: {:?}/frame", start.elapsed() / n);
    // Rebuilding the view alone.
    let start = Instant::now();
    for _ in 0..n {
        rt.update(|s, _| s.changed());
        rt.frame(1.0 / 60.0);
    }
    eprintln!("rebuilt frame: {:?}/frame", start.elapsed() / n);

    // A real stream: a long conversation, the answer growing every few frames as the host
    // sends it.
    let mut rt = runtime(fixtures::agent_chat);
    let WireView::Detail {
        markdown,
        metadata,
        actions,
        input,
        mut transcript,
        ..
    } = fixtures::agent_chat_view()
    else {
        unreachable!()
    };
    let earlier = transcript[2].markdown.clone();
    for _ in 0..6 {
        transcript.insert(2, transcript[2].clone());
        transcript[2].markdown = format!(
            "{earlier}\n\n{}",
            "Lorem ipsum dolor sit amet, consectetur adipiscing elit. ".repeat(8)
        );
    }
    let answer = "Three simulators are **unavailable** and safe to delete: two iPhone 14 runtimes and an old iPad, about 9 GB together. ".repeat(6);
    let mut worst = std::time::Duration::ZERO;
    let frames = 240;
    let start = Instant::now();
    for i in 0..frames {
        let t = i as f64 / 60.0;
        if i % 3 == 0 {
            let upto = (i / 3 * 9).min(answer.len());
            let mut said = transcript.clone();
            said.push(Utterance {
                voice: Voice::Oracle,
                markdown: answer[..answer.floor_char_boundary(upto)].to_string(),
            });
            let message = HostMessage::Render {
                session: "s1".into(),
                depth: 0,
                view: WireView::Detail {
                    markdown: markdown.clone(),
                    metadata: metadata.clone(),
                    actions: actions.clone(),
                    input: input.clone(),
                    activity: Some(Activity::Speaking),
                    transcript: said,
                },
            };
            let one = Instant::now();
            rt.update(move |s, tx| s.receive(message, tx));
            worst = worst.max(one.elapsed());
        }
        let one = Instant::now();
        rt.update(move |s, tx| {
            s.animate_oracle(t, tx);
        });
        rt.frame(1.0 / 60.0);
        worst = worst.max(one.elapsed());
    }
    let mean = start.elapsed() / frames as u32;
    eprintln!("streaming frame: {mean:?}/frame, worst {worst:?}");
    assert!(
        mean.as_millis() < 4 && worst.as_millis() < 16,
        "streaming must stay well inside a frame"
    );
}

/// Typing to the oracle (`cargo test --release typing_is_cheap -- --ignored --nocapture`):
/// every frame of it, with the wand casting each letter and the oracle hearing it, while it
/// listens and in a conversation. A key must show on the next frame.
#[test]
#[ignore]
fn typing_is_cheap() {
    use std::time::{Duration, Instant};
    let words = "what is filling up my disk and which simulators can I delete";
    for (name, scene) in [
        ("listening", fixtures::listening as fn(&mut Cantrip)),
        ("conversation", fixtures::agent_chat),
    ] {
        let mut rt = runtime(scene);
        let (mut worst, mut keys, mut total) = (Duration::ZERO, Duration::ZERO, Duration::ZERO);
        let frames = words.len() * 4;
        for i in 0..frames {
            let t = 5.0 + i as f64 / 60.0;
            let one = Instant::now();
            if i % 4 == 0 {
                let typed = &words[..i / 4 + 1];
                rt.update(move |s, _| s.type_query(typed));
            }
            rt.update(move |s, tx| {
                s.animate_wand(t, tx);
                s.animate_oracle(t, tx);
            });
            rt.frame(1.0 / 60.0);
            let took = one.elapsed();
            worst = worst.max(took);
            total += took;
            if i % 4 == 0 {
                keys += took;
            }
        }
        eprintln!(
            "{name}: {:?}/frame, {:?}/keystroke frame, worst {worst:?}",
            total / frames as u32,
            keys / (frames / 4) as u32
        );
    }
}
