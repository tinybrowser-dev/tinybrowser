use rt::SyncRwLock;
use std::sync::{Arc, RwLockReadGuard};

use crate::protocol::TimeZone;

// https://tc39.es/ecma262/#sec-local-time-zone-adjustment
pub(crate) type TimeZoneCell = Arc<SyncRwLock<TimeZone>>;

pub(crate) fn time_zone_cell(zone: TimeZone) -> TimeZoneCell {
    Arc::new(SyncRwLock::new(zone))
}

pub(crate) fn read_time_zone(cell: &TimeZoneCell) -> RwLockReadGuard<'_, TimeZone> {
    cell.read()
}

pub(crate) fn write_time_zone(cell: &TimeZoneCell, zone: TimeZone) {
    *cell.write() = zone;
}
