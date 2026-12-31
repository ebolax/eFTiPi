//! Add Settings to the application menu created by winit.
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSApplication, NSMenuItem};
use objc2_foundation::{NSObject, ns_string};

define_class!(
    // SAFETY: NSObject has no extra subclassing requirements. AppKit calls
    // the action on the main thread.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = egui::Context]
    struct EftipiMenuTarget;

    impl EftipiMenuTarget {
        #[unsafe(method(quitEftipi:))]
        fn quit(&self, _sender: &AnyObject) {
            self.ivars().send_viewport_cmd(egui::ViewportCommand::Close);
        }

        #[unsafe(method(showSettings:))]
        fn show_settings(&self, _sender: &AnyObject) {
            request_settings(self.ivars());
        }
    }
);

pub fn request_settings(ctx: &egui::Context) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::new("open-settings"), ()));
    ctx.request_repaint();
}

pub fn settings_requested(ctx: &egui::Context) -> bool {
    ctx.data_mut(|data| {
        data.remove_temp::<()>(egui::Id::new("open-settings"))
            .is_some()
    })
}

pub fn install(ctx: &egui::Context) {
    let mtm = MainThreadMarker::new().expect("the UI runs on the main thread");
    let Some(menu) = NSApplication::sharedApplication(mtm)
        .mainMenu()
        .and_then(|bar| bar.itemAtIndex(0))
        .and_then(|item| item.submenu())
    else {
        tracing::warn!("No application menu for Settings");
        return;
    };

    let target = EftipiMenuTarget::alloc(mtm).set_ivars(ctx.clone());
    // SAFETY: NSObject's init returns the initialized receiver.
    let target: Retained<EftipiMenuTarget> = unsafe { msg_send![super(target), init] };
    // SAFETY: showSettings: takes the sender and returns void. The menu item
    // retains the target as its represented object since setTarget is weak.
    let item = unsafe {
        let item = NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            ns_string!("Settings…"),
            Some(sel!(showSettings:)),
            ns_string!(","),
        );
        // Keep Command-comma on layouts where AppKit substitutes a letter.
        if objc2::available!(macos = 12.0) {
            item.setAllowsAutomaticKeyEquivalentLocalization(false);
        }
        item.setRepresentedObject(Some(&target));
        item.setTarget(Some(&target));
        item
    };
    // Route Command-Q through the same cancellable close request as the window.
    for index in 0..menu.numberOfItems() {
        if let Some(quit) = menu.itemAtIndex(index)
            && quit.action() == Some(sel!(terminate:))
        {
            // SAFETY: quitEftipi: has the menu action signature. The Settings
            // item above retains the shared target for the menu's lifetime.
            unsafe {
                quit.setAction(Some(sel!(quitEftipi:)));
                quit.setTarget(Some(&target));
            }
            break;
        }
    }
    // winit puts About and a separator before Services.
    menu.insertItem_atIndex(&item, 2);
    menu.insertItem_atIndex(&NSMenuItem::separatorItem(mtm), 3);
}
