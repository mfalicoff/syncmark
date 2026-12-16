//! Logging that works in both builds: defmt over RTT on the DK, plain text over UARTE0 in the
//! Renode build. Format strings use only `{}` with integers and `&str`, which both accept.

#[cfg(feature = "rtt")]
macro_rules! info {
    ($($t:tt)*) => { defmt::info!($($t)*) };
}
#[cfg(feature = "rtt")]
macro_rules! warn {
    ($($t:tt)*) => { defmt::warn!($($t)*) };
}

#[cfg(feature = "sim")]
macro_rules! info {
    ($($t:tt)*) => { $crate::sim::log("INFO", format_args!($($t)*)) };
}
#[cfg(feature = "sim")]
macro_rules! warn {
    ($($t:tt)*) => { $crate::sim::log("WARN", format_args!($($t)*)) };
}

/// Short names for log lines (the core types only derive `Debug`).
pub fn input_name(input: syncmark_core::Input) -> &'static str {
    use syncmark_core::Input::*;
    match input {
        Up => "up",
        Down => "down",
        NextSlot => "next-slot",
        Sync => "sync",
        Acked { .. } => "acked",
        SyncFailed => "sync-failed",
        Pair => "pair",
    }
}

pub fn sync_name(sync: syncmark_core::SyncStatus) -> &'static str {
    use syncmark_core::SyncStatus::*;
    match sync {
        Idle => "idle",
        Syncing => "syncing",
        Synced => "synced",
        Failed => "failed",
    }
}
