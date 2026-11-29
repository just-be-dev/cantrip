//! Hiding other apps' menu bar items left of one of ours, the way Bartender and Hidden Bar do.
//!
//! macOS 27 draws every status item in MenuBarAgent and drops an item that grows too wide, so
//! the old trick (stretch a spacer item until everything left of it falls off the screen) no
//! longer hides anything. What works there is the allow-list behind assessment (exam) mode, in
//! the private MenuBarClientCore framework: while an `MBAssessmentModeAssertion` is held, macOS
//! shows only the listed apps' items (and the system items it's told to keep) and reflows the
//! bar itself. It ends when the assertion is invalidated or this process exits, so a crash or a
//! quit always gives the bar back.
//!
//! The allow-list is per app, so "left of the item" means: every app with no item right of it.
//! Where items sit comes from Accessibility (each app's `AXExtrasMenuBar`). Hidden items report
//! stale positions, so an app hidden by us is never placed by where it says it is. An app that
//! starts while items are hidden isn't on the list, so it stays hidden until the next time round.
//!
//! Showing has a problem of its own: next to a notch there's rarely room for every item, and
//! macOS tucks the ones that don't fit (the leftmost: the ones we just showed) behind its own »
//! button. So once shown, if anything is behind », the apps right of our item nearest to it are
//! hidden until there's room (`make_room`), checked again after the bar settles.
//!
//! macOS only matches the list to apps it knows by bundle id, which (Hidden Bar measured) needs
//! the app to run from an Applications folder; anywhere else it would hide Cantrip's own items,
//! the toggle included, so outside one nothing is hidden.

use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use block2::RcBlock;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, Sel};
use objc2::{MainThreadMarker, msg_send, sel};
use objc2_app_kit::{NSApplicationActivationPolicy, NSStatusItem, NSWorkspace};
use objc2_foundation::{
    NSArray, NSBundle, NSDictionary, NSError, NSNumber, NSRunLoop, NSRunLoopCommonModes, NSString,
    NSTimer,
};

// MARK: The hider

/// Hides other apps' items left of a status item while asked to (`set`), and makes room for
/// them when they're shown. Dropping it gives the bar back.
pub struct Hider {
    state: Rc<RefCell<State>>,
}

struct State {
    item: Retained<NSStatusItem>,
    on_note: Box<dyn Fn(String)>,
    wanted: bool,
    /// What's held: the hiding while `wanted`, or the room made while not.
    hold: Option<Hold>,
    hidden: bool,
    /// Apps right of the item hidden to make room while shown.
    made_room: Vec<String>,
    /// Make-room checks left before giving up.
    tries: u8,
    timer: Option<Retained<NSTimer>>,
}

/// Each step waits a moment: for a new item to take its place, and for the bar to settle after
/// a change, so the positions read are where items really are.
const SETTLE: f64 = 0.35;
const ROOM_TRIES: u8 = 3;

impl Hider {
    /// `on_note` is told, in a sentence, why items can't be hidden.
    pub fn new(item: Retained<NSStatusItem>, on_note: impl Fn(String) + 'static) -> Self {
        Hider {
            state: Rc::new(RefCell::new(State {
                item,
                on_note: Box::new(on_note),
                wanted: false,
                hold: None,
                hidden: false,
                made_room: Vec::new(),
                tries: 0,
                timer: None,
            })),
        }
    }

    pub fn set(&self, wanted: bool) {
        let mut s = self.state.borrow_mut();
        if s.wanted == wanted {
            return;
        }
        s.wanted = wanted;
        if !wanted {
            // Showing is instant; making room waits for the bar to settle.
            s.hold = None;
            s.hidden = false;
            s.made_room.clear();
            s.tries = ROOM_TRIES;
        }
        drop(s);
        schedule(&self.state);
    }
}

impl Drop for Hider {
    fn drop(&mut self) {
        let mut s = self.state.borrow_mut();
        if let Some(timer) = s.timer.take() {
            timer.invalidate();
        }
        s.hold = None;
    }
}

fn schedule(state: &Rc<RefCell<State>>) {
    let weak: Weak<RefCell<State>> = Rc::downgrade(state);
    let block = RcBlock::new(move |_: std::ptr::NonNull<NSTimer>| {
        if let Some(state) = weak.upgrade() {
            step(&state);
        }
    });
    let timer = unsafe { NSTimer::timerWithTimeInterval_repeats_block(SETTLE, false, &block) };
    unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
    if let Some(old) = state.borrow_mut().timer.replace(timer) {
        old.invalidate();
    }
}

