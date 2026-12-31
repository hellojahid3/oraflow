use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Context, FontWeight, ListAlignment, ListState, SharedString, Window, div, list, prelude::*, px,
};

use super::dialogs::Dialog;
use super::shell::{Shell, heading};
use super::theme::{MONO, Palette, RADIUS};
use super::widgets::{self, Look, Mark, Tone, any, button, card, group, note, progress, step_row, with_icon};
use crate::model::{Mode, Settings};
use crate::workflow::export::{delete_incomplete, size_text};
use crate::workflow::{self, End, Event, Kind, Resume, RunResult, Status, import};

struct StepView {
    name: &'static str,
    status: Status,
    started: Option<Instant>,
    took: Option<Duration>,
}

pub struct RunView {
    pub kind: Kind,
    pub result: Option<RunResult>,
    /**
     * What this run was started with, for a retry.
     */
    settings: Settings,
    resume: Resume,
    detail: String,
    /**
     * Written to the FILESIZE box when the new dump is imported.
     */
    file_size: String,
    /**
     * The schema in the new dump, when there is only one.
     */
    owner: String,
    steps: Vec<StepView>,
    lines: Vec<SharedString>,
    output: ListState,
    started: Instant,
    took: Duration,
    cancel: Arc<AtomicBool>,
    events: Receiver<Event>,
}

/**
 * A duration as `5s`, `1m 05s` or `1h 02m`.
 */
fn time_text(time: Duration) -> String {
    let seconds = time.as_secs();
    match (seconds / 3600, seconds / 60 % 60, seconds % 60) {
        (0, 0, seconds) => format!("{seconds}s"),
        (0, minutes, seconds) => format!("{minutes}m {seconds:02}s"),
        (hours, minutes, _) => format!("{hours}h {minutes:02}m"),
    }
}

impl RunView {
    /**
     * Take in everything the run has reported. Returns false once it is over.
     */
    fn update(&mut self) -> bool {
        loop {
            match self.events.try_recv() {
                Ok(Event::Step(index, status)) => {
                    let step = &mut self.steps[index];
                    if status == Status::Running {
                        step.started = Some(Instant::now());
                    } else {
                        step.took = step.started.map(|started| started.elapsed());
                    }
                    step.status = status;
                }
                Ok(Event::Line(line)) => {
                    self.lines.push(line.into());
                    let count = self.output.item_count();
                    self.output.splice(count..count, 1);
                }
                Ok(Event::Finished(result)) => {
                    self.result = Some(result);
                    self.took = self.started.elapsed();
                    return false;
                }
                Err(TryRecvError::Empty) => {
                    self.took = self.started.elapsed();
                    return true;
                }
                Err(TryRecvError::Disconnected) => {
                    self.result = Some(RunResult {
                        end: End::Failed,
                        failed_step: None,
                        message: "The run stopped because of an error in this app.".into(),
                        next: "Check the database or dump file before you run it again.".into(),
                        log: None,
                        dump: Vec::new(),
                        incomplete: Vec::new(),
                        done: Vec::new(),
                    });
                    return false;
                }
            }
        }
    }
}

