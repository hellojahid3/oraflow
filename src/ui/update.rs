use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::{AnyElement, Context, Div, FontWeight, Role, Stateful, Window, div, prelude::*, px};

use super::dialogs::{Dialog, buttons, title};
use super::profiles::Next;
use super::shell::{Shell, View, heading};
use super::theme::{EDGE, Palette};
use super::widgets::{self, Look, Scroller, Tone, any, button, card, note, progress, small, with_icon};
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
                    Ok(Some(release)) => {
                        shell.update_later = false;
                        shell.update = Update::Available(release);
                    }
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
        self.update_later = false;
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
                let busy = shell.run.is_some()
                    || shell.dialog.is_some()
                    || !shell.settings.import.dump.is_empty()
                    || shell.has_unsaved_changes(cx);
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
     * Whether the Settings tab should draw attention to an update.
     */
    pub fn has_update(&self) -> bool {
        !matches!(self.update, Update::None | Update::Checking)
    }

    /**
     * What the update bar and the Settings screen both show: the state in words, the progress and the button.
     */
    fn update_state(&self, p: Palette, cx: &mut Context<Self>) -> (String, Option<Div>, AnyElement) {
        match &self.update {
            state @ (Update::None | Update::Checking) => {
                let idle = matches!(state, Update::None);
                let label = with_icon(widgets::RESET, if idle { "Check for updates" } else { "Checking" });
                let check =
                    button("check-update", label, Look::Plain, idle, p, cx, |s, _, cx| s.check_for_update(true, cx));
                ("Looks for a new version on GitHub at every start".to_string(), None, any(check))
            }
            Update::Available(new) => {
                let label = with_icon(widgets::IMPORT, "Update");
                let start = button("update-start", label, Look::Primary, true, p, cx, |s, _, cx| s.download_update(cx));
                (format!("Version {} is available", new.version), None, any(start))
            }
            Update::Downloading(new, transfer) => {
                let part = transfer.part(new).clamp(0., 1.);
                let stopping = transfer.cancelled();
                let shared = transfer.clone();
                let stop = button("update-cancel", "Cancel", Look::Plain, !stopping, p, cx, move |_, _, cx| {
                    shared.cancel();
                    cx.notify();
                });
                let text = if stopping {
                    "Stopping the download".to_string()
                } else if part < 1. {
                    format!("Downloading version {}, {:.0}%", new.version, part * 100.)
                } else {
                    format!("Preparing version {}", new.version)
                };
                (text, Some(progress(part, p.accent, p)), any(stop))
            }
            Update::Ready(new, _) => {
                let idle = self.running().is_none();
                let when = if idle { "" } else { ". Restart after this run" };
                let label = with_icon(widgets::RESET, "Restart now");
                let restart = button("update-restart", label, Look::Primary, idle, p, cx, |s, window, cx| {
                    s.leave_profile(Next::Restart, window, cx)
                });
                (format!("Version {} is ready{when}", new.version), None, any(restart))
            }
            Update::Failed(new, _) => {
                let again =
                    button("update-again", "Try again", Look::Primary, true, p, cx, |s, _, cx| s.download_update(cx));
                (format!("Version {} was not installed", new.version), None, any(again))
            }
        }
    }

    /**
     * The bar under the tabs that tells about an update. The Settings screen shows the same, so it has no bar.
     */
    pub fn update_bar(&self, p: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.has_update() || self.update_later || self.view == View::Settings {
            return None;
        }
        let (text, bar, action) = self.update_state(p, cx);
        let more = match &self.update {
            Update::Failed(..) => {
                Some(button("update-more", "Details", Look::Plain, true, p, cx, |s, _, cx| s.show(View::Settings, cx)))
            }
            Update::Available(release) => news_button(release, p, cx),
            _ => None,
        };
        let later = (!matches!(self.update, Update::Downloading(..))).then(|| {
            button("update-later", "Later", Look::Plain, true, p, cx, |s, _, cx| {
                s.update_later = true;
                cx.notify();
            })
        });
        let buttons = div().flex().flex_none().gap(px(8.)).children(later).children(more).child(action);
        let text = div().flex_1().min_w_0().font_weight(FontWeight::SEMIBOLD).child(text);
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
            .child(div().flex().items_center().gap(px(8.)).child(text).child(buttons))
            .children(bar)))
    }

    /**
     * The Settings screen: the version of the app and its update.
     */
    pub fn settings_page(&mut self, p: Palette, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (text, bar, action) = self.update_state(p, cx);
        let (release, problem) = match &self.update {
            Update::None | Update::Checking => (None, None),
            Update::Failed(release, error) => (Some(release), Some(note(Tone::Bad, p).child(error.clone()))),
            Update::Available(release) | Update::Downloading(release, _) | Update::Ready(release, _) => {
                (Some(release), None)
            }
        };
        let more = release.and_then(|release| news_button(release, p, cx));
        let version = div().font_weight(FontWeight::SEMIBOLD).child(format!("OraFlow {VERSION}"));
        let state = div().id("update-state").role(Role::Status).flex_1().min_w_0().child(version).child(small(text, p));
        let row = div().flex().items_center().gap(px(8.)).child(state).children(more).child(action);
        let cards = vec![any(card(p).child(row).children(bar).children(problem))];
        self.page(heading("Settings", None, Vec::new(), p), cards, None, p, window)
    }
}

/**
 * The button that opens the release notes, or `None` when the release has no notes.
 */
fn news_button(release: &Release, p: Palette, cx: &mut Context<Shell>) -> Option<Stateful<Div>> {
    if release.notes.trim().is_empty() {
        return None;
    }
    let (version, notes) = (release.version.clone(), release.notes.clone());
    Some(button("update-news", "What's new", Look::Plain, true, p, cx, move |s, window, cx| {
        s.news_scroll = Scroller::default();
        s.open_dialog(Dialog::News { version: version.clone(), notes: notes.clone() }, window, cx)
    }))
}

/**
 * The release notes. Headings are bold, and the other marks of Markdown are left out.
 * Long notes scroll above the Close button, which stays in sight.
 */
pub fn news(version: &str, notes: &str, scroll: &Scroller, p: Palette, cx: &mut Context<Shell>) -> Vec<AnyElement> {
    let lines = notes.lines().map(str::trim).filter(|line| !line.is_empty()).map(|line| {
        let plain = line.replace("**", "").replace('`', "");
        if plain.starts_with('#') {
            return div().font_weight(FontWeight::SEMIBOLD).child(plain.trim_start_matches('#').trim().to_string());
        }
        let item = plain.strip_prefix("- ").or_else(|| plain.strip_prefix("* ")).map(|item| format!("• {item}"));
        div().child(item.unwrap_or(plain))
    });
    let lines = div().flex().flex_col().gap(px(6.)).text_size(px(13.)).children(lines);
    vec![
        title(format!("New in OraFlow {version}")),
        any(scroll.view_up_to(px(440.), "news", lines, p)),
        buttons(vec![any(button("close-news", "Close", Look::Primary, true, p, cx, |s, window, cx| {
            s.close_dialog(window, cx)
        }))]),
    ]
}
