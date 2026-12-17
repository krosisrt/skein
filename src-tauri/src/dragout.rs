//! Drag out of the Files panel to Finder or the desktop (SKEIN-42, owner 2026-12-15).
//!
//! A web view cannot hand over a file it does not have yet, so on macOS the drag is AppKit's own,
//! started from the window while the button is still down: one `NSFilePromiseProvider` per file
//! or folder, a promise Finder keeps by naming the place after the drop; Skein then downloads
//! there (`files::promise_download`, on the promise's own queue), with its progress in the
//! panel's footer as any download. Inside Skein a drop does nothing (the source allows a copy
//! outside the app only).
//!
//! Linux: not yet (GTK has no file promise; a drag of files fetched first is the way there).

use crate::files::DragItem;
use tauri::WebviewWindow;

#[cfg(target_os = "macos")]
pub fn start(window: &WebviewWindow, host: String, items: Vec<DragItem>) -> Result<(), String> {
    use tauri::Manager;
    let app = window.app_handle().clone();
    let w = window.clone();
    window
        .run_on_main_thread(move || {
            if let Err(e) = mac::begin(&w, &app, &host, &items) {
                eprintln!("skein: drag out: {e}");
            }
        })
        .map_err(|e| e.to_string())
}

#[cfg(not(target_os = "macos"))]
pub fn start(_window: &WebviewWindow, _host: String, _items: Vec<DragItem>) -> Result<(), String> {
    Err("Dragging out to the desktop works on macOS for now: use Download or Download To…".into())
}

#[cfg(target_os = "macos")]
mod mac {
    use crate::files::DragItem;
    use block2::DynBlock;
    use objc2::rc::Retained;
    use objc2::runtime::ProtocolObject;
    use objc2::{define_class, msg_send, AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSApplication, NSDragOperation, NSDraggingContext, NSDraggingItem, NSDraggingSession, NSDraggingSource, NSEvent, NSEventModifierFlags,
        NSEventType, NSFilePromiseProvider, NSFilePromiseProviderDelegate, NSView, NSWorkspace,
    };
    use objc2_foundation::{NSArray, NSError, NSObject, NSObjectProtocol, NSOperationQueue, NSPoint, NSRect, NSSize, NSString, NSURL};
    use std::path::PathBuf;
    use std::sync::{Mutex, OnceLock};
    use tauri::{AppHandle, WebviewWindow};

    /// What a promise downloads, and for which window's login.
    pub struct PromiseIvars {
        app: AppHandle,
        window: String,
        host: String,
        path: String,
        name: String,
    }

    define_class!(
        // SAFETY: NSObject has no subclassing requirements; Promise does not implement Drop. Its
        // ivars are Send + Sync: AppKit calls it on the main thread (the name) and on the queue
        // it gives (the download).
        #[unsafe(super(NSObject))]
        #[name = "SkeinFilePromise"]
        #[ivars = PromiseIvars]
        struct Promise;

        unsafe impl NSObjectProtocol for Promise {}

        unsafe impl NSFilePromiseProviderDelegate for Promise {
            #[unsafe(method_id(filePromiseProvider:fileNameForType:))]
            fn file_name(&self, _provider: &NSFilePromiseProvider, _file_type: &NSString) -> Retained<NSString> {
                NSString::from_str(&self.ivars().name)
            }

            /// Finder kept the promise: download to `url`, then say so (an error if it failed).
            #[unsafe(method(filePromiseProvider:writePromiseToURL:completionHandler:))]
            fn write(&self, _provider: &NSFilePromiseProvider, url: &NSURL, done: &DynBlock<dyn Fn(*mut NSError)>) {
                let i = self.ivars();
                let result = match url.path() {
                    Some(p) => {
                        let target = PathBuf::from(p.to_string());
                        tauri::async_runtime::block_on(crate::files::promise_download(&i.app, &i.window, &i.host, &i.path, &target))
                    }
                    None => Err("the drop gave no place".into()),
                };
                match result {
                    Ok(()) => done.call((std::ptr::null_mut(),)),
                    Err(e) => {
                        eprintln!("skein: drag out of {}: {e}", i.path);
                        let domain = NSString::from_str("Skein");
                        // SAFETY: no user info; the domain is a valid string.
                        let err = unsafe { NSError::errorWithDomain_code_userInfo(&domain, 1, None) };
                        done.call((Retained::as_ptr(&err) as *mut NSError,));
                    }
                }
            }

            /// Downloads run off the main thread, on a queue of their own.
            #[unsafe(method_id(operationQueueForFilePromiseProvider:))]
            fn queue(&self, _provider: &NSFilePromiseProvider) -> Retained<NSOperationQueue> {
                NSOperationQueue::new()
            }
        }
    );

    impl Promise {
        fn new(ivars: PromiseIvars) -> Retained<Self> {
            let this = Self::alloc().set_ivars(ivars);
            // SAFETY: NSObject's init on a fresh instance.
            unsafe { msg_send![super(this), init] }
        }
    }

