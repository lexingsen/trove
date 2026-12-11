// Release builds must not open a console window on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod conversation_list;
mod discover;
mod export;
mod find;
mod image_export;
mod import;
mod message_list;
mod model;
mod pdf_export;
mod rich_render;
mod store;
mod sync;
mod theme;

use gpui_kit::*;

use crate::app::{
    OphelApp, OphelCloseModal, OphelFind, OphelFocusSearch, OphelImportFiles, OphelNewPrompt,
    OphelSwitchDiscover, OphelSwitchLibrary, OphelSwitchPrompts, OphelSwitchSettings,
    OphelToggleOutline, OphelToggleTheme, OphelZen,
};

/// The platform chord prefix for a statically bound shortcut. `KeyBinding::new`
/// parses without an OS, so `secondary-` would be rejected; pick the concrete
/// modifier instead. macOS uses Command, Windows/Linux use Control.
macro_rules! mod_key {
    ($key:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $key)
        } else {
            concat!("ctrl-", $key)
        }
    };
}

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            cx.bind_keys([
                KeyBinding::new(mod_key!("1"), OphelSwitchLibrary, None),
                KeyBinding::new(mod_key!("2"), OphelSwitchDiscover, None),
                KeyBinding::new(mod_key!("3"), OphelSwitchPrompts, None),
                KeyBinding::new(mod_key!("4"), OphelSwitchSettings, None),
                KeyBinding::new(mod_key!("k"), OphelFocusSearch, None),
                // Inputs bind the mod-F chord to their own inline search by
                // default; override it so the app-wide find always wins.
                KeyBinding::new(mod_key!("f"), OphelFind, Some("Input")),
                KeyBinding::new(mod_key!("f"), OphelFind, None),
                KeyBinding::new(mod_key!("o"), OphelImportFiles, None),
                KeyBinding::new(mod_key!("n"), OphelNewPrompt, None),
                KeyBinding::new(mod_key!("shift-t"), OphelToggleTheme, None),
                KeyBinding::new(mod_key!("shift-o"), OphelToggleOutline, None),
                KeyBinding::new(mod_key!("shift-z"), OphelZen, None),
                KeyBinding::new("escape", OphelCloseModal, None),
            ]);

            let bounds = Bounds {
                origin: point(px(120.), px(90.)),
                size: size(px(1400.), px(900.)),
            };
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(1120.), px(680.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Trove".into()),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                ..Default::default()
            };

            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| OphelApp::new(window, cx))
            })
            .expect("failed to open the Trove window");

            cx.activate(true);
        });
}
