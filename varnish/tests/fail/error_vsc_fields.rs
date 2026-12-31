use std::sync::atomic::AtomicU64;
use varnish::VscMetric;

#[derive(VscMetric)]
#[repr(C)]
pub struct BadFields {
    no_attribute: AtomicU64,

    #[counter]
    #[gauge]
    two_kinds: AtomicU64,

    #[counter(level = "bogus")]
    bad_level: AtomicU64,

    #[gauge(format = "bytes")]
    #[gauge(format = "duration")]
    same_kind_twice: AtomicU64,

    #[counter(level = "bogus")]
    #[gauge(format = "bogus")]
    two_kinds_and_bad_arguments: AtomicU64,
}

#[derive(VscMetric)]
#[repr(C)]
pub struct TupleStruct(AtomicU64);

#[derive(VscMetric)]
#[repr(C)]
pub struct Generic<AtomicU64> {
    #[counter]
    not_a_counter: AtomicU64,
}

#[derive(VscMetric)]
#[repr(C)]
pub enum Enum {
    Variant,
}

fn main() {}
