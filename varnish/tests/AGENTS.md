# varnish/tests — macro-output fixtures + integration subcrate

See also: [varnish/](../AGENTS.md) · [varnish-macros](../../varnish-macros/AGENTS.md) · [examples](../../examples/AGENTS.md)

Two unrelated things live here: macro-output test fixtures, and a real integration-test subcrate.

## Macro-output fixtures (trybuild + insta)

- `compile.rs` — trybuild harness. `fail/*.rs` must fail to compile, paired with expected `fail/*.stderr`; its output must be identical with and without `full` (the vrt pass reuses the same `.stderr`). `fail_vrt/*.rs` same, gated on `not(full)`: `full`-only arg/return types (`BackendRef`, `Probe`, `SocketAddr`, `FetchFilters`...) must get the macro's "requires the `full` feature" error. `pass/*.rs` must compile, with and without `full` (`just check-vrt-abi` runs the vrt pass). `pass_no_snapshot/*.rs` same, but not read by the insta harness: these fixtures only have to compile, and their snapshots, one set per Varnish version, would be noise. `pass_full/*.rs` must compile, gated on `full` (fixtures using filters, probes, `SocketAddr`...). `pass_ffi/*.rs` must compile, gated on `ffi` feature. `pass_vrt/*.rs` must compile, gated on `not(full)`, and `fail_full/*.rs` must fail, gated on `full`: both hold the same `assert_abi_vrt!` fixture. Neither is read by the insta harness.
- Same `pass/*.rs`, `pass_full/*.rs` and `pass_ffi/*.rs` fixtures are **also** read by `varnish-macros/src/tests.rs` (insta) — parser/generator run directly, 4 outputs snapshotted per fixture (`@model`, `@docs`, `@code`, `@json`) into `varnish/snapshots<version>/`, path picked via full `env!("VARNISHAPI_VERSION_NUMBER")` (major.minor.patch, or `trunk`) — not just major version. `varnish/snapshots*` holds more entries than that, but only `snapshotstrunk` and one `snapshotsX.Y.0` per supported Varnish minor version (e.g. `snapshots9.0.0`) are real directories with actual snapshot data — every other entry (e.g. `snapshots9.0.3`) is a **symlink** pointing at the `X.Y.0` directory of its minor version, added per patch release instead of duplicating data.
- **Update both**: `just bless` (regens insta snapshots + trybuild `.stderr` for the currently-installed Varnish version). `just bless-all` does all versions via Docker.
- New pass-fixture in `tests/pass/*.rs` (or `pass_full/` if it needs `full`) → auto-exercised by both harnesses. New fail-fixture → add `tests/fail/X.rs` (or `fail_vrt/` if it only fails without `full`), generate `X.stderr` via `just bless`.
- Unreferenced snapshots across version dirs are OK (`--unreferenced=ignore`) — some fixtures may exist only for some versions.

## `vmod_test/` subcrate

Real workspace member, crate name `vmod_test`, VCL module name `rustest` (`import rustest from "${vmod}";` — that's the name to look for at the VCL-import/build-artifact boundary, not the crate name), `varnish = { features = ["ffi"] }`. Exercises nearly every framework feature: workspace reservation, hashing controls, probes, IP building, blobs, backends. Embeds `varnish::run_vtc_tests!("tests/*.vtc")` over a `tests/*.vtc` file per scenario.

**This is the closest thing to a full `varnishd` integration test** — when adding a new framework feature, add coverage here (or in a matching `examples/vmod_*`), not just unit tests.

## `vmod_test_vrt/` subcrate

What `vmod_test` can't cover, as it needs `full`. Its `tests-vrt/*.vtc` are only valid for a build without `full`, so they have no `run_vtc_tests!`: `just check-vrt-abi` builds the crate and runs them.
