pub struct Foo;

#[varnish::vmod]
mod two_constructors {
    use super::*;

    impl Foo {
        pub fn new() -> Self {
            Self
        }
    }

    impl Foo {
        #[vcl_rename(other)]
        pub fn other() -> Self {
            Self
        }
    }
}

#[varnish::vmod]
mod second_block_without_constructor {
    use super::*;

    impl Foo {
        pub fn new() -> Self {
            Self
        }
    }

    impl Foo {
        pub fn method(&self) {}
    }
}

// `r#Foo` is the same type
#[varnish::vmod]
mod raw_name {
    use super::*;

    impl Foo {
        pub fn new() -> Self {
            Self
        }
    }

    impl r#Foo {
        #[vcl_rename(other)]
        pub fn other() -> Self {
            Self
        }
    }
}

#[varnish::vmod]
mod struct_in_mod {
    pub struct Bar;

    impl Bar {
        pub fn new() -> Self {
            Self
        }
    }
}

fn main() {}
