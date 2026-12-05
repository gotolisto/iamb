//! What the front end sees, and how it maps onto the service's messages.
//!
//! The front end never speaks IPC (architecture §6.2, ADR-0017). It calls the Tauri commands in
//! `app::commands` and listens to two Tauri events; this module holds their data types (mirrored
//! by hand in `apps/desktop/src/ipc.ts`) and the pure functions that turn them into
//! `iamb-ipc` requests and back:
//!
//! | Command | Request sent | Response read |
//! | --- | --- | --- |
//! | `status` | `GetStatus` | `Status` |
//! | `set_paused` | `SetPaused` | `Status` |
//! | `list_snippets` | `ListSnippets` | `Snippets` |
//! | `get_snippet` | `GetSnippet` | `Snippet` |
//!
//! | Service event | Front-end event ([`UiEvent`] on `iamb:event`, or [`StatusView`] on `iamb:status`) |
//! | --- | --- |
//! | `status_changed` | `iamb:status` |
//! | `library_changed` | `library_changed` |
//! | `form_requested` | `form_requested` (session, snippet, fields; never the remembered values or the focus token). The form panel itself is fed by `crate::form` on its own event, `iamb:form`, sent to the `form` window only, with the values (task 3.5) |
//! | `palette_requested` | `palette_requested` (the focus token stays in Rust) |
//! | `diagnostic_added` | `diagnostic_added` (code, snippet, app, detail and time) |
//! | `settings_changed` | `settings_changed` |
//! | `expansion_finished` | `expansion_finished` (nothing else: the front end plays the sound) |
//!
//! `outbox_changed` belongs to the sync group, which the `ui` role does not hear.
//!
//! `tests/contract.rs` runs these functions against `iamb-ipc`'s golden files, so a protocol
//! change that the bridge does not follow breaks a test.

use iamb_core::model::{Id, Snippet, SnippetKind, Trigger};
use iamb_ipc::{
    ChangedRows, DiagnosticDetail, ErrorBody, EventBody, RequestBody, ResponseBody, ServiceStatus,
    SnippetQuery, WireDiagnostic, WireField,
};
use serde::{Deserialize, Serialize};

/// The Tauri commands the front end may call, by name: the list in `app/mod.rs`'s
/// `generate_handler!` and `COMMANDS` in `apps/desktop/src/ipc.ts` (`tests/front_end_contract.rs`
/// compares the three).
pub const COMMANDS: &[&str] = &[
    "status",
    "refresh_status",
    "set_paused",
    "list_snippets",
    "get_snippet",
    "report_first_paint",
    "dismiss",
    "app_quit",
    // The library's commands (`app/library_commands.rs`, task 3.3).
    "library_list_folders",
    "library_list_tags",
    "library_list_summaries",
    "library_get_snippet",
    "library_save_snippet",
    "library_delete_snippet",
    "library_set_enabled",
    "library_save_folder",
    "library_delete_folder",
    "library_save_tag",
    "library_delete_tag",
    "library_check_abbreviation",
    // Library health and the usage reset (task 3.10).
    "library_health",
    "library_reset_usage",
    // Passwords (`passwords.rs`, ADR-0032).
    "library_list_passwords",
    "library_save_password",
    "library_delete_password",
    // The template editor's commands (`app/template_commands.rs`, task 3.4).
    "template_parse",
    "template_preview",
    // Formatted snippets (`app/template_commands.rs`, task 3.8).
    "template_add_attachment",
    "template_try_form",
    // Links in a formatted preview (`app/template_commands.rs`, `link.rs`).
    "template_open_link",
    // The fill-in form's commands (`app/form_panel.rs`, task 3.5).
    "form_ready",
    "form_current",
    "form_laid_out",
    "form_painted",
    "form_submit",
    "form_cancel",
    "form_abandon",
    // Settings → Account (`account.rs`, `app/account_commands.rs`; ADR-0020, ADR-0029).
    "account_status",
    "account_sign_in",
    "account_cancel_sign_in",
    "account_sign_out",
    "account_sync_now",
    // Settings and diagnostics (`app/settings_commands.rs`, task 3.9).
    "settings_get",
    "settings_put",
    "settings_list_exclusions",
    "settings_put_exclusion",
    "settings_login_item",
    "settings_about",
    "settings_open_log_folder",
    "diagnostics_recent",
    "diagnostics_test",
    // The onboarding window's commands (`app/onboarding_commands.rs`, task 3.7).
    "onboarding_permissions",
    "onboarding_open_permission_settings",
    "onboarding_test_field",
    "onboarding_restart_helper",
    "onboarding_finish",
    "onboarding_login_item",
    "onboarding_open_library",
    "onboarding_close",
    "app_restart_service",
    // The search palette's commands (`app/palette_panel.rs`, task 3.6).
    "palette_ready",
    "palette_current",
    "palette_painted",
    "palette_search",
    "palette_recent",
    "palette_preview",
    "palette_pick",
    "palette_open",
    "library_take_request",
    // The notice for a refused pick or insert (`app/notice_window.rs`).
    "notice_current",
];

