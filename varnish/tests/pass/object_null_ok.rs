#![expect(unused_variables)]
#![expect(non_camel_case_types)]

use varnish::vmod;

fn main() {}

pub struct kv;

#[vmod]
mod null_ok {
    use super::kv;
    use varnish::vcl::Ctx;

    /// An object that VCL may leave uncreated
    impl kv {
        pub fn new(cap: Option<i64>) -> Self {
            Self
        }

        pub fn new_fixed() -> Self {
            Self
        }

        pub fn get(this: Option<&Self>, key: &str) -> String {
            String::default()
        }

        pub fn set(
            this: Option<&Self>,
            #[shared_per_task] tsk: &mut Option<Box<i64>>,
            key: &str,
            value: Option<&str>,
        ) {
        }

        pub fn check(this: Option<&Self>) -> Result<(), &'static str> {
            Ok(())
        }

        pub fn name<'a>(this: Option<&'a Self>, ctx: &Ctx) -> &'a str {
            ""
        }
    }
}
