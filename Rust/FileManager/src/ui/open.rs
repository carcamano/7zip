// ui/open.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! Files that macOS asks the app to open: a double-click in the Finder, *Open With*, `open -a`,
//! or a drop on the icon in the Dock.
//!
//! macOS sends an Apple event. winit has no code for it, so AppKit would answer that the app
//! cannot open the file. The handler here replaces the one of AppKit.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use eframe::egui;
use objc2::rc::Retained;
use objc2::{AnyThread, DefinedClass, define_class, msg_send, sel};
use objc2_app_kit::NSApplicationWillFinishLaunchingNotification;
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleEventManager, NSNotification, NSNotificationCenter, NSObject,
};

const CORE_EVENT_CLASS: u32 = u32::from_be_bytes(*b"aevt");
const OPEN_DOCUMENTS: u32 = u32::from_be_bytes(*b"odoc");
const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");

/// Keeps the files until the window can open them. At a start of the app they arrive before the
/// window exists.
#[derive(Clone, Default)]
pub struct OpenQueue(Arc<Mutex<Queue>>);

#[derive(Default)]
struct Queue {
    /// The files of each event.
    requests: VecDeque<Vec<PathBuf>>,
    /// The window to wake up.
    ctx: Option<egui::Context>,
}

impl OpenQueue {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn push(&self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let mut queue = self.lock();
        queue.requests.push_back(paths);
        let ctx = queue.ctx.clone();
        drop(queue);
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    }

    pub(super) fn connect(&self, ctx: &egui::Context) {
        self.lock().ctx = Some(ctx.clone());
    }

    /// The files of the oldest event.
    pub(super) fn next(&self) -> Option<Vec<PathBuf>> {
        self.lock().requests.pop_front()
    }
}

define_class!(
    // SAFETY: NSObject has no rules for subclasses, and `Receiver` does not implement `Drop`.
    #[unsafe(super(NSObject))]
    #[ivars = OpenQueue]
    struct Receiver;

    impl Receiver {
        #[unsafe(method(willFinishLaunching:))]
        fn will_finish_launching(&self, _: &NSNotification) {
            let manager = NSAppleEventManager::sharedAppleEventManager();
            // SAFETY: The method exists and has these parameters, and `openDocuments:reply:` below
            // has the signature that the manager expects. The manager does not retain the
            // receiver, but `OpenHandler` keeps it until the process ends.
            let () = unsafe {
                msg_send![
                    &manager,
                    setEventHandler: self,
                    andSelector: sel!(openDocuments:reply:),
                    forEventClass: CORE_EVENT_CLASS,
                    andEventID: OPEN_DOCUMENTS,
                ]
            };
        }

        #[unsafe(method(openDocuments:reply:))]
        fn open_documents(&self, event: &NSAppleEventDescriptor, _: &NSAppleEventDescriptor) {
            // SAFETY: The method exists, takes a four-character code and returns an object or nil.
            let files: Option<Retained<NSAppleEventDescriptor>> =
                unsafe { msg_send![event, paramDescriptorForKeyword: DIRECT_OBJECT] };
            if let Some(files) = files {
                self.ivars().push(paths(&files));
            }
        }
    }
);

/// The files in a list, or the only one if it is not a list.
fn paths(files: &NSAppleEventDescriptor) -> Vec<PathBuf> {
    let path = |file: &NSAppleEventDescriptor| file.fileURLValue()?.to_file_path();
    match files.numberOfItems() {
        0 => path(files).into_iter().collect(),
        count => (1..=count)
            .filter_map(|index| files.descriptorAtIndex(index))
            .filter_map(|file| path(&file))
            .collect(),
    }
}

/// Receives the event as long as it exists.
pub struct OpenHandler(Retained<Receiver>);

impl OpenHandler {
    /// Must be called before the application starts, or the file that started it is lost.
    pub fn install(queue: OpenQueue) -> Self {
        let receiver = Receiver::alloc().set_ivars(queue);
        // SAFETY: `init` of NSObject has this signature.
        let receiver: Retained<Receiver> = unsafe { msg_send![super(receiver), init] };
        // This is the time that Apple gives for it: AppKit has set its own handler, and the first
        // event has not arrived yet.
        // SAFETY: The selector exists and takes a notification. `drop` removes the observer.
        unsafe {
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                &receiver,
                sel!(willFinishLaunching:),
                Some(NSApplicationWillFinishLaunchingNotification),
                None,
            );
        }
        Self(receiver)
    }
}

impl Drop for OpenHandler {
    fn drop(&mut self) {
        let manager = NSAppleEventManager::sharedAppleEventManager();
        // SAFETY: The methods exist and have these parameters.
        unsafe {
            NSNotificationCenter::defaultCenter().removeObserver(&self.0);
            let () = msg_send![
                &manager,
                removeEventHandlerForEventClass: CORE_EVENT_CLASS,
                andEventID: OPEN_DOCUMENTS,
            ];
        }
    }
}

#[cfg(test)]
mod tests {
    use objc2_foundation::NSURL;

    use super::*;

    fn descriptor(path: &str) -> Retained<NSAppleEventDescriptor> {
        NSAppleEventDescriptor::descriptorWithFileURL(&NSURL::from_file_path(path).unwrap())
    }

    #[test]
    fn requests_wait_in_order() {
        let queue = OpenQueue::default();
        let sender = queue.clone();
        sender.push(vec!["a.7z".into()]);
        sender.push(Vec::new());
        sender.push(vec!["b.zip".into(), "c.zip".into()]);
        assert_eq!(queue.next(), Some(vec!["a.7z".into()]));
        assert_eq!(queue.next(), Some(vec!["b.zip".into(), "c.zip".into()]));
        assert_eq!(queue.next(), None);
    }

    #[test]
    fn a_request_wakes_the_window() {
        let queue = OpenQueue::default();
        queue.push(vec!["before.7z".into()]);
        let ctx = egui::Context::default();
        queue.connect(&ctx);
        assert_eq!(queue.next(), Some(vec!["before.7z".into()]));

        let (sender, repaints) = std::sync::mpsc::channel();
        ctx.set_request_repaint_callback(move |_| sender.send(()).unwrap());
        queue.push(vec!["after.7z".into()]);
        assert!(repaints.try_recv().is_ok());
    }

    #[test]
    fn files_of_an_event() {
        // macOS gives the accents of a file name as characters of their own.
        let names = ["/tmp/a b.7z", "/tmp/ac\u{327}a\u{303}o 100% #1.zip", "/tmp/日本.tar"];
        let list = NSAppleEventDescriptor::listDescriptor();
        for (name, index) in names.into_iter().zip(1..) {
            list.insertDescriptor_atIndex(&descriptor(name), index);
        }
        assert_eq!(paths(&list), names.map(PathBuf::from));
        assert_eq!(paths(&descriptor(names[0])), [PathBuf::from(names[0])]);
        assert!(paths(&NSAppleEventDescriptor::listDescriptor()).is_empty());
    }
}
