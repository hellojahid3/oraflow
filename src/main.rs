#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use gpui::{App, Bounds, Context, TitlebarOptions, Window, WindowBounds, WindowOptions, prelude::*, px, size};
use oraflow::storage::{self, AppPaths};
use oraflow::ui::{Shell, key_bindings};
use oraflow::update::{UPDATED, Updater, VERSION};
use oraflow::{credentials, elevate};

/**
 * The content of the window. It says so when an update has just been installed, and looks for a newer version.
 */
fn first_view(window: &mut Window, cx: &mut Context<Shell>) -> Shell {
    let mut shell = Shell::new(AppPaths::discover(), window, cx);
    if std::env::args().any(|arg| arg == UPDATED) {
        shell.say(format!("OraFlow was updated to version {VERSION}."), cx);
    }
    shell.check_for_update(false, cx);
    shell
}

/**
 * Open the one window at its fixed size and quit when it is closed.
 * Without administrator rights, a copy that has them takes over, unless the user says no to Windows.
 */
fn main() {
    if elevate::start_as_admin() {
        return;
    }
    let old =
        storage::move_passwords(&AppPaths::discover(), credentials::OLD_KEYS, credentials::load, credentials::delete);
    if let Err(error) = old {
        eprintln!("The saved passwords could not be moved: {error:#}");
    }
    gpui_platform::application().run(|cx: &mut App| {
        cx.bind_keys(key_bindings());
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(560.), px(680.)), cx))),
            is_resizable: false,
            titlebar: Some(TitlebarOptions { title: Some("OraFlow".into()), ..Default::default() }),
            ..Default::default()
        };
        let window = cx.open_window(options, |window, cx| cx.new(|cx| first_view(window, cx)));
        cx.spawn(async move |cx| {
            if let Err(error) = window.await {
                eprintln!("The window could not be opened: {error:#}");
                cx.update(|cx| cx.quit());
            } else {
                cx.update(|cx| cx.activate(true));
                cx.background_spawn(async { Updater::default().remove_old() }).detach();
            }
        })
        .detach();
    });
}
