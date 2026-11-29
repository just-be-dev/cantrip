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
//! Where items sit comes from Accessibility (each app's `AXExtrasMenuBar`), read just before
//! hiding, while nothing is hidden (hidden items report stale positions). An app that starts
//! while items are hidden isn't on the list, so it stays hidden until the next time round.
//! macOS only matches the list to apps it knows by bundle id, which (Hidden Bar measured) needs
//! the app to run from an Applications folder; anywhere else it would hide Cantrip's own items,
//! the toggle included, so outside one nothing is hidden.

use std::ffi::c_void;

use block2::RcBlock;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, Sel};
use objc2::{msg_send, sel};
use objc2_app_kit::{NSApplicationActivationPolicy, NSStatusItem, NSWorkspace};
use objc2_foundation::{NSArray, NSBundle, NSDictionary, NSError, NSNumber, NSString};

/// Hides every other app's items left of an item until dropped.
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

/// Hide every other app's items left of `item`. The error is a sentence for the user.
pub fn hide_left_of(item: &NSStatusItem) -> Result<Hold, String> {
    if !available() {
        return Err("Hiding menu bar items needs macOS 27 or later".into());
    }
    let bundle = NSBundle::mainBundle();
    let path = bundle.bundlePath().to_string();
    let own = bundle.bundleIdentifier().map(|b| b.to_string());
    let Some(own) = own.filter(|_| in_applications(&path)) else {
        return Err("Hiding menu bar items needs Cantrip in Applications".into());
    };
    if !trusted(true) {
        return Err(
            "Allow Cantrip in Privacy & Security ▸ Accessibility to hide menu bar items".into(),
        );
    }
    let Some(edge) = center_x(item) else {
        return Err("Couldn't find the item in the menu bar".into());
    };
    let mut allowed = visible_right_of(edge);
    allowed.retain(|b| *b != own);
    allowed.push(own);
    activate(&allowed)
}

fn in_applications(path: &str) -> bool {
    path.starts_with("/Applications/") || path.starts_with("/System/Applications/")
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

/// The middle of `item` on screen, along the menu bar.
fn center_x(item: &NSStatusItem) -> Option<f64> {
    let mtm = objc2::MainThreadMarker::new()?;
    let window = item.button(mtm)?.window()?;
    let frame = window.frame();
    Some(frame.origin.x + frame.size.width / 2.0)
}

/// The bundle ids of apps with a menu bar item right of `edge` (screen x), and of apps that
/// didn't answer (they may have one, and an app on the list without items costs nothing).
fn visible_right_of(edge: f64) -> Vec<String> {
    let mut visible = Vec::new();
    let apps = NSWorkspace::sharedWorkspace().runningApplications();
    for app in apps.iter() {
        if app.activationPolicy() == NSApplicationActivationPolicy::Prohibited {
            continue;
        }
        let Some(bundle) = app.bundleIdentifier() else {
            continue;
        };
        let element = unsafe { AXUIElementCreateApplication(app.processIdentifier()) };
        if element.is_null() {
            continue;
        }
        let element = unsafe { Retained::from_raw(element as *mut AnyObject) };
        let Some(element) = element else { continue };
        let el = Retained::as_ptr(&element) as CFTypeRef;
        // A hung app mustn't hang the menu bar: the default wait is six seconds.
        unsafe { AXUIElementSetMessagingTimeout(el, 0.25) };
        let shows = match attribute(el, "AXExtrasMenuBar") {
            Ok(bar) => {
                let children = attribute(Retained::as_ptr(&bar) as CFTypeRef, "AXChildren");
                let children = children
                    .ok()
                    .and_then(|c| c.downcast::<NSArray>().ok())
                    .map(|c| c.to_vec())
                    .unwrap_or_default();
                children.iter().any(|child| {
                    let child = Retained::as_ptr(child) as CFTypeRef;
                    let at: Option<CGPoint> = ax_value(child, "AXPosition", AX_VALUE_CG_POINT);
                    let size: Option<CGSize> = ax_value(child, "AXSize", AX_VALUE_CG_SIZE);
                    at.is_some_and(|p| p.x + size.map_or(0.0, |s| s.width) / 2.0 >= edge)
                })
            }
            Err(AX_ERROR_NO_VALUE | AX_ERROR_ATTRIBUTE_UNSUPPORTED) => false,
            Err(_) => true,
        };
        if shows {
            visible.push(bundle.to_string());
        }
    }
    visible
}

#[cfg(test)]
mod tests {
    /// Hides the real menu bar for two seconds: `cargo test --release hides_the_left -- --ignored --nocapture`
    /// with `CANTRIP_HIDE_EDGE` the screen x to hide left of. Run it from a terminal that has
    /// Accessibility.
    #[test]
    #[ignore]
    fn hides_the_left_of_the_bar_for_a_moment() {
        let edge: f64 = std::env::var("CANTRIP_HIDE_EDGE").map_or(1100.0, |e| e.parse().unwrap());
        assert!(super::available(), "needs macOS 27");
        assert!(super::trusted(false), "needs Accessibility");
        let allowed = super::visible_right_of(edge);
        eprintln!("kept: {allowed:?}");
        let hold = super::activate(&allowed).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(2));
        let _ = std::process::Command::new("screencapture")
            .args(["-x", "-R0,0,1512,24", "/tmp/bt/rust-held.png"])
            .status();
        drop(hold);
    }
}
