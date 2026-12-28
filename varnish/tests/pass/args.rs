use varnish::vmod;

fn main() {}

#[vmod]
mod args {
    use std::time::SystemTime;

    use varnish::ffi::{VCL_DURATION, VCL_TIME};
    use varnish::vcl::subroutine::Subroutine;

    pub fn arg_subroutine(_sub: Subroutine) {}

    pub fn arg_time(_v: SystemTime) {}
    pub fn opt_time(_v: Option<SystemTime>) {}

    pub fn arg_vcl_duration(_v: VCL_DURATION) {}
    pub fn opt_vcl_duration(_v: Option<VCL_DURATION>) {}

    pub fn arg_vcl_time(_v: VCL_TIME) {}
    pub fn opt_vcl_time(_v: Option<VCL_TIME>) {}
}
