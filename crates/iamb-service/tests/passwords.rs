//! Passwords (ADR-0032), through the service endpoint on the mock: a password is kept in the
//! vault and not in the library, is listed without its value, is typed as keys into a password
//! field from a palette pick, is refused in an ordinary field unless it allows any field, and is
//! removed with its value.

mod common;

use std::fs;

use common::{Harness, LIBRARY, diagnostic_codes, files_under};
use iamb_core::model::Id;
use iamb_core::password::Password;
use iamb_ipc::{Client, ErrorCode, FocusRef, RequestBody, ResponseBody, Role, Secret};
use iamb_platform::FocusToken;
use iamb_platform::mock::MockWindow;

const VALUE: &str = "Tr0ub4dor&3 é";

fn put(
    ui: &mut Client,
    id: Option<Id>,
    label: &str,
    any_field: bool,
    value: Option<&str>,
) -> Result<Password, Option<ErrorCode>> {
    match ui.call(RequestBody::PutPassword {
        id,
        label: label.to_owned(),
        any_field,
        value: value.map(|v| Secret::new(v.to_owned())),
    }) {
        Ok(ResponseBody::Passwords { mut passwords }) => Ok(passwords.remove(0)),
        Ok(other) => panic!("unexpected {other:?}"),
        Err(e) => Err(e.remote_code()),
    }
}

fn list(ui: &mut Client) -> Vec<Password> {
    match ui.call(RequestBody::ListPasswords {}).expect("list") {
        ResponseBody::Passwords { passwords } => passwords,
        other => panic!("unexpected {other:?}"),
    }
}

fn type_into(h: &Harness, ui: &mut Client, id: Id, window: FocusToken) {
    h.os.focus(window).expect("open");
    h.worker().sync();
    assert_eq!(
        ui.call(RequestBody::TypePassword {
            id,
            focus: Some(FocusRef::from(window)),
        }),
        Ok(ResponseBody::Done {})
    );
    h.settle();
}

/// Whether any file under the data root, other than the vault, holds `needle`.
fn anywhere_but_the_vault(root: &std::path::Path, needle: &str) -> bool {
    files_under(root).into_iter().any(|path| {
        !path.starts_with(root.join("passwords"))
            && fs::read(&path)
                .is_ok_and(|bytes| bytes.windows(needle.len()).any(|w| w == needle.as_bytes()))
    })
}

#[test]
fn a_password_is_typed_into_a_password_field_as_keys() {
    let h = Harness::start(LIBRARY);
    let mut ui = h.client(Role::Ui);
    let saved = put(&mut ui, None, "Bank", false, Some(VALUE)).expect("saved");
    assert_eq!(list(&mut ui), std::slice::from_ref(&saved));

    let bank =
        h.os.open_window(MockWindow::new("org.example.bank", 400).secure());
    let before = h.os.clipboard_history().len();
    type_into(&h, &mut ui, saved.id, bank);
    assert_eq!(h.text(bank), VALUE);
    assert_eq!(
        h.os.clipboard_history().len(),
        before,
        "never through the clipboard"
    );
    drop(ui);
    let dir = h.stop();
    assert!(
        !anywhere_but_the_vault(dir.path(), VALUE),
        "the value is in the vault only: not in the library, the logs or anywhere else"
    );
}

#[test]
fn a_password_is_refused_in_an_ordinary_field_unless_it_allows_any_field() {
    let h = Harness::start(LIBRARY);
    let mut ui = h.client(Role::Ui);
    let only = put(&mut ui, None, "Bank", false, Some("first")).expect("saved");
    type_into(&h, &mut ui, only.id, h.editor);
    assert_eq!(h.text(h.editor), "", "an ordinary field gets nothing");
    assert!(diagnostic_codes(&mut ui).contains(&"refused_not_password_field".to_owned()));

    let any = put(&mut ui, Some(only.id), "Bank", true, None).expect("changed");
    assert!(any.any_field);
    assert_eq!(any.created_at, only.created_at);
    type_into(&h, &mut ui, any.id, h.editor);
    assert_eq!(h.text(h.editor), "first", "the value was kept");
}

