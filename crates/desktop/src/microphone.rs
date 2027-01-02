//! The microphone. An app's page asks for it as in any browser, and hears back once someone has said whether that app may
//! have it. The library for webviews can only answer at once and without knowing which page asks, so this listens itself.
//! Only the app's own pages are heard. The camera and the screen are refused.

use std::cell::RefCell;
use std::collections::BTreeMap;

use tauri::Webview;

/// What a page that asked waits for. It always gets an answer, and when nobody has one that's a no.
pub struct Asked(Option<Box<dyn FnOnce(bool)>>);

impl Asked {
    fn new(answer: impl FnOnce(bool) + 'static) -> Self {
        Self(Some(Box::new(answer)))
    }

    fn answer(mut self, yes: bool) {
        if let Some(answer) = self.0.take() {
            answer(yes);
        }
    }
}

impl Drop for Asked {
    fn drop(&mut self) {
        if let Some(answer) = self.0.take() {
            answer(false);
        }
    }
}

thread_local! {
    /// Those who wait, each by a number. They belong to the webviews, so they stay on the main thread.
    static WAITING: RefCell<BTreeMap<u64, Asked>> = const { RefCell::new(BTreeMap::new()) };
}

/// Keeps one until [`answer`] is called with the same number. Both are for the main thread.
pub fn hold(n: u64, asked: Asked) {
    WAITING.with(|all| all.borrow_mut().insert(n, asked));
}

pub fn answer(n: u64, yes: bool) {
    // Taken out first, since an answer can lead straight to the next question.
    let asked = WAITING.with(|all| all.borrow_mut().remove(&n));
    if let Some(asked) = asked {
        asked.answer(yes);
    }
}

/// Calls `asked` on the main thread whenever a page of `own` wants the microphone. `mixed` says whether pages of other sites
/// can be in there too.
#[cfg(target_os = "linux")]
pub fn listen(webview: &Webview, own: &tauri::Url, mixed: impl Fn() -> bool + Send + 'static, asked: impl Fn(Asked) + Send + 'static) -> tauri::Result<()> {
    use webkit2gtk::glib::object::Cast;
    use webkit2gtk::{PermissionRequestExt, SettingsExt, UserMediaPermissionRequest, UserMediaPermissionRequestExt, WebViewExt};
    let own = own.origin().ascii_serialization();
    webview.with_webview(move |webview| {
        let webview = webview.inner();
        if let Some(settings) = webview.settings() {
            settings.set_enable_media_stream(true);
            // Devices that aren't there, for the tests.
            settings.set_enable_mock_capture_devices(cfg!(debug_assertions) && std::env::var_os("CELL_MOCK_MICROPHONE").is_some());
        }
        webview.connect_permission_request(move |_, request| {
            let Some(media) = request.downcast_ref::<UserMediaPermissionRequest>() else { return false };
            if media.is_for_video_device() || !media.is_for_audio_device() {
                request.deny();
            } else if mixed() {
                // WebKitGTK doesn't say which page asks.
                eprintln!("{own}: on Linux, an app that shows pages of other sites can't have the microphone, since it could be one of those that asks");
                request.deny();
            } else {
                let request = request.clone();
                asked(Asked::new(move |yes| if yes { request.allow() } else { request.deny() }));
            }
            true
        });
    })
}