impl Shell {
    /**
     * Start the confirmed run on its own thread and follow it ten times a second.
     */
    pub fn start_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Confirm { kind, job, .. }) = self.dialog.take() else { return };
        self.close_dialog(window, cx);
        let settings = &job.settings;
        let detail = match kind {
            Kind::Import => {
                let target = match settings.import.mode {
                    Mode::Full => "every schema in the dump".into(),
                    _ => import::target(&settings.import),
                };
                format!("{} into {target}", settings.import.dump)
            }
            Kind::Export => format!("{} to {}", settings.export_source().database, settings.export.path),
        };
        let owner = settings.export.owners.trim().to_string();
        let one_owner =
            settings.export.mode == Mode::Schema && !owner.contains(|c: char| c == ',' || c.is_whitespace());
        let steps = workflow::plan(kind, settings, job.resume.from)
            .into_iter()
            .map(|step| StepView {
                name: step.name,
                status: step.skip.map_or(Status::Pending, |reason| Status::Skipped(reason.into())),
                started: None,
                took: None,
            })
            .collect();
        let (sender, events) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.run = Some(RunView {
            kind,
            result: None,
            settings: settings.clone(),
            resume: job.resume.clone(),
            detail,
            file_size: settings.export.file_size.trim().to_string(),
            owner: if one_owner { owner } else { String::new() },
            steps,
            lines: Vec::new(),
            output: ListState::new(0, ListAlignment::Bottom, px(200.)),
            started: Instant::now(),
            took: Duration::ZERO,
            cancel: cancel.clone(),
            events,
        });
        thread::spawn(move || workflow::run(kind, *job, sender, cancel));
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let going = this.update(cx, |shell, cx| {
                    let going = shell.run.as_mut().is_some_and(RunView::update);
                    if !going && matches!(shell.dialog, Some(Dialog::Stop)) {
                        shell.dialog = None;
                    }
                    cx.notify();
                    going
                });
                if !going.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    /**
     * Ask to confirm a retry of the failed run. An import goes on at the step that failed.
     * An export starts over, with a new file name when the old one is taken.
     */
    fn retry_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(run) = &self.run else { return };
        let Some(result) = run.result.as_ref().filter(|result| result.end == End::Failed) else { return };
        let kind = run.kind;
        let plan = match kind {
            Kind::Import => import::resume(&run.settings, &run.resume, result, &self.settings),
            Kind::Export => {
                let mut settings = self.settings.clone();
                settings.export.path = free_path(settings.export.path.trim());
                Ok((settings, Resume::default()))
            }
        };
        let job = plan
            .and_then(|(settings, resume)| self.job(kind, settings, resume, cx))
            .and_then(|job| workflow::precheck(kind, &job).map(|()| job));
        match job {
            Ok(job) => {
                self.open_dialog(Dialog::Confirm { kind, job: Box::new(job), risks: false, tasks: false }, window, cx)
            }
            Err(error) => {
                if let Some(result) = self.run.as_mut().and_then(|run| run.result.as_mut()) {
                    result.next = format!("Cannot retry: {error:#}");
                }
                cx.notify();
            }
        }
    }

    /**
     * Ask the run to stop.
     */
    pub fn stop_run(&mut self) {
        if let Some(run) = &self.run {
            run.cancel.store(true, Ordering::SeqCst);
        }
    }

    /**
     * The screen of a run: progress, result, steps and live output. After a failure the bar stays partly filled.
     */
    pub fn run_page(&mut self, p: Palette, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(run) = &self.run else { return any(div()) };
        let label = run.kind.label();
        let stopping = run.cancel.load(Ordering::SeqCst);
        let title = match &run.result {
            None if stopping => format!("{label} stopping"),
            None => format!("{label} running"),
            Some(result) => match (result.end, result.failed_step) {
                (End::Success, _) => format!("{label} completed"),
                (End::Warning, _) => format!("{label} completed with warnings"),
                (End::Cancelled, _) => format!("{label} cancelled"),
                (End::Failed, Some(step)) => format!("{label} failed at: {step}"),
                (End::Failed, None) => format!("{label} failed"),
            },
        };
        let detail = format!("{}. Elapsed {}", run.detail, time_text(run.took));
        let buttons = match &run.result {
            None => vec![any(button(
                "cancel-run",
                with_icon(widgets::STOP, format!("Cancel {}", label.to_lowercase())),
                Look::Danger,
                !stopping,
                p,
                cx,
                |s, window, cx| s.open_dialog(Dialog::Stop, window, cx),
            ))],
            Some(result) => {
                let log = result.log.clone();
                vec![
                    any(button(
                        "open-log",
                        with_icon(widgets::FOLDER, "Open log folder"),
                        Look::Plain,
                        log.is_some(),
                        p,
                        cx,
                        move |_, _, cx| {
                            if let Some(log) = &log {
                                cx.reveal_path(log);
                            }
                        },
                    )),
                    any(button(
                        "new-run",
                        with_icon(widgets::PLUS, format!("New {}", label.to_lowercase())),
                        Look::Primary,
                        true,
                        p,
                        cx,
                        |s, _, cx| {
                            s.close_run(cx);
                        },
                    )),
                ]
            }
        };

        let counted: Vec<_> =
            run.steps.iter().filter(|step| step.started.is_some() || step.status == Status::Pending).collect();
        let done = counted.iter().filter(|step| matches!(step.status, Status::Done | Status::Warning)).count();
        let broken = run.result.as_ref().is_some_and(|result| matches!(result.end, End::Failed | End::Cancelled));
        let part = done as f32 / counted.len().max(1) as f32;
        let mut cards = vec![any(progress(part, if broken { p.bad } else { p.accent }, p))];
        if let Some(result) = &run.result {
            let retry = (result.end == End::Failed && result.failed_step.is_some()).then(|| {
                let label = with_icon(widgets::RESET, "Retry");
                button("retry-run", label, Look::Primary, true, p, cx, |s, window, cx| s.retry_run(window, cx))
            });
            cards.push(result_note(result, retry.map(any), p));
            cards.extend(self.file_notes(run, result, p, cx));
        }
        let steps =
            card(p).child(group("Steps", true)).child(div().children(run.steps.iter().map(|step| step_line(step, p))));
        let lines = run.lines.clone();
        let output = card(p).child(group("Live output", true)).child(
            div()
                .h(px(340.))
                .p(px(12.))
                .rounded(RADIUS)
                .bg(p.output_back)
                .text_color(p.output_ink)
                .font_family(MONO)
                .text_size(px(12.))
                .line_height(px(18.))
                .child(
                    list(run.output.clone(), move |index, _, _| {
                        let line = lines.get(index).cloned().filter(|line| !line.is_empty()).unwrap_or(" ".into());
                        any(div().w_full().child(line))
                    })
                    .size_full(),
                ),
        );
        let columns = if window.viewport_size().width > px(700.) { 2 } else { 1 };
        cards.push(any(div()
            .grid()
            .grid_cols(columns)
            .gap(super::theme::GAP)
            .items_start()
            .child(steps)
            .child(output)));
        self.page(heading(title, Some(detail), buttons, p), cards, None, p, window)
    }

    /**
     * What an export left on disk: a finished dump, or an incomplete file.
     */
    fn file_notes(&self, run: &RunView, result: &RunResult, p: Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut notes = Vec::new();
        if let Some(first) = result.dump.first().cloned() {
            let size: u64 = result.dump.iter().filter_map(|file| file.metadata().ok()).map(|info| info.len()).sum();
            let files = result.dump.len();
            let mut detail = format!("{}, finished in {}", size_text(size), time_text(run.took));
            if files > 1 {
                detail = format!("{files} files, {detail}");
            }
            let shown = first.clone();
            notes.push(any(note(Tone::Info, p)
                .child(div().font_weight(FontWeight::SEMIBOLD).child(first.display().to_string()))
                .child(detail)
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(8.))
                        .pt(px(4.))
                        .child(button(
                            "open-dump",
                            with_icon(widgets::FOLDER, "Open folder"),
                            Look::Plain,
                            true,
                            p,
                            cx,
                            move |_, _, cx| {
                                cx.reveal_path(&shown);
                            },
                        ))
                        .child(button(
                            "import-dump",
                            with_icon(widgets::IMPORT, "Import this file"),
                            Look::Primary,
                            true,
                            p,
                            cx,
                            move |s, _, cx| {
                                s.import_new_dump(&first, cx);
                            },
                        )),
                )));
        }
        if !result.incomplete.is_empty() {
            let names: Vec<_> = result.incomplete.iter().map(|file| file.display().to_string()).collect();
            notes.push(any(note(Tone::Bad, p)
                .child(div().font_weight(FontWeight::SEMIBOLD).child("Incomplete dump file"))
                .child(format!("{} cannot be used for an import.", names.join(", ")))
                .child(div().flex().pt(px(4.)).child(button(
                    "delete-incomplete",
                    with_icon(widgets::TRASH, "Delete incomplete file"),
                    Look::Plain,
                    true,
                    p,
                    cx,
                    |s, _, cx| s.delete_incomplete(cx),
                )))));
        }
        notes
    }

    /**
     * Delete the files a failed export left behind.
     */
    fn delete_incomplete(&mut self, cx: &mut Context<Self>) {
        let Some(result) = self.run.as_mut().and_then(|run| run.result.as_mut()) else { return };
        let outcome = delete_incomplete(&result.incomplete);
        result.incomplete.retain(|file| file.exists());
        match outcome {
            Ok(()) => self.say("Incomplete file deleted.", cx),
            Err(error) => self.say(format!("{error:#}"), cx),
        }
    }

    /**
     * Open the Import screen with the dump that was just exported.
     */
    fn import_new_dump(&mut self, dump: &std::path::Path, cx: &mut Context<Self>) {
        let Some(run) = self.run.take() else { return };
        let form = &mut self.settings.import;
        let mut extra: Vec<String> = form
            .extra
            .split_whitespace()
            .filter(|item| !item.to_ascii_uppercase().starts_with("FILESIZE="))
            .map(String::from)
            .collect();
        if !run.file_size.is_empty() {
            extra.push(format!("FILESIZE={}", run.file_size));
        }
        form.extra = extra.join(" ");
        if !run.owner.is_empty() {
            form.from_user = run.owner;
        }
        self.settings.export.path = workflow::export::suggested_path(&self.settings.export);
        self.view = super::shell::View::Import;
        self.set_dump(dump, cx);
        self.fill_fields(cx);
    }

    /**
     * Go back to the form. An export gets a new file name, because files are never overwritten.
     */
    fn close_run(&mut self, cx: &mut Context<Self>) {
        self.run = None;
        self.settings.export.path = workflow::export::suggested_path(&self.settings.export);
        self.space = None;
        self.fill_fields(cx);
        self.check_space(cx);
        cx.notify();
    }
}