/// The requests the bridge sends, by wire name (the `type` of each).
pub const REQUESTS: [&str; 4] = ["get_status", "set_paused", "list_snippets", "get_snippet"];

/// The service events the bridge forwards, by wire name (the `topic` of each).
pub const EVENTS: [&str; 7] = [
    "library_changed",
    "status_changed",
    "palette_requested",
    "form_requested",
    "diagnostic_added",
    "settings_changed",
    "expansion_finished",
];

/// The Tauri event that carries a [`StatusView`].
pub const STATUS_EVENT: &str = "iamb:status";

/// The Tauri event that carries a [`UiEvent`].
pub const UI_EVENT: &str = "iamb:event";

/// Whether the bridge holds a connection to the service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionState {
    /// Trying to connect (at start, and after a connection ended).
    Connecting,
    /// Connected and welcomed.
    Connected,
    /// The last attempt failed; the next one follows after a backoff.
    Disconnected,
}

impl ConnectionState {
    /// The state's name, for logs and the tray.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Connecting => "connecting",
            Self::Connected => "connected",
            Self::Disconnected => "disconnected",
        }
    }
}

/// The part of the service's status the UI shows.
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent flags of a status record, as in iamb_ipc::ServiceStatus"
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceView {
    /// The service's build version.
    pub version: String,
    /// Global pause is on.
    pub paused: bool,
    /// The pause was kept from before the worker started (it outlives a quit, a logout and a
    /// restart of the machine) and nobody has paused or resumed since.
    #[serde(default)]
    pub paused_kept: bool,
    /// Typed keys are dropped right now (a secure field, an excluded app, pause, …).
    pub suspended: bool,
    /// Snippets in the current snapshot.
    pub snippets: u64,
    /// The library revision.
    pub revision: u64,
    /// The key listener is installed.
    pub listener: bool,
    /// The keystroke buffers are locked in memory.
    pub memory_locked: bool,
}

impl From<&ServiceStatus> for ServiceView {
    fn from(s: &ServiceStatus) -> Self {
        Self {
            version: s.version.clone(),
            paused: s.paused,
            paused_kept: s.paused && s.paused_kept,
            suspended: s.suspended,
            snippets: s.snippets,
            revision: s.revision,
            listener: s.listener,
            memory_locked: s.memory_locked,
        }
    }
}

/// The connection and, while connected, the service's status: the `status` command's answer
/// and the payload of `iamb:status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusView {
    /// The connection.
    pub connection: ConnectionState,
    /// The service's status, while connected and once known.
    pub service: Option<ServiceView>,
}

impl StatusView {
    /// The view of `connection` with `service`'s status (dropped unless connected).
    #[must_use]
    pub fn new(connection: ConnectionState, service: Option<&ServiceStatus>) -> Self {
        Self {
            connection,
            service: match connection {
                ConnectionState::Connected => service.map(ServiceView::from),
                ConnectionState::Connecting | ConnectionState::Disconnected => None,
            },
        }
    }

    /// Pause is on, as far as the UI knows.
    #[must_use]
    pub fn paused(&self) -> bool {
        self.service.as_ref().is_some_and(|s| s.paused)
    }
}

/// One snippet in a list. Library content, not typed text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnippetSummary {
    /// The snippet's id.
    pub id: String,
    /// Its folder's id.
    pub folder_id: String,
    /// What the user types.
    pub abbreviation: String,
    /// The label.
    pub label: String,
    /// `plain` or `rich`.
    pub kind: String,
    /// Whether it expands.
    pub enabled: bool,
}

impl From<&Snippet> for SnippetSummary {
    fn from(s: &Snippet) -> Self {
        Self {
            id: s.meta.id.to_string(),
            folder_id: s.folder_id.to_string(),
            abbreviation: s.abbreviation.as_str().to_owned(),
            label: s.label.clone(),
            kind: match s.kind {
                SnippetKind::Plain => "plain",
                SnippetKind::Rich => "rich",
            }
            .to_owned(),
            enabled: s.enabled,
        }
    }
}

/// One snippet with its template, for the editor (task 3.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnippetDetail {
    /// The list fields.
    #[serde(flatten)]
    pub summary: SnippetSummary,
    /// The template source.
    pub body: String,
    /// `immediate` or `delimiter`.
    pub trigger: String,
    /// The library revision of the row.
    pub rev: u64,
}

