use varnish::vmod;

fn main() {}

varnish::assert_abi_vrt!();

#[vmod]
mod assert_abi_vrt {
    pub fn noop() {}
}
