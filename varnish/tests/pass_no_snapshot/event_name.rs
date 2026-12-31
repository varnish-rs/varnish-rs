// An event function has no VCL name, so a function can be renamed like one.

#[varnish::vmod]
mod event_name {
    use varnish::vcl::Event;

    #[event]
    pub fn event(_event: Event) {}

    #[vcl_rename(event)]
    pub fn other() {}
}

fn main() {}
