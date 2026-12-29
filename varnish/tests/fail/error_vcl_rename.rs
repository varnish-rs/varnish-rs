pub struct Obj;

#[varnish::vmod]
mod vcl_rename_on_impl {
    use super::Obj;

    #[vcl_rename(foo)]
    impl Obj {
        pub fn new() -> Self {
            Self
        }
    }
}

#[varnish::vmod]
mod vcl_rename_arg {
    #[vcl_rename("foo")]
    pub fn not_ident() {}
    #[vcl_rename(_)]
    pub fn underscore() {}
}

fn main() {}
