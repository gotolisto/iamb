//! Unit tests of the engine API beyond the scripted sessions: the snapshot, `dry_run`, the
//! state accessors and the small public types.

#[path = "../../iamb-testkit/src/env.rs"]
#[allow(
    dead_code,
    reason = "shared with the testkit crate; not every helper is used here"
)]
mod env;

use env::FakeEnv;
use iamb_core::engine::{
    Action, AppId, BoundaryKind, Diagnostic, Engine, EngineSettings, Environment, Event,
    ExclusionReason, ExpansionId, FormSessionId, InjectionState, Reason, SecureState, Snapshot,
    SuspendReason, dry_run,
};
use iamb_core::matcher::Delimiters;
use iamb_core::model::{Abbreviation, Id, Snippet, SyncMeta, Timestamp, Trigger};
use iamb_core::sensitive::Sensitive;
use iamb_core::template::{ErrorKind, FormValues, SnippetSource};

fn id(n: u8) -> Id {
    Id::from_bytes([n; 16])
}

fn snippet(n: u8, abbr: &str, body: &str) -> Snippet {
    Snippet::new_defaults(
        SyncMeta::new(id(n), Timestamp(0)),
        id(0),
        Abbreviation::new(abbr).expect("abbreviation"),
        "",
        body,
        None,
    )
}