#[test]
fn a_snippet_is_still_refused_in_a_password_field() {
    let h = Harness::start(LIBRARY);
    let mut ui = h.client(Role::Ui);
    let bank =
        h.os.open_window(MockWindow::new("org.example.bank", 400).secure());
    h.os.focus(bank).expect("open");
    h.worker().sync();
    ui.call(RequestBody::ExpandSnippet {
        id: common::id(2),
        focus: Some(FocusRef::from(bank)),
    })
    .expect("accepted");
    h.settle();
    assert_eq!(h.text(bank), "");
    assert!(diagnostic_codes(&mut ui).contains(&"refused_secure_field".to_owned()));
}

#[test]
fn bad_labels_and_values_are_refused_and_nothing_is_written() {
    let h = Harness::start(LIBRARY);
    let mut ui = h.client(Role::Ui);
    assert_eq!(
        put(&mut ui, None, " ", false, Some("x")),
        Err(Some(ErrorCode::Invalid))
    );
    assert_eq!(
        put(&mut ui, None, "Bank", false, Some("two\nlines")),
        Err(Some(ErrorCode::Invalid))
    );
    assert_eq!(
        put(&mut ui, None, "Bank", false, None),
        Err(Some(ErrorCode::Invalid)),
        "a new password needs a value"
    );
    assert_eq!(
        put(&mut ui, Some(common::id(77)), "Bank", false, Some("x")),
        Err(Some(ErrorCode::NotFound))
    );
    assert!(list(&mut ui).is_empty());
    assert!(!h.dir.path().join("passwords").exists());
}

#[test]
fn a_deleted_password_takes_its_value_with_it() {
    let h = Harness::start(LIBRARY);
    let mut ui = h.client(Role::Ui);
    let p = put(&mut ui, None, "Bank", false, Some("secret")).expect("saved");
    let file = h.dir.path().join("passwords").join(p.id.to_string());
    assert!(file.exists());
    assert_eq!(
        ui.call(RequestBody::DeletePassword { id: p.id }),
        Ok(ResponseBody::Done {})
    );
    assert!(!file.exists());
    assert!(list(&mut ui).is_empty());
    assert_eq!(
        ui.call(RequestBody::DeletePassword { id: p.id })
            .map_err(|e| e.remote_code()),
        Err(Some(ErrorCode::NotFound))
    );
    assert_eq!(
        ui.call(RequestBody::TypePassword {
            id: p.id,
            focus: None
        })
        .map_err(|e| e.remote_code()),
        Err(Some(ErrorCode::NotFound))
    );
}

#[test]
fn a_password_whose_value_is_gone_types_nothing_and_says_so() {
    let h = Harness::start(LIBRARY);
    let mut ui = h.client(Role::Ui);
    let p = put(&mut ui, None, "Bank", false, Some("secret")).expect("saved");
    fs::remove_file(h.dir.path().join("passwords").join(p.id.to_string())).expect("removed");
    let bank =
        h.os.open_window(MockWindow::new("org.example.bank", 400).secure());
    type_into(&h, &mut ui, p.id, bank);
    assert_eq!(h.text(bank), "");
    assert!(diagnostic_codes(&mut ui).contains(&"password_unavailable".to_owned()));
    // A value changed outside Iamb to hold a line break is not typed: it would press Enter.
    fs::write(
        h.dir.path().join("passwords").join(p.id.to_string()),
        "a\nb",
    )
    .expect("written");
    type_into(&h, &mut ui, p.id, bank);
    assert_eq!(h.text(bank), "");
    // The expansion ended: the next one runs.
    fs::write(
        h.dir.path().join("passwords").join(p.id.to_string()),
        "back",
    )
    .expect("written");
    type_into(&h, &mut ui, p.id, bank);
    assert_eq!(h.text(bank), "back");
}

#[test]
fn the_command_line_tool_cannot_reach_passwords() {
    let h = Harness::start(LIBRARY);
    let mut cli = h.client(Role::Cli);
    for request in [
        RequestBody::ListPasswords {},
        RequestBody::TypePassword {
            id: common::id(1),
            focus: None,
        },
    ] {
        let code = cli.call(request).map_err(|e| e.remote_code());
        assert!(
            matches!(code, Err(Some(ErrorCode::NotPermitted))),
            "{code:?}"
        );
    }
}
