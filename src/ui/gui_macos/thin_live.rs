//! Live resize for the GUI thin client's macOS window ([`super::thin_cocoa`]).
//!
//! While the user drags a window edge AppKit runs its own event-tracking loop inside
//! `sendEvent:`, so the thin window's loop is parked until the mouse comes up. This module gives
//! that drag a way back in, still event-driven:
//!
//! - a window delegate (a small runtime-registered `NSObject` subclass) whose
//!   `windowDidResize:` / `windowDidEndLiveResize:` call the window's hook, so it re-measures,
//!   repaints and (throttled) tells the host the new grid at every size step;
//! - `biltermWake:`, which the wake thread performs on the main thread in
//!   `NSEventTrackingRunLoopMode`, so a frame the host sends mid-drag is painted mid-drag. At
//!   most one such perform is queued at a time ([`schedule_wake`]), so wakes outside a drag
//!   never pile up.

use std::cell::RefCell;
use std::ffi::c_char;
use std::sync::atomic::{AtomicBool, Ordering};

use super::*;
use super::quit_hooks;

/// What the delegate saw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LiveEvent {
    /// The window's size changed (during a drag, at every step).
    Resized,
    /// The resize drag ended.
    EndedLiveResize,
    /// The session has something (performed in the tracking run-loop mode only).
    Wake,
}

type Hook = Box<dyn FnMut(LiveEvent)>;

thread_local! {
    /// The window's hook (main thread only; AppKit calls the delegate there).
    static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
}

/// Set while a `biltermWake:` perform is queued and not yet run.
static WAKE_QUEUED: AtomicBool = AtomicBool::new(false);

const CLASS_NAME: &std::ffi::CStr = c"BiltermThinWindowDelegate";

type Imp = unsafe extern "C" fn(Id, Sel, Id);

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_allocateClassPair(superclass: Id, name: *const c_char, extra: usize) -> Id;
    fn objc_registerClassPair(cls: Id);
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    static NSEventTrackingRunLoopMode: Id;
}

fn call_hook(ev: LiveEvent) {
    HOOK.with(|h| {
        // A re-entrant call (the hook's own AppKit calls resized the window) is dropped: the
        // outer call re-measures anyway.
        if let Ok(mut h) = h.try_borrow_mut()
            && let Some(f) = h.as_mut()
        {
            f(ev);
        }
    });
}

unsafe extern "C" fn did_resize(_this: Id, _cmd: Sel, _note: Id) {
    call_hook(LiveEvent::Resized);
}

unsafe extern "C" fn did_end_live_resize(_this: Id, _cmd: Sel, _note: Id) {
    call_hook(LiveEvent::EndedLiveResize);
}

unsafe extern "C" fn wake(_this: Id, _cmd: Sel, _arg: Id) {
    WAKE_QUEUED.store(false, Ordering::Release);
    call_hook(LiveEvent::Wake);
}

/// The delegate class, registered once per process.
fn delegate_class() -> Id {
    let existing = class(CLASS_NAME);
    if !existing.is_null() {
        return existing;
    }
    // SAFETY: runs on the main thread (via install); the pair is null-checked before use, each IMP matches the "v@:@" encoding (void, self, _cmd, id) it is registered with, and the class is registered exactly once after its methods are added.
    unsafe {
        let cls = objc_allocateClassPair(class(c"NSObject"), CLASS_NAME.as_ptr(), 0);
        if cls.is_null() {
            return null_mut();
        }
        let methods: [(&std::ffi::CStr, Imp); 3] =
            [(c"windowDidResize:", did_resize), (c"windowDidEndLiveResize:", did_end_live_resize), (c"biltermWake:", wake)];
        for (name, imp) in methods {
            quit_hooks::class_addMethod(cls, sel(name), imp as *const std::ffi::c_void, c"v@:@".as_ptr());
        }
        quit_hooks::add_window_should_close(cls);
        objc_registerClassPair(cls);
        cls
    }
}

