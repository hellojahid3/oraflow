use gpui::{AnyElement, Context, FontWeight, Window, div, prelude::*, px};

use super::dialogs::{Dialog, buttons, cancel, title};
use super::shell::{Check, PASSWORDS, Shell, View, heading};
use super::theme::{GAP, Palette};
use super::widgets::{
    self, Look, Tone, any, button, card, icon_button, labelled, select, small, tag, toggle, with_icon,
};
use crate::model::Settings;
use crate::profiles::Profiles;
use crate::workflow::export;

/**
 * What the user wants to do after leaving the profile in use.
 */
#[derive(Clone, Copy)]
pub enum Next {
    Open(usize),
    Create,
    /**
     * Start the version that an update has downloaded.
     */
    Restart,
}

impl Shell {
    /**
     * The Profiles screen: every profile, with buttons to use, reset, rename and delete it.
     */
    pub fn profiles_page(&mut self, p: Palette, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let idle = self.running().is_none();
        let several = self.profiles.list().len() > 1;
        let mut body = card(p);
        for (index, profile) in self.profiles.list().iter().enumerate() {
            let used = index == self.profiles.position();
            let (state, tone) = if used { ("In use", Tone::Good) } else { ("Not in use", Tone::Info) };
            let check = (!used).then(|| {
                icon_button(
                    format!("profile-use-{index}"),
                    "Use this profile",
                    widgets::CHECK,
                    p.good,
                    idle,
                    p,
                    cx,
                    move |s, window, cx| s.leave_profile(Next::Open(index), window, cx),
                )
            });
            let reset = icon_button(
                format!("profile-reset-{index}"),
                "Reset",
                widgets::RESET,
                p.ink,
                idle,
                p,
                cx,
                move |s, window, cx| s.open_dialog(Dialog::ResetProfile(index), window, cx),
            );
            let rename = icon_button(
                format!("profile-rename-{index}"),
                "Rename",
                widgets::PENCIL,
                p.ink,
                true,
                p,
                cx,
                move |s, window, cx| {
                    let name = s.profiles.list()[index].name.clone();
                    s.open_name_dialog(Some(index), &name, window, cx);
                },
            );
            let delete = icon_button(
                format!("profile-delete-{index}"),
                "Delete",
                widgets::TRASH,
                p.bad,
                idle && several,
                p,
                cx,
                move |s, window, cx| s.open_dialog(Dialog::DeleteProfile(index), window, cx),
            );
            let name = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(profile.name.clone()))
                .child(div().flex().child(tag(state, tone, p)));
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(GAP)
                    .when(index > 0, |this| this.border_t_1().border_color(p.line).pt(px(8.)))
                    .child(name)
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(4.))
                            .children(check)
                            .child(reset)
                            .child(rename)
                            .child(delete),
                    ),
            );
        }
        let add = any(icon_button("profile-new", "New profile", widgets::PLUS, p.ink, idle, p, cx, |s, window, cx| {
            s.leave_profile(Next::Create, window, cx)
        }));
        let detail = "Each has its own connections, passwords, options and SQL tasks.".to_string();
        self.page(heading("Profiles", Some(detail), vec![add], p), vec![any(body)], None, p, window)
    }

    /**
     * Go on to another profile, or ask first when this one has changes that are not saved.
     */
    pub fn leave_profile(&mut self, next: Next, window: &mut Window, cx: &mut Context<Self>) {
        if self.running().is_some() {
            return self.say("Wait until the run has ended, then change the profile.", cx);
        }
        if self.has_unsaved_changes(cx) {
            self.open_dialog(Dialog::Unsaved(next), window, cx);
        } else {
            self.go_on(next, window, cx);
        }
    }

    /**
     * Whether the screens differ from what is saved. The files of a run, which are not saved, do not count.
     */
    pub fn has_unsaved_changes(&self, cx: &Context<Self>) -> bool {
        let plain = |settings: &Settings| {
            let mut settings = settings.clone();
            settings.export.path.clear();
            settings.import.dump.clear();
            settings
        };
        plain(&self.settings) != plain(&self.profiles.current().settings)
            || PASSWORDS.iter().any(|(field, _)| !self.text(field, cx).is_empty())
    }

    /**
     * Do what the user asked for before the question about unsaved changes.
     */
    fn go_on(&mut self, next: Next, window: &mut Window, cx: &mut Context<Self>) {
        match next {
            Next::Open(index) => {
                let mut profiles = self.profiles.clone();
                profiles.select(index);
                self.use_profiles(profiles, cx);
            }
            Next::Create => self.open_name_dialog(None, "", window, cx),
            Next::Restart => self.restart_updated(cx),
        }
    }

    /**
     * Save the profiles and fill every screen from the one in use. Nothing changes when saving fails.
     */
    fn use_profiles(&mut self, profiles: Profiles, cx: &mut Context<Self>) -> bool {
        if !self.save_profiles(profiles, cx) {
            return false;
        }
        self.fill_from_profile(cx);
        true
    }

    /**
     * Fill every screen from the saved profile in use, and drop results that belong to another one.
     */
    fn fill_from_profile(&mut self, cx: &mut Context<Self>) {
        self.settings = self.profiles.current().settings.clone();
        self.settings.export.path = export::suggested_path(&self.settings.export);
        self.problem = None;
        self.menu = None;
        self.run = None;
        self.space = None;
        self.tests = Default::default();
        self.clear_passwords(cx);
        self.fill_fields(cx);
        self.check_dump(cx);
        self.check_space(cx);
        for index in 0..3 {
            self.tools[index] = Check::Running;
            self.check_tool(index, cx);
        }
        cx.notify();
    }

    /**
     * Ask for the name of a new profile, or for another name of the one at `index`.
     */
    fn open_name_dialog(&mut self, index: Option<usize>, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_text("profile.name", name, cx);
        self.open_dialog(Dialog::ProfileName { index, copy: None, problem: None }, window, cx);
        self.focus_field("profile.name", window, cx);
    }

    /**
     * Choose the profile that the new one in the open dialog starts from.
     */
    fn copy_from(&mut self, from: Option<usize>) {
        self.menu = None;
        if let Some(Dialog::ProfileName { copy, .. }) = &mut self.dialog {
            *copy = from;
        }
    }

    /**
     * The form that names a profile.
     */
    pub fn profile_editor(
        &self,
        index: Option<usize>,
        copy: Option<usize>,
        problem: Option<String>,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let new = index.is_none();
        let mut parts = vec![
            title(if new { "New profile" } else { "Rename profile" }),
            any(labelled("Profile name", self.input("profile.name"))),
        ];
        parts.extend(problem.map(|problem| any(div().text_color(p.bad).child(problem))));
        if new {
            let used = self.profiles.position();
            parts.push(any(toggle(
                "profile-copy",
                "Copy everything from another profile",
                "",
                copy.is_some(),
                p,
                cx,
                move |s, on, _| s.copy_from(on.then_some(used)),
            )));
            let mut hint = "Starts empty. Only the paths of the Oracle tools are kept.";
            if let Some(from) = copy {
                hint = "Starts with the saved connections, options, SQL tasks and passwords of that profile.";
                parts.push(any(select(
                    "profile-from",
                    "Copy from",
                    self.profiles.list().iter().map(|profile| profile.name.clone()),
                    from,
                    self.menu == Some("profile-from"),
                    p,
                    cx,
                    |s, from, _| s.copy_from(Some(from)),
                )));
            }
            parts.push(any(small(hint, p)));
        }
        let ready = !self.text("profile.name", cx).trim().is_empty();
        let (shape, label) = if new { (widgets::PLUS, "Create profile") } else { (widgets::SAVE, "Rename") };
        parts.push(buttons(vec![
            cancel(p, cx),
            any(button("profile-save", with_icon(shape, label), Look::Primary, ready, p, cx, |s, window, cx| {
                s.save_name(window, cx);
            })),
        ]));
        parts
    }

    /**
     * Create or rename a profile from the open dialog. A name that cannot be used keeps the dialog open.
     */
    fn save_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::ProfileName { index, copy, .. }) = self.dialog else { return };
        let name = self.text("profile.name", cx);
        let mut profiles = self.profiles.clone();
        let result = if let Some(index) = index {
            profiles.rename(index, &name)
        } else {
            match copy.and_then(|from| self.profiles.list().get(from)).cloned() {
                Some(from) => profiles.add(&name, from.settings, from.passwords),
                None => {
                    let tools = self.profiles.current().settings.tools.clone();
                    profiles.add(&name, Settings { tools, ..Default::default() }, Default::default())
                }
            }
        };
        if let Err(error) = result {
            if let Some(Dialog::ProfileName { problem, .. }) = &mut self.dialog {
                *problem = Some(format!("{error:#}"));
            }
            return cx.notify();
        }
        let name = name.trim().to_string();
        if index.is_some() {
            if self.save_profiles(profiles, cx) {
                self.close_dialog(window, cx);
                self.say(format!("Renamed to {name}."), cx);
            }
            return;
        }
        if !self.use_profiles(profiles, cx) {
            return;
        }
        self.close_dialog(window, cx);
        self.show(View::Connections, cx);
        let next = if copy.is_some() { "Check its connections." } else { "Fill in its connections and save them." };
        self.say(format!("{name} created. {next}"), cx);
    }

    /**
     * Ask whether to keep changes before another profile is opened.
     */
    pub fn unsaved_question(&self, next: Next, p: Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            title("Save your changes?"),
            any(format!("{} has changes that are not saved.", self.profiles.current().name)),
            buttons(vec![
                cancel(p, cx),
                any(button("discard-changes", "Do not save", Look::Plain, true, p, cx, move |s, window, cx| {
                    s.close_dialog(window, cx);
                    s.fill_from_profile(cx);
                    s.go_on(next, window, cx);
                })),
                any(button(
                    "keep-changes",
                    with_icon(widgets::SAVE, "Save"),
                    Look::Primary,
                    true,
                    p,
                    cx,
                    move |s, window, cx| {
                        s.close_dialog(window, cx);
                        if s.save_with_passwords(|saved, now| *saved = now.clone(), cx) {
                            s.go_on(next, window, cx);
                        }
                    },
                )),
            ]),
        ]
    }

    /**
     * Ask before a profile is emptied.
     */
    pub fn reset_question(&self, index: usize, p: Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            title(format!("Reset {}?", self.profiles.list()[index].name)),
            any(
                "Its connections, options, SQL tasks and saved passwords are cleared. This cannot be undone. The profile name and the paths of the Oracle tools stay.",
            ),
            buttons(vec![
                cancel(p, cx),
                any(button(
                    "reset-profile",
                    with_icon(widgets::RESET, "Reset profile"),
                    Look::Danger,
                    true,
                    p,
                    cx,
                    move |s, window, cx| s.reset_profile(index, window, cx),
                )),
            ]),
        ]
    }

    /**
     * Empty a profile, and the screens too when it is in use.
     * Saving twice takes the old values out of the backup file too.
     */
    fn reset_profile(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.close_dialog(window, cx);
        let mut profiles = self.profiles.clone();
        profiles.reset(index);
        if self.save_profiles(profiles.clone(), cx) && self.save_profiles(profiles, cx) {
            if index == self.profiles.position() {
                self.fill_from_profile(cx);
            }
            self.say(format!("{} was reset.", self.profiles.list()[index].name), cx);
        }
    }

    /**
     * Ask before a profile is deleted.
     */
    pub fn delete_question(&self, index: usize, p: Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            title(format!("Delete {}?", self.profiles.list()[index].name)),
            any(
                "Its connections, options, SQL tasks and saved passwords are removed. This cannot be undone. Databases, dump files and logs are not affected.",
            ),
            buttons(vec![
                cancel(p, cx),
                any(button(
                    "delete-profile",
                    with_icon(widgets::TRASH, "Delete profile"),
                    Look::Danger,
                    true,
                    p,
                    cx,
                    move |s, window, cx| s.delete_profile(index, window, cx),
                )),
            ]),
        ]
    }

    /**
     * Delete a profile with its passwords. When it is in use, the one before it is opened.
     * Saving twice takes it out of the backup file too.
     */
    fn delete_profile(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.close_dialog(window, cx);
        let mut profiles = self.profiles.clone();
        let used = index == profiles.position();
        match profiles.remove(index) {
            Ok(removed) => {
                if self.save_profiles(profiles.clone(), cx) && self.save_profiles(profiles, cx) {
                    if used {
                        self.fill_from_profile(cx);
                    } else {
                        self.tests = Default::default();
                    }
                    self.say(format!("{} deleted.", removed.name), cx);
                }
            }
            Err(error) => self.say(format!("{error:#}"), cx),
        }
    }
}
