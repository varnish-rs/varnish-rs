// With `vcl 4.0`, a function and a constructor can have VCL names that differ only by case.

pub struct Thing;

#[varnish::vmod]
mod function_constructor_case {
    use super::Thing;

    pub fn kv() {}

    impl Thing {
        #[vcl_rename(Kv)]
        pub fn new() -> Self {
            Self
        }
    }
}

fn main() {}
