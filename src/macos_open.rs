//! Files macOS asks Octa to open: a Finder double-click, **Open With**, a
//! file dropped on the Dock icon. They arrive as an Apple event, never on the
//! command line, both at a cold start and to a window already open.
//!
//! [`listen`] runs in `main.rs` before eframe starts AppKit. It waits for
//! `NSApplicationWillFinishLaunchingNotification` and only then claims the
//! open-documents event, because AppKit installs its own handler while it
//! launches and the event for a cold start is sent right after. The handler
//! only queues paths; the window takes them each frame through [`take`] and
//! opens them like the files another `octa <file>` hands over.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use objc2::rc::Retained;
use objc2::runtime::NSObject;
use objc2::{AnyThread, define_class, msg_send, sel};
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleEventManager, NSNotification, NSNotificationCenter, ns_string,
};

static OPENED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
/// Wakes an idle window when a file arrives; set by the first [`take`].
static WAKE: OnceLock<egui::Context> = OnceLock::new();

// Four-character codes of the Apple Event Manager (`AE/AppleEvents.h`),
// spelled out: the typed setter needs the `objc2-core-services` crate, which
// nothing else here uses.
const CORE_EVENT_CLASS: u32 = u32::from_be_bytes(*b"aevt");
const OPEN_DOCUMENTS: u32 = u32::from_be_bytes(*b"odoc");
const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and `OpenListener`
    // does not implement `Drop`.
    #[unsafe(super(NSObject))]
    #[name = "OctaOpenListener"]
    struct OpenListener;

    impl OpenListener {
        #[unsafe(method(octaWillFinishLaunching:))]
        fn will_finish_launching(&self, _note: Option<&NSNotification>) {
            let manager = NSAppleEventManager::sharedAppleEventManager();
            // SAFETY: the listener lives as long as the process (`listen`
            // leaks it) and answers the selector; both codes are `UInt32`.
            let () = unsafe {
                msg_send![
                    &manager,
                    setEventHandler: self,
                    andSelector: sel!(octaOpenDocuments:withReplyEvent:),
                    forEventClass: CORE_EVENT_CLASS,
                    andEventID: OPEN_DOCUMENTS
                ]
            };
        }

        #[unsafe(method(octaOpenDocuments:withReplyEvent:))]
        fn open_documents(
            &self,
            event: Option<&NSAppleEventDescriptor>,
            _reply: Option<&NSAppleEventDescriptor>,
        ) {
            let Some(event) = event else {
                return;
            };
            // SAFETY: `paramDescriptorForKeyword:` takes an `AEKeyword`
            // (`UInt32`) and returns a descriptor or nil.
            let list: Option<Retained<NSAppleEventDescriptor>> =
                unsafe { msg_send![event, paramDescriptorForKeyword: DIRECT_OBJECT] };
            let Some(list) = list else {
                return;
            };
            let count = list.numberOfItems();
            // Finder sends a list, even of one; a lone file is taken as well.
            let items: Vec<Retained<NSAppleEventDescriptor>> = if count > 0 {
                (1..=count).filter_map(|i| list.descriptorAtIndex(i)).collect()
            } else {
                vec![list]
            };
            let paths: Vec<PathBuf> = items
                .iter()
                .filter_map(|d| d.fileURLValue()?.to_file_path())
                .collect();
            if paths.is_empty() {
                return;
            }
            OPENED
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .extend(paths);
            if let Some(ctx) = WAKE.get() {
                ctx.request_repaint();
            }
        }
    }
);

/// Start listening. Call once, on the main thread, before eframe runs.
pub fn listen() {
    let this = OpenListener::alloc().set_ivars(());
    // SAFETY: NSObject's `init` on a freshly allocated object.
    let listener: Retained<OpenListener> = unsafe { msg_send![super(this), init] };
    // SAFETY: the listener answers the selector and is never freed (below).
    unsafe {
        NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
            &listener,
            sel!(octaWillFinishLaunching:),
            Some(ns_string!("NSApplicationWillFinishLaunchingNotification")),
            None,
        );
    }
    // Neither the notification centre nor the Apple event manager keeps its
    // observer or handler alive.
    std::mem::forget(listener);
}

/// The files macOS asked to open since the last call. Keeps `ctx` so a later
/// event wakes the window even while it is idle.
pub fn take(ctx: &egui::Context) -> Vec<PathBuf> {
    WAKE.get_or_init(|| ctx.clone());
    std::mem::take(&mut *OPENED.lock().unwrap_or_else(|e| e.into_inner()))
}
