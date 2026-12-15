//! Close button, app-menu and Dock quit: AppKit is told "not yet" and the app asks the user.
//!
//! A quit that comes with a reason (log out, restart, shut down) is let through, so the system is
//! never held up by a dialog.

use std::sync::atomic::{AtomicBool, Ordering};

use super::*;

static CLOSE_REQUESTED: AtomicBool = AtomicBool::new(false);

const CLASS_NAME: &std::ffi::CStr = c"BiltermQuitDelegate";

/// `NSApplicationTerminateReply`.
const TERMINATE_CANCEL: usize = 0;
const TERMINATE_NOW: usize = 1;

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_allocateClassPair(superclass: Id, name: *const std::ffi::c_char, extra: usize) -> Id;
    fn objc_registerClassPair(cls: Id);
    pub(super) fn class_addMethod(cls: Id, name: Sel, imp: *const std::ffi::c_void, types: *const std::ffi::c_char) -> bool;
}

/// True once after the user asked to close or quit.
pub(super) fn take_close_request() -> bool {
    CLOSE_REQUESTED.swap(false, Ordering::AcqRel)
}

unsafe extern "C" fn window_should_close(_this: Id, _cmd: Sel, _sender: Id) -> i8 {
    CLOSE_REQUESTED.store(true, Ordering::Release);
    0
}

/// Whether the quit Apple event carries a reason (`kAEQuitReason`, `'why?'`): the system is
/// logging out, restarting or shutting down.
fn system_is_ending_the_session() -> bool {
    const KEYWORD_WHY: u32 = u32::from_be_bytes(*b"why?");
    // SAFETY: main thread (AppKit calls the delegate there); each receiver is null-checked by
    // Objective-C messaging itself (a message to nil returns nil).
    unsafe {
        let manager = msg_send_id_0(class(c"NSAppleEventManager"), sel(c"sharedAppleEventManager"));
        let event = msg_send_id_0(manager, sel(c"currentAppleEvent"));
        if event.is_null() {
            return false;
        }
        let f: unsafe extern "C" fn(Id, Sel, u32) -> Id = std::mem::transmute(objc_msgSend as *const ());
        !f(event, sel(c"attributeDescriptorForKeyword:"), KEYWORD_WHY).is_null()
    }
}

unsafe extern "C" fn should_terminate(_this: Id, _cmd: Sel, _sender: Id) -> usize {
    if system_is_ending_the_session() {
        return TERMINATE_NOW;
    }
    CLOSE_REQUESTED.store(true, Ordering::Release);
    TERMINATE_CANCEL
}

/// Adds `windowShouldClose:` to a window delegate class that is not yet registered.
pub(super) fn add_window_should_close(cls: Id) {
    // SAFETY: `cls` is an allocated, unregistered class pair; the IMP matches "c@:@".
    unsafe {
        class_addMethod(cls, sel(c"windowShouldClose:"), window_should_close as *const std::ffi::c_void, c"c@:@".as_ptr());
    }
}

/// Makes the application's delegate (and, for a window without its own, the window's) ask first.
/// The delegate object lives as long as the process.
pub(super) fn install(ns_app: Id, window: Option<Id>) {
    let mut cls = class(CLASS_NAME);
    if cls.is_null() {
        // SAFETY: main thread; the pair is null-checked, each IMP matches its type encoding and
        // the class is registered once, after its methods are added.
        unsafe {
            cls = objc_allocateClassPair(class(c"NSObject"), CLASS_NAME.as_ptr(), 0);
            if cls.is_null() {
                return;
            }
            add_window_should_close(cls);
            class_addMethod(cls, sel(c"applicationShouldTerminate:"), should_terminate as *const std::ffi::c_void, c"Q@:@".as_ptr());
            objc_registerClassPair(cls);
        }
    }
    // SAFETY: main thread; `cls` is the registered NSObject subclass, `ns_app` and `window` are
    // live; neither retains its delegate, and this one is never released.
    unsafe {
        let delegate = msg_send_id_0(msg_send_id_0(cls, sel(c"alloc")), sel(c"init"));
        if delegate.is_null() {
            return;
        }
        msg_send_void_id(ns_app, sel(c"setDelegate:"), delegate);
        if let Some(window) = window {
            msg_send_void_id(window, sel(c"setDelegate:"), delegate);
        }
    }
}
