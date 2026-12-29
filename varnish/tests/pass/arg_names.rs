//! Argument names that are keywords in Rust (`type`), in C (`default`), or in both (`static`)

#![expect(unused_variables)]

use varnish::vmod;

fn main() {}

pub struct Obj;

#[vmod]
mod arg_names {
    use super::Obj;

    pub fn mandatory(r#type: i64, default: i64, r#static: i64) {}

    pub fn optional(
        /// Docs of `type`
        r#type: i64,
        /// Docs of `default`
        default: Option<i64>,
        r#static: Option<&str>,
    ) {
    }

    /// In C, `valid_n` is also the name of the flag telling that `n` is set
    pub fn flag(n: Option<i64>, valid_n: i64) {}

    pub fn shared(
        #[shared_per_task] r#static: &mut Option<Box<i64>>,
        #[shared_per_vcl] default: Option<&i64>,
        r#type: Option<i64>,
    ) {
    }

    impl Obj {
        pub fn new(
            #[shared_per_vcl] default: &mut Option<Box<i64>>,
            r#type: Option<i64>,
        ) -> Self {
            Self
        }

        pub fn method(&self, default: i64, r#static: Option<i64>) {}
    }
}
