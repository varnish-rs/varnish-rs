#![allow(non_camel_case_types)]

pub struct kv;
pub struct obj;
pub struct kv1;
pub struct kv_a;

#[varnish::vmod]
mod function_method_collision {
    use super::*;

    pub fn kv1_set() {}

    impl kv1 {
        pub fn new() -> Self {
            Self
        }

        pub fn set(&self) {}
    }
}

#[varnish::vmod]
mod destructor_collision {
    use super::*;

    impl obj {
        pub fn new() -> Self {
            Self
        }

        pub fn _fini(&self) {}
    }
}

#[varnish::vmod]
mod method_method_collision {
    use super::*;

    impl kv {
        pub fn new() -> Self {
            Self
        }

        pub fn a_b(&self) {}
    }

    impl kv_a {
        #[vcl_rename(new_a)]
        pub fn new() -> Self {
            Self
        }

        pub fn b(&self) {}
    }
}

pub struct obj2;

#[varnish::vmod]
mod function_destructor_collision {
    use super::*;

    pub fn obj2__fini() {}

    impl obj2 {
        pub fn new() -> Self {
            Self
        }
    }
}

fn main() {}