    define_class!(
        // SAFETY: NSObject has no subclassing requirements; Source does not implement Drop.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "SkeinDragSource"]
        struct Source;

        unsafe impl NSObjectProtocol for Source {}

        unsafe impl NSDraggingSource for Source {
            /// A copy outside Skein; nothing inside it (the panel takes dropped files from
            /// Finder, not its own).
            #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
            fn mask(&self, _session: &NSDraggingSession, context: NSDraggingContext) -> NSDragOperation {
                if context == NSDraggingContext::OutsideApplication {
                    NSDragOperation::Copy
                } else {
                    NSDragOperation::None
                }
            }

            /// The drag is over. WebKit saw the press but never its release (AppKit's drag took
            /// it), so it still thinks the button is down and the next press starts no drag (the
            /// Mac look): the release is given to the window now, where the press was.
            #[unsafe(method(draggingSession:endedAtPoint:operation:))]
            fn ended(&self, _session: &NSDraggingSession, _at: NSPoint, _operation: NSDragOperation) {
                let Some((window, x, y)) = *PRESS.lock().unwrap_or_else(|p| p.into_inner()) else { return };
                let up = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                    NSEventType::LeftMouseUp,
                    NSPoint::new(x, y),
                    NSEventModifierFlags::empty(),
                    0.0,
                    window,
                    None,
                    0,
                    1,
                    0.0,
                );
                if let Some(up) = up {
                    NSApplication::sharedApplication(self.mtm()).postEvent_atStart(&up, false);
                }
            }
        }
    );

    /// The one source, for the app's life (as an address: a Retained is not Sync).
    static SOURCE: OnceLock<usize> = OnceLock::new();
    /// Where the last drag was pressed: its window's number and the point in it.
    static PRESS: Mutex<Option<(isize, f64, f64)>> = Mutex::new(None);

    fn source(mtm: MainThreadMarker) -> &'static Source {
        let addr = *SOURCE.get_or_init(|| {
            let this = mtm.alloc::<Source>().set_ivars(());
            // SAFETY: NSObject's init on a fresh instance.
            let s: Retained<Source> = unsafe { msg_send![super(this), init] };
            Retained::into_raw(s) as usize
        });
        // SAFETY: kept for the app's life (never released), used on the main thread only.
        unsafe { &*(addr as *const Source) }
    }

    /// Starts the drag from the window's view while the button is still down: with the mouse
    /// event going on, or, when AppKit's current event is another by the time this runs (the Mac
    /// look: the first drag started, a later one did not), a drag event made at the pointer.
    pub fn begin(window: &WebviewWindow, app: &AppHandle, host: &str, items: &[DragItem]) -> Result<(), String> {
        let mtm = MainThreadMarker::new().ok_or("not on the main thread")?;
        if NSEvent::pressedMouseButtons() & 1 == 0 {
            return Err("the button is no longer down".into());
        }
        let ptr = window.ns_view().map_err(|e| e.to_string())? as *mut NSView;
        // SAFETY: Tauri's window content view, alive while its window is; retained here.
        let view = unsafe { Retained::retain(ptr) }.ok_or("no view to drag from")?;
        let current = NSApplication::sharedApplication(mtm).currentEvent();
        let event = match current {
            Some(e) if matches!(e.r#type(), NSEventType::LeftMouseDragged | NSEventType::LeftMouseDown) => e,
            other => {
                let win = view.window().ok_or("the view has no window")?;
                let at = win.convertPointFromScreen(NSEvent::mouseLocation());
                let time = other.map(|e| e.timestamp()).unwrap_or(0.0);
                NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                    NSEventType::LeftMouseDragged,
                    at,
                    NSEventModifierFlags::empty(),
                    time,
                    win.windowNumber(),
                    None,
                    0,
                    1,
                    1.0,
                )
                .ok_or("no drag event could be made")?
            }
        };
        if let Some(win) = view.window() {
            let p = event.locationInWindow();
            *PRESS.lock().unwrap_or_else(|p| p.into_inner()) = Some((win.windowNumber(), p.x, p.y));
        }
        let at = view.convertPoint_fromView(event.locationInWindow(), None);
        let workspace = NSWorkspace::sharedWorkspace();
        let mut dragged: Vec<Retained<NSDraggingItem>> = Vec::with_capacity(items.len());
        for (n, it) in items.iter().enumerate() {
            let name = skein::sftp::base_name(&it.path).to_string();
            let promise = Promise::new(PromiseIvars {
                app: app.clone(),
                window: window.label().to_string(),
                host: host.to_string(),
                path: it.path.clone(),
                name: name.clone(),
            });
            let kind = NSString::from_str(if it.dir { "public.folder" } else { "public.data" });
            let provider = NSFilePromiseProvider::initWithFileType_delegate(NSFilePromiseProvider::alloc(), &kind, ProtocolObject::from_ref(&*promise));
            // The provider's delegate is weak: its user info (strong) keeps the promise alive
            // for as long as the provider is.
            // SAFETY: any object may be the user info.
            unsafe { provider.setUserInfo(Some(&promise)) };
            let item = NSDraggingItem::initWithPasteboardWriter(NSDraggingItem::alloc(), ProtocolObject::from_ref(&*provider));
            let ext = name.rsplit_once('.').map(|(_, e)| e).filter(|_| !it.dir).unwrap_or("");
            // iconForContentType wants a UTType (another framework crate); this one still works.
            #[allow(deprecated)]
            let icon = workspace.iconForFileType(&NSString::from_str(if it.dir { "public.folder" } else { ext }));
            let k = n.min(6) as f64 * 4.0;
            let frame = NSRect::new(NSPoint::new(at.x - 16.0 + k, at.y - 16.0 - k), NSSize::new(32.0, 32.0));
            // SAFETY: an NSImage is what the contents may be.
            unsafe { item.setDraggingFrame_contents(frame, Some(&icon)) };
            dragged.push(item);
        }
        let array = NSArray::from_retained_slice(&dragged);
        view.beginDraggingSessionWithItems_event_source(&array, &event, ProtocolObject::from_ref(source(mtm)));
        Ok(())
    }
}
