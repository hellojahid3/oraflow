use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::{AnyElement, Context, FontWeight, Role, Window, div, prelude::*, px};

use super::dialogs::{Dialog, buttons, title};
use super::profiles::Next;
use super::shell::Shell;
use super::theme::{EDGE, Palette};
use super::widgets::{self, Look, any, button, card, progress, small, with_icon};
use crate::update::{Release, Transfer, VERSION};

/**
 * Where an update stands.
 */
#[derive(Clone, Default)]
pub enum Update {
    #[default]
    None,
    Checking,
    Available(Release),
    Downloading(Release, Arc<Transfer>),
    /**
     * Unpacked in this folder, waiting for a restart.
     */
    Ready(Release, PathBuf),
    Failed(Release, String),
}

impl Shell {
    /**
     * Look for a newer version in the background. `asked` is set when the user pressed the button;
     * otherwise a failure or an up-to-date app stays silent.
     */
    pub fn check_for_update(&mut self, asked: bool, cx: &mut Context<Self>) {
        if !matches!(self.update, Update::None) {
            return;
        }
        self.update = Update::Checking;
        let updater = self.updater.clone();
        let work = cx.background_spawn(async move { updater.check(VERSION) });
        cx.spawn(async move |this, cx| {
            let found = work.await;
            this.update(cx, |shell, cx| {
                shell.update = Update::None;
                match found {
                    Ok(Some(release)) => shell.update = Update::Available(release),
                    Ok(None) if asked => shell.say(format!("OraFlow {VERSION} is the latest version."), cx),
                    Err(error) if asked => shell.say(format!("{error:#}"), cx),
                    _ => {}
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /**
     * Download the update while the app stays usable. When the user is not in the middle of something,
     * the new version then starts by itself.
     */
    fn download_update(&mut self, cx: &mut Context<Self>) {
        let (Update::Available(release) | Update::Failed(release, _)) = self.update.clone() else { return };
        let transfer = Arc::new(Transfer::default());
        self.update = Update::Downloading(release.clone(), transfer.clone());
        let (updater, asked, shared) = (self.updater.clone(), release.clone(), transfer.clone());
        let work = cx.background_spawn(async move { updater.download(&asked, &shared) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |shell, cx| {
                shell.update = match result {
                    _ if transfer.cancelled() => Update::Available(release),
                    Ok(files) => Update::Ready(release, files),
                    Err(error) => Update::Failed(release, format!("{error:#}")),
                };
                let busy = shell.run.is_some() || shell.dialog.is_some() || shell.has_unsaved_changes(cx);
                if !busy {
                    shell.restart_updated(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let going = this.update(cx, |shell, cx| {
                    cx.notify();
                    matches!(shell.update, Update::Downloading(..))
                });
                if !going.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /**
     * Put the downloaded version in place, start it and quit. A run in progress is never interrupted.
     */
    pub fn restart_updated(&mut self, cx: &mut Context<Self>) {
        let Update::Ready(release, files) = self.update.clone() else { return };
        if self.running().is_some() {
            return;
        }
        match self.updater.install(&files) {
            Ok(()) => {
                self.update = Update::None;
                cx.quit();
            }
            Err(error) => self.update = Update::Failed(release, format!("{error:#}")),
        }
        cx.notify();
    }

    /**
     * The bar under the tabs that tells about an update. It is not there when there is nothing to tell.
     */
    pub fn update_bar(&self, p: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let later = |cx: &mut Context<Self>| {
            any(button("update-later", "Later", Look::Plain, true, p, cx, |s, _, cx| {
                s.update = Update::None;
                cx.notify();
            }))
        };
        let (text, bar, actions) = match &self.update {
            Update::None | Update::Checking => return None,
            Update::Available(release) => {
                let (version, notes) = (release.version.clone(), release.notes.clone());
                let mut actions = vec![later(cx)];
                if !notes.trim().is_empty() {
                    let open = move |s: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                        s.open_dialog(Dialog::News { version: version.clone(), notes: notes.clone() }, window, cx)
                    };
                    actions.push(any(button("update-news", "What's new", Look::Plain, true, p, cx, open)));
                }
                let update = with_icon(widgets::IMPORT, "Update");
                actions.push(any(button("update-start", update, Look::Primary, true, p, cx, |s, _, cx| {
                    s.download_update(cx)
                })));
                (format!("OraFlow {} is available", release.version), None, actions)
            }
            Update::Downloading(release, transfer) => {
                let part = transfer.part(release).clamp(0., 1.);
                let stopping = transfer.cancelled();
                let shared = transfer.clone();
                let stop = button("update-cancel", "Cancel", Look::Plain, !stopping, p, cx, move |_, _, cx| {
                    shared.cancel();
                    cx.notify();
                });
                let text = if stopping {
                    "Stopping the download".to_string()
                } else if part < 1. {
                    format!("Downloading OraFlow {}, {:.0}%", release.version, part * 100.)
                } else {
                    format!("Preparing OraFlow {}", release.version)
                };
                (text, Some(progress(part, p.accent, p)), vec![any(stop)])
            }
            Update::Ready(release, _) => {
                let idle = self.running().is_none();
                let text = if idle {
                    format!("OraFlow {} is ready", release.version)
                } else {
                    format!("OraFlow {} is ready. Restart after this run", release.version)
                };
                let restart = with_icon(widgets::RESET, "Restart now");
                let restart = button("update-restart", restart, Look::Primary, idle, p, cx, |s, window, cx| {
                    s.leave_profile(Next::Restart, window, cx)
                });
                (text, None, vec![any(restart)])
            }
            Update::Failed(_, problem) => {
                let again =
                    button("update-again", "Try again", Look::Primary, true, p, cx, |s, _, cx| s.download_update(cx));
                (format!("The update failed. {problem}"), None, vec![later(cx), any(again)])
            }
        };
        Some(any(div()
            .id("update-bar")
            .debug_selector(|| "update-bar".into())
            .role(Role::Status)
            .flex_none()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(EDGE)
            .py(px(8.))
            .bg(p.soft)
            .border_b_1()
            .border_color(p.line)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().font_weight(FontWeight::SEMIBOLD).child(text))
                    .child(div().flex().flex_none().gap(px(8.)).children(actions)),
            )
            .children(bar)))
    }

    /**
     * The version of the app with a button that looks for a newer one.
     */
    pub fn version_card(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let checking = matches!(self.update, Update::Checking);
        let idle = matches!(self.update, Update::None);
        let label = if checking { "Checking" } else { "Check for updates" };
        any(card(p).child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .min_w_0()
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("OraFlow {VERSION}")))
                        .child(small("Looks for a new version on GitHub each time it starts", p)),
                )
                .child(button(
                    "check-update",
                    with_icon(widgets::RESET, label),
                    Look::Plain,
                    idle,
                    p,
                    cx,
                    |s, _, cx| s.check_for_update(true, cx),
                )),
        ))
    }
}

/**
 * The release notes. Headings are bold, and the other marks of Markdown are left out.
 */
pub fn news(version: &str, notes: &str, p: Palette, cx: &mut Context<Shell>) -> Vec<AnyElement> {
    let lines = notes.lines().map(str::trim).filter(|line| !line.is_empty()).map(|line| {
        let plain = line.replace("**", "").replace('`', "");
        if plain.starts_with('#') {
            return div().font_weight(FontWeight::SEMIBOLD).child(plain.trim_start_matches('#').trim().to_string());
        }
        let item = plain.strip_prefix("- ").or_else(|| plain.strip_prefix("* ")).map(|item| format!("• {item}"));
        div().child(item.unwrap_or(plain))
    });
    vec![
        title(format!("New in OraFlow {version}")),
        any(div().flex().flex_col().gap(px(6.)).text_size(px(13.)).children(lines)),
        buttons(vec![any(button("close-news", "Close", Look::Primary, true, p, cx, |s, window, cx| {
            s.close_dialog(window, cx)
        }))]),
    ]
}