#[cfg(target_os = "macos")]
pub fn listen(webview: &Webview, own: &tauri::Url, _mixed: impl Fn() -> bool + Send + 'static, asked: impl Fn(Asked) + Send + 'static) -> tauri::Result<()> {
    let own = (own.scheme().to_owned(), own.host_str().unwrap_or_default().to_owned(), own.port().unwrap_or(0));
    webview.with_webview(move |webview| mac::listen(webview.inner(), own, Box::new(asked)))
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;
    use std::ptr;

    use block2::Block;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject, Sel};
    use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, ffi, msg_send, sel};
    use objc2_web_kit::{WKFrameInfo, WKMediaCaptureType, WKPermissionDecision, WKSecurityOrigin, WKUIDelegate, WKWebView};

    use super::Asked;

    /// A page's scheme, host and port, with 0 for the usual one.
    type Origin = (String, String, u16);

    pub struct Ivars {
        /// The delegate that the library for webviews made, for everything else.
        other: Retained<ProtocolObject<dyn WKUIDelegate>>,
        own: Origin,
        asked: Box<dyn Fn(Asked)>,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "CellMicrophoneDelegate"]
        #[ivars = Ivars]
        struct Delegate;

        unsafe impl NSObjectProtocol for Delegate {}

        unsafe impl WKUIDelegate for Delegate {
            #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
            fn asks(&self, _: &WKWebView, origin: &WKSecurityOrigin, frame: &WKFrameInfo, what: WKMediaCaptureType, decide: &Block<dyn Fn(WKPermissionDecision)>) {
                // SAFETY: WebKit gives live objects, on the main thread.
                let framed = unsafe { frame.securityOrigin() };
                let own = is(origin, &self.ivars().own) && is(&framed, &self.ivars().own);
                if what != WKMediaCaptureType::Microphone || !own {
                    return decide.call((WKPermissionDecision::Deny,));
                }
                let decide = decide.copy();
                (self.ivars().asked)(Asked::new(move |yes| decide.call((if yes { WKPermissionDecision::Grant } else { WKPermissionDecision::Deny },))));
            }
        }

        impl Delegate {
            // WebKit asks this once for each thing that a delegate may do.
            #[unsafe(method(respondsToSelector:))]
            fn responds(&self, name: Sel) -> bool {
                // SAFETY: both take a selector and give back a BOOL.
                let own: bool = unsafe { msg_send![super(self), respondsToSelector: name] };
                own || unsafe { msg_send![&*self.ivars().other, respondsToSelector: name] }
            }

            #[unsafe(method(forwardingTargetForSelector:))]
            fn forward(&self, _: Sel) -> *const AnyObject {
                ptr::from_ref(&*self.ivars().other).cast()
            }
        }
    );

    fn is(origin: &WKSecurityOrigin, (scheme, host, port): &Origin) -> bool {
        // SAFETY: these only read what's there.
        unsafe { origin.protocol().to_string() == *scheme && origin.host().to_string() == *host && origin.port() == isize::try_from(*port).unwrap_or(-1) }
    }

    /// Its address is the key under which a webview keeps its delegate.
    static KEPT: u8 = 0;

    pub fn listen(webview: *mut c_void, own: Origin, asked: Box<dyn Fn(Asked)>) {
        // SAFETY: on a Mac this is the WKWebView, and Tauri runs this on the main thread.
        let (Some(main), webview) = (MainThreadMarker::new(), unsafe { &*webview.cast::<WKWebView>() }) else { return };
        // Without one there's nobody to answer, and then WebKit asks by itself.
        let Some(other) = (unsafe { webview.UIDelegate() }) else { return };
        let delegate = main.alloc::<Delegate>().set_ivars(Ivars { other, own, asked });
        // SAFETY: NSObject's init takes nothing and gives back the object.
        let delegate: Retained<Delegate> = unsafe { msg_send![super(delegate), init] };
        if cfg!(debug_assertions) && std::env::var_os("CELL_MOCK_MICROPHONE").is_some() {
            // Devices that aren't there, for the tests. Only WebKit's own tests use them otherwise, so their name isn't in its library.
            // SAFETY: the configuration is the webview's own, and this is only called where it's there.
            unsafe {
                let preferences = webview.configuration().preferences();
                let set = sel!(_setMockCaptureDevicesEnabled:);
                if preferences.respondsToSelector(set) {
                    let _: () = msg_send![&preferences, _setMockCaptureDevicesEnabled: true];
                }
            }
        }
        // A webview doesn't keep its delegate alive by itself.
        // SAFETY: both are live objects, and the key is the address of something that never moves.
        unsafe {
            ffi::objc_setAssociatedObject(ptr::from_ref(webview).cast_mut().cast(), (&raw const KEPT).cast(), Retained::as_ptr(&delegate).cast_mut().cast(), ffi::OBJC_ASSOCIATION_RETAIN_NONATOMIC);
            webview.setUIDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        }
        debug_assert!(delegate.respondsToSelector(sel!(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:)));
    }
}
