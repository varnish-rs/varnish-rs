use std::sync::atomic::AtomicU64;
use varnish::VscMetric;

#[derive(VscMetric)]
#[repr(C, align(64))]
pub struct OverAligned {
    #[counter]
    hits: AtomicU64,
}

#[derive(VscMetric)]
#[repr(C)]
#[repr(align(64))]
pub struct OverAlignedSplit {
    #[counter]
    hits: AtomicU64,
}

#[derive(VscMetric)]
pub struct NoReprC {
    #[counter]
    hits: AtomicU64,
}

#[derive(VscMetric)]
#[repr(C, align(64,))]
pub struct TrailingComma {
    #[counter]
    hits: AtomicU64,
}

fn main() {}
