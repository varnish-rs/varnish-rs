use std::sync::atomic::AtomicU64;
use varnish::{Vsc, VscMetric};

#[derive(VscMetric)]
#[repr(C)]
pub struct BadArguments {
    #[counter(level = "bogus")]
    bad_level: AtomicU64,

    #[gauge(format = "bogus")]
    bad_format: AtomicU64,

    #[counter(lvl = "debug")]
    misspelled: AtomicU64,

    #[gauge(foo)]
    unknown: AtomicU64,

    #[bitmap(format = "bytes")]
    bitmap_format: AtomicU64,

    #[counter = "x"]
    name_value: AtomicU64,

    #[counter(level = debug)]
    unquoted: AtomicU64,

    #[counter]
    #[counter(lvl = "debug")]
    repeated: AtomicU64,

    #[counter(level = "bogus", lvl = "debug", format = 3)]
    several: AtomicU64,
}

fn main() {
    // The errors above are enough: this must not add one about a missing `VscMetric`
    Vsc::<BadArguments>::new("name", "prefix");
}