fn step(state: &Rc<RefCell<State>>) {
    let mut s = state.borrow_mut();
    s.timer = None;
    if s.wanted {
        if s.hidden {
            return;
        }
        match hide(&s) {
            Ok(hold) => {
                // The new hold is in place before the old one (any room made) lets go: no flash.
                s.hold = Some(hold);
                s.hidden = true;
                s.made_room.clear();
            }
            Err(why) => (s.on_note)(why),
        }
        return;
    }
    if s.tries == 0 {
        return;
    }
    s.tries -= 1;
    // Quietly: the user asked to see items, not to be told hiding can't work.
    let Ok(own) = ready(false) else { return };
    let Some(edge) = center_x(&s.item) else {
        return;
    };
    let bar = read();
    let Some(hide) = make_room(&bar, edge, &own, &s.made_room) else {
        return;
    };
    match activate(&everyone_but(&bar, &own, &hide)) {
        Ok(hold) => {
            s.hold = Some(hold);
            s.made_room = hide;
            drop(s);
            // Widths are estimates: look again once the bar has moved.
            schedule(state);
        }
        Err(why) => eprintln!("Cantrip: making room in the menu bar failed: {why}"),
    }
}

fn hide(s: &State) -> Result<Hold, String> {
    let own = ready(true)?;
    let edge = center_x(&s.item).ok_or("Couldn't find the item in the menu bar")?;
    activate(&kept_when_hidden(&read(), edge, &own, &s.made_room))
}

/// Whether hiding can work; Cantrip's bundle id if so. The error is a sentence for the user.
/// `prompt` asks for Accessibility when it's missing.
fn ready(prompt: bool) -> Result<String, String> {
    if !available() {
        return Err("Hiding menu bar items needs macOS 27 or later".into());
    }
    let bundle = NSBundle::mainBundle();
    let path = bundle.bundlePath().to_string();
    let own = bundle.bundleIdentifier().map(|b| b.to_string());
    let Some(own) = own.filter(|_| in_applications(&path)) else {
        return Err("Hiding menu bar items needs Cantrip in Applications".into());
    };
    if !trusted(prompt) {
        return Err(
            "Allow Cantrip in Privacy & Security ▸ Accessibility to hide menu bar items".into(),
        );
    }
    Ok(own)
}

fn in_applications(path: &str) -> bool {
    path.starts_with("/Applications/") || path.starts_with("/System/Applications/")
}

// MARK: What to show

