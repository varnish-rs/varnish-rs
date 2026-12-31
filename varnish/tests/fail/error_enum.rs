#[varnish::vmod]
mod err_enum {
    enum NotPublic {
        A,
    }
    pub enum Empty {}
    pub enum Generic<const N: usize> {
        A,
    }
    #[vcl_rename(foo)]
    pub enum Renamed {
        A,
    }
    pub enum Variants {
        Tuple(i64),
        Struct { a: i64 },
        _Underscore,
        Été,
        #[vcl_rename(_a)]
        A,
        #[vcl_rename(C)]
        B,
        C,
        #[vcl_rename("d")]
        D,
        #[vcl_rename(include)]
        Include,
    }
    pub fn no_error_here(a: NotPublic, b: Empty, c: Generic, d: Renamed, e: Variants) {}
}

pub enum Outside {
    A,
}

#[varnish::vmod]
mod err_enum_args {
    use super::Outside;

    pub enum Mode {
        Fast,
        Slow,
    }

    pub fn outside(a: Outside) {}
    pub fn by_ref(a: &Mode) {}
    pub fn returned() -> Mode {
        Mode::Fast
    }
    pub fn required(#[required] a: Option<Mode>) {}
    pub fn default_str(#[default("Fast")] a: Mode) {}
    pub fn default_unknown(#[default(Mode::Medium)] a: Mode) {}
    pub fn default_short(#[default(Fast)] a: Mode) {}
    pub fn default_not_enum(#[default(Mode::Fast)] a: i64) {}
    #[event]
    pub fn event(a: Mode) {}
}

#[varnish::vmod]
mod err_enum_impl {
    use std::fmt::{Display, Formatter, Result};

    pub enum Mode {
        Fast,
    }
    impl Mode {
        pub fn name(&self) -> &'static str {
            "fast"
        }
    }
    // The same name as `Mode`
    impl r#Mode {
        pub fn raw_name(&self) -> &'static str {
            "fast"
        }
    }
    impl Display for Mode {
        fn fmt(&self, f: &mut Formatter<'_>) -> Result {
            f.write_str("fast")
        }
    }
    impl From<Mode> for i64 {
        fn from(_: Mode) -> Self {
            0
        }
    }
    pub fn f(a: Mode) {}
}

#[varnish::vmod]
mod err_enum_twice {
    #[cfg(any())]
    pub enum Mode {
        Fast,
    }
    #[cfg(not(any()))]
    pub enum Mode {
        Fast,
        Slow,
    }
    #[cfg(any())]
    pub enum r#Mode {
        Fast,
    }
    pub fn f(a: Mode) {}
}

#[varnish::vmod]
mod err_enum_cfg {
    pub enum Mode {
        Fast,
        #[cfg(any())]
        Slow,
    }
    pub fn f(a: Mode) {}
}

#[varnish::vmod]
mod err_enum_unused {
    pub enum Unused {
        A,
    }
    pub fn f() {}
}

fn main() {}
