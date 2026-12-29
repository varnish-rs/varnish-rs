varnish::run_vtc_tests!("tests/*.vtc");

/// An object holding on to the value of an enum
pub struct Formatter {
    case: enums::Case,
}

/// Demonstrates enum arguments: VCL can only pass one of the names listed by the enum.
///
/// Any other name is caught at VCL compile time: the `vcl.load` command fails with
/// "Wrong enum value", and lists the expected ones.
#[varnish::vmod(docs = "README.md")]
mod enums {
    use super::Formatter;

    /// The case to convert a string to
    #[derive(Clone, Copy)]
    pub enum Case {
        /// `Foo Bar` becomes `foo bar`
        #[vcl_rename(LOWER)]
        Lower,
        /// `Foo Bar` becomes `FOO BAR`
        #[vcl_rename(UPPER)]
        Upper,
    }

    /// The part of a string to look at
    #[derive(Clone, Copy)]
    pub enum Side {
        #[vcl_rename(BOTH)]
        Both,
        #[vcl_rename(START)]
        Start,
        #[vcl_rename(END)]
        End,
    }

    /// Convert a string to upper or lower case
    pub fn change_case(s: &str, to: Case) -> String {
        match to {
            Case::Lower => s.to_lowercase(),
            Case::Upper => s.to_uppercase(),
        }
    }

    /// Remove the spaces around a string
    pub fn trim(
        s: &str,
        /// Where to remove spaces from
        #[default(Side::Both)]
        side: Side,
    ) -> String {
        match side {
            Side::Both => s.trim(),
            Side::Start => s.trim_start(),
            Side::End => s.trim_end(),
        }
        .to_owned()
    }

    impl Formatter {
        pub fn new(to: Case) -> Self {
            Self { case: to }
        }

        /// Convert a string to the case given to the constructor, unless told otherwise
        pub fn format(&self, s: &str, to: Option<Case>) -> String {
            change_case(s, to.unwrap_or(self.case))
        }
    }
}
