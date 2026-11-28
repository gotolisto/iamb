//! The answer to `secure_state`, step by step, against a small [`Desk`] trait and the
//! inspection thread. No system call: `os` implements the trait and the tests fake it.
//!
//! 1. The window asked about must be the one in front, before anything is read. Otherwise
//!    the answer is `Unknown(FocusMoved)`, or `Unknown(NoFocus)` when nothing is in front.
//! 2. A window of a higher privilege level than Iamb's is `Unknown(Elevated)`: Windows
//!    refuses both the inspection and the injection there.
//! 3. The control with the keyboard focus is looked at by its window class and style
//!    (`classify`). A system edit control answers the question by itself.
//! 4. For any other control the inspection thread asks UI Automation, within what is left of
//!    the caller's time. No answer in time is `Unknown(Timeout)`. While the watcher runs, the
//!    question names the window, its focused control and that control's kind, and the count of
//!    focus changes (`epoch`). An answer that came too late for an earlier question about the
//!    same subject serves a report the watcher made again ([`Watching::again`]) if it arrived
//!    at most a quarter of a second ago and its call took at most a second
//!    (`inspect`, "A late answer"), and only when the element it describes is provided by the
//!    window's process, by the process of its focused control's window, or by a process that
//!    owns a window on that control's own line: one of its ancestors up to the window in front,
//!    or one of its descendants (an embedded browser engine runs several processes, and the one
//!    that answers for the page need not own the control the system names as focused). A
//!    process with a window elsewhere inside the window in front (a preview pane, a plug-in
//!    beside the page) is not accepted; any element it provides is `Unknown(NotInspectable)`.
//!    Process ancestry is not looked at: it cannot be read reliably (a parent may have ended
//!    and its id been given to another process), so the processes are the ones the system
//!    names as owners of those windows. An element found by looking inside the window
//!    (`uia`, "Looking inside") passes the same test even when it came in time, with one
//!    more way through, for a browser engine that draws into the window without a window of
//!    its own (the system's web view hosted visually in a `WinUI` window, `WhatsApp` for Windows
//!    in the real-machine data): in an engine's window, an element of the engine's own
//!    framework ("Chrome") from a process that owns **no** window anywhere inside the window
//!    in front ([`Desk::owns_window_inside`]). Such an element is in the window's accessibility
//!    tree only because the application put it there; a process with a window of its own
//!    beside the page is still refused.
//! 5. The window must still be in front. If it is not, the answer just obtained may be about
//!    another window and is thrown away: `Unknown(FocusMoved)`.
//!
//! Steps 1 to 3 and 5 read values the system keeps itself and never wait for the
//! application; only step 4 can, and it has the limit.

use std::time::{Duration, Instant};

use iamb_platform::{FieldSecurity, FocusToken, UnknownReason};

use super::classify::{ControlKind, Framework, Judgement, Observation, classify, custom_candidate};
use super::inspect::{Answer, Inspector, Lateness, ProbeSource, Subject, Wake};

/// The window in front.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Front {
    /// The window handle, as a number.
    pub(crate) window: u64,
    /// The process that owns the window.
    pub(crate) pid: u32,
}

impl Front {
    /// The token that names this window.
    pub(crate) const fn token(self) -> FocusToken {
        FocusToken::from_raw(self.pid, self.window)
    }
}

/// How a process's privilege level compares with Iamb's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Privilege {
    /// The same or lower: Iamb may inspect it and type into it.
    NotHigher,
    /// Higher: Windows refuses both.
    Higher,
    /// The system did not say.
    Unknown,
}

/// The control with the keyboard focus in the window in front.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Control {
    /// Its window handle: the window in front itself when the system names no control.
    pub(crate) window: u64,
    /// The process that owns that window.
    pub(crate) pid: u32,
    /// Its kind.
    pub(crate) kind: ControlKind,
}

/// What `secure_state` reads from the system without waiting for an application.
pub(crate) trait Desk {
    /// The window in front and its process.
    fn front(&self) -> Option<Front>;
    /// The privilege level of process `pid`, compared with this process's.
    fn privilege(&self, pid: u32) -> Privilege;
    /// The control that has the keyboard focus in `front`.
    fn control(&self, front: Front) -> Control;
    /// True when process `pid` owns a window on the line of `control`, the focused control's
    /// window in `front`: one of its ancestors up to `front`, or one of its descendants. A web
    /// view's engine process does, for the window it draws the page in.
    fn on_control_line(&self, front: Front, control: u64, pid: u32) -> bool;
    /// True when process `pid` owns `front` or any window inside it (module docs, step 4).
    fn owns_window_inside(&self, front: Front, pid: u32) -> bool;
}

/// What the running watcher tells a question (`None` to [`judge`] without one).
pub(crate) struct Watching {
    /// The count of focus changes, as it is now.
    pub(crate) epoch: u64,
    /// The question is for a report the watcher made again of the same window (after a pause,
    /// or because a late answer arrived), not for a change: only then may it take a late
    /// answer.
    pub(crate) again: bool,
    /// Has the watcher report the window again, when this question's answer comes late.
    pub(crate) wake: Option<Wake>,
}

