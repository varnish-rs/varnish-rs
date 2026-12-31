use varnish::vmod;

fn main() {}

type Result<T> = std::result::Result<T, String>;

pub struct Object;

#[vmod]
mod result_aliases {
    use varnish::vcl::VclResult;

    use super::{Object, Result};

    #[event]
    pub fn on_event() -> VclResult<()> {
        Ok(())
    }

    pub fn vcl_result() -> VclResult<i64> {
        Ok(0)
    }

    pub fn full_path() -> varnish::vcl::VclResult<String> {
        Ok(String::new())
    }

    pub fn user_alias(s: &str) -> Result<i64> {
        s.parse().map_err(|_| "not a number".to_string())
    }

    impl Object {
        pub fn new() -> VclResult<Self> {
            Ok(Self)
        }

        pub fn method(&self) -> super::Result<bool> {
            Ok(true)
        }
    }
}

/// An enum can still have the name of the alias
#[vmod]
mod vcl_result_enum {
    pub enum VclResult {
        A,
    }

    pub fn f(_a: VclResult) {}
}
