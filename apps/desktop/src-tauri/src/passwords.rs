//! The library window's passwords (ADR-0032): listed, added, changed and removed through the
//! service, which keeps each value in the system's secret store.
//!
//! | Command | Request sent | Answer |
//! | --- | --- | --- |
//! | `library_list_passwords` | `ListPasswords` | [`PasswordView`]s |
//! | `library_save_password` | `PutPassword` | the [`PasswordView`] written |
//! | `library_delete_password` | `DeletePassword` | nothing |
//!
//! A value crosses this side once, from the window's password input to the `PutPassword`
//! frame ([`Secret`], printed as `<redacted>`), and is never logged, kept or sent back. No
//! answer holds one.

use iamb_core::password::Password;
use iamb_ipc::{RequestBody, ResponseBody, Secret};
use serde::{Deserialize, Serialize};

use crate::bridge::{Bridge, command};
use crate::contract::{CommandError, parse_id};

/// The requests this module sends, by wire name.
pub const REQUESTS: &[&str] = &["list_passwords", "put_password", "delete_password"];

type Res<T> = Result<T, CommandError>;

/// One password as the front end sees it: no value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PasswordView {
    /// Its id.
    pub id: String,
    /// Its label.
    pub label: String,
    /// What typed in a password field types it; empty for none.
    pub abbreviation: String,
    /// It may be typed into an ordinary field too.
    pub any_field: bool,
    /// When it last changed, in milliseconds since the epoch.
    pub updated_at: i64,
}

impl From<Password> for PasswordView {
    fn from(p: Password) -> Self {
        Self {
            id: p.id.to_string(),
            label: p.label,
            abbreviation: p.abbreviation.map(String::from).unwrap_or_default(),
            any_field: p.any_field,
            updated_at: p.updated_at.0,
        }
    }
}

/// What the front end sends to save a password.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasswordDraft {
    /// The password to change; absent for a new one.
    #[serde(default)]
    pub id: Option<String>,
    /// Its label.
    pub label: String,
    /// What typed in a password field types it; empty or absent for none.
    #[serde(default)]
    pub abbreviation: Option<String>,
    /// It may be typed into an ordinary field too.
    #[serde(default)]
    pub any_field: bool,
    /// A new value; absent keeps the stored one.
    #[serde(default)]
    pub value: Option<String>,
}

impl std::fmt::Debug for PasswordDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasswordDraft")
            .field("id", &self.id)
            .field("any_field", &self.any_field)
            .field("value", &self.value.as_ref().map(|_| "<redacted>"))
            .finish_non_exhaustive()
    }
}

fn unexpected(request: &str) -> CommandError {
    CommandError::new(
        "unexpected_response",
        format!("the service's answer to {request} was not the one expected"),
    )
}

/// The `PutPassword` request of `draft`; the value moves into it.
///
/// # Errors
///
/// `invalid` for an id that is not one.
pub fn put_password(draft: PasswordDraft) -> Res<RequestBody> {
    let id = draft.id.as_deref().map(parse_id).transpose()?;
    Ok(RequestBody::PutPassword {
        id,
        label: draft.label,
        abbreviation: draft.abbreviation.filter(|a| !a.trim().is_empty()),
        any_field: draft.any_field,
        value: draft.value.map(Secret::new),
    })
}

/// Every password, without values.
///
/// # Errors
///
/// The call's errors, or an unexpected response.
pub fn list(bridge: &Bridge) -> Res<Vec<PasswordView>> {
    match bridge
        .call(RequestBody::ListPasswords {})
        .map_err(command)?
    {
        ResponseBody::Passwords { passwords } => {
            Ok(passwords.into_iter().map(PasswordView::from).collect())
        }
        _ => Err(unexpected("list_passwords")),
    }
}

/// Adds or changes a password.
///
/// # Errors
///
/// `invalid` (a label or value the service refuses), `not_found`, the call's other errors, or an
/// unexpected response.
pub fn save(bridge: &Bridge, draft: PasswordDraft) -> Res<PasswordView> {
    match bridge.call(put_password(draft)?).map_err(command)? {
        ResponseBody::Passwords { mut passwords } if passwords.len() == 1 => {
            Ok(passwords.remove(0).into())
        }
        _ => Err(unexpected("put_password")),
    }
}

/// Removes a password and its value.
///
/// # Errors
///
/// `not_found`, the call's other errors, or an unexpected response.
pub fn delete(bridge: &Bridge, id: &str) -> Res<()> {
    match bridge
        .call(RequestBody::DeletePassword { id: parse_id(id)? })
        .map_err(command)?
    {
        ResponseBody::Done {} => Ok(()),
        _ => Err(unexpected("delete_password")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_never_prints_its_value() {
        let draft = PasswordDraft {
            id: None,
            label: "Bank".into(),
            abbreviation: Some(";bank".into()),
            any_field: false,
            value: Some("hunter2".into()),
        };
        let printed = format!("{draft:?}");
        assert!(!printed.contains("hunter2"), "{printed}");
        let body = put_password(draft).expect("request");
        assert!(!format!("{body:?}").contains("hunter2"));
        let RequestBody::PutPassword { value, .. } = body else {
            panic!("not put_password");
        };
        assert_eq!(value.map(Secret::into_inner).as_deref(), Some("hunter2"));
    }

    #[test]
    fn a_bad_id_is_refused_before_anything_is_sent() {
        let draft = PasswordDraft {
            id: Some("nope".into()),
            label: "Bank".into(),
            abbreviation: None,
            any_field: false,
            value: None,
        };
        assert_eq!(
            put_password(draft).map(|_| ()).expect_err("bad id").code,
            "invalid"
        );
    }

    #[test]
    fn a_view_has_no_value() {
        let view = PasswordView::from(Password {
            id: iamb_core::model::Id::from_bytes([1; 16]),
            label: "Bank".into(),
            abbreviation: None,
            any_field: true,
            created_at: iamb_core::model::Timestamp(1),
            updated_at: iamb_core::model::Timestamp(2),
        });
        let json = serde_json::to_value(&view).expect("json");
        assert_eq!(
            json,
            serde_json::json!({
                "id": "01010101-0101-0101-0101-010101010101",
                "label": "Bank",
                "abbreviation": "",
                "anyField": true,
                "updatedAt": 2
            })
        );
    }
}
