//! Passwords (ADR-0032): what Iamb knows about one, and the rules for its label and value.
//!
//! A password is not a snippet. Its row holds an id, a label and whether it may be typed into
//! an ordinary field; the value lives in the system's secret store and never in this type. A
//! value in memory is a [`Sensitive<String>`](crate::sensitive::Sensitive), checked with
//! [`check_value`] and overwritten with [`wipe`] when it is no longer needed.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::model::{Abbreviation, Id, Timestamp};

/// The longest label, in Unicode scalar values.
pub const LABEL_MAX_CHARS: usize = 100;

/// The longest value, in Unicode scalar values.
pub const VALUE_MAX_CHARS: usize = 256;

/// One password, without its value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Password {
    /// Its id; also the name of its entry in the secret store.
    pub id: Id,
    /// What the palette and the library show, for example "Bank sign-in".
    pub label: String,
    /// What the user types in a password field, followed by a delimiter, to have the password
    /// typed there instead (`;bank`). None: the password is picked in the palette only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abbreviation: Option<Abbreviation>,
    /// It may also be typed into a field Iamb sees as ordinary (a terminal's password prompt, a
    /// box a page draws itself). Off: password fields only.
    pub any_field: bool,
    /// When it was added.
    pub created_at: Timestamp,
    /// When its label, setting or value last changed.
    pub updated_at: Timestamp,
}

/// A label or value that breaks a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordError {
    /// The label is empty or only spaces.
    EmptyLabel,
    /// The label is longer than [`LABEL_MAX_CHARS`].
    LabelTooLong,
    /// The value is empty.
    EmptyValue,
    /// The value is longer than [`VALUE_MAX_CHARS`].
    ValueTooLong,
    /// The value holds a line break, a tab or another control character, which typing would
    /// turn into keys that move the focus or submit a form.
    ControlCharacter,
}

impl PasswordError {
    /// The stable code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::EmptyLabel => "password_label_empty",
            Self::LabelTooLong => "password_label_too_long",
            Self::EmptyValue => "password_value_empty",
            Self::ValueTooLong => "password_value_too_long",
            Self::ControlCharacter => "password_value_control_character",
        }
    }
}

impl fmt::Display for PasswordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::EmptyLabel => "a password needs a name",
            Self::LabelTooLong => "a password's name has at most 100 characters",
            Self::EmptyValue => "the password is empty",
            Self::ValueTooLong => "a password has at most 256 characters",
            Self::ControlCharacter => {
                "a password cannot hold a line break, a tab or another control character"
            }
        })
    }
}

impl std::error::Error for PasswordError {}

/// Checks a label.
///
/// # Errors
///
/// [`PasswordError::EmptyLabel`] or [`PasswordError::LabelTooLong`].
pub fn check_label(label: &str) -> Result<(), PasswordError> {
    if label.trim().is_empty() {
        return Err(PasswordError::EmptyLabel);
    }
    if label.chars().count() > LABEL_MAX_CHARS {
        return Err(PasswordError::LabelTooLong);
    }
    Ok(())
}

/// Checks a value. Never shows the value in its error.
///
/// # Errors
///
/// [`PasswordError::EmptyValue`], [`PasswordError::ValueTooLong`] or
/// [`PasswordError::ControlCharacter`].
pub fn check_value(value: &str) -> Result<(), PasswordError> {
    if value.is_empty() {
        return Err(PasswordError::EmptyValue);
    }
    if value.chars().count() > VALUE_MAX_CHARS {
        return Err(PasswordError::ValueTooLong);
    }
    if value.chars().any(char::is_control) {
        return Err(PasswordError::ControlCharacter);
    }
    Ok(())
}

/// Overwrites the bytes of `value` with zeros and empties it, so that the memory it held no
/// longer has the password when it is freed. Copies made earlier (a reallocation, another
/// `String`) are not reached.
pub fn wipe(value: &mut String) {
    let mut bytes = std::mem::take(value).into_bytes();
    bytes.fill(0);
    // Keeps the compiler from dropping the writes to memory that is freed right after.
    std::hint::black_box(&bytes);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_needs_text_and_fits() {
        assert_eq!(check_label("Bank"), Ok(()));
        assert_eq!(check_label("  "), Err(PasswordError::EmptyLabel));
        assert_eq!(check_label(&"x".repeat(100)), Ok(()));
        assert_eq!(
            check_label(&"x".repeat(101)),
            Err(PasswordError::LabelTooLong)
        );
    }

    #[test]
    fn a_value_is_one_line_of_printable_text() {
        assert_eq!(check_value("p@ss wörd {x}"), Ok(()));
        assert_eq!(check_value(""), Err(PasswordError::EmptyValue));
        assert_eq!(check_value(&"é".repeat(256)), Ok(()));
        assert_eq!(
            check_value(&"é".repeat(257)),
            Err(PasswordError::ValueTooLong)
        );
        for bad in ["a\nb", "a\tb", "a\rb", "a\u{7f}"] {
            assert_eq!(check_value(bad), Err(PasswordError::ControlCharacter));
        }
    }

    #[test]
    fn an_error_never_names_the_value() {
        let e = check_value("hunter2\n").expect_err("control character");
        assert!(!e.to_string().contains("hunter2"));
        assert_eq!(e.code(), "password_value_control_character");
    }

    #[test]
    fn wipe_empties_the_value() {
        let mut v = String::from("hunter2");
        wipe(&mut v);
        assert!(v.is_empty());
    }

    #[test]
    fn a_password_round_trips_through_json() {
        let p = Password {
            id: Id::from_bytes([1; 16]),
            label: "Bank".into(),
            abbreviation: Some(Abbreviation::new(";bank").expect("abbreviation")),
            any_field: true,
            created_at: Timestamp(1),
            updated_at: Timestamp(2),
        };
        let json = serde_json::to_string(&p).expect("json");
        assert_eq!(serde_json::from_str::<Password>(&json).expect("back"), p);
    }
}
