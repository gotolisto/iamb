//! Settings → Account's Tauri commands (`crate::account`; ADR-0020, ADR-0029). Each runs on
//! Tauri's blocking pool; `apps/desktop/src/library/settings/account.ts` is the typed TypeScript
//! side. None of them logs its arguments: the sign-in carries the address the user typed.

use std::sync::Arc;

use tauri::{State, WebviewWindow};

use super::Ui;
use crate::account::{Account, AccountView};
use crate::contract::CommandError;

type Res<T> = Result<T, CommandError>;

async fn blocking<T: Send + 'static>(
    ui: &Ui,
    f: impl FnOnce(&Account) -> Res<T> + Send + 'static,
) -> Res<T> {
    let account = ui.account.clone();
    tauri::async_runtime::spawn_blocking(move || f(&account))
        .await
        .map_err(|_| CommandError::new("internal", "the request did not finish"))?
}

/// The account as last heard (`unavailable` while no sync agent answers).
#[tauri::command]
pub async fn account_status(ui: State<'_, Arc<Ui>>, window: WebviewWindow) -> Res<AccountView> {
    super::commands::caller(&window, &[super::windows::LIBRARY])?;
    blocking(&ui, |a| Ok(a.view())).await
}

/// Emails a sign-in link to `email`; the browser finishes the sign-in on this computer.
#[tauri::command]
pub async fn account_sign_in(
    ui: State<'_, Arc<Ui>>,
    window: WebviewWindow,
    email: String,
) -> Res<AccountView> {
    super::commands::caller(&window, &[super::windows::LIBRARY])?;
    blocking(&ui, move |a| a.sign_in(email)).await
}

/// Stops waiting for the sign-in link.
#[tauri::command]
pub async fn account_cancel_sign_in(
    ui: State<'_, Arc<Ui>>,
    window: WebviewWindow,
) -> Res<AccountView> {
    super::commands::caller(&window, &[super::windows::LIBRARY])?;
    blocking(&ui, Account::cancel_sign_in).await
}

/// Signs this computer out; the library stays.
#[tauri::command]
pub async fn account_sign_out(ui: State<'_, Arc<Ui>>, window: WebviewWindow) -> Res<AccountView> {
    super::commands::caller(&window, &[super::windows::LIBRARY])?;
    blocking(&ui, Account::sign_out).await
}

/// Syncs now.
#[tauri::command]
pub async fn account_sync_now(ui: State<'_, Arc<Ui>>, window: WebviewWindow) -> Res<AccountView> {
    super::commands::caller(&window, &[super::windows::LIBRARY])?;
    blocking(&ui, Account::sync_now).await
}