impl From<&Snippet> for SnippetDetail {
    fn from(s: &Snippet) -> Self {
        Self {
            summary: SnippetSummary::from(s),
            body: s.body.clone(),
            trigger: match s.trigger {
                Trigger::Immediate => "immediate",
                Trigger::Delimiter => "delimiter",
            }
            .to_owned(),
            rev: s.meta.rev,
        }
    }
}

/// A fill-in field, as the form panel will show it (task 3.5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldView {
    /// The label, also the key of the values.
    pub name: String,
    /// `text`, `area`, `choice` or `toggle`.
    pub kind: String,
    /// The options of a `choice`.
    pub options: Vec<String>,
    /// The default value (from the template, library content).
    pub default: String,
}

impl From<&WireField> for FieldView {
    fn from(f: &WireField) -> Self {
        Self {
            name: f.name.clone(),
            kind: f.kind.clone(),
            options: f.options.clone(),
            default: f.default.clone(),
        }
    }
}

/// The rows a library change touched (`iamb_ipc::ChangedRows`, as ids in text).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedView {
    /// Snippets written, deleted or restored.
    pub snippets: Vec<String>,
    /// Folders written or deleted.
    pub folders: Vec<String>,
    /// Tags written or deleted.
    pub tags: Vec<String>,
}

impl From<&ChangedRows> for ChangedView {
    fn from(c: &ChangedRows) -> Self {
        let ids = |v: &[Id]| v.iter().map(ToString::to_string).collect();
        Self {
            snippets: ids(&c.snippets),
            folders: ids(&c.folders),
            tags: ids(&c.tags),
        }
    }
}

/// A service event, as the front end hears it on `iamb:event`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiEvent {
    /// Library content changed.
    LibraryChanged {
        /// The new library revision.
        revision: u64,
        /// The rows the change touched; `None` when it may have touched any (an import), so
        /// the library reloads.
        changed: Option<ChangedView>,
    },
    /// A fill-in form is wanted.
    FormRequested {
        /// The form session.
        session: u64,
        /// The snippet's id.
        snippet: String,
        /// Its fields, in order.
        fields: Vec<FieldView>,
    },
    /// The palette hotkey was pressed.
    PaletteRequested {},
    /// A diagnostic was recorded.
    DiagnosticAdded {
        /// Its reason code.
        code: String,
        /// The snippet it names, if any.
        snippet: Option<String>,
        /// The app it happened in, if the service named one.
        app: Option<String>,
        /// The technical detail of the reason, if the service gave one.
        detail: Option<String>,
        /// When it was recorded (UTC milliseconds).
        at: i64,
    },
    /// Settings or exclusions changed.
    SettingsChanged {},
    /// An expansion finished (the front end may play its sound).
    ExpansionFinished {},
}

/// What the bridge does with a service event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Forward {
    /// A new status: emit [`STATUS_EVENT`].
    Status(ServiceStatus),
    /// Emit [`UI_EVENT`] with this.
    Ui(UiEvent),
    /// Not for the UI.
    Ignore,
}

/// How the bridge forwards `event` (module docs).
#[must_use]
pub fn forward(event: &EventBody) -> Forward {
    match event {
        EventBody::StatusChanged { status } => Forward::Status(status.clone()),
        EventBody::LibraryChanged { revision, changed } => Forward::Ui(UiEvent::LibraryChanged {
            revision: *revision,
            changed: changed.as_ref().map(ChangedView::from),
        }),
        EventBody::FormRequested {
            session,
            snippet,
            spec,
            focus: _,
            last_values: _,
        } => Forward::Ui(UiEvent::FormRequested {
            session: *session,
            snippet: snippet.to_string(),
            fields: spec.iter().map(FieldView::from).collect(),
        }),
        EventBody::PaletteRequested { focus: _ } => Forward::Ui(UiEvent::PaletteRequested {}),
        EventBody::DiagnosticAdded { entry } => Forward::Ui(diagnostic(entry)),
        EventBody::SettingsChanged {} => Forward::Ui(UiEvent::SettingsChanged {}),
        EventBody::ExpansionFinished {} => Forward::Ui(UiEvent::ExpansionFinished {}),
        // The sync group's event is not the UI's; the account endpoint's comes from `iamb-sync`
        // on a connection of its own, never from the service.
        EventBody::OutboxChanged { .. } | EventBody::AccountChanged { .. } => Forward::Ignore,
    }
}

