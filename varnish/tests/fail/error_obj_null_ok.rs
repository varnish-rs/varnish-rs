struct Mixed;
struct SelfAfterOption;
struct NotFirst;
struct InConstructor;
struct MutRef;
struct SelfReceiver;
struct NoSelf;

#[varnish::vmod]
mod err {
    use super::*;

    impl Mixed {
        pub fn new() -> Self {
            Mixed
        }
        pub fn skippable(this: Option<&Self>) {}
        pub fn required(&self) {}
    }

    impl SelfAfterOption {
        pub fn new() -> Self {
            SelfAfterOption
        }
        pub fn required(&self) {}
        pub fn skippable(this: Option<&Self>) {}
    }

    impl NotFirst {
        pub fn new() -> Self {
            NotFirst
        }
        pub fn method(a: i64, this: Option<&Self>) {}
    }

    impl InConstructor {
        pub fn new(this: Option<&Self>) -> Self {
            InConstructor
        }
    }

    impl MutRef {
        pub fn new() -> Self {
            MutRef
        }
        pub fn method(this: Option<&mut Self>) {}
    }

    impl SelfReceiver {
        pub fn new() -> Self {
            SelfReceiver
        }
        pub fn method(self: Option<&Self>) {}
    }

    impl NoSelf {
        pub fn new() -> Self {
            NoSelf
        }
        pub fn method(a: i64) {}
    }
}

fn main() {}
