#![expect(unused_variables)]

use varnish::vmod;

fn main() {}

/// An enum can have the name of any type that `#[vmod]` knows
#[vmod]
mod enum_names {
    pub enum Event {
        Start,
        Stop,
    }

    pub enum Duration {
        Short,
        Long,
    }

    pub fn event(a: Event, b: Option<Event>) {}

    pub fn duration(a: Duration) {}
}
