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

fn main() {}
