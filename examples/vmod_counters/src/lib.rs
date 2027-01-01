use std::sync::atomic::AtomicU64;

use varnish::vcl::VclError;
use varnish::{Vsc, VscMetric};

varnish::run_vtc_tests!("tests/*.vtc");

#[derive(VscMetric)]
#[repr(C)] // required for correct memory layout
pub struct VariousStats {
    /// Some arbitrary counter
    #[counter]
    foo: AtomicU64,

    /// Some arbitrary gauge
    #[gauge]
    temperature: AtomicU64,

    /// An arbitrary gauge with a longer description
    ///
    /// A more detailed description than the above oneliner could go here.
    #[gauge(level = "debug", format = "bytes")]
    memory: AtomicU64,

    /// Some arbitrary bitmap
    #[bitmap]
    flags: AtomicU64,
}

pub struct Stats {
    stats: Vsc<VariousStats>,
}

/// `get_flags()` returns an `i64`, whose last bit is the sign: only bits 0 to 62 can be used.
fn flag_mask(bit: i64) -> Result<u64, VclError> {
    if (0..=62).contains(&bit) {
        Ok(1 << bit)
    } else {
        Err(VclError::new(format!(
            "bit must be between 0 and 62, got {bit}"
        )))
    }
}

#[varnish::vmod(docs = "README.md")]
mod stats {
    use varnish::vcl::VclError;
    use varnish::Vsc;

    use super::{flag_mask, Stats, VariousStats};

    impl Stats {
        #[allow(clippy::new_without_default)]
        pub fn new() -> Self {
            let stats = Vsc::<VariousStats>::new("mystats", "default");
            Self { stats }
        }

        pub fn increment_foo(&self) {
            self.stats
                .foo
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }

        pub fn get_foo(&self) -> i64 {
            self.stats
                .foo
                .load(std::sync::atomic::Ordering::Relaxed)
                .try_into()
                .expect("counter value must fit in i64")
        }

        /// Fails the VCL if `value` is negative: the gauge is unsigned.
        pub fn update_temperature(&self, value: i64) -> Result<(), VclError> {
            let value = u64::try_from(value)
                .map_err(|_| format!("temperature can't be negative, got {value}"))?;
            self.stats
                .temperature
                .store(value, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        }

        pub fn get_temperature(&self) -> i64 {
            self.stats
                .temperature
                .load(std::sync::atomic::Ordering::Relaxed)
                .try_into()
                .expect("temperature value must fit in i64")
        }

        pub fn get_memory(&self) -> i64 {
            self.stats
                .memory
                .load(std::sync::atomic::Ordering::Relaxed)
                .try_into()
                .expect("memory value must fit in i64")
        }

        /// Fails the VCL if `value` is negative: the gauge is unsigned.
        pub fn update_memory(&self, value: i64) -> Result<(), VclError> {
            let value = u64::try_from(value)
                .map_err(|_| format!("memory can't be negative, got {value}"))?;
            self.stats
                .memory
                .store(value, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        }

        /// Fails the VCL if `bit` is not between 0 and 62.
        pub fn set_flag(&self, bit: i64) -> Result<(), VclError> {
            let mask = flag_mask(bit)?;
            self.stats
                .flags
                .fetch_or(mask, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        }

        /// Fails the VCL if `bit` is not between 0 and 62.
        pub fn clear_flag(&self, bit: i64) -> Result<(), VclError> {
            let mask = !flag_mask(bit)?;
            self.stats
                .flags
                .fetch_and(mask, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        }

        pub fn get_flags(&self) -> i64 {
            self.stats
                .flags
                .load(std::sync::atomic::Ordering::Relaxed)
                .try_into()
                .expect("flags value must fit in i64")
        }
    }
}
