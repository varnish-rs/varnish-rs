#![expect(unused_variables)]

use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicUsize, Ordering};

use varnish::ffi::{vmod_data, vmod_priv, vrt_ctx};
use varnish::vmod;

static DROPPED: AtomicUsize = AtomicUsize::new(0);

// Not the ones of `varnish::vcl`, that the generated code uses

pub struct Workspace(String);

impl Drop for Workspace {
    fn drop(&mut self) {
        DROPPED.fetch_add(1, Ordering::Relaxed);
    }
}

pub struct Ctx;

#[vmod]
mod shared_names {
    use super::Workspace;

    pub fn per_task(#[shared_per_task] ws: &mut Option<Box<Workspace>>) {
        *ws = Some(Box::new(Workspace("shared".to_string())));
    }
}

/// This one also needs the `Workspace` of `varnish::vcl`, so it uses a path for the other one
#[vmod]
mod shared_paths {
    use varnish::vcl::Workspace;

    pub fn per_task(#[shared_per_task] ws: &mut Option<Box<super::Workspace>>) {
        *ws = Some(Box::new(super::Workspace("shared".to_string())));
    }

    pub fn workspace(ws: &mut Workspace) {}
}

// The two other ways to share an object: these only have to compile

#[vmod]
mod shared_names_others {
    use std::cell::RefCell;

    use super::{Ctx, Workspace};

    pub fn per_task(#[shared_per_task] ws: &RefCell<Option<Workspace>>) {}

    #[event]
    pub fn per_vcl(#[shared_per_vcl] ctx: &mut Option<Box<Ctx>>) {}
}

#[vmod]
mod shared_paths_others {
    use std::cell::RefCell;

    use super::Workspace;

    pub fn per_task(#[shared_per_task] ws: &RefCell<Option<self::Workspace>>) {}

    #[event]
    pub fn per_vcl(#[shared_per_vcl] ctx: &mut Option<Box<super::Ctx>>) {}
}

#[repr(C)]
struct Func {
    per_task: unsafe extern "C" fn(*mut vrt_ctx, *mut vmod_priv),
}

extern "C" {
    static Vmod_shared_names_Data: vmod_data;
    static Vmod_shared_paths_Data: vmod_data;
}

/// Like varnishd, call `per_task()`, then free the object at the end of the task
unsafe fn run_task(data: &vmod_data) {
    let func = &*data.func.cast::<Func>();
    let mut vp = vmod_priv {
        priv_: null_mut(),
        len: 0,
        methods: null(),
    };
    (func.per_task)(null_mut(), &mut vp);
    let fini = (*vp.methods).fini.expect("the object must have a `fini` callback");
    fini(null(), vp.priv_);
}

// trybuild also runs this: the compiler doesn't notice if an object is freed as the wrong type
fn main() {
    unsafe { run_task(&Vmod_shared_names_Data) };
    assert_eq!(DROPPED.load(Ordering::Relaxed), 1);
    unsafe { run_task(&Vmod_shared_paths_Data) };
    assert_eq!(DROPPED.load(Ordering::Relaxed), 2);
}
