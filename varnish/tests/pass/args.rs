use varnish::vmod;

fn main() {}

#[vmod]
mod args {
    use varnish::ffi::VCL_DURATION;
    use varnish::vcl::subroutine::Subroutine;

    pub fn arg_subroutine(_sub: Subroutine) {}

    pub fn arg_vcl_duration(_v: VCL_DURATION) {}
    pub fn opt_vcl_duration(_v: Option<VCL_DURATION>) {}
}
