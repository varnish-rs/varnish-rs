use varnish::vmod;

fn main() {}

struct Obj;

#[vmod]
mod errors {
    #[restrict(not_a_scope)]
    pub fn all(a: String) -> Vec<u8> {
        panic!()
    }

    pub unsafe fn f() -> Vec<u8> {
        panic!()
    }

    use super::Obj;

    impl Obj {
        pub fn new(#[vcl_name] n: &str) -> Option<Self> {
            panic!()
        }
    }
}