/// Makes a delegate object, sets it on `window` and routes its callbacks to `hook`. Returns the
/// delegate (owned; give it back to [`uninstall`]), or null when the class could not be made
/// (the window then only catches up when the drag ends, as before).
pub(super) fn install(window: Id, hook: Hook) -> Id {
    let cls = delegate_class();
    if cls.is_null() {
        return null_mut();
    }
    // SAFETY: `cls` is the non-null registered NSObject subclass; alloc/init returns a +1 object (or nil, checked below) owned by the caller until uninstall.
    let delegate = unsafe { msg_send_id_0(msg_send_id_0(cls, sel(c"alloc")), sel(c"init")) };
    if delegate.is_null() {
        return null_mut();
    }
    HOOK.with(|h| *h.borrow_mut() = Some(hook));
    // SAFETY: main thread; `window` is a live NSWindow and `delegate` a live object; NSWindow keeps the delegate unretained, and uninstall clears it before releasing the delegate.
    unsafe { msg_send_void_id(window, sel(c"setDelegate:"), delegate) };
    delegate
}

/// Detaches the delegate from `window` and drops the hook.
pub(super) fn uninstall(window: Id, delegate: Id) {
    if delegate.is_null() {
        return;
    }
    // SAFETY: main thread; `window` is still a live NSWindow and setting a nil delegate stops AppKit calling the object released below.
    unsafe { msg_send_void_id(window, sel(c"setDelegate:"), null_mut()) };
    HOOK.with(|h| h.borrow_mut().take());
    // A perform still queued, and the wake thread (`spawn_waker`), each hold their own retain.
    // SAFETY: balances the +1 from alloc/init in install; the window no longer references it and other users hold their own retains.
    unsafe { msg_send_void_0(delegate, sel(c"release")) };
}

unsafe fn msg_send_perform(obj: Id, s: Sel, action: Sel, arg: Id, wait: bool, modes: Id) {
    // SAFETY: objc_msgSend is retyped to the `(id, SEL, SEL, id, BOOL, NSArray*) -> void` ABI of performSelectorOnMainThread:withObject:waitUntilDone:modes:.
    let f: unsafe extern "C" fn(Id, Sel, Sel, Id, bool, Id) = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    // SAFETY: the caller guarantees `obj` is a live NSObject and `s` is that selector, so the typed call matches.
    unsafe { f(obj, s, action, arg, wait, modes) }
}

/// From the wake thread: queues one `biltermWake:` on the main thread in the event-tracking
/// run-loop mode (the mode a resize drag runs in), unless one is already queued. Call inside an
/// autorelease pool.
pub(super) fn schedule_wake(delegate: Id) {
    if delegate.is_null() || WAKE_QUEUED.swap(true, Ordering::AcqRel) {
        return;
    }
    // `delegate` stays alive here even after `uninstall`: the wake thread holds its own retain
    // (`thin_cocoa::spawn_waker`), and the queued perform retains it again until it has run.
    // SAFETY: live receivers; `arrayWithObject:`/`performSelectorOnMainThread:...` match their typed sends.
    unsafe {
        let modes = msg_send_id_id(class(c"NSArray"), sel(c"arrayWithObject:"), NSEventTrackingRunLoopMode);
        msg_send_perform(delegate, sel(c"performSelectorOnMainThread:withObject:waitUntilDone:modes:"), sel(c"biltermWake:"), null_mut(), false, modes);
    }
}

unsafe fn msg_send_id_id(obj: Id, s: Sel, a: Id) -> Id {
    // SAFETY: objc_msgSend is retyped to the `(id, SEL, id) -> id` ABI of the one-object-argument selectors this is used with (`arrayWithObject:`).
    let f: unsafe extern "C" fn(Id, Sel, Id) -> Id = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    // SAFETY: the caller guarantees `obj` responds to `s` with that signature.
    unsafe { f(obj, s, a) }
}
