varnish::run_vtc_tests!("tests/*.vtc");

/// Measure time in VCL
#[varnish::vmod(docs = "README.md")]
mod timestamp {
    use std::mem;
    use std::ops::Add;
    use std::time::{Duration, Instant, SystemTime};

    use varnish::ffi::VCL_DURATION;

    /// Just return the current system time. This will actually return different values if called
    /// multiple times in the same VCL subroutine, contrary to the `now` keyword that always has
    /// the same value for a given subroutine.
    pub fn now() -> SystemTime {
        SystemTime::now()
    }

    /// Add `time` and `duration` and return the resulting time. A negative `duration` fails the VCL.
    pub fn add_duration(time: SystemTime, duration: Duration) -> SystemTime {
        // No check needed: a `Duration` is never negative, the VCL fails before we get called
        time.add(duration)
    }

    /// Return the absolute value of `duration`, e.g. to compare two times whatever their order:
    /// `timestamp.abs(t1 - t2) < 5s`
    pub fn abs(duration: VCL_DURATION) -> Result<Duration, String> {
        // Unlike a `Duration`, a `VCL_DURATION` can be negative or NaN, and it's up to us to handle
        // it. This is the raw number of seconds, as an `f64`.
        let secs = duration.0 .0;
        Duration::try_from_secs_f64(secs.abs()).map_err(|e| format!("abs: {e}"))
    }

    /// Returns the duration since the same function was called for the last time (in the same task).
    /// If it's the first time it's been called, return 0.
    ///
    /// There could be only one type of per-task shared context data type in a Varnish VMOD.
    pub fn timestamp(#[shared_per_task] shared: &mut Option<Box<Instant>>) -> Duration {
        // we will need this either way
        let now = Instant::now();

        match shared {
            None => {
                // This is the first time we're running this function in the task's context
                *shared = Some(Box::new(now));
                Duration::default()
            }
            Some(shared) => {
                // Update box content in-place to the new value, and get the old value
                let old_now = mem::replace(&mut **shared, now);
                // Since Instant implements Copy, we can continue using it and subtract the old value
                now.duration_since(old_now)
            }
        }
    }
}