/// `Ok` when `target` is the window in front.
fn in_front<D: Desk>(desk: &D, target: &FocusToken) -> Result<Front, UnknownReason> {
    let front = desk.front().ok_or(UnknownReason::NoFocus)?;
    if front.token() == *target {
        Ok(front)
    } else {
        Err(UnknownReason::FocusMoved)
    }
}

/// Whether the focused field of window `target` is a password field, waiting at most
/// `timeout` for the application. `watching` is `None` when no watcher runs: then no late
/// answer is kept or used.
pub(crate) fn judge<D: Desk, S: ProbeSource>(
    desk: &D,
    inspector: &Inspector<S>,
    target: &FocusToken,
    watching: Option<Watching>,
    timeout: Duration,
) -> Judgement {
    let started = Instant::now();
    let unknown = |reason| Judgement::settled(FieldSecurity::Unknown(reason));
    let front = match in_front(desk, target) {
        Ok(front) => front,
        Err(reason) => return unknown(reason),
    };
    match desk.privilege(front.pid) {
        Privilege::NotHigher => {}
        Privilege::Higher => return unknown(UnknownReason::Elevated),
        Privilege::Unknown => return unknown(UnknownReason::NotInspectable),
    }
    let control = desk.control(front);
    let judgement = match control.kind {
        ControlKind::PasswordEdit => Judgement::settled(FieldSecurity::Secure),
        ControlKind::PlainEdit => Judgement::settled(FieldSecurity::Normal),
        kind @ (ControlKind::WebEngine | ControlKind::Other) => {
            let left = timeout.saturating_sub(started.elapsed());
            if left.is_zero() {
                // The caller gave no time to ask in; asking again would be no different.
                unknown(UnknownReason::Timeout)
            } else {
                let subject = watching.as_ref().map(|watching| Subject {
                    window: target.window(),
                    control: control.window,
                    kind,
                    epoch: watching.epoch,
                });
                let again = watching.as_ref().is_some_and(|watching| watching.again);
                let lateness = watching.map_or(Lateness::NONE, |watching| Lateness {
                    subject,
                    may_take: watching.again,
                    wake: watching.wake,
                });
                // A custom element is believed at a second look of the same subject only
                // (`classify`, "A control without a kind").
                let judged = |observation| {
                    let candidate = custom_candidate(kind, observation);
                    let confirmed = inspector.custom_again(subject, candidate) && again;
                    classify(kind, observation, confirmed)
                };
                // A late answer from a process off the control's line is evidence that the focus
                // was elsewhere: it voids a first look of a custom element (the
                // re-verification's N2). A timeout or a probe that could not open is not: it is
                // the same look still waiting, whose answer comes a moment later (the second
                // re-verification's N4).
                let elsewhere = |judgement| {
                    inspector.custom_again(subject, false);
                    judgement
                };
                let on_line = |observation| {
                    provided_by(observation, |process| {
                        process == front.pid
                            || process == control.pid
                            || desk.on_control_line(front, control.window, process)
                    })
                };
                // An engine drawing into the window without a window of its own (module docs,
                // step 4): only for an element found inside.
                let hosted = |observation| match observation {
                    Observation::Element {
                        process, detail, ..
                    } => {
                        detail.inside
                            && process != 0
                            && matches!(kind, ControlKind::WebEngine)
                            && matches!(detail.framework, Framework::Chrome)
                            && !desk.owns_window_inside(front, process)
                    }
                    Observation::NoElement | Observation::Failed => false,
                };
                let accepted = |observation| on_line(observation) || hosted(observation);
                match inspector.observe(lateness, left) {
                    // An element found by looking inside the window, not named by the system as
                    // focused (`uia`, "Looking inside"), passes the same test as a late answer:
                    // the window in front may hold another process's window beside the page.
                    Answer::Observed(observation) if found_inside(observation) => {
                        if accepted(observation) {
                            judged(observation)
                        } else {
                            elsewhere(Judgement::passing(UnknownReason::NotInspectable))
                        }
                    }
                    Answer::Observed(observation) => judged(observation),
                    Answer::Late(observation) => {
                        if accepted(observation) {
                            judged(observation)
                        } else {
                            elsewhere(Judgement::passing(UnknownReason::NotInspectable))
                        }
                    }
                    Answer::TimedOut => Judgement::passing(UnknownReason::Timeout),
                    Answer::Unavailable => Judgement::passing(UnknownReason::NotInspectable),
                }
            }
        }
    };
    match in_front(desk, target) {
        Ok(_) => judgement,
        Err(reason) => unknown(reason),
    }
}

/// True for an element found by looking inside the window in front (`uia`, "Looking inside").
const fn found_inside(observation: Observation) -> bool {
    matches!(observation, Observation::Element { detail, .. } if detail.inside)
}

