//! The Dock icon's menu (macOS, SKEIN-19; STYLE.md "Windows"): "New Window", above the windows
//! macOS lists there itself. Tauri 2 has no API for it and does not expose the NSMenu behind its
//! own menus, so the menu is built here with objc2: a small Objective-C target whose action opens
//! a window, and `applicationDockMenu:` added to the app delegate's class (tao's) to return it.
//! The same file serves Kairo (docs/windows/PLAN.md, step 5).
//!
//! The delegate also gets `applicationShouldTerminate:` (step 10), which tao does not implement:
//! the app menu's Quit, the Dock tile's own Quit and logging out all call `terminate:`, and each
//! now asks `windows::request_quit` first, so Quit asks once for every window's terminals.

#[cfg(target_os = "macos")]
pub fn install(app: &tauri::AppHandle) {
    mac::install(app);
}

#[cfg(not(target_os = "macos"))]
pub fn install(_app: &tauri::AppHandle) {}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Imp, NSObject, Sel};
    use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{NSApplication, NSMenu, NSMenuItem};
    use objc2_foundation::NSString;
    use std::sync::OnceLock;
    use tauri::AppHandle;

    static APP: OnceLock<AppHandle> = OnceLock::new();
    /// The menu, kept for the app's life (as an address: a Retained is not Sync).
    static MENU: OnceLock<usize> = OnceLock::new();

    define_class!(
        // SAFETY: NSObject has no subclassing requirements, and DockTarget does not implement Drop.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "SkeinDockTarget"]
        struct DockTarget;

        impl DockTarget {
            #[unsafe(method(newWindow:))]
            fn new_window(&self, _sender: Option<&AnyObject>) {
                if let Some(app) = APP.get() {
                    let _ = crate::windows::window_new(app.clone(), None);
                }
            }
        }
    );

    /// `-[delegate applicationShouldTerminate:]`: NSTerminateNow (1), or NSTerminateCancel (0)
    /// while the current window asks; its answer quits through `windows::quit_confirm`.
    unsafe extern "C-unwind" fn should_terminate(_this: *mut AnyObject, _cmd: Sel, _sender: *mut AnyObject) -> usize {
        match APP.get() {
            Some(app) if !crate::windows::request_quit(app) => 0,
            _ => 1,
        }
    }

    /// `-[delegate applicationDockMenu:]`: the menu, owned by us (AppKit does not release it).
    unsafe extern "C-unwind" fn dock_menu(_this: *mut AnyObject, _cmd: Sel, _sender: *mut AnyObject) -> *mut AnyObject {
        MENU.get().map_or(std::ptr::null_mut(), |p| *p as *mut AnyObject)
    }

    pub fn install(app: &AppHandle) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        if APP.set(app.clone()).is_err() {
            return;
        }
        let target: Retained<DockTarget> = unsafe { msg_send![DockTarget::alloc(mtm), init] };
        let menu = NSMenu::new(mtm);
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str("New Window"),
                Some(sel!(newWindow:)),
                &NSString::from_str(""),
            )
        };
        unsafe { item.setTarget(Some(&target)) };
        menu.addItem(&item);
        // A menu item does not retain its target: this one lives as long as the app.
        std::mem::forget(target);
        let _ = MENU.set(Retained::into_raw(menu) as usize);

        let ns_app = NSApplication::sharedApplication(mtm);
        let Some(delegate) = ns_app.delegate() else { return };
        let obj: &AnyObject = AsRef::<AnyObject>::as_ref(&*delegate);
        let cls = obj.class();
        // SAFETY: the function has the method's signature (an object return, self, _cmd, sender:
        // "@@:@"), and adding a method the class lacks changes nothing else in it.
        unsafe {
            let imp: Imp = std::mem::transmute::<
                unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut AnyObject,
                Imp,
            >(dock_menu);
            objc2::ffi::class_addMethod(
                cls as *const objc2::runtime::AnyClass as *mut objc2::runtime::AnyClass,
                sel!(applicationDockMenu:),
                imp,
                c"@@:@".as_ptr(),
            );
        }
        // SAFETY: as above, with an NSUInteger return ("Q@:@"); tao's class has no such method.
        unsafe {
            let imp: Imp = std::mem::transmute::<unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize, Imp>(
                should_terminate,
            );
            objc2::ffi::class_addMethod(
                cls as *const objc2::runtime::AnyClass as *mut objc2::runtime::AnyClass,
                sel!(applicationShouldTerminate:),
                imp,
                c"Q@:@".as_ptr(),
            );
        }
    }
}