fn texts(actions: &[Action]) -> String {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::TypeText { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn snapshot_reference_and_matchable_sets() {
    let mut deleted = snippet(9, "gone", "x");
    deleted.meta.deleted_at = Some(Timestamp(1));
    let mut disabled = snippet(3, "off", "disabled body");
    disabled.enabled = false;
    let mut disabled_bad = snippet(8, "offbad", "{time fmt=\"%Q\"}");
    disabled_bad.enabled = false;
    let snapshot = Snapshot::build(
        [
            snippet(1, "BRB", "first"),
            snippet(2, "brb", "loser"),
            disabled,
            disabled_bad,
            snippet(4, "bad", "{date"),
            snippet(1, "again", "same id twice"),
            deleted,
            snippet(5, "οδος", "final sigma"),
            snippet(6, "οδοσ", "medial sigma"),
            snippet(7, "a", "short"),
        ],
        EngineSettings::default(),
    );
    assert_eq!(snapshot.len(), 8);
    assert!(!snapshot.is_empty());
    assert!(
        snapshot.snippet(id(9)).is_none(),
        "deleted snippets are skipped"
    );
    assert_eq!(
        snapshot.snippet(id(1)).map(|s| s.body.as_str()),
        Some("first"),
        "a repeated id keeps the first"
    );
    assert!(
        snapshot.snippet(id(2)).is_some(),
        "losers stay in the reference set"
    );
    assert!(
        snapshot.compiled(id(2)).is_none(),
        "losers are not compiled"
    );
    assert!(matches!(snapshot.compiled(id(3)), Some(Ok(_))));
    assert!(matches!(snapshot.compiled(id(8)), Some(Err(_))));
    assert!(snapshot.compiled(id(99)).is_none());

    let reasons: Vec<(Id, String)> = snapshot
        .excluded()
        .iter()
        .map(|e| {
            let r = match &e.reason {
                ExclusionReason::Duplicate { kept } => format!("dup of {:?}", kept.as_bytes()[0]),
                ExclusionReason::Template(t) => t.code().to_owned(),
            };
            (e.snippet, r)
        })
        .collect();
    assert_eq!(
        reasons,
        // The sigma pair has one fold key (review 1.9 finding 12), so it is a loser listed in
        // input order, before template errors.
        vec![
            (id(2), "dup of 1".to_owned()),
            (id(6), "dup of 5".to_owned()),
            (id(4), "E_UNCLOSED_MACRO".to_owned()),
        ]
    );
    // The matchable set: BRB, οδος, a.
    assert_eq!(snapshot.matcher().len(), 3);

    // {snippet} lookups: case-sensitive, losers never resolve, disabled ones do.
    assert_eq!(snapshot.body("BRB"), Some("first"));
    assert_eq!(snapshot.body("brb"), None);
    assert_eq!(snapshot.body("Brb"), None);
    assert_eq!(snapshot.body("off"), Some("disabled body"));
    assert_eq!(snapshot.body("missing"), None);

    let debug = format!("{snapshot:?}");
    assert!(debug.contains("snippets: 8"), "{debug}");
    assert!(Snapshot::default().is_empty());
    assert_eq!(snapshot.settings(), &EngineSettings::default());
}

#[test]
fn snapshot_reports_shadowing() {
    let mut ad = snippet(1, "ad", "advert");
    ad.trigger = Trigger::Immediate;
    let snapshot = Snapshot::build(
        [ad, snippet(2, "add", "address")],
        EngineSettings::default(),
    );
    let shadowed = snapshot.shadowed();
    assert_eq!(shadowed.len(), 1);
    assert_eq!((shadowed[0].by, shadowed[0].hidden), (id(1), id(2)));
}

#[test]
fn snapshot_is_cheap_to_clone() {
    let a = Snapshot::build([snippet(1, "brb", "x")], EngineSettings::default());
    let b = a.clone();
    assert!(std::ptr::eq(a.matcher(), b.matcher()));
}

#[test]
fn dry_run_expands_every_abbreviation() {
    let snapshot = Snapshot::build(
        [
            snippet(1, "brb", "be right back"),
            snippet(2, "omw", "on my way"),
            snippet(3, "dear", r#"Dear {field name="Name"},"#),
        ],
        EngineSettings::default(),
    );
    let env = FakeEnv::default();
    let actions = dry_run(&snapshot, "brb omw.", &env, None);
    assert_eq!(texts(&actions), "be right back on my way.");
    assert_eq!(
        actions
            .iter()
            .filter(|a| matches!(a, Action::Expanded { .. }))
            .count(),
        2
    );

    let values: FormValues = [("Name", "Kim")].into_iter().collect();
    let actions = dry_run(&snapshot, "dear brb ", &env, Some(&values));
    assert!(matches!(actions[0], Action::ShowForm { .. }));
    assert_eq!(texts(&actions), "Dear Kim, be right back ");

    // Without values the form stays open and later matches are dropped.
    let actions = dry_run(&snapshot, "dear brb ", &env, None);
    assert_eq!(actions.len(), 2);
    assert!(matches!(actions[0], Action::ShowForm { .. }));
    assert!(matches!(
        &actions[1],
        Action::Diagnostic(Diagnostic { reason: Reason::FormOpen, snippet: Some(s), .. }) if *s == id(1)
    ));

    assert!(dry_run(&snapshot, "", &env, None).is_empty());
}

#[test]
fn environment_is_read_once_per_expansion() {
    let snapshot = Snapshot::build(
        [
            snippet(1, "c", "{clipboard}{clipboard} {date}{time}"),
            snippet(2, "p", "plain"),
        ],
        EngineSettings::default(),
    );
    let env = FakeEnv::default().with_clipboard("x");
    let actions = dry_run(&snapshot, "c p ", &env, None);
    assert_eq!(texts(&actions), "xx 2026-03-1814:05 plain ");
    assert_eq!(env.now_calls(), 2);
    assert_eq!(env.clipboard_calls(), 1);
}

#[test]
fn engine_state_accessors() {
    let snapshot = Snapshot::build(
        [
            snippet(1, "brb", "be right back"),
            snippet(2, "dear", r#"Dear {field name="Name"},"#),
        ],
        EngineSettings::default(),
    );
    let env = FakeEnv::default();
    let mut engine = Engine::new(snapshot);
    assert!(engine.is_suspended());
    assert_eq!(engine.injection_state(), InjectionState::Idle);
    assert_eq!(engine.snapshot().len(), 2);
    engine.handle(Event::SecureState(SecureState::Normal), &env);
    assert!(!engine.is_suspended());

    let mut out = Vec::new();
    for ch in "brb ".chars() {
        out.extend(engine.handle(Event::char(ch, 0), &env));
    }
    let Some(Action::Expanded { expansion, .. }) = out.last().cloned() else {
        panic!("no expansion: {out:?}");
    };
    assert_eq!(engine.injection_state(), InjectionState::Pending(expansion));
    engine.handle(Event::InjectionStarted { expansion, seq: 9 }, &env);
    assert_eq!(
        engine.injection_state(),
        InjectionState::Injecting(expansion)
    );
    engine.handle(Event::InjectionFinished { expansion, seq: 10 }, &env);
    assert_eq!(engine.injection_state(), InjectionState::Idle);

    let shown = engine.handle(Event::ExpandRequest { snippet: id(2) }, &env);
    let Some(Action::ShowForm { session, .. }) = shown.first() else {
        panic!("no form");
    };
    let session = *session;
    assert_eq!(engine.open_form(), Some(session));
    assert!(!engine.remembers_form_values(id(2)));
    let values: FormValues = [("Name", "Kim")].into_iter().collect();
    engine.handle(
        Event::FormSubmitted {
            session,
            values: Sensitive::new(values),
        },
        &env,
    );
    assert!(engine.remembers_form_values(id(2)));
    engine.forget_form_values();
    assert!(!engine.remembers_form_values(id(2)));
    assert!(format!("{engine:?}").contains("Engine"));
}

#[test]
fn an_abandoned_form_closes_its_session_and_keeps_its_values() {
    let snapshot = Snapshot::build(
        [
            snippet(1, "brb", "be right back"),
            snippet(2, "dear", r#"Dear {field name="Name"},"#),
        ],
        EngineSettings::default(),
    );
    let env = FakeEnv::default();
    let mut engine = Engine::new(snapshot);
    engine.handle(Event::SecureState(SecureState::Normal), &env);
    let shown = engine.handle(Event::ExpandRequest { snippet: id(2) }, &env);
    let Some(Action::ShowForm { session, .. }) = shown.first() else {
        panic!("no form");
    };
    let session = *session;
    let values = || Sensitive::new([("Name", "Kim")].into_iter().collect::<FormValues>());
    // Another session is not the open one: nothing changes.
    let other = FormSessionId::from_raw(session.raw() + 1);
    assert_eq!(engine.abandon_form(other, values()), None);
    assert_eq!(engine.open_form(), Some(session));
    // The open one ends, typing nothing, and its values are kept for a reopen.
    assert_eq!(engine.abandon_form(session, values()), Some(id(2)));
    assert_eq!(engine.open_form(), None);
    assert!(engine.remembers_form_values(id(2)));
    let mut out = Vec::new();
    for ch in "brb ".chars() {
        out.extend(engine.handle(Event::char(ch, 0), &env));
    }
    assert!(
        matches!(out.last(), Some(Action::Expanded { .. })),
        "typed matches expand again: {out:?}"
    );
    assert_eq!(engine.abandon_form(session, values()), None, "once");
}

#[test]
fn custom_delimiters_and_sentinel_guard() {
    // NUL is a delimiter here, so no placeholder is pushed after an expansion.
    let settings = EngineSettings {
        delimiters: Delimiters::new([' ', '\0']),
        ..EngineSettings::default()
    };
    let mut zz = snippet(1, "zz", "foo");
    zz.trigger = Trigger::Immediate;
    let snapshot = Snapshot::build([zz], settings);
    let env = FakeEnv::default();
    let mut engine = Engine::new(snapshot);
    engine.handle(Event::SecureState(SecureState::Normal), &env);
    engine.handle(Event::char('z', 0), &env);
    let out = engine.handle(Event::char('z', 1), &env);
    assert!(matches!(out.last(), Some(Action::Expanded { .. })));
    assert_eq!(engine.buffered_len(), 0);
}

#[test]
fn small_types() {
    assert_eq!(BoundaryKind::Enter.as_delimiter(), Some('\n'));
    assert_eq!(BoundaryKind::Tab.as_delimiter(), Some('\t'));
    assert_eq!(BoundaryKind::Click.as_delimiter(), None);
    assert_eq!(FormSessionId::from_raw(7).raw(), 7);
    assert_eq!(ExpansionId::from_raw(8).raw(), 8);

    let reasons = [
        (Reason::Template(ErrorKind::DateRange), "E_DATE_RANGE"),
        (Reason::FormOpen, "form_open"),
        (Reason::UnknownFormSession, "unknown_form_session"),
        (Reason::NoLastForm, "no_last_form"),
        (Reason::UnknownSnippet, "unknown_snippet"),
        (Reason::InjectionBusy, "injection_busy"),
        (Reason::TypedDuringInjection, "typed_during_injection"),
        (Reason::InjectionCancelled, "injection_cancelled"),
        (
            Reason::UnexpectedInjectionEvent,
            "unexpected_injection_event",
        ),
        (
            Reason::Suspended(SuspendReason::SecureField),
            "suspended_secure_field",
        ),
        (
            Reason::Suspended(SuspendReason::ExcludedApp),
            "suspended_excluded_app",
        ),
        (
            Reason::Suspended(SuspendReason::UnknownFocus),
            "suspended_unknown_focus",
        ),
        (
            Reason::Suspended(SuspendReason::OwnWindow),
            "suspended_own_window",
        ),
        (
            Reason::Suspended(SuspendReason::Composing),
            "suspended_composing",
        ),
        (
            Reason::RefusedSuspended(SuspendReason::SecureField),
            "refused_secure_field",
        ),
        (
            Reason::RefusedSuspended(SuspendReason::ExcludedApp),
            "refused_excluded_app",
        ),
        (
            Reason::RefusedSuspended(SuspendReason::UnknownFocus),
            "refused_unknown_focus",
        ),
        (
            Reason::RefusedSuspended(SuspendReason::OwnWindow),
            "refused_own_window",
        ),
        (
            Reason::RefusedSuspended(SuspendReason::Composing),
            "refused_composing",
        ),
        (
            Reason::RefusedNotPasswordField,
            "refused_not_password_field",
        ),
        (Reason::RequestCancelled, "request_cancelled"),
        (Reason::NotADelimiter, "not_a_delimiter"),
    ];
    assert_eq!(SuspendReason::of(SecureState::Normal), None);
    assert_eq!(
        SuspendReason::of(SecureState::OwnWindow),
        Some(SuspendReason::OwnWindow)
    );
    for (reason, code) in reasons {
        assert_eq!(reason.code(), code);
        assert_eq!(reason.to_string(), code);
    }
    let d = Diagnostic::new(Reason::FormOpen)
        .with_snippet(id(1))
        .with_expansion(ExpansionId::from_raw(2));
    assert_eq!(d.snippet, Some(id(1)));
    assert_eq!(d.expansion, Some(ExpansionId::from_raw(2)));
    assert_eq!(d.app, None);

    let s: Sensitive<String> = String::from("x").into();
    assert_eq!(s.clone().into_inner(), "x");
    assert!(Sensitive::<String>::default().expose().is_empty());
    assert!(s == Sensitive::new(String::from("x")));
    assert_eq!(AppId("a".into()), AppId("a".into()));

    for action in [
        Action::DeleteBack(1),
        Action::MoveCaretBack(2),
        Action::Wait(3),
        Action::TypePassword { password: id(4) },
        Action::PressKey {
            key: iamb_core::template::KeyName::Tab,
            shift: true,
            times: 2,
        },
    ] {
        assert!(!format!("{action:?}").is_empty());
    }
}

#[test]
fn fake_env_counts_calls() {
    let env = FakeEnv::default();
    assert_eq!(env.clipboard_text(), None);
    env.set_clipboard(Some("c".into()));
    assert_eq!(env.clipboard_text().as_deref(), Some("c"));
    let _ = env.now();
    assert_eq!((env.now_calls(), env.clipboard_calls()), (1, 2));
}

#[test]
fn palette_expansion_while_suspended_leaves_the_buffer_empty() {
    // Found by the property test: the placeholder for "a letter precedes the caret" must not be
    // pushed while suspended, when the buffer has to stay empty.
    let snapshot = Snapshot::build([snippet(1, "w", "word")], EngineSettings::default());
    let env = FakeEnv::default();
    // A palette pick runs while paused (in a normal field), and typing stays suspended.
    let mut engine = Engine::new(snapshot);
    engine.handle(Event::SecureState(SecureState::Normal), &env);
    engine.handle(Event::Paused(true), &env);
    assert!(engine.is_suspended());
    let out = engine.handle(Event::ExpandRequest { snippet: id(1) }, &env);
    assert_eq!(texts(&out), "word");
    assert_eq!(engine.buffered_len(), 0);
    engine.handle(Event::char('x', 0), &env);
    assert_eq!(engine.buffered_len(), 0);
}

/// Review 1.9 finding 5: before the first verdict an explicit request is held, not run.
#[test]
fn explicit_request_before_the_first_verdict_is_held() {
    let snapshot = Snapshot::build([snippet(1, "w", "word")], EngineSettings::default());
    let env = FakeEnv::default();
    let mut engine = Engine::new(snapshot);
    assert!(
        engine
            .handle(Event::ExpandRequest { snippet: id(1) }, &env)
            .is_empty()
    );
    assert!(engine.holds_request());
    let out = engine.handle(Event::SecureState(SecureState::Normal), &env);
    assert_eq!(texts(&out), "word");
    assert!(!engine.holds_request());
}

/// Review 1.9 finding 4: a snippet that parses but fails to resolve stays matchable; typing it
/// reports the resolve error, deletes nothing, and a shorter abbreviation cannot fire instead.
#[test]
fn typed_resolve_error_is_reported_not_skipped() {
    let mut shorter = snippet(2, "ost", "SHORTER");
    shorter.word_start = false;
    let snapshot = Snapshot::build(
        [
            snippet(1, "lost", "{snippet abbr=\"nowhere\"}"),
            shorter,
            snippet(3, "conf", "{field name=a}{field name=a type=area}"),
            snippet(4, "deep", "{snippet abbr=deep}"),
        ],
        EngineSettings::default(),
    );
    assert!(snapshot.excluded().is_empty());
    let env = FakeEnv::default();
    for (typed, code, n) in [
        ("lost ", ErrorKind::SnippetNotFound, 1),
        ("conf ", ErrorKind::FieldConflict, 3),
        ("deep ", ErrorKind::SnippetCycle, 4),
    ] {
        let out = dry_run(&snapshot, typed, &env, None);
        assert_eq!(
            out,
            [Action::Diagnostic(
                Diagnostic::new(Reason::Template(code)).with_snippet(id(n))
            )],
            "{typed}"
        );
    }
}

#[test]
fn enter_or_tab_after_an_abbreviation_is_named_not_expanded() {
    let mut imm = snippet(2, ";sig", "Kind regards");
    imm.trigger = Trigger::Immediate;
    let snapshot = Snapshot::build(
        [snippet(1, "brb", "be right back"), imm],
        EngineSettings::default(),
    );
    let env = FakeEnv::default();
    let mut engine = Engine::new(snapshot);
    engine.handle(Event::SecureState(SecureState::Normal), &env);
    for (i, c) in "brb".chars().enumerate() {
        assert!(engine.handle(Event::char(c, i as u64), &env).is_empty());
    }
    for kind in [BoundaryKind::Enter, BoundaryKind::Tab] {
        let out = engine.handle(Event::Boundary { kind, seq: 9 }, &env);
        if kind == BoundaryKind::Enter {
            assert_eq!(
                out,
                vec![Action::Diagnostic(
                    Diagnostic::new(Reason::NotADelimiter).with_snippet(id(1))
                )]
            );
        } else {
            // The buffer was cleared by the Enter: nothing to name.
            assert!(out.is_empty());
        }
        assert_eq!(engine.buffered_len(), 0);
    }
    // Other boundaries, and Enter after text that is no abbreviation, say nothing.
    for c in "brb".chars() {
        engine.handle(Event::char(c, 20), &env);
    }
    let out = engine.handle(
        Event::Boundary {
            kind: BoundaryKind::Arrow,
            seq: 21,
        },
        &env,
    );
    assert!(out.is_empty());
    for c in "xyz".chars() {
        engine.handle(Event::char(c, 22), &env);
    }
    let out = engine.handle(
        Event::Boundary {
            kind: BoundaryKind::Tab,
            seq: 23,
        },
        &env,
    );
    assert!(out.is_empty());

    // When the user made Enter a delimiter, it expands instead.
    let settings = EngineSettings {
        delimiters: Delimiters::new([' ', '\n']),
        ..EngineSettings::default()
    };
    let mut engine = Engine::new(Snapshot::build(
        [snippet(1, "brb", "be right back")],
        settings,
    ));
    engine.handle(Event::SecureState(SecureState::Normal), &env);
    for c in "brb".chars() {
        engine.handle(Event::char(c, 30), &env);
    }
    let out = engine.handle(
        Event::Boundary {
            kind: BoundaryKind::Enter,
            seq: 31,
        },
        &env,
    );
    assert!(matches!(out.last(), Some(Action::Expanded { .. })));
}

#[test]
fn an_unsaved_abbreviation_is_checked_against_the_matchable_set() {
    let mut ad = snippet(1, "ad", "advert");
    ad.trigger = Trigger::Immediate;
    let snapshot = Snapshot::build(
        [ad, snippet(2, "address", "x"), snippet(3, "brb", "y")],
        EngineSettings::default(),
    );
    let m = snapshot.matcher();
    // A delimiter-mode "add" is hidden by the immediate "ad" and hides nothing.
    assert_eq!(
        m.shadowing_of("add", Trigger::Delimiter, None),
        (vec![], vec![id(1)])
    );
    // An immediate "addr" would hide "address", and is hidden by "ad".
    assert_eq!(
        m.shadowing_of("ADDR", Trigger::Immediate, None),
        (vec![id(2)], vec![id(1)])
    );
    // The snippet being edited is left out.
    assert_eq!(
        m.shadowing_of("a", Trigger::Immediate, Some(id(2))),
        (vec![id(1)], vec![])
    );
    assert_eq!(
        m.shadowing_of("brb", Trigger::Immediate, None),
        (vec![], vec![])
    );
}

fn password(n: u8, any_field: bool) -> Event {
    Event::PasswordRequest {
        password: id(n),
        any_field,
    }
}

fn codes(actions: &[Action]) -> Vec<&'static str> {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::Diagnostic(d) => Some(d.reason.code()),
            _ => None,
        })
        .collect()
}

/// ADR-0032: a password is typed in a secure field, the one place a snippet never is.
#[test]
fn a_password_is_typed_in_a_password_field() {
    let env = FakeEnv::default();
    let mut engine = Engine::new(Snapshot::build([], EngineSettings::default()));
    engine.handle(Event::FocusChanged(AppId("chrome".into())), &env);
    engine.handle(Event::SecureState(SecureState::Secure), &env);
    let out = engine.handle(password(7, false), &env);
    let Some(Action::Expanded {
        expansion,
        snippet,
        chars_saved,
    }) = out.last().cloned()
    else {
        panic!("no expansion: {out:?}");
    };
    assert_eq!(out[0], Action::TypePassword { password: id(7) });
    assert_eq!(out.len(), 2);
    assert_eq!((snippet, chars_saved), (id(7), 0));
    assert_eq!(engine.injection_state(), InjectionState::Pending(expansion));
    assert_eq!(engine.buffered_len(), 0);
    engine.handle(Event::InjectionStarted { expansion, seq: 1 }, &env);
    assert!(
        engine
            .handle(Event::InjectionFinished { expansion, seq: 2 }, &env)
            .is_empty()
    );
    assert_eq!(engine.injection_state(), InjectionState::Idle);
}

/// ADR-0032: an ordinary field takes a password only when the user allowed it; every other
/// verdict refuses it as it refuses a snippet.
#[test]
fn a_password_is_refused_outside_a_password_field() {
    let env = FakeEnv::default();
    let cases = [
        (
            SecureState::Normal,
            false,
            Some("refused_not_password_field"),
        ),
        (SecureState::Normal, true, None),
        (SecureState::Unknown, true, Some("refused_unknown_focus")),
        (SecureState::Excluded, true, Some("refused_excluded_app")),
        (SecureState::OwnWindow, true, Some("refused_own_window")),
    ];
    for (state, any_field, refused) in cases {
        let mut engine = Engine::new(Snapshot::build([], EngineSettings::default()));
        engine.handle(Event::SecureState(state), &env);
        let out = engine.handle(password(3, any_field), &env);
        match refused {
            Some(code) => {
                assert_eq!(codes(&out), [code], "{state:?} {any_field}");
                assert!(
                    !out.iter().any(|a| matches!(a, Action::TypePassword { .. })),
                    "{state:?}"
                );
                let Some(Action::Diagnostic(d)) = out.first() else {
                    panic!("{out:?}");
                };
                assert_eq!(d.snippet, Some(id(3)));
            }
            None => assert_eq!(out[0], Action::TypePassword { password: id(3) }),
        }
    }
    let mut engine = Engine::new(Snapshot::build([], EngineSettings::default()));
    engine.handle(Event::SecureState(SecureState::Secure), &env);
    engine.handle(Event::Composing(true), &env);
    assert_eq!(
        codes(&engine.handle(password(3, true), &env)),
        ["refused_composing"]
    );
}

/// ADR-0032: a password waits for the verdict like a palette pick, and a focus change to
/// another application cancels it.
#[test]
fn a_password_waits_for_the_verdict_and_follows_its_application() {
    let env = FakeEnv::default();
    let mut engine = Engine::new(Snapshot::build([], EngineSettings::default()));
    engine.handle(Event::FocusChanged(AppId("app".into())), &env);
    assert!(engine.handle(password(5, false), &env).is_empty());
    assert!(engine.holds_request());
    let out = engine.handle(Event::SecureState(SecureState::Secure), &env);
    assert!(out.contains(&Action::TypePassword { password: id(5) }));

    let mut engine = Engine::new(Snapshot::build([], EngineSettings::default()));
    engine.handle(Event::FocusChanged(AppId("app".into())), &env);
    engine.handle(password(5, false), &env);
    let out = engine.handle(Event::FocusChanged(AppId("other".into())), &env);
    assert_eq!(codes(&out), ["request_cancelled"]);
    let out = engine.handle(Event::SecureState(SecureState::Secure), &env);
    assert!(!out.iter().any(|a| matches!(a, Action::TypePassword { .. })));
}

/// A snippet is still refused in a password field: only passwords go there.
#[test]
fn a_snippet_is_still_refused_in_a_password_field() {
    let env = FakeEnv::default();
    let mut engine = Engine::new(Snapshot::build(
        [snippet(1, "w", "word")],
        EngineSettings::default(),
    ));
    engine.handle(Event::SecureState(SecureState::Secure), &env);
    let out = engine.handle(Event::ExpandRequest { snippet: id(1) }, &env);
    assert_eq!(codes(&out), ["refused_secure_field"]);
}

/// One expansion at a time: a password asked for while another is in flight is dropped.
#[test]
fn a_password_waits_for_no_expansion_in_flight() {
    let env = FakeEnv::default();
    let mut engine = Engine::new(Snapshot::build([], EngineSettings::default()));
    engine.handle(Event::SecureState(SecureState::Secure), &env);
    engine.handle(password(1, false), &env);
    assert_eq!(
        codes(&engine.handle(password(2, false), &env)),
        ["injection_busy"]
    );
}

/// ADR-0032: a password belongs to its window; another window of the same application taking
/// the focus before the verdict (a popup) cancels it.
#[test]
fn a_password_is_cancelled_by_another_window_of_its_application() {
    let env = FakeEnv::default();
    let mut engine = Engine::new(Snapshot::build([], EngineSettings::default()));
    engine.handle(Event::FocusChanged(AppId("browser".into())), &env);
    engine.handle(password(5, false), &env);
    let out = engine.handle(Event::FocusChanged(AppId("browser".into())), &env);
    assert_eq!(codes(&out), ["request_cancelled"]);
    let out = engine.handle(Event::SecureState(SecureState::Secure), &env);
    assert!(!out.iter().any(|a| matches!(a, Action::TypePassword { .. })));

    // A snippet pick stays held across windows of one application, as before.
    let mut engine = Engine::new(Snapshot::build(
        [snippet(1, "w", "word")],
        EngineSettings::default(),
    ));
    engine.handle(Event::FocusChanged(AppId("browser".into())), &env);
    engine.handle(Event::ExpandRequest { snippet: id(1) }, &env);
    assert!(
        engine
            .handle(Event::FocusChanged(AppId("browser".into())), &env)
            .is_empty()
    );
    assert!(engine.holds_request());
}

fn with_password(abbr: &str) -> Snapshot {
    Snapshot::build_with_passwords(
        [snippet(1, "brb", "be right back")],
        EngineSettings::default(),
        [(id(9), Abbreviation::new(abbr).expect("abbreviation"))],
    )
}

fn type_str(engine: &mut Engine, env: &FakeEnv, text: &str) -> Vec<Action> {
    let mut out = Vec::new();
    for (i, c) in text.chars().enumerate() {
        out.extend(engine.handle(Event::char(c, i as u64), env));
    }
    out
}

/// ADR-0032: a password's abbreviation typed in a password field, then a delimiter, is deleted
/// and the password typed in its place; the delimiter is not typed again.
#[test]
fn a_password_abbreviation_types_the_password_in_a_password_field() {
    let env = FakeEnv::default();
    let mut engine = Engine::new(with_password(";bank"));
    engine.handle(Event::SecureState(SecureState::Secure), &env);
    let out = type_str(&mut engine, &env, ";bank ");
    assert_eq!(out[0], Action::DeleteBack(6));
    assert_eq!(out[1], Action::TypePassword { password: id(9) });
    assert!(matches!(out[2], Action::Expanded { snippet, chars_saved: 0, .. } if snippet == id(9)));
    assert_eq!(out.len(), 3);
    assert_eq!(engine.buffered_len(), 0);
}

/// Snippets never expand in a password field, and a password's abbreviation never expands in
/// an ordinary one.
#[test]
fn password_abbreviations_and_snippets_keep_to_their_fields() {
    let env = FakeEnv::default();
    let mut engine = Engine::new(with_password(";bank"));
    engine.handle(Event::SecureState(SecureState::Secure), &env);
    assert!(type_str(&mut engine, &env, "brb ").is_empty());

    let mut engine = Engine::new(with_password(";bank"));
    engine.handle(Event::SecureState(SecureState::Normal), &env);
    assert!(type_str(&mut engine, &env, ";bank ").is_empty());
    assert_eq!(
        texts(&type_str(&mut engine, &env, "brb ")),
        "be right back "
    );
}

/// With no password abbreviation, nothing typed in a password field is stored (ADR-0012), and
/// pause stops password abbreviations too.
#[test]
fn a_password_field_stores_nothing_without_a_password_abbreviation_or_while_paused() {
    let env = FakeEnv::default();
    let mut engine = Engine::new(Snapshot::build(
        [snippet(1, "brb", "be right back")],
        EngineSettings::default(),
    ));
    engine.handle(Event::SecureState(SecureState::Secure), &env);
    type_str(&mut engine, &env, "hunter");
    assert_eq!(engine.buffered_len(), 0);

    let mut engine = Engine::new(with_password(";bank"));
    engine.handle(Event::SecureState(SecureState::Secure), &env);
    engine.handle(Event::Paused(true), &env);
    assert!(type_str(&mut engine, &env, ";bank ").is_empty());
    assert_eq!(engine.buffered_len(), 0);
}

/// An abbreviation in the middle of a word does not fire: a password typed by hand that holds
/// one after other characters is left alone.
#[test]
fn a_password_abbreviation_inside_a_word_does_not_fire() {
    let env = FakeEnv::default();
    let mut engine = Engine::new(with_password("bank"));
    engine.handle(Event::SecureState(SecureState::Secure), &env);
    assert!(type_str(&mut engine, &env, "mybank ").is_empty());
}
