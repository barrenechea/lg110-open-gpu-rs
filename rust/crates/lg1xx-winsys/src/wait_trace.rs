//! The T-WAIT-TRACE wait timing and counters.
//!
//! This module ports the C T-WAIT-TRACE block (`lg1xx_winsys.c:62` to `:149`),
//! the process-wide wait timing the two blocking waits feed: `WAIT_CS` in
//! `lg1xx_fence_wait` and `GEM_WAIT_IDLE` in `lg1xx_bo_wait_idle`. With
//! `LG1XX_WAIT_TRACE` on it times and counts each wait, printing a per-call line
//! and a running `SUMMARY` every `LG1XX_WAIT_TRACE_BATCH` waits, and a final
//! `SUMMARY` from the winsys destroy. Unset or "0" gives no timing reads and no
//! output, the behaviour identical to the C.
//!
//! The counters are process-wide, matching the C statics (`:86` to `:88`). The C
//! keeps them as plain statics without a lock, the comment at `:74` to `:76`
//! recording that a single winsys is created, so the port keeps them in a mutex,
//! a safe tightening that keeps the printed counters consistent under the driver
//! threads. The knob read goes through `env_knob_on`, the table `read` the winsys
//! uses, and the table lists `LG1XX_WAIT_TRACE` as `TruthyFirstChar`, the C
//! `ev && ev[0] && ev[0] != '0'` gate (`:95`).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::device::env_knob_on;

/// The C `LG1XX_WAIT_TRACE_BATCH` (`lg1xx_winsys.c:78`): the running `SUMMARY`
/// prints every this many waits.
const WAIT_TRACE_BATCH: u64 = 64;

/// Mirror of the C `struct lg1xx_wait_stat` (`lg1xx_winsys.c:80`): the running
/// wait counters the trace accumulates per wait kind. The fields stay private to
/// this module, the wait functions only pass the stat reference to
/// [`wait_trace_add`] and [`wait_trace_dump`], matching the C call sites that
/// hand the stat pointer to the generic add.
pub(crate) struct WaitStat {
    /// The C `st->calls` (`:81`), the number of waits seen.
    calls: u64,
    /// The C `st->total_ms` (`:82`), the summed wait milliseconds.
    total_ms: u64,
    /// The C `st->timeouts` (`:83`), the number of waits that did not signal.
    timeouts: u64,
}

/// The C `lg1xx_wait_cs_stat` (`lg1xx_winsys.c:86`), the `WAIT_CS` counters.
pub(crate) static WAIT_CS_STAT: Mutex<WaitStat> = Mutex::new(WaitStat {
    calls: 0,
    total_ms: 0,
    timeouts: 0,
});

/// The C `lg1xx_wait_idle_stat` (`lg1xx_winsys.c:87`), the `GEM_WAIT_IDLE`
/// counters.
pub(crate) static WAIT_IDLE_STAT: Mutex<WaitStat> = Mutex::new(WaitStat {
    calls: 0,
    total_ms: 0,
    timeouts: 0,
});

/// The C `lg1xx_wait_trace_seen` (`lg1xx_winsys.c:88`): set once any wait saw the
/// trace on, so the destroy dump only emits when the trace was actually seen.
static WAIT_TRACE_SEEN: AtomicBool = AtomicBool::new(false);

/// Mirror of the C `lg1xx_wait_trace` (`lg1xx_winsys.c:91`): read
/// `LG1XX_WAIT_TRACE` per call, set the seen flag when it is on and report
/// whether to time the wait. The C reads the env per call, the port through
/// `env_knob_on` reads per call too, so a `setenv` between waits is seen.
pub(crate) fn wait_trace() -> bool {
    let on = env_knob_on("LG1XX_WAIT_TRACE");
    if on {
        WAIT_TRACE_SEEN.store(true, Ordering::Relaxed);
    }
    on
}

/// Mirror of the C `lg1xx_wait_trace_add` (`lg1xx_winsys.c:112`): accumulate one
/// wait into the stat and print the per-call line, plus a running `SUMMARY` every
/// `WAIT_TRACE_BATCH` calls. The C computes `took_ms` as `took_ns / 1000000`
/// (`:115`), the port the same integer division.
#[expect(
    clippy::similar_names,
    reason = "the parameter and local names mirror the C took_ns and took_ms at lg1xx_winsys.c:112 and :115"
)]
pub(crate) fn wait_trace_add(st: &Mutex<WaitStat>, who: &str, took_ns: u64, signalled: bool) {
    let took_ms = took_ns / 1_000_000;
    // The C has no poison concept, so recovering from poison matches it.
    let mut guard = st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.calls += 1;
    guard.total_ms += took_ms;
    if !signalled {
        guard.timeouts += 1;
    }

    lg1xx_log::stderr(format_args!(
        "[wait-trace] {} call={} took_ms={} status={} total_calls={} total_ms={} timeout_count={}\n",
        who,
        guard.calls,
        took_ms,
        if signalled { "signalled" } else { "timeout" },
        guard.calls,
        guard.total_ms,
        guard.timeouts,
    ));

    if guard.calls % WAIT_TRACE_BATCH == 0 {
        lg1xx_log::stderr(format_args!(
            "[wait-trace] SUMMARY {} total_calls={} total_ms={} timeout_count={}\n",
            who, guard.calls, guard.total_ms, guard.timeouts,
        ));
    }
}

/// Mirror of the C `lg1xx_wait_trace_dump` (`lg1xx_winsys.c:141`): print the
/// final `SUMMARY` line for one stat.
pub(crate) fn wait_trace_dump(who: &str, st: &Mutex<WaitStat>) {
    // The C has no poison concept, so recovering from poison matches it.
    let guard = st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    lg1xx_log::stderr(format_args!(
        "[wait-trace] SUMMARY {} total_calls={} total_ms={} timeout_count={}\n",
        who, guard.calls, guard.total_ms, guard.timeouts,
    ));
}

/// Mirror of the C `lg1xx_winsys_destroy` wait-trace dump (`lg1xx_winsys.c:472`
/// to `:475`): when the trace was seen, dump both stats. Only ever emits when
/// `LG1XX_WAIT_TRACE` was actually seen, matching the C `lg1xx_wait_trace_seen`
/// gate.
pub(crate) fn wait_trace_dump_seen() {
    if WAIT_TRACE_SEEN.load(Ordering::Relaxed) {
        wait_trace_dump("WAIT_CS", &WAIT_CS_STAT);
        wait_trace_dump("GEM_WAIT_IDLE", &WAIT_IDLE_STAT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pins the batch constant against the C `LG1XX_WAIT_TRACE_BATCH` 64.
    /// Negative control: changing the constant to any other value fails the
    /// assert.
    #[test]
    fn the_batch_constant_matches_the_c() {
        assert_eq!(WAIT_TRACE_BATCH, 64);
    }
}
