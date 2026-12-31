pub struct Foo;

#[varnish::vmod]
mod renamed_method_collision {
    use super::*;

    impl Foo {
        pub fn new() -> Self {
            Self
        }

        #[vcl_rename(lookup)]
        pub fn find(&self) {}

        #[vcl_rename(lookup)]
        pub fn search(&self) {}
    }
}

#[varnish::vmod]
mod case_only_collision {
    pub fn get() {}

    #[vcl_rename(GET)]
    pub fn get2() {}
}

fn main() {}
