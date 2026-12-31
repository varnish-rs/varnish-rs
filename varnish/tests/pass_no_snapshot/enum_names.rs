#![expect(unused_variables)]

use varnish::vmod;

fn main() {}

pub struct Object;

/// An enum can have the name of any type that `#[vmod]` knows, or that the generated code uses
#[vmod]
mod enum_names {
    // The variants have names of the prelude too
    use self::Answer::*;
    use super::Object;

    pub enum Event {
        Start,
        Stop,
    }

    pub enum Duration {
        Short,
        Long,
    }

    pub enum Box {
        A,
    }

    pub enum Default {
        A,
    }

    pub enum Option {
        A,
    }

    pub enum Result {
        A,
    }

    pub enum TryFrom {
        A,
    }

    pub enum Answer {
        Err,
        None,
        Ok,
        Some,
    }

    // These two are also the crates that the generated code uses
    #[expect(non_camel_case_types)]
    pub enum std {
        A,
    }

    #[expect(non_camel_case_types)]
    pub enum varnish {
        A,
    }

    // With or without `r#`, these are the same names
    pub enum Speed {
        r#Fast,
        Slow,
    }

    pub fn event(a: Event, b: ::std::option::Option<Event>) {}

    pub fn duration(a: Duration) {}

    pub fn crates(a: std, b: varnish) {}

    pub fn raw_type(a: r#Speed, b: ::std::option::Option<r#Speed>) {}

    pub fn raw_default(
        #[default(Speed::Fast)] a: Speed,
        #[default(Speed::r#Slow)] b: Speed,
        #[default(r#Speed::Slow)] c: Speed,
    ) {
    }

    // `drop()` is in the prelude too, and all the rest adds code that uses it
    #[restrict(client)]
    pub fn drop(
        #[shared_per_task] task: &::std::cell::RefCell<::std::option::Option<i64>>,
        a: Box,
        b: Default,
        c: Option,
        d: Result,
        e: TryFrom,
    ) -> i64 {
        0
    }

    pub fn answer(a: ::std::option::Option<Answer>) -> i64 {
        match a.unwrap_or(None) {
            None => 0,
            Some => 1,
            Ok => 2,
            Err => 3,
        }
    }

    impl Object {
        pub fn new(a: Box) -> Self {
            Self
        }
    }
}