/**
 * The path itself, or one with a number when that file exists. A failed export leaves its file behind.
 */
fn free_path(path: &str) -> String {
    let base = path.strip_suffix(".dmp").unwrap_or(path);
    let numbered = (1..1000).map(|number| format!("{base}_retry{number}.dmp"));
    std::iter::once(path.to_string())
        .chain(numbered)
        .find(|path| !std::path::Path::new(path).exists())
        .unwrap_or_else(|| path.to_string())
}

/**
 * How the run ended and what to do next, with the Retry button after a failure.
 */
fn result_note(result: &RunResult, retry: Option<AnyElement>, p: Palette) -> AnyElement {
    let tone = match result.end {
        End::Success => Tone::Good,
        End::Warning | End::Cancelled => Tone::Warn,
        End::Failed => Tone::Bad,
    };
    any(note(tone, p)
        .debug_selector(|| "result".into())
        .children(result.message.lines().map(|line| div().child(line.to_string())))
        .when(!result.next.is_empty(), |this| this.child(result.next.clone()))
        .children(retry.map(|retry| div().flex().pt(px(4.)).child(retry))))
}

/**
 * One step with its status and time.
 */
fn step_line(step: &StepView, p: Palette) -> AnyElement {
    let plain = (p.soft, p.accent);
    let (mark, colors, ink, detail) = match &step.status {
        Status::Pending => (Mark::Empty, (p.track, p.mute), p.mute, None),
        Status::Running => (Mark::Dot, (p.accent, p.on_accent), p.ink, Some("Running".to_string())),
        Status::Done => (Mark::Check, plain, p.ink, None),
        Status::Warning => (Mark::Alert, plain, p.ink, Some("Finished with warnings".into())),
        Status::Skipped(reason) => (Mark::Dash, (p.track, p.mute), p.mute, Some(format!("Skipped: {reason}"))),
        Status::Failed => (Mark::Cross, (p.bad_back, p.bad), p.bad, Some("Failed".into())),
        Status::Cancelled => (Mark::Cross, (p.bad_back, p.bad), p.bad, Some("Cancelled".into())),
    };
    let time = match step.status {
        Status::Running => step.started.map(|started| started.elapsed()),
        _ => step.took,
    };
    let row = step_row(mark, colors, ink, step.name, detail, time.map(time_text), p);
    any(row.when(step.status == Status::Running, |this| this.font_weight(FontWeight::SEMIBOLD)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /**
     * Seconds, minutes and hours each use their short form.
     */
    #[test]
    fn times_are_short() {
        let text = |seconds| time_text(Duration::from_secs(seconds));
        assert_eq!([text(5), text(65), text(3720)], ["5s", "1m 05s", "1h 02m"]);
    }
}
