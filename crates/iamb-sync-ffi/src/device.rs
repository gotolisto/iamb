//! The sync agent's device on the phone: the library opened for each call of the agent and closed
//! again (ADR-0036 point 3), so the keyboard's process waits for the lock only while one call
//! writes, never for a whole round with its network calls.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

use iamb_core::model::Id;
use iamb_core::sync::{
    AccessRemoval, AccessRoot, AckOutcome, ApplyMode, ApplyStatus, LostLine, OpResult, OutboxBatch,
    OutboxPhase, ReconcileScope, RemoteRow, SyncInfo,
};
use iamb_ipc::SyncStatus;
use iamb_store::Store;
use iamb_sync::device::{Device, DeviceError, DeviceResult};
use iamb_sync::model::StoreDevice;

use crate::{LOCK_WAIT, now_ms};

/// The library in `dir`, one store transaction per call, on the phone's clock.
pub struct PhoneDevice {
    dir: PathBuf,
}

impl PhoneDevice {
    pub const fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// Opens the store (waiting up to [`LOCK_WAIT`] for the other process), runs `f` on it and
    /// closes it.
    fn with<R>(&mut self, f: impl FnOnce(&mut StoreDevice) -> DeviceResult<R>) -> DeviceResult<R> {
        let store = Store::open_with_timeout(&self.dir, LOCK_WAIT)
            .map_err(|e| DeviceError(e.to_string()))?;
        let mut device = StoreDevice::new(store, Rc::new(Cell::new(now_ms())));
        f(&mut device)
    }
}

impl Device for PhoneDevice {
    fn info(&mut self) -> DeviceResult<SyncInfo> {
        self.with(Device::info)
    }

    fn set_account(&mut self, user: Id, personal_profile: Id, device: Id) -> DeviceResult<()> {
        self.with(|d| d.set_account(user, personal_profile, device))
    }

    fn set_device_id(&mut self, device: Id) -> DeviceResult<()> {
        self.with(|d| d.set_device_id(device))
    }

    fn set_position(&mut self, position: Option<&str>) -> DeviceResult<()> {
        self.with(|d| d.set_position(position))
    }

    fn outbox_read(&mut self, limit: usize, phase: OutboxPhase) -> DeviceResult<OutboxBatch> {
        self.with(|d| d.outbox_read(limit, phase))
    }

    fn outbox_ack(&mut self, results: &[OpResult]) -> DeviceResult<AckOutcome> {
        self.with(|d| d.outbox_ack(results))
    }

    fn apply(
        &mut self,
        rows: &[RemoteRow],
        position: Option<&str>,
        mode: ApplyMode,
    ) -> DeviceResult<Vec<ApplyStatus>> {
        self.with(|d| d.apply(rows, position, mode))
    }

    fn purge_folder(&mut self, folder: Id, except: &[Id]) -> DeviceResult<()> {
        self.with(|d| d.purge_folder(folder, except))
    }

    fn reconcile_begin(
        &mut self,
        scope: ReconcileScope,
        lost: Option<&LostLine>,
    ) -> DeviceResult<String> {
        self.with(|d| d.reconcile_begin(scope, lost))
    }

    fn reconcile_end(
        &mut self,
        token: &str,
        position: Option<&str>,
    ) -> DeviceResult<Vec<AccessRemoval>> {
        self.with(|d| d.reconcile_end(token, position))
    }

    fn clear_lost_lines(&mut self) -> DeviceResult<()> {
        self.with(Device::clear_lost_lines)
    }

    fn set_access(&mut self, roots: &[AccessRoot]) -> DeviceResult<()> {
        self.with(|d| d.set_access(roots))
    }

    fn set_blocked(&mut self, seqs: &[i64], reason: &str) -> DeviceResult<()> {
        self.with(|d| d.set_blocked(seqs, reason))
    }

    fn unblock(&mut self, reason: Option<&str>) -> DeviceResult<()> {
        self.with(|d| d.unblock(reason))
    }

    fn note_access_removal(&mut self, entry: &AccessRemoval, refused: bool) -> DeviceResult<()> {
        self.with(|d| d.note_access_removal(entry, refused))
    }

    fn signed_out(&mut self, confirmed: bool, keep: bool) -> DeviceResult<()> {
        self.with(|d| d.signed_out(confirmed, keep))
    }

    fn foreign_folders(&mut self) -> DeviceResult<Vec<Id>> {
        self.with(Device::foreign_folders)
    }

    fn max_rev(&mut self) -> DeviceResult<u64> {
        self.with(Device::max_rev)
    }

    // The phone shows neither the plan's entitlements nor the agent's status from the store: the
    // account screen reads `SyncAgent::status`, kept by the sync process itself.
    fn set_entitlements(&mut self, _entitlements: &BTreeMap<String, String>) -> DeviceResult<()> {
        Ok(())
    }

    fn set_status(&mut self, _status: &SyncStatus) -> DeviceResult<()> {
        Ok(())
    }
}