/// False when `observation` is an element provided by a process `known` does not accept, or
/// by process 0 (module docs, step 4).
fn provided_by(observation: Observation, known: impl Fn(u32) -> bool) -> bool {
    match observation {
        Observation::Element { process, .. } => process != 0 && known(process),
        Observation::NoElement | Observation::Failed => true,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;

    use super::super::inspect::fake::{FakeSource, Step, hang};
    use super::*;

    const LONG: Duration = Duration::from_secs(10);
    const SHORT: Duration = Duration::from_millis(30);
    // The call limit (`LATE_CALL_LIMIT`) is set to `LONG` here: the fake's waits are counted in
    // `SHORT`s, and a slow runner stretches them past 250 ms; `inspect` tests the limit.

    const EDITOR: Front = Front {
        window: 0x1_0000_0A10,
        pid: 40,
    };
    const OTHER: Front = Front {
        window: 0x1_0000_0B20,
        pid: 41,
    };

    /// The engine's window inside `EDITOR`, owned by another process (a web view's).
    const ENGINE: Control = Control {
        window: 0x1_0000_0A20,
        pid: 50,
        kind: ControlKind::WebEngine,
    };

    /// An element provided by `EDITOR`'s process.
    const fn element(password: bool, control_type: i32) -> Observation {
        from(password, control_type, EDITOR.pid)
    }

    const fn from(password: bool, control_type: i32, process: u32) -> Observation {
        Observation::Element {
            password,
            control_type,
            process,
            detail: super::super::classify::Detail::NONE,
        }
    }

    /// A desk that follows a script: each call to `front` takes the next entry, and the last
    /// one stays.
    struct FakeDesk {
        fronts: RefCell<VecDeque<Option<Front>>>,
        privilege: Privilege,
        control: Cell<Control>,
        controls_read: Cell<u32>,
        /// Processes that own windows on the focused control's line.
        inner: Vec<u32>,
        /// Processes that own a window elsewhere inside the window in front.
        beside: Vec<u32>,
    }

    impl FakeDesk {
        fn showing(kind: ControlKind) -> Self {
            Self::with(Control { kind, ..ENGINE })
        }

        fn with(control: Control) -> Self {
            Self {
                fronts: RefCell::new(VecDeque::from([Some(EDITOR)])),
                privilege: Privilege::NotHigher,
                control: Cell::new(control),
                controls_read: Cell::new(0),
                inner: Vec::new(),
                beside: Vec::new(),
            }
        }

        fn fronts(self, fronts: &[Option<Front>]) -> Self {
            *self.fronts.borrow_mut() = fronts.iter().copied().collect();
            self
        }
    }

    impl Desk for FakeDesk {
        fn front(&self) -> Option<Front> {
            let mut fronts = self.fronts.borrow_mut();
            if fronts.len() > 1 {
                fronts.pop_front().flatten()
            } else {
                fronts.front().copied().flatten()
            }
        }

        fn privilege(&self, _pid: u32) -> Privilege {
            self.privilege
        }

        fn control(&self, _front: Front) -> Control {
            self.controls_read.set(self.controls_read.get() + 1);
            self.control.get()
        }

        fn on_control_line(&self, _front: Front, _control: u64, pid: u32) -> bool {
            self.inner.contains(&pid)
        }

        fn owns_window_inside(&self, front: Front, pid: u32) -> bool {
            pid == front.pid || self.inner.contains(&pid) || self.beside.contains(&pid)
        }
    }

    fn unknown(reason: UnknownReason) -> Judgement {
        Judgement::settled(FieldSecurity::Unknown(reason))
    }

    #[test]
    fn a_system_edit_control_answers_without_asking_the_application() {
        for (control, field) in [
            (ControlKind::PasswordEdit, FieldSecurity::Secure),
            (ControlKind::PlainEdit, FieldSecurity::Normal),
        ] {
            let source = FakeSource::default();
            let inspector = Inspector::new(source.clone());
            let desk = FakeDesk::showing(control);
            // Even without any time to wait in.
            assert_eq!(
                judge(&desk, &inspector, &EDITOR.token(), None, Duration::ZERO),
                Judgement::settled(field)
            );
            assert_eq!(source.0.asked(), 0);
            assert_eq!(inspector.workers(), 0, "no inspection thread was needed");
        }
    }

    #[test]
    fn other_controls_are_what_ui_automation_says() {
        for (control, observation, expected) in [
            (
                ControlKind::Other,
                element(false, 50004),
                Judgement::settled(FieldSecurity::Normal),
            ),
            (
                ControlKind::Other,
                element(true, 50004),
                Judgement::settled(FieldSecurity::Secure),
            ),
            (
                ControlKind::WebEngine,
                element(true, 50004),
                Judgement::settled(FieldSecurity::Secure),
            ),
            (
                ControlKind::WebEngine,
                element(false, 50004),
                Judgement::settled(FieldSecurity::Normal),
            ),
            // The browser shows its window, not a field: not believed, asked again.
            (
                ControlKind::WebEngine,
                element(false, 50033),
                Judgement::passing(UnknownReason::NotInspectable),
            ),
            (
                ControlKind::Other,
                Observation::Failed,
                Judgement::passing(UnknownReason::NotInspectable),
            ),
        ] {
            let source = FakeSource::answering(&[observation]);
            let inspector = Inspector::new(source.clone());
            let desk = FakeDesk::showing(control);
            assert_eq!(
                judge(&desk, &inspector, &EDITOR.token(), None, LONG),
                expected,
                "{control:?} {observation:?}"
            );
            assert_eq!(source.0.asked(), 1);
        }
    }

    #[test]
    fn the_answer_is_only_ever_about_the_window_asked_for() {
        let source = FakeSource::answering(&[element(false, 50004)]);
        let inspector = Inspector::new(source.clone());

        // Another window is in front: nothing is read, nothing is asked.
        let desk = FakeDesk::showing(ControlKind::Other).fronts(&[Some(OTHER)]);
        assert_eq!(
            judge(&desk, &inspector, &EDITOR.token(), None, LONG),
            unknown(UnknownReason::FocusMoved)
        );
        assert_eq!(desk.controls_read.get(), 0);

        // The same window handle in another process is another window (handles are reused).
        let reused = Front {
            window: EDITOR.window,
            pid: 99,
        };
        let desk = FakeDesk::showing(ControlKind::Other).fronts(&[Some(reused)]);
        assert_eq!(
            judge(&desk, &inspector, &EDITOR.token(), None, LONG),
            unknown(UnknownReason::FocusMoved)
        );

        // Nothing is in front.
        let desk = FakeDesk::showing(ControlKind::Other).fronts(&[None]);
        assert_eq!(
            judge(&desk, &inspector, &EDITOR.token(), None, LONG),
            unknown(UnknownReason::NoFocus)
        );
        assert_eq!(source.0.asked(), 0);
    }

    #[test]
    fn an_answer_obtained_while_the_focus_moved_is_thrown_away() {
        for (after, reason) in [
            (Some(OTHER), UnknownReason::FocusMoved),
            (None, UnknownReason::NoFocus),
        ] {
            // "Normal" from the probe, and "secure" from the control itself: neither counts.
            let source = FakeSource::answering(&[element(false, 50004)]);
            let inspector = Inspector::new(source.clone());
            let desk = FakeDesk::showing(ControlKind::Other).fronts(&[Some(EDITOR), after]);
            assert_eq!(
                judge(&desk, &inspector, &EDITOR.token(), None, LONG),
                unknown(reason)
            );
            assert_eq!(source.0.asked(), 1);

            let desk = FakeDesk::showing(ControlKind::PasswordEdit).fronts(&[Some(EDITOR), after]);
            assert_eq!(
                judge(&desk, &inspector, &EDITOR.token(), None, LONG),
                unknown(reason)
            );
        }
    }

    #[test]
    fn a_window_of_a_higher_privilege_level_is_not_inspected() {
        for (privilege, reason) in [
            (Privilege::Higher, UnknownReason::Elevated),
            (Privilege::Unknown, UnknownReason::NotInspectable),
        ] {
            let source = FakeSource::answering(&[element(false, 50004)]);
            let inspector = Inspector::new(source.clone());
            let mut desk = FakeDesk::showing(ControlKind::PlainEdit);
            desk.privilege = privilege;
            assert_eq!(
                judge(&desk, &inspector, &EDITOR.token(), None, LONG),
                unknown(reason)
            );
            assert_eq!(desk.controls_read.get(), 0);
            assert_eq!(source.0.asked(), 0);
        }
    }

    #[test]
    fn an_application_that_does_not_answer_in_time_is_a_timeout() {
        let source = FakeSource::default();
        let (step, release) = hang(element(false, 50004));
        source.0.push(step);
        let inspector = Inspector::new(source);
        inspector.wait_open();
        let desk = FakeDesk::showing(ControlKind::Other);

        let started = Instant::now();
        assert_eq!(
            judge(&desk, &inspector, &EDITOR.token(), None, SHORT),
            Judgement::passing(UnknownReason::Timeout)
        );
        let waited = started.elapsed();
        assert!(waited >= SHORT, "{waited:?}");
        assert!(waited < Duration::from_secs(5), "{waited:?}");
        drop(release);
    }

    #[test]
    fn without_time_the_application_is_not_asked() {
        let source = FakeSource::answering(&[element(false, 50004)]);
        let inspector = Inspector::new(source.clone());
        let desk = FakeDesk::showing(ControlKind::Other);
        assert_eq!(
            judge(&desk, &inspector, &EDITOR.token(), None, Duration::ZERO),
            unknown(UnknownReason::Timeout)
        );
        assert_eq!(source.0.asked(), 0);
    }

    /// A question for a change (`again: false`) or a report again, with a wake that says on
    /// `woken` when a late answer arrived.
    #[allow(
        clippy::unnecessary_wraps,
        reason = "the argument of `judge`, beside `None` for no watcher"
    )]
    fn watching(epoch: u64, again: bool, woken: &std::sync::mpsc::Sender<()>) -> Option<Watching> {
        let woken = woken.clone();
        Some(Watching {
            epoch,
            again,
            wake: Some(Box::new(move || {
                let _ = woken.send(());
            })),
        })
    }

    /// The first look of a change times out with `observation` hanging; returns the inspector
    /// once the late answer has arrived and woken the watcher.
    fn late(
        source: &FakeSource,
        desk: &FakeDesk,
        observation: Observation,
    ) -> (Inspector<FakeSource>, std::sync::mpsc::Sender<()>) {
        let (step, release) = hang(observation);
        source.0.push(step);
        let inspector = Inspector::new(source.clone());
        inspector.wait_open();
        let (woken, wakes) = std::sync::mpsc::channel();
        assert_eq!(
            judge(
                desk,
                &inspector,
                &EDITOR.token(),
                watching(3, false, &woken),
                SHORT
            ),
            Judgement::passing(UnknownReason::Timeout)
        );
        release.send(()).expect("the thread still waits");
        wakes
            .recv_timeout(LONG)
            .expect("the arrival wakes the watcher");
        (inspector, woken)
    }

    #[test]
    fn a_slow_application_is_judged_by_its_late_answer_at_once() {
        for (observation, field) in [
            (element(false, 50004), FieldSecurity::Normal),
            (element(true, 50004), FieldSecurity::Secure),
            // An embedded engine's element, provided by the process of the engine's window.
            (from(false, 50004, ENGINE.pid), FieldSecurity::Normal),
        ] {
            let source = FakeSource::default();
            let desk = FakeDesk::with(ENGINE);
            let (inspector, woken) = late(&source, &desk, observation);
            // The watcher reports the window again at once: the late answer is its field's.
            assert_eq!(
                judge(
                    &desk,
                    &inspector,
                    &EDITOR.token(),
                    watching(3, true, &woken),
                    LONG
                ),
                Judgement::settled(field),
                "{observation:?}"
            );
            assert_eq!(source.0.asked(), 1);
        }
    }

    #[test]
    fn a_late_answer_that_waited_is_not_taken_and_a_new_password_field_is_secure() {
        // Finding M1 of the late-answer review: the late "plain field" arrived, the page then
        // turned it into a password field without a focus change, and the next look came
        // after the freshness bound.
        let source = FakeSource::default();
        let desk = FakeDesk::with(ENGINE);
        let (step, release) = hang(element(false, 50004));
        source.0.push(step);
        source.0.push(Step::Answer(element(true, 50004)));
        let inspector = Inspector::new(source.clone()).with_late_fresh(SHORT);
        inspector.wait_open();
        let (woken, wakes) = std::sync::mpsc::channel();
        assert_eq!(
            judge(
                &desk,
                &inspector,
                &EDITOR.token(),
                watching(3, false, &woken),
                SHORT
            ),
            Judgement::passing(UnknownReason::Timeout)
        );
        release.send(()).expect("the thread still waits");
        wakes.recv_timeout(LONG).expect("woken");
        std::thread::sleep(SHORT * 3);
        assert_eq!(
            judge(
                &desk,
                &inspector,
                &EDITOR.token(),
                watching(3, true, &woken),
                LONG
            ),
            Judgement::settled(FieldSecurity::Secure)
        );
        assert_eq!(source.0.asked(), 2);
    }

    #[test]
    fn a_late_answer_is_not_taken_by_a_change_after_a_count_or_without_a_watcher() {
        let (woken, _wakes) = std::sync::mpsc::channel();
        for later in [watching(3, false, &woken), watching(4, true, &woken), None] {
            let label = format!("{:?}", later.as_ref().map(|w| (w.epoch, w.again)));
            let source = FakeSource::default();
            let desk = FakeDesk::with(ENGINE);
            let (inspector, _) = late(&source, &desk, element(false, 50004));
            source.0.push(Step::Answer(element(true, 50004)));
            // The user moved into a password field: the late "plain field" is about the field
            // before and is not taken.
            assert_eq!(
                judge(&desk, &inspector, &EDITOR.token(), later, LONG),
                Judgement::settled(FieldSecurity::Secure),
                "{label}"
            );
            assert_eq!(source.0.asked(), 2, "{label}");
        }
    }

    #[test]
    fn a_late_answer_is_not_taken_for_another_focused_control() {
        // Finding L2 of the late-answer review: the engine's window had the focus and answered
        // late with the unbuilt page; the focus then moved to another control of the same
        // window, not counted yet. Under that control's kind the page would be believed.
        for moved in [
            Control {
                window: 0x1_0000_0A30,
                pid: EDITOR.pid,
                kind: ControlKind::Other,
            },
            Control {
                kind: ControlKind::Other,
                ..ENGINE
            },
            Control {
                window: 0x1_0000_0A30,
                ..ENGINE
            },
        ] {
            let source = FakeSource::default();
            let desk = FakeDesk::with(ENGINE);
            let (inspector, woken) = late(&source, &desk, from(false, 50030, ENGINE.pid));
            source.0.push(Step::Answer(element(true, 50004)));
            desk.control.set(moved);
            assert_eq!(
                judge(
                    &desk,
                    &inspector,
                    &EDITOR.token(),
                    watching(3, true, &woken),
                    LONG
                ),
                Judgement::settled(FieldSecurity::Secure),
                "{moved:?}"
            );
            assert_eq!(source.0.asked(), 2, "{moved:?}");
        }
    }

    /// What one focus change came to when every call takes `call`, with the real limits and
    /// the watcher played as `watch.rs` and `focus.rs` play it (the re-verification's N1): the
    /// first look with `FIRST_LOOK_TIMEOUT`, then for an unknown that may pass a look again on
    /// the budget of `rules::Settle`, made at once when a late answer arrives (and spending one
    /// look, `Settle::spend`) or else after the pause. The pauses themselves are not waited
    /// for: a pause only lets the application finish its call, and the wait for an arrival
    /// below gives it more than that. Returns the last verdict, the questions and the calls.
    fn one_change(call: Duration, observation: Observation) -> (Judgement, u32, u32) {
        use iamb_platform::{FIRST_LOOK_TIMEOUT, SECURE_STATE_TIMEOUT};

        use super::super::rules::Settle;

        let source = FakeSource::default();
        for _ in 0..20 {
            source.0.push(Step::Slow(call, observation));
        }
        let desk = FakeDesk::with(ENGINE);
        let inspector = Inspector::new(source.clone());
        inspector.wait_open();
        let (woken, wakes) = std::sync::mpsc::channel();
        let mut settle = Settle::default();
        settle.event(EDITOR.window);
        let mut judgement = judge(
            &desk,
            &inspector,
            &EDITOR.token(),
            watching(1, false, &woken),
            FIRST_LOOK_TIMEOUT,
        );
        let mut questions = 1;
        while judgement.look_again {
            // `secure_state`: an unknown that may pass starts a pause, if any is left.
            let paused = settle.look_again(EDITOR.window).is_some();
            // The watcher: an arrival reports at once, in the pause's place (`Settle::arrival`);
            // else the pause's timer reports.
            let report = match wakes.recv_timeout(call + Duration::from_millis(700)) {
                Ok(()) => settle.arrival(EDITOR.window, paused),
                Err(_) => paused,
            };
            if !report {
                break;
            }
            questions += 1;
            assert!(questions <= 20, "asked without end");
            judgement = judge(
                &desk,
                &inspector,
                &EDITOR.token(),
                watching(1, true, &woken),
                SECURE_STATE_TIMEOUT,
            );
        }
        (judgement, questions, source.0.asked())
    }

    #[test]
    fn a_slow_application_is_judged_once_by_its_late_answer_with_the_real_limits() {
        // 600 ms: far above the first look (300 ms), far below the call limit (1 s).
        let (judgement, questions, calls) =
            one_change(Duration::from_millis(600), element(false, 50004));
        assert_eq!(judgement, Judgement::settled(FieldSecurity::Normal));
        assert_eq!((questions, calls), (2, 1));
        // A password field the same.
        let (judgement, ..) = one_change(Duration::from_millis(600), element(true, 50004));
        assert_eq!(judgement, Judgement::settled(FieldSecurity::Secure));
    }

    #[test]
    fn a_too_slow_application_settles_unknown_on_the_budget() {
        // 1.6 s: far above the call limit. Every late answer is refused; the window is asked on
        // the watcher's budget only, then stays unknown, without asking back to back for ever.
        let (judgement, questions, calls) =
            one_change(Duration::from_millis(1600), element(false, 50004));
        assert_eq!(
            judgement.field,
            FieldSecurity::Unknown(UnknownReason::Timeout)
        );
        let budget = u32::try_from(super::super::rules::LOOK_AGAIN_MS.len()).expect("small");
        assert!(questions <= 1 + budget, "{questions} questions");
        assert!(
            calls <= questions,
            "{calls} calls for {questions} questions"
        );
    }

    #[test]
    fn an_element_found_inside_is_believed_only_from_a_process_on_the_control_line() {
        use super::super::classify::{Detail, Framework};
        // The text field of a page, found by looking inside the window in front.
        let found = |process| Observation::Element {
            password: false,
            control_type: 50004,
            process,
            detail: Detail {
                has_focus: true,
                window_root: false,
                framework: Framework::Chrome,
                inside: true,
            },
        };
        let normal = Judgement::settled(FieldSecurity::Normal);
        let elsewhere = Judgement::passing(UnknownReason::NotInspectable);
        for (process, inner, beside, expected) in [
            // The window's process, the engine window's, one with a window on its line.
            (EDITOR.pid, vec![], vec![], normal),
            (ENGINE.pid, vec![], vec![], normal),
            (60, vec![60], vec![], normal),
            // A process with a window elsewhere in the window (a pane beside the page), or none.
            (60, vec![], vec![60], elsewhere),
            (0, vec![], vec![], elsewhere),
            // The engine drawing into the window without a window of its own (the real-machine
            // data of WhatsApp for Windows): its process owns no window inside.
            (70, vec![], vec![], normal),
        ] {
            let source = FakeSource::answering(&[found(process)]);
            let mut desk = FakeDesk::with(ENGINE);
            desk.inner = inner;
            desk.beside = beside;
            let inspector = Inspector::new(source);
            inspector.wait_open();
            assert_eq!(
                judge(&desk, &inspector, &EDITOR.token(), None, LONG),
                expected,
                "process {process}"
            );
        }
        // The same element named by the system as focused needs no such test.
        let named = Observation::Element {
            password: false,
            control_type: 50004,
            process: 60,
            detail: Detail::NONE,
        };
        let inspector = Inspector::new(FakeSource::answering(&[named]));
        inspector.wait_open();
        assert_eq!(
            judge(
                &FakeDesk::with(ENGINE),
                &inspector,
                &EDITOR.token(),
                None,
                LONG
            ),
            normal
        );
    }

    #[test]
    fn a_process_without_a_window_is_believed_only_for_the_engines_element_in_its_window() {
        use super::super::classify::Detail;
        let element = |password, framework| Observation::Element {
            password,
            control_type: 50004,
            process: 70,
            detail: Detail {
                has_focus: true,
                window_root: false,
                framework,
                inside: true,
            },
        };
        let found = |framework| element(false, framework);
        let judged = |control: Control, observation| {
            let inspector = Inspector::new(FakeSource::answering(&[observation]));
            inspector.wait_open();
            judge(
                &FakeDesk::with(control),
                &inspector,
                &EDITOR.token(),
                None,
                LONG,
            )
        };
        let elsewhere = Judgement::passing(UnknownReason::NotInspectable);
        assert_eq!(
            judged(ENGINE, found(Framework::Chrome)),
            Judgement::settled(FieldSecurity::Normal)
        );
        // Not the engine's framework: a toolkit's element from a process with no window.
        assert_eq!(judged(ENGINE, found(Framework::Xaml)), elsewhere);
        // Not an engine's window: the rule is for engines only.
        let other = Control {
            kind: ControlKind::Other,
            ..ENGINE
        };
        assert_eq!(judged(other, found(Framework::Chrome)), elsewhere);
        // A password field found that way is settled as one.
        let password = element(true, Framework::Chrome);
        assert_eq!(
            judged(ENGINE, password),
            Judgement::settled(FieldSecurity::Secure)
        );
    }

    #[test]
    fn a_fast_application_is_judged_at_the_first_look() {
        let (judgement, questions, calls) =
            one_change(Duration::from_millis(20), element(false, 50004));
        assert_eq!(judgement, Judgement::settled(FieldSecurity::Normal));
        assert_eq!((questions, calls), (1, 1));
    }

    /// A focused custom element of the engine's framework, provided by `process`.
    fn custom_from(process: u32) -> Observation {
        use super::super::classify::{Detail, Framework, control_type};
        Observation::Element {
            password: false,
            control_type: control_type::CUSTOM,
            process,
            detail: Detail {
                has_focus: true,
                window_root: false,
                framework: Framework::Chrome,
                inside: false,
            },
        }
    }

    #[test]
    fn a_timeout_between_two_custom_looks_keeps_the_first_and_another_process_voids_it() {
        // The second re-verification's N4: custom, then a look that times out (the same look
        // still waiting), then its late answer, custom: that is the second look, believed.
        let custom = custom_from(ENGINE.pid);
        let source = FakeSource::answering(&[custom]);
        let (step, release) = hang(custom);
        source.0.push(step);
        let desk = FakeDesk::with(ENGINE);
        let inspector = Inspector::new(source.clone());
        inspector.wait_open();
        let (woken, wakes) = std::sync::mpsc::channel();
        let look = |again, limit| {
            judge(
                &desk,
                &inspector,
                &EDITOR.token(),
                watching(3, again, &woken),
                limit,
            )
        };
        assert_eq!(
            look(false, LONG),
            Judgement::passing(UnknownReason::NotInspectable)
        );
        assert_eq!(
            look(true, SHORT),
            Judgement::passing(UnknownReason::Timeout)
        );
        release.send(()).expect("the thread still waits");
        wakes
            .recv_timeout(LONG)
            .expect("the arrival wakes the watcher");
        assert_eq!(look(true, LONG), Judgement::settled(FieldSecurity::Normal));

        // The re-verification's N2: a late answer from a process off the control's line, in
        // between, is evidence that the focus was elsewhere: the next custom answer is a first
        // look again.
        let source = FakeSource::answering(&[custom]);
        let (step, release) = hang(custom_from(77));
        source.0.push(step);
        source.0.push(Step::Answer(custom));
        source.0.push(Step::Answer(custom));
        let inspector = Inspector::new(source.clone());
        inspector.wait_open();
        let look = |again, limit| {
            judge(
                &desk,
                &inspector,
                &EDITOR.token(),
                watching(3, again, &woken),
                limit,
            )
        };
        assert_eq!(
            look(false, LONG),
            Judgement::passing(UnknownReason::NotInspectable)
        );
        assert_eq!(
            look(true, SHORT),
            Judgement::passing(UnknownReason::Timeout)
        );
        release.send(()).expect("the thread still waits");
        wakes
            .recv_timeout(LONG)
            .expect("the arrival wakes the watcher");
        assert_eq!(
            look(true, LONG),
            Judgement::passing(UnknownReason::NotInspectable),
            "refused by its process"
        );
        assert_eq!(
            look(true, LONG),
            Judgement::passing(UnknownReason::NotInspectable),
            "a first look again"
        );
        assert_eq!(look(true, LONG), Judgement::settled(FieldSecurity::Normal));
    }

    #[test]
    fn a_custom_editor_of_a_slow_application_is_believed_within_the_budget() {
        // The second re-verification's N4, with the real limits: calls of 200 ms (slower than
        // a look again, quicker than the first look) and of 400 ms (slower than both).
        let budget = u32::try_from(super::super::rules::LOOK_AGAIN_MS.len()).expect("small");
        for call in [Duration::from_millis(200), Duration::from_millis(400)] {
            let (judgement, questions, calls) = one_change(call, custom_from(ENGINE.pid));
            assert_eq!(
                judgement,
                Judgement::settled(FieldSecurity::Normal),
                "{call:?}"
            );
            assert!(questions <= 1 + budget, "{call:?}: {questions} questions");
            assert!(calls <= questions, "{call:?}: {calls} calls");
            // A password element in the same setup is secure.
            let Observation::Element {
                control_type,
                process,
                detail,
                ..
            } = custom_from(ENGINE.pid)
            else {
                unreachable!("an element");
            };
            let password = Observation::Element {
                password: true,
                control_type,
                process,
                detail,
            };
            let (judgement, questions, _) = one_change(call, password);
            assert_eq!(
                judgement,
                Judgement::settled(FieldSecurity::Secure),
                "{call:?}"
            );
            assert!(questions <= 1 + budget, "{call:?}: {questions} questions");
        }
    }

    #[test]
    fn a_focused_custom_element_of_the_engine_is_believed_at_the_second_look_only() {
        use super::super::classify::{Detail, Framework, control_type};
        // The cached-probe review's M1: the first custom answer for a subject is looked at
        // again; the same answer at the watcher's look again settles.
        let custom = Observation::Element {
            password: false,
            control_type: control_type::CUSTOM,
            process: ENGINE.pid,
            detail: Detail {
                has_focus: true,
                window_root: false,
                framework: Framework::Chrome,
                inside: false,
            },
        };
        let (woken, _wakes) = std::sync::mpsc::channel();
        let desk = FakeDesk::with(ENGINE);
        let source = FakeSource::answering(&[custom; 6]);
        let inspector = Inspector::new(source.clone());
        let look = |epoch, again| {
            judge(
                &desk,
                &inspector,
                &EDITOR.token(),
                watching(epoch, again, &woken),
                LONG,
            )
        };
        assert_eq!(
            look(3, false),
            Judgement::passing(UnknownReason::NotInspectable),
            "the first look"
        );
        assert_eq!(
            look(3, true),
            Judgement::settled(FieldSecurity::Normal),
            "the look again"
        );
        // After a counted change it starts again.
        assert_eq!(
            look(4, false),
            Judgement::passing(UnknownReason::NotInspectable)
        );
        // A question that is not a look again (a re-judge) does not settle it.
        assert_eq!(
            look(4, false),
            Judgement::passing(UnknownReason::NotInspectable)
        );
        // Without a watcher, never.
        assert_eq!(
            judge(&desk, &inspector, &EDITOR.token(), None, LONG),
            Judgement::passing(UnknownReason::NotInspectable)
        );
        assert_eq!(
            judge(&desk, &inspector, &EDITOR.token(), None, LONG),
            Judgement::passing(UnknownReason::NotInspectable)
        );
    }

    #[test]
    fn a_late_answer_from_another_process_with_a_window_inside_is_believed() {
        // The page's process of a web view need not be the one that owns the focused control:
        // one that owns a window on the focused control's line is accepted (and the fake desk's
        // `inner` stands for those; the real line is tested on Windows, `os_tests`).
        let source = FakeSource::default();
        let mut desk = FakeDesk::with(ENGINE);
        desk.inner = vec![77];
        let (inspector, woken) = late(&source, &desk, from(false, 50004, 77));
        assert_eq!(
            judge(
                &desk,
                &inspector,
                &EDITOR.token(),
                watching(3, true, &woken),
                LONG
            ),
            Judgement::settled(FieldSecurity::Normal)
        );
    }

    #[test]
    fn a_late_answer_about_an_element_of_another_process_is_not_believed() {
        // Finding L4 of the late-answer review.
        let source = FakeSource::default();
        let desk = FakeDesk::with(ENGINE);
        let (inspector, woken) = late(&source, &desk, from(false, 50004, 77));
        assert_eq!(
            judge(
                &desk,
                &inspector,
                &EDITOR.token(),
                watching(3, true, &woken),
                LONG
            ),
            Judgement::passing(UnknownReason::NotInspectable)
        );
        assert_eq!(source.0.asked(), 1);
    }

    #[test]
    fn a_late_answer_for_a_window_no_longer_in_front_is_never_taken() {
        let source = FakeSource::default();
        let desk = FakeDesk::with(ENGINE);
        let (inspector, woken) = late(&source, &desk, element(false, 50004));
        let desk = FakeDesk::with(ENGINE).fronts(&[Some(OTHER)]);
        assert_eq!(
            judge(
                &desk,
                &inspector,
                &EDITOR.token(),
                watching(3, true, &woken),
                LONG
            ),
            unknown(UnknownReason::FocusMoved)
        );
    }

    #[test]
    fn a_probe_that_cannot_be_opened_is_not_normal() {
        let source = FakeSource::answering(&[element(false, 50004)]);
        *source.0.refuse_open.lock().expect("not poisoned") = true;
        let inspector = Inspector::new(source);
        let desk = FakeDesk::showing(ControlKind::Other);
        assert_eq!(
            judge(&desk, &inspector, &EDITOR.token(), None, LONG),
            Judgement::passing(UnknownReason::NotInspectable)
        );
    }
}