/// The menu bar as Accessibility sees it.
#[derive(Debug, Default)]
pub struct Bar {
    pub items: Vec<Item>,
    /// Apps that didn't answer: they may have items, so they're never hidden.
    pub unknown: Vec<String>,
    /// The right edge of macOS's » button, while some items don't fit. Those items are piled up
    /// under it.
    pub overflow: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct Item {
    pub bundle: String,
    pub x: f64,
    pub width: f64,
}

impl Item {
    fn right_of(&self, edge: f64) -> bool {
        self.x + self.width / 2.0 >= edge
    }
}

/// Who stays while hiding left of `edge`: apps with an item right of it, apps hidden to make
/// room (they were right of it; their positions are stale), the unknown, and us.
fn kept_when_hidden(bar: &Bar, edge: f64, own: &str, made_room: &[String]) -> Vec<String> {
    let mut kept: Vec<String> = bar
        .items
        .iter()
        .filter(|i| !made_room.contains(&i.bundle) && i.right_of(edge))
        .map(|i| i.bundle.clone())
        .chain(made_room.iter().cloned())
        .chain(bar.unknown.iter().cloned())
        .chain([own.to_string()])
        .collect();
    kept.sort();
    kept.dedup();
    kept
}

/// While shown, which apps right of `edge` to hide so the items behind » fit: the nearest to
/// `edge` first, on top of those `already` hidden for it. `None` when nothing more is needed
/// (or can be done). Never us, nor macOS's own apps.
fn make_room(bar: &Bar, edge: f64, own: &str, already: &[String]) -> Option<Vec<String>> {
    let overflow = bar.overflow?;
    let needed: f64 = bar
        .items
        .iter()
        .filter(|i| i.x < overflow && !already.contains(&i.bundle))
        .map(|i| i.width)
        .sum();
    if needed <= 0.0 {
        return None;
    }
    // Each app once, at its leftmost item, with all its items' width.
    let mut candidates: Vec<(String, f64, f64)> = Vec::new();
    for item in &bar.items {
        let ours = item.bundle == own || item.bundle.starts_with("com.apple.");
        if ours || already.contains(&item.bundle) || item.x < overflow {
            continue;
        }
        match candidates.iter_mut().find(|(b, ..)| *b == item.bundle) {
            Some((_, x, w)) => {
                *x = x.min(item.x);
                *w += item.width;
            }
            None => candidates.push((item.bundle.clone(), item.x, item.width)),
        }
    }
    // An app straddling the edge stays: it's partly on the shown side.
    candidates.retain(|(b, ..)| {
        bar.items
            .iter()
            .filter(|i| i.bundle == *b)
            .all(|i| i.right_of(edge))
    });
    candidates.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut hide = already.to_vec();
    let mut freed = 0.0;
    for (bundle, _, width) in candidates {
        if freed >= needed {
            break;
        }
        freed += width;
        hide.push(bundle);
    }
    (hide.len() > already.len()).then_some(hide)
}

/// Every app in the bar but `hidden`, and us.
fn everyone_but(bar: &Bar, own: &str, hidden: &[String]) -> Vec<String> {
    let mut all: Vec<String> = bar
        .items
        .iter()
        .map(|i| i.bundle.clone())
        .chain(bar.unknown.iter().cloned())
        .filter(|b| !hidden.contains(b))
        .chain([own.to_string()])
        .collect();
    all.sort();
    all.dedup();
    all
}

// MARK: MenuBarClientCore

/// A held allow-list; dropping it shows everything again.
pub struct Hold {
    assertion: Retained<AnyObject>,
}

impl Drop for Hold {
    fn drop(&mut self) {
        unsafe {
            let _: () = msg_send![&*self.assertion, invalidate];
        }
    }
}

const FRAMEWORK: &std::ffi::CStr =
    c"/System/Library/PrivateFrameworks/MenuBarClientCore.framework/MenuBarClientCore";

fn classes() -> Option<(&'static AnyClass, &'static AnyClass)> {
    // Loaded at runtime, so a macOS that changes or drops it just can't hide.
    let handle = unsafe { libc::dlopen(FRAMEWORK.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    if handle.is_null() {
        return None;
    }
    let config = AnyClass::get(c"MBAssessmentModeConfiguration")?;
    let assertion = AnyClass::get(c"MBAssessmentModeAssertion")?;
    let has = |class: &AnyClass, s: Sel| class.instance_method(s).is_some();
    (has(
        config,
        sel!(initWithAllowedSystemItems:allowedBundleIdentifiers:),
    ) && has(
        assertion,
        sel!(activateWithConfiguration:completionHandler:),
    ) && has(assertion, sel!(invalidate)))
    .then_some((config, assertion))
}

pub fn available() -> bool {
    classes().is_some()
}

/// Keep only `bundles` (and macOS's own items) in the menu bar.
fn activate(bundles: &[String]) -> Result<Hold, String> {
    let (config_class, assertion_class) =
        classes().ok_or("Hiding menu bar items needs macOS 27 or later")?;
    // Unknown system item ids are ignored, so this keeps every system item (0–63 seen on 27.0).
    let system: Vec<Retained<NSNumber>> = (0..64).map(NSNumber::new_i32).collect();
    let system = NSArray::from_retained_slice(&system);
    let bundles: Vec<Retained<NSString>> = bundles.iter().map(|b| NSString::from_str(b)).collect();
    let bundles = NSArray::from_retained_slice(&bundles);
    unsafe {
        let alloc: Allocated<AnyObject> = msg_send![config_class, alloc];
        let config: Option<Retained<AnyObject>> = msg_send![
            alloc,
            initWithAllowedSystemItems: &*system,
            allowedBundleIdentifiers: &*bundles
        ];
        let config = config.ok_or("Couldn't set up hiding")?;
        let assertion: Option<Retained<AnyObject>> = msg_send![assertion_class, new];
        let assertion = assertion.ok_or("Couldn't set up hiding")?;
        // Called off the main thread: only log.
        let done = RcBlock::new(|error: *mut NSError| {
            if let Some(error) = error.as_ref() {
                eprintln!(
                    "Cantrip: hiding menu bar items failed: {}",
                    error.localizedDescription()
                );
            }
        });
        let _: () =
            msg_send![&*assertion, activateWithConfiguration: &*config, completionHandler: &*done];
        Ok(Hold { assertion })
    }
}

// MARK: Accessibility

type AXUIElementRef = *const c_void;
type CFTypeRef = *const c_void;

#[repr(C)]
#[derive(Default)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Default)]
struct CGSize {
    width: f64,
    height: f64,
}

const AX_VALUE_CG_POINT: u32 = 1;
const AX_VALUE_CG_SIZE: u32 = 2;
const AX_ERROR_ATTRIBUTE_UNSUPPORTED: i32 = -25205;
const AX_ERROR_NO_VALUE: i32 = -25212;
/// Draws macOS's own items and the » button.
const MENU_BAR_AGENT: &str = "com.apple.MenuBarAgent";

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrustedWithOptions(options: CFTypeRef) -> bool;
    fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    fn AXUIElementSetMessagingTimeout(element: AXUIElementRef, seconds: f32) -> i32;
    fn AXUIElementCopyAttributeValue(
        element: AXUIElementRef,
        attribute: CFTypeRef,
        value: *mut CFTypeRef,
    ) -> i32;
    fn AXValueGetValue(value: CFTypeRef, kind: u32, out: *mut c_void) -> bool;
    static kAXTrustedCheckOptionPrompt: CFTypeRef;
}

/// Whether Cantrip may use Accessibility. `prompt` shows macOS's dialog when it may not.
pub fn trusted(prompt: bool) -> bool {
    unsafe {
        let key: &NSString = &*(kAXTrustedCheckOptionPrompt as *const NSString);
        let options =
            NSDictionary::from_slices(&[key], &[&*NSNumber::new_bool(prompt) as &AnyObject]);
        AXIsProcessTrustedWithOptions(Retained::as_ptr(&options) as CFTypeRef)
    }
}

/// An attribute's value, owned. `Err` is the AX error code.
fn attribute(element: CFTypeRef, name: &str) -> Result<Retained<AnyObject>, i32> {
    let name = NSString::from_str(name);
    let mut value: CFTypeRef = std::ptr::null();
    let error = unsafe {
        AXUIElementCopyAttributeValue(element, Retained::as_ptr(&name) as CFTypeRef, &mut value)
    };
    if error != 0 {
        return Err(error);
    }
    // CF types are Objective-C objects; Copy hands us one reference.
    unsafe { Retained::from_raw(value as *mut AnyObject) }.ok_or(AX_ERROR_NO_VALUE)
}

fn ax_value<T: Default>(element: CFTypeRef, name: &str, kind: u32) -> Option<T> {
    let value = attribute(element, name).ok()?;
    let mut out = T::default();
    unsafe {
        AXValueGetValue(
            Retained::as_ptr(&value) as CFTypeRef,
            kind,
            &mut out as *mut T as *mut c_void,
        )
    }
    .then_some(out)
}

fn ax_string(element: CFTypeRef, name: &str) -> Option<String> {
    let value = attribute(element, name).ok()?;
    Some(value.downcast::<NSString>().ok()?.to_string())
}

/// The middle of `item` on screen, along the menu bar.
fn center_x(item: &NSStatusItem) -> Option<f64> {
    let mtm = MainThreadMarker::new()?;
    let window = item.button(mtm)?.window()?;
    let frame = window.frame();
    Some(frame.origin.x + frame.size.width / 2.0)
}

/// Every app's menu bar items, and macOS's » button.
fn read() -> Bar {
    let mut bar = Bar::default();
    let apps = NSWorkspace::sharedWorkspace().runningApplications();
    for app in apps.iter() {
        if app.activationPolicy() == NSApplicationActivationPolicy::Prohibited {
            continue;
        }
        let Some(bundle) = app.bundleIdentifier().map(|b| b.to_string()) else {
            continue;
        };
        let element = unsafe { AXUIElementCreateApplication(app.processIdentifier()) };
        let Some(element) = (unsafe { Retained::from_raw(element as *mut AnyObject) }) else {
            continue;
        };
        let el = Retained::as_ptr(&element) as CFTypeRef;
        // A hung app mustn't hang the menu bar: the default wait is six seconds.
        unsafe { AXUIElementSetMessagingTimeout(el, 0.25) };
        let children = match attribute(el, "AXExtrasMenuBar") {
            Ok(extras) => attribute(Retained::as_ptr(&extras) as CFTypeRef, "AXChildren")
                .ok()
                .and_then(|c| c.downcast::<NSArray>().ok())
                .map(|c| c.to_vec())
                .unwrap_or_default(),
            Err(AX_ERROR_NO_VALUE | AX_ERROR_ATTRIBUTE_UNSUPPORTED) => continue,
            Err(_) => {
                bar.unknown.push(bundle);
                continue;
            }
        };
        for child in &children {
            let child = Retained::as_ptr(child) as CFTypeRef;
            let at: Option<CGPoint> = ax_value(child, "AXPosition", AX_VALUE_CG_POINT);
            let size: CGSize = ax_value(child, "AXSize", AX_VALUE_CG_SIZE).unwrap_or_default();
            let Some(at) = at else { continue };
            if bundle == MENU_BAR_AGENT {
                // Its own items are kept anyway; its one button is the ».
                if ax_string(child, "AXRole").as_deref() == Some("AXButton") {
                    bar.overflow = Some(at.x + size.width);
                }
                continue;
            }
            bar.items.push(Item {
                bundle: bundle.clone(),
                x: at.x,
                width: size.width,
            });
        }
    }
    bar
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(bundle: &str, x: f64) -> Item {
        Item {
            bundle: bundle.into(),
            x,
            width: 20.0,
        }
    }

    /// Like the bar shown on a notched MacBook: our wand and ring don't fit, behind » at 896;
    /// the chevron's middle is at 965.
    fn crowded() -> Bar {
        Bar {
            items: vec![
                item("us", 871.0),
                item("us", 874.0),
                item("slack", 916.0),
                item("us", 958.0),
                item("hex", 972.0),
                item("cleanshot", 995.0),
                item("ollama", 1015.0),
                item("com.apple.campo", 1244.0),
            ],
            unknown: vec!["hung".into()],
            overflow: Some(896.0),
        }
    }

    #[test]
    fn hiding_keeps_apps_right_of_the_edge_and_those_made_room_for() {
        let kept = kept_when_hidden(&crowded(), 965.0, "us", &["far".into()]);
        assert_eq!(
            kept,
            [
                "cleanshot",
                "com.apple.campo",
                "far",
                "hex",
                "hung",
                "ollama",
                "us"
            ]
        );
    }

    #[test]
    fn room_is_made_from_the_nearest_apps_right_of_the_edge() {
        let bar = crowded();
        // Two items behind » (40 points): hex and cleanshot go, ollama stays.
        let hide = make_room(&bar, 965.0, "us", &[]).unwrap();
        assert_eq!(hide, ["hex", "cleanshot"]);
        assert_eq!(
            everyone_but(&bar, "us", &hide),
            ["com.apple.campo", "hung", "ollama", "slack", "us"]
        );
        // Still crowded after that: one more, never macOS's own.
        let more = make_room(&bar, 965.0, "us", &hide).unwrap();
        assert_eq!(more, ["hex", "cleanshot", "ollama"]);
        let all = ["hex".into(), "cleanshot".into(), "ollama".into()];
        assert_eq!(make_room(&bar, 965.0, "us", &all), None);
    }

    #[test]
    fn no_room_is_made_when_everything_fits() {
        let bar = Bar {
            overflow: None,
            ..crowded()
        };
        assert_eq!(make_room(&bar, 965.0, "us", &[]), None);
    }

    /// Hides the real menu bar for two seconds: `cargo test --release hides_the_left -- --ignored
    /// --nocapture` with `CANTRIP_HIDE_EDGE` the screen x to hide left of. Run it from a terminal
    /// that has Accessibility.
    #[test]
    #[ignore]
    fn hides_the_left_of_the_bar_for_a_moment() {
        let edge: f64 = std::env::var("CANTRIP_HIDE_EDGE").map_or(1100.0, |e| e.parse().unwrap());
        assert!(available(), "needs macOS 27");
        assert!(trusted(false), "needs Accessibility");
        let bar = read();
        eprintln!("{bar:#?}");
        let hold = activate(&kept_when_hidden(&bar, edge, "dev.just-be.cantrip", &[])).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(2));
        let _ = std::process::Command::new("screencapture")
            .args(["-x", "-R0,0,1512,24", "/tmp/bt/rust-held.png"])
            .status();
        drop(hold);
    }
}

#[cfg(test)]
mod live {
    use super::*;

    /// Shows how room is made on the real bar for two seconds: `cargo test --release
    /// makes_room -- --ignored --nocapture` with the bar shown, `CANTRIP_HIDE_EDGE` the
    /// chevron's middle. Needs Accessibility.
    #[test]
    #[ignore]
    fn makes_room_on_the_real_bar() {
        let edge: f64 = std::env::var("CANTRIP_HIDE_EDGE").map_or(961.0, |e| e.parse().unwrap());
        let own = "dev.just-be.cantrip";
        let bar = read();
        eprintln!("overflow: {:?}", bar.overflow);
        let hide = make_room(&bar, edge, own, &[]).expect("nothing behind »");
        eprintln!("hiding to make room: {hide:?}");
        let hold = activate(&everyone_but(&bar, own, &hide)).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(1));
        let after = read();
        eprintln!("overflow after: {:?}", after.overflow);
        let _ = std::process::Command::new("screencapture")
            .args(["-x", "-R0,0,1512,24", "/tmp/bt/room.png"])
            .status();
        drop(hold);
    }
}