fn diagnostic(entry: &WireDiagnostic) -> UiEvent {
    UiEvent::DiagnosticAdded {
        code: entry.code.clone(),
        snippet: entry.snippet.map(|id| id.to_string()),
        app: entry.app.clone(),
        detail: entry
            .detail
            .and_then(DiagnosticDetail::code)
            .map(str::to_owned),
        at: entry.at.0,
    }
}

/// `GetStatus`.
#[must_use]
pub const fn get_status() -> RequestBody {
    RequestBody::GetStatus {}
}

/// `SetPaused`.
#[must_use]
pub const fn set_paused(paused: bool) -> RequestBody {
    RequestBody::SetPaused { paused }
}

/// `ListSnippets`, of one folder or of all.
#[must_use]
pub const fn list_snippets(folder: Option<Id>) -> RequestBody {
    RequestBody::ListSnippets {
        query: SnippetQuery { folder, tag: None },
    }
}

/// `GetSnippet`.
#[must_use]
pub const fn get_snippet(id: Id) -> RequestBody {
    RequestBody::GetSnippet { id }
}

/// A response of another type than the request is answered with: the service and the bridge
/// disagree about the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unexpected {
    /// The response's wire name.
    pub got: &'static str,
}

/// The status in a `Status` response.
///
/// # Errors
///
/// [`Unexpected`] for any other response.
pub fn status_from(response: ResponseBody) -> Result<ServiceStatus, Unexpected> {
    match response {
        ResponseBody::Status { status } => Ok(status),
        other => Err(Unexpected { got: other.name() }),
    }
}

/// The snippets in a `Snippets` response.
///
/// # Errors
///
/// [`Unexpected`] for any other response.
pub fn snippets_from(response: ResponseBody) -> Result<Vec<SnippetSummary>, Unexpected> {
    match response {
        ResponseBody::Snippets { snippets, .. } => {
            Ok(snippets.iter().map(SnippetSummary::from).collect())
        }
        other => Err(Unexpected { got: other.name() }),
    }
}

/// The snippet in a `Snippet` response.
///
/// # Errors
///
/// [`Unexpected`] for any other response.
pub fn snippet_from(response: ResponseBody) -> Result<SnippetDetail, Unexpected> {
    match response {
        ResponseBody::Snippet { snippet, .. } => Ok(SnippetDetail::from(&snippet)),
        other => Err(Unexpected { got: other.name() }),
    }
}

/// An error as the front end receives it from a command: a stable code and a sentence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandError {
    /// `disconnected`, `timeout`, `invalid`, `unexpected_response`, or the service's error
    /// code (`not_found`, `unavailable`, …).
    pub code: String,
    /// For people. Written by the service or the bridge; never typed text or form values.
    pub message: String,
}

impl CommandError {
    /// An error with this code and message.
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

impl From<ErrorBody> for CommandError {
    fn from(e: ErrorBody) -> Self {
        Self::new(e.code.as_str(), e.message)
    }
}

impl From<Unexpected> for CommandError {
    fn from(e: Unexpected) -> Self {
        Self::new(
            "unexpected_response",
            format!("the service answered with {}", e.got),
        )
    }
}

/// Parses an id the front end passed.
///
/// # Errors
///
/// `invalid` when it is not an id.
pub fn parse_id(text: &str) -> Result<Id, CommandError> {
    text.parse()
        .map_err(|_| CommandError::new("invalid", "not a snippet or folder id"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_service_part_is_shown_only_while_connected() {
        let status = ServiceStatus {
            version: "1".to_owned(),
            pid: 1,
            paused: true,
            paused_kept: false,
            suspended: false,
            injection: iamb_ipc::InjectionStatus::Idle,
            snippets: 2,
            revision: 3,
            listener: true,
            memory_locked: true,
            clients: 1,
            ui_connected: true,
        };
        assert!(StatusView::new(ConnectionState::Connected, Some(&status)).paused());
        assert_eq!(
            StatusView::new(ConnectionState::Disconnected, Some(&status)).service,
            None
        );
        assert!(!StatusView::new(ConnectionState::Connecting, None).paused());
    }

    #[test]
    fn ids_are_checked() {
        assert!(parse_id("01010101-0101-0101-0101-010101010101").is_ok());
        assert_eq!(
            parse_id("nope").map_err(|e| e.code),
            Err("invalid".to_owned())
        );
    }

    #[test]
    fn front_end_payloads_have_stable_shapes() {
        let view = StatusView::new(ConnectionState::Connecting, None);
        assert_eq!(
            serde_json::to_value(&view).expect("json"),
            serde_json::json!({"connection": "connecting", "service": null})
        );
        assert_eq!(
            serde_json::to_value(UiEvent::PaletteRequested {}).expect("json"),
            serde_json::json!({"type": "palette_requested"})
        );
    }
}
