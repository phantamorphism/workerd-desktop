//! Quit on a Mac, from the menu or the Dock. The library for windows ends the program at once then, and says so only
//! after that.

use std::ffi::CStr;
use std::ptr::NonNull;
use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Imp, Sel};
use objc2::{MainThreadMarker, ffi, msg_send, sel};
use objc2_app_kit::NSApplication;
use objc2_foundation::NSAppleEventManager;

/// What the system calls for an answer: one object in, and a number out.
type ShouldTerminate = unsafe extern "C-unwind" fn(NonNull<AnyObject>, Sel, *mut AnyObject) -> usize;
const LIKE: &CStr = c"Q@:@";
/// `NSApplicationTerminateReply`.
const CANCEL: usize = 0;
const NOW: usize = 1;
/// In the system's own request to quit: why it asks. It's only there when someone logs out, restarts or shuts down.
const WHY: u32 = u32::from_be_bytes(*b"why?");

static MAY: OnceLock<Box<dyn Fn() -> bool + Send + Sync>> = OnceLock::new();

/// From now on, `may` says whether this program can end when someone chooses Quit. When it can't yet, it's for `may` to
/// end it later. Nobody is asked when the computer shuts down or its user logs out. Call it on the main thread, once the
/// program runs.
pub fn ask_before(may: impl Fn() -> bool + Send + Sync + 'static) {
    let Some(main) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(main);
    let Some(delegate) = app.delegate() else { return };
    if MAY.set(Box::new(may)).is_err() {
        return;
    }
    let class = AsRef::<AnyObject>::as_ref(&*delegate).class();
    let answer: ShouldTerminate = should_terminate;
    // SAFETY: the method has the shape that `LIKE` says, and the class is a live one. Adding one that it has already changes nothing.
    unsafe {
        let answer = std::mem::transmute::<ShouldTerminate, Imp>(answer);
        ffi::class_addMethod(std::ptr::from_ref(class).cast_mut(), sel!(applicationShouldTerminate:), answer, LIKE.as_ptr());
    }
    // The system may note what its delegate can do when it gets it.
    app.setDelegate(None);
    app.setDelegate(Some(&delegate));
}

unsafe extern "C-unwind" fn should_terminate(_this: NonNull<AnyObject>, _name: Sel, _app: *mut AnyObject) -> usize {
    let event = NSAppleEventManager::sharedAppleEventManager().currentAppleEvent();
    let system = event.is_some_and(|event| {
        // SAFETY: it takes a code of four letters, and gives back an object or nothing.
        let why: Option<Retained<AnyObject>> = unsafe { msg_send![&event, attributeDescriptorForKeyword: WHY] };
        why.is_some()
    });
    if system || MAY.get().is_none_or(|may| may()) { NOW } else { CANCEL }
}
