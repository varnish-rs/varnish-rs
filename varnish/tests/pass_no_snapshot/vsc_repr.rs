use std::sync::atomic::AtomicU64;
use varnish::VscMetric;

// Every way of asking for `repr(C)` with an alignment that Varnish provides

#[derive(VscMetric)]
#[repr(C, align(8))]
pub struct ReprCFirst {
    #[counter]
    hits: AtomicU64,
}

#[derive(VscMetric)]
#[repr(align(8), C)]
pub struct ReprCLast {
    #[counter]
    hits: AtomicU64,
}

#[derive(VscMetric)]
#[repr(C)]
#[repr(align(8))]
pub struct SplitRepr {
    #[counter]
    hits: AtomicU64,
}

// An argument given by a macro reaches the derive in an invisible group
macro_rules! stats {
    ($name:ident, $level:literal, $format:expr) => {
        #[derive(VscMetric)]
        #[repr(C)]
        pub struct $name {
            #[counter(level = $level, format = $format)]
            hits: AtomicU64,
        }
    };
}
stats!(FromMacro, "debug", "bytes");

// The generated code must not depend on the names of this module
#[allow(non_upper_case_globals)]
pub static arg0: u8 = 0;
#[allow(non_upper_case_globals)]
pub static hits: u8 = 0;

fn main() {}
