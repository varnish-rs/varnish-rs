//! What `vmod_test` can't test, as it needs the `full` feature

/// Test vmod for builds without the `full` feature
#[varnish::vmod]
mod vrtest {
    use std::sync::OnceLock;

    use varnish::vcl::Event;

    /// Make the event function of this VCL return an error on the listed events, e.g.
    /// `"Cold,Discard"`
    pub fn fail_on(#[shared_per_vcl] failing: Option<&OnceLock<String>>, events: &str) {
        if let Some(failing) = failing {
            let _ = failing.set(events.to_owned());
        }
    }

    #[event]
    pub fn event(
        #[shared_per_vcl] failing: &mut Option<Box<OnceLock<String>>>,
        event: Event,
    ) -> Result<(), String> {
        if matches!(event, Event::Load) {
            *failing = Some(Box::default());
        }
        let name = format!("{event:?}");
        match failing.as_ref().and_then(|f| f.get()) {
            Some(events) if events.contains(&name) => Err(format!("asked to fail on {name}")),
            _ => Ok(()),
        }
    }
}
