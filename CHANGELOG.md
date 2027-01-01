# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.9.0](https://github.com/varnish-rs/varnish-rs/compare/v0.8.0...v0.9.0) - 2027-01-01

### Fixed

- fail fetch/delivery when a processor returns an error ([#360](https://github.com/varnish-rs/varnish-rs/pull/360))
- fix comment ([#326](https://github.com/varnish-rs/varnish-rs/pull/326))

### Other

- Don't panic the child when an event function fails on Warm or Cold ([#418](https://github.com/varnish-rs/varnish-rs/pull/418))
- Correct documentation ([#417](https://github.com/varnish-rs/varnish-rs/pull/417))
- Don't panic on an oversized count or a refused filter ([#420](https://github.com/varnish-rs/varnish-rs/pull/420))
- Read the Varnish version from the headers, fix dev scripts ([#423](https://github.com/varnish-rs/varnish-rs/pull/423))
- Accept `VclResult<T>` and `Result<T>` in `#[vmod]` ([#422](https://github.com/varnish-rs/varnish-rs/pull/422))
- Fail the VCL on values vmod_counters cannot hold ([#421](https://github.com/varnish-rs/varnish-rs/pull/421))
- Drop the response object when its body can't be set up ([#419](https://github.com/varnish-rs/varnish-rs/pull/419))
- Fix the vmod lookup, test names and errors of the VTC harness ([#412](https://github.com/varnish-rs/varnish-rs/pull/412))
- Guard Ctx against a missing subroutine and a null body chunk ([#411](https://github.com/varnish-rs/varnish-rs/pull/411))
- Export `VdpAction` from `varnish::vcl` ([#410](https://github.com/varnish-rs/varnish-rs/pull/410))
- Fix misleading output of the `#[vmod]` macro ([#414](https://github.com/varnish-rs/varnish-rs/pull/414))
- Fix three small bugs in the VSC reader and publisher ([#413](https://github.com/varnish-rs/varnish-rs/pull/413))
- Give an omitted `Option` argument its `#[default(...)]` ([#407](https://github.com/varnish-rs/varnish-rs/pull/407))
- Don't mix up the types of a vmod with the ones of the generated code ([#403](https://github.com/varnish-rs/varnish-rs/pull/403))
- Drop the last Varnish 8.0 code, and fail the build below Varnish 9.0 ([#401](https://github.com/varnish-rs/varnish-rs/pull/401))
- Accept enums as VMOD function arguments ([#396](https://github.com/varnish-rs/varnish-rs/pull/396))
- Stop aborting on counters whose name or description isn't valid UTF-8 ([#400](https://github.com/varnish-rs/varnish-rs/pull/400))
- Free the VSM handle when a `MetricsReader` or its builder is dropped ([#399](https://github.com/varnish-rs/varnish-rs/pull/399))
- Make `MetricsReader::update()` see counters created or destroyed after `build()` ([#398](https://github.com/varnish-rs/varnish-rs/pull/398))
- Add `Probe::expect_close` so VCL probes keep their `.expect_close` ([#369](https://github.com/varnish-rs/varnish-rs/pull/369))
- Set the magic of blobs built with `Workspace::vcl_blob_builder()` ([#372](https://github.com/varnish-rs/varnish-rs/pull/372))
- Fix vmod arguments named like Rust or C keywords ([#397](https://github.com/varnish-rs/varnish-rs/pull/397))
- Fail the VCL on a negative or NaN `Duration` argument instead of panicking ([#376](https://github.com/varnish-rs/varnish-rs/pull/376))
- Fix the `getip` callback and the partly initialized `http_conn` of Rust backends ([#381](https://github.com/varnish-rs/varnish-rs/pull/381))
- Pass the `Vsc::new()` prefix as a printf argument, not as the format ([#380](https://github.com/varnish-rs/varnish-rs/pull/380))
- Emit valid JSON from the default `backend.list` callbacks ([#377](https://github.com/varnish-rs/varnish-rs/pull/377))
- 0.8+ supports libvarnish 9.0 and 9.1 ([#348](https://github.com/varnish-rs/varnish-rs/pull/348))
- add snapshots link for Varnish 9.1.1 ([#357](https://github.com/varnish-rs/varnish-rs/pull/357))
- Fix the double close in VclBackend::pipe() ([#345](https://github.com/varnish-rs/varnish-rs/pull/345))
- Treat a probe with no .url or .request as GET / ([#335](https://github.com/varnish-rs/varnish-rs/pull/335))
- Add `full` Cargo feature for $ABI vrt VMOD support ([#324](https://github.com/varnish-rs/varnish-rs/pull/324))
- Fix soundness bugs around the workspace and raw pointers ([#415](https://github.com/varnish-rs/varnish-rs/pull/415))
- Pass an int as the precision of a `%.*s` argument ([#409](https://github.com/varnish-rs/varnish-rs/pull/409))
- Fix clippy lints that break CI on Rust 1.101 ([#363](https://github.com/varnish-rs/varnish-rs/pull/363))
- *(deps)* update bindgen_helpers to 0.8.0 ([#354](https://github.com/varnish-rs/varnish-rs/pull/354))
- post release tweaks ([#328](https://github.com/varnish-rs/varnish-rs/pull/328))
- Accept `#[default(1f64)]` on an `f64` argument ([#406](https://github.com/varnish-rs/varnish-rs/pull/406))
- Describe a VSC segment with the doc comment of its struct ([#404](https://github.com/varnish-rs/varnish-rs/pull/404))
- Report unusable `#[default(...)]` strings on the argument ([#405](https://github.com/varnish-rs/varnish-rs/pull/405))
- Read numeric `#[default(...)]` values as Rust literals ([#385](https://github.com/varnish-rs/varnish-rs/pull/385))
- Keep doc lines in source order below a `#[vmod]` helper attribute ([#373](https://github.com/varnish-rs/varnish-rs/pull/373))
- Keep every line of a VSC counter's long description ([#383](https://github.com/varnish-rs/varnish-rs/pull/383))
- Keep the indentation of doc comments in generated VMOD docs ([#349](https://github.com/varnish-rs/varnish-rs/pull/349))
- Fix clippy lints that break CI on Rust 1.99 ([#334](https://github.com/varnish-rs/varnish-rs/pull/334))

### Changed

- **Breaking**: most of the API now sits behind the new `full` feature, enabled by default. Builds using `default-features = false` now get the `$ABI vrt` subset; add `features = ["full"]` to keep the previous API.
- **Breaking**: `Probe` has a new `expect_close` field: code building one must set it, or end with `..Default::default()`. With `true`, the VCL default, the probe fails if the backend does not close the connection within `timeout`, so a `Request::Text` HTTP request should include `Connection: close`. Until now Varnish was always told `false`; a `Probe` deserialized without the field now gets `true` too ([#365](https://github.com/varnish-rs/varnish-rs/issues/365))
- **Breaking**: converting a `VCL_DURATION` to a `Duration`, or a `VCL_PROBE` to an `Option<Probe>`, now uses `TryFrom` instead of `From`, and fails if a duration is negative or NaN ([#374](https://github.com/varnish-rs/varnish-rs/issues/374))
- `varnish_sys::ffi`: libc helpers pulled in from system headers (`strncpy`, `memchr`, `strndup`, ...) now take and return `usize` for `size_t` instead of `c_ulong`. Bindgen now runs with `-fno-builtin`, so that clang >= 23 no longer turns these into opaque `__BindgenOpaqueArray8` types.
- The default `VclBackend::pipe()` logs `Backend does not support pipe` as `VCL_Error` instead of `Error`, like Varnish does for a backend that can't pipe.
- Building against Varnish older than 9.0, unsupported since 0.8.0, now stops in the `varnish-sys` build script with an error pointing to the [version table](https://github.com/varnish-rs/varnish-rs#requirements). The build used to go on, and only versions older than 8.0 got a warning.

### Added

- `$ABI vrt` support: building without the `full` feature produces a vmod restricted to the `vrt.h` API, loadable by any `varnishd` sharing the VRT major version.
- `assert_abi_vrt!`: compile-time check that a vmod crate is built as `$ABI vrt`, for when feature unification turns `full` back on.
- `VCL_DURATION` can be used as an argument type, to receive the raw value of a duration, negative and NaN included ([#374](https://github.com/varnish-rs/varnish-rs/issues/374))
- `ENUM` arguments: a `pub enum` declared inside the `#[vmod]` module can be used as an argument type. VCL compilation fails if it is given anything but one of the variants, which `#[vcl_rename]` can rename.
- `#[vcl_rename]` accepts Rust keywords, like `match`
- `FetchProcCtx::error()` and `DeliveryProcCtx::error()`: fail the fetch or delivery with a custom message (`FetchError` / `Error`) instead of the generic one logged for `PullResult::Err` / `PushResult::Err`. Processing fails even if the processor then returns `Ok` ([#355](https://github.com/varnish-rs/varnish-rs/issues/355))
- `Probe` implements `Default`, with the same values as an empty VCL `probe {}`. Set only the fields you need and end with `..Default::default()`: that code also keeps compiling when `Probe` gets a new field
- `varnish::vcl::VdpAction`: the action type of `DeliveryProcessor::push()` can now be imported without the `ffi` feature ([#359](https://github.com/varnish-rs/varnish-rs/issues/359))

### Fixed

- A VCL probe now keeps its `.expect_close` when it goes through a `Probe`. It was always turned into `false`, while VCL defaults to `true`, so a backend answering the expected status but keeping the connection open past `timeout` was counted as healthy. Such a backend now turns sick, as it does with the same probe in plain VCL. To keep it healthy, set `.expect_close = false` in the probe: each check then lasts the full `.timeout` ([#365](https://github.com/varnish-rs/varnish-rs/issues/365))
- Keep the indentation of doc comments in the generated VMOD docs: code blocks and nested lists were flattened to the left margin
- Lines starting with `#` in a fenced code block of a doc comment, like shell or VCL comments, are no longer changed in the generated VMOD docs: they were taken for headings and got extra `#`
- Set the magic of the `VCL_BLOB` built by `Workspace::vcl_blob_builder()` (`WsBlobBuffer::finish()`); it was left at 0, so Varnish panicked the child as soon as it checked the blob, e.g. in `blob.equal()` or `set beresp.body` ([#371](https://github.com/varnish-rs/varnish-rs/issues/371))
- `Workspace::copy_blob()` accepts an empty slice and returns an empty `VCL_BLOB`, instead of failing
- `Workspace::slice_builder()` with a zero-sized type, like `()`, is now a compile error instead of a division by zero at runtime
- A `TestCtx` can be moved: its `Ctx` used a dangling workspace pointer afterwards
- Stop closing the client fd when the `TcpStream` given to `VclBackend::pipe()` is dropped. Varnish closes it too, and the second close panicked the child with `EBADF`, default implementation included. The stream is now a duplicate of the client connection: dropping it no longer closes Varnish's descriptor, but `shutdown()` and socket options still apply to the connection Varnish holds ([#331](https://github.com/varnish-rs/varnish-rs/issues/331))
- Keep doc comment lines in source order when `#[restrict]`, `#[vcl_rename]`, `#[event]` or an argument attribute (`#[default]`, `#[required]`, `#[shared_per_task]`...) is written above them: the last line took the place of the attribute, in the generated VMOD docs and in the item's rustdoc ([#370](https://github.com/varnish-rs/varnish-rs/issues/370))
- An argument named with a raw identifier, like `r#type`, is now `type` in VCL and in the generated VMOD docs. It kept its `r#`: VCL could not give it by name, and the macro panicked if it was optional
- The runtime error of a `#[restrict]` function called from the wrong subroutine now gives its `#[vcl_rename]` name, the one used in VCL, instead of its Rust name
- A function with an optional argument no longer breaks every VCL that imports the vmod if one of its arguments has a name that C can't use, like `default`, `linux` or `r#type` ([#394](https://github.com/varnish-rs/varnish-rs/issues/394))
- An `Option` argument with a `#[default(...)]` now gets this default when VCL omits it, as the generated docs say, instead of `None` ([#395](https://github.com/varnish-rs/varnish-rs/issues/395))
- A `#[vmod]` module can now have names like `Result`, `Option` or `Box`, declared or imported. The generated code took them for the standard ones: with `use std::io::Result` in the module, a function with a `&str` argument didn't compile, for instance
- `#[vmod]` functions, methods, constructors and events can now return `VclResult<T>`, or an alias called `Result` with only one type argument, like `Result<T>`. They were refused as an unsupported type. The error type must still convert to `VclError`, which `std::io::Error` doesn't
- Free the object of a `#[shared_per_task] &mut Option<Box<T>>` argument as a `T` when `T` is a type of your own called `Ctx` or `Workspace`, or a path like `super::Config` in a module that has another `Config`. It was freed as the other type of the same name, without any compilation error: its `Drop` didn't run, and releasing its memory with the wrong layout is undefined behavior
- The type of a `#[shared_per_task]` or `#[shared_per_vcl]` argument can now be a path that starts with `super::` or `self::`, without importing the type too
- The docs no longer list `&[u8]`, `Option<Probe>`, `Option<CowProbe>` and `Option<SocketAddr>` as return types: they never compiled. They now show how to return a `VCL_BLOB` ([#343](https://github.com/varnish-rs/varnish-rs/issues/343))
- Accept a VCL probe with neither `.url` nor `.request` as a `Probe` argument, treating it as a `GET /` like Varnish does, instead of panicking
- A negative (`-1s`) or NaN VCL duration given to a `Duration` argument now fails the VCL with an error instead of panicking the child. One too large becomes `Duration::MAX` ([#374](https://github.com/varnish-rs/varnish-rs/issues/374))
- Keep `Probe::threshold` when converting a `Probe` to a `VCL_PROBE`; it was dropped, so Varnish fell back to its default of 3
- Dropping a `MetricsReader`, or a `MetricsReaderBuilder` that didn't attach, now frees its VSM handle. It was leaked, and each reader left 5 file descriptors open
- Emit valid JSON from the default `VclBackend::report_json()`, `VclBackend::report_details_json()` and `VclDirector::report_details_json()`. The state was not quoted (`[0, 0, healthy]`) and `{}` lacked the trailing comma Varnish expects, so `backend.list -j` and `backend.list -j -p` returned invalid JSON as soon as a backend or director relying on them was loaded ([#375](https://github.com/varnish-rs/varnish-rs/issues/375))
- A `FetchProcessor` returning `PullResult::Err` now fails the fetch and logs `FetchError: Fetch filter <name> failed`. Before, Varnish treated the truncated body as complete: it cached it and sent it with the wrong length, leaving the client hanging ([#355](https://github.com/varnish-rs/varnish-rs/issues/355))
- A `FetchProcessor::pull()` or `VclResponse::read()` returning more bytes than its buffer holds now fails the fetch with a `FetchError`. It panicked the child, or let Varnish read past the buffer
- `Vsc::new()` now hands `module_prefix` to Varnish as the argument of a `%s` format instead of as the format itself. Before, a `%` in the prefix was interpreted: `%%` became `%` in the counter names, and conversions like `%s` or `%d` made Varnish read arguments that were never passed ([#378](https://github.com/varnish-rs/varnish-rs/issues/378))
- The error returned by a `FetchProcessor::new()` (`InitResult::Err`) is now logged as `FetchError: Fetch filter <name> failed to open: <error>`; it was dropped, leaving only a generic message ([#355](https://github.com/varnish-rs/varnish-rs/issues/355))
- Registering a filter whose name is already used now only refuses the VCL, with the reason. It also panicked the child
- `MetricsReader::update()` now sees the counters created and destroyed after the reader attached, as documented. It was stuck with the ones that existed at that point, and kept returning their last value after a restart of the child process
- Reading `beresp.backend.ip` (VCL 4.0) for a backend implemented in Rust no longer panics the child: the `getip` callback asserted the wrong magic number, so `VclResponse::get_ip()` was never reached. A backend whose `get_response()` returned `Ok(None)` now gives no IP instead of panicking ([#379](https://github.com/varnish-rs/varnish-rs/issues/379))
- `Ctx::cached_req_body()` now returns an empty list for an empty cached body, instead of a list with one empty slice
- `Ctx::response_buffer()` now returns an error, as documented, when no VCL subroutine is running, e.g. in `VclBackend::get_response()` or `VclBackend::report()`. It panicked the child
- `VARNISH_INCLUDE_PATHS` now reads the Varnish version from the headers (`vmod_abi.h`) instead of assuming the latest supported one, so building against Varnish 9.0 headers works
- Retrying a fetch after `std.rollback(bereq)`, in any VCL version, no longer risks crashing the child when a backend's `get_response()` returns `Ok(None)`: the `http_conn` handed to Varnish was only partly initialized, and leftover workspace bytes were freed as if they were the response object. They could also crash the panic handler, cutting the panic message short ([#381](https://github.com/varnish-rs/varnish-rs/pull/381))
- The `VclResponse` returned by `get_response()` is now dropped when the backend workspace is too full to set up the response body. The fetch failed as it should, but the object was leaked with everything it held, such as a connection or a file
- A `FetchProcessor` whose `new()` returns `InitResult::Pass` is now bypassed and the body passes through untouched; it used to fail the fetch with `Fetch filter <name> failed to open` (503)
- Keep every line of a `#[derive(VscMetric)]` field's doc comment in the counter's long description (`docs`, shown by `varnishstat` under the oneliner); only the first line after the oneliner was kept, the others were silently dropped ([#382](https://github.com/varnish-rs/varnish-rs/issues/382))
- The doc comment of a `#[derive(VscMetric)]` struct is now the description of its segment in the generated metadata: the first line is its `oneliner`, the others its `docs`. It was ignored ([#388](https://github.com/varnish-rs/varnish-rs/issues/388))
- `MetricsReader` no longer aborts the process on a counter whose name or description isn't valid UTF-8: the invalid bytes are replaced with `U+FFFD`
- `MetricsReaderBuilder::build()` no longer writes progress dots to stdin while waiting for `varnishd`
- `Metric::get_clamped_value()` only turns a value above `i64::MAX` into 0 for gauges, like `varnishstat`. A bitmap with its highest bit set was read as 0
- `Vsc::new()` now includes the terminating NUL in the metadata it gives Varnish. For some metadata sizes, `varnishstat` and other readers could read past its end and crash
- A `DeliveryProcessor` returning `PushResult::Err` now logs `Error: Delivery filter <name> failed`. Delivery already stopped and the connection was closed, but nothing was logged ([#355](https://github.com/varnish-rs/varnish-rs/issues/355))
- An `#[event]` function returning an error on `Warm` or `Cold` no longer panics the child. On `Warm`, the VCL is refused with the error as the reason, as on `Load`. `Cold` and `Discard` can't fail, so the error is logged as `VCL_Error`. Without the `full` feature, an error on any of these three events is written to stderr instead, and ends up in the log of the manager
- A `#[default(...)]` string that can't be used is now a compile error on the argument: `c"\xff"`, not valid UTF-8, made `#[vmod]` panic, and `"a\0b"` was cut at the NUL without a warning ([#386](https://github.com/varnish-rs/varnish-rs/issues/386))
- `#[default(...)]` on an `i64` or `f64` argument now accepts digit separators, radix prefixes, a trailing dot and the argument's own type suffix (`1_000`, `0x10`, `1.`, `10i64`, `1.5f64`); these made `#[vmod]` panic. An integer that does not fit in an `i64` is now a compile error instead of becoming the VCL default, and so are a non-finite float (`1e999`) and a suffix of another type (`10u8`) ([#384](https://github.com/varnish-rs/varnish-rs/issues/384))
- `#[default(1f64)]` is now accepted on an `f64` argument; it was refused as an integer ([#387](https://github.com/varnish-rs/varnish-rs/issues/387))
- An unsupported return type no longer hides the other `#[vmod]` errors of the same function, like an unsupported argument type. Only an object function without `&self` still gets its argument errors one compilation later
- The error returned by a `DeliveryProcessor::new()` (`InitResult::Err`) is now logged as `Error: Delivery filter <name> failed to open: <error>`, before Varnish's generic `Failure to push processors`; it was dropped. A delivery processor whose `new()` failed no longer risks panicking the child when Varnish cleans up the pipeline ([#355](https://github.com/varnish-rs/varnish-rs/issues/355))
- An error returned by `VclResponse::read()` now fails the fetch, and is logged as `FetchError` instead of `Error`. Before, Varnish treated the truncated body as complete: it cached it and served it as a 200 ([#355](https://github.com/varnish-rs/varnish-rs/issues/355))
- `Ctx::fail()`, `log()`, `Backend::new()` and `Director::new()` now pass Varnish arguments of the type its printf-like functions expect. The length of the string had the wrong type: harmless on common platforms, but a message of 2 GiB or more could make Varnish read past its end ([#358](https://github.com/varnish-rs/varnish-rs/issues/358))
- `run_vtc_tests!` now finds the vmod of a package with a `-` in its name: it looked for `libvmod-foo.so`, while cargo builds `libvmod_foo.so`
- `run_vtc_tests!` no longer generates two tests with the same name, a compilation error, for files like `a-b.vtc`, `a_b.vtc` and `a_b_1.vtc`
- `varnishtest::run_all_tests()` now returns the error when a single test fails, instead of an empty string, and starts each failure on its own line when there are several

## [0.8.0](https://github.com/varnish-rs/varnish-rs/compare/v0.7.2...v0.8.0) - 2026-09-21

### Other

- update varnish-sys/bindings.for-doc
- compile on both 9.0 and 9.1
- Fix CI: clippy lint, snapshot flakes, and Varnish-trunk build ([#322](https://github.com/varnish-rs/varnish-rs/pull/322))
- Blocklist libc runtime symbols from bindgen output ([#319](https://github.com/varnish-rs/varnish-rs/pull/319))
- Add Ctx::response_buffer() and vmod_synthbuffer example ([#316](https://github.com/varnish-rs/varnish-rs/pull/316))
- Add Ctx::subroutine() to expose the currently executing VCL subroutine ([#315](https://github.com/varnish-rs/varnish-rs/pull/315))

### Added

- Add Ctx::subroutine() to expose the currently executing VCL subroutine ([#315](https://github.com/varnish-rs/varnish-rs/pull/315))
- Add Ctx::response_buffer() to write directly into the vcl_synth/vcl_backend_error response body, plus a vmod_synthbuffer example ([#316](https://github.com/varnish-rs/varnish-rs/pull/316))

### Fixed

- Generate docs for `#[restrict(...)]`-decorated vmod functions, and show `(optional)`/`(optional, default: ...)` for optional and defaulted arguments instead of bracket notation ([#317](https://github.com/varnish-rs/varnish-rs/pull/317))

## [0.7.2](https://github.com/varnish-rs/varnish-rs/compare/v0.7.1...v0.7.2) - 2026-08-10

### Added

- Add Ctx::req_body/req_body_state for reading bereq's/req's body ([#305](https://github.com/varnish-rs/varnish-rs/pull/305))
- Add probe support to NativeBackendBuilder ([#310](https://github.com/varnish-rs/varnish-rs/pull/310))

### Fixed

- Fix build against syn 3 / darling 0.24 / prettyplease 0.3 ([#313](https://github.com/varnish-rs/varnish-rs/pull/313))

## [0.7.1](https://github.com/varnish-rs/varnish-rs/compare/v0.7.0...v0.7.1)

### Other

- Add new Acl type ([#297](https://github.com/varnish-rs/varnish-rs/pull/297))

## [0.7.0](https://github.com/varnish-rs/varnish-rs/compare/v0.6.0...v0.7.0) - 2026-06-11

### Fixed

- NativeBackendBuilder::tls() now returns self ([#284](https://github.com/varnish-rs/varnish-rs/pull/284))

### Other

- Doc update ([#299](https://github.com/varnish-rs/varnish-rs/pull/299))
- introduce the SubRoutine to call VCL routines from vmods ([#298](https://github.com/varnish-rs/varnish-rs/pull/298))
- Introduce NativeBackendBuilder::build_with_vcl() ([#264](https://github.com/varnish-rs/varnish-rs/pull/264))
- remove impl IntoVCL<VCL_STRING> for &[u8] ([#291](https://github.com/varnish-rs/varnish-rs/pull/291))
- [convert] Add internal write_ip_to_buf() ([#272](https://github.com/varnish-rs/varnish-rs/pull/272))
- implement the $Restrict equivalent of the C world ([#278](https://github.com/varnish-rs/varnish-rs/pull/278))
- Add hash_always_miss and hash_ignore_* functions/ ([#261](https://github.com/varnish-rs/varnish-rs/pull/261))
- implement weaken_etag() ([#281](https://github.com/varnish-rs/varnish-rs/pull/281))
- remove all unwrap() calls ([#282](https://github.com/varnish-rs/varnish-rs/pull/282))
- Fix/267 tls enable flag ([#288](https://github.com/varnish-rs/varnish-rs/pull/288))
- use #[allow(non_snake_case)]  ([#287](https://github.com/varnish-rs/varnish-rs/pull/287))
- Add local_socket support to the VCL context ([#285](https://github.com/varnish-rs/varnish-rs/pull/285))
- add test for blob_copy ([#279](https://github.com/varnish-rs/varnish-rs/pull/279))
- [internal] cleanup version_after_v6 blocks ([#262](https://github.com/varnish-rs/varnish-rs/pull/262))

## [0.6.0](https://github.com/varnish-rs/varnish-rs/compare/v0.5.5...v0.6.0) - 2026-03-23

### Other

- Remove old version support and clean up ([#257](https://github.com/varnish-rs/varnish-rs/pull/257))
- Drop 7.x versions ([#256](https://github.com/varnish-rs/varnish-rs/pull/256))
- Introduce new Backend types ([#246](https://github.com/varnish-rs/varnish-rs/pull/246))
- Support VCL_TIME as vmod arguments and returns ([#242](https://github.com/varnish-rs/varnish-rs/pull/242))
- [clippy] reference as raw pointer ([#255](https://github.com/varnish-rs/varnish-rs/pull/255))
- Update doc bindings ([#254](https://github.com/varnish-rs/varnish-rs/pull/254))
- Trunk support ([#253](https://github.com/varnish-rs/varnish-rs/pull/253))
- Add set_url() method to HttpHeaders ([#250](https://github.com/varnish-rs/varnish-rs/pull/250))
- allow VCL_BLOB arguments as &[u8] ([#239](https://github.com/varnish-rs/varnish-rs/pull/239))

## [0.5.5](https://github.com/varnish-rs/varnish-rs/compare/v0.5.4...v0.5.5) - 2025-09-18

### Other

- upgrade to be compatible with 8.0 ([#231](https://github.com/varnish-rs/varnish-rs/pull/231))
- be clearer about lifetime elisions ([#226](https://github.com/varnish-rs/varnish-rs/pull/226))
- fix readme vmod example links ([#224](https://github.com/varnish-rs/varnish-rs/pull/224))
- CI fixes

## [0.5.4](https://github.com/varnish-rs/varnish-rs/compare/v0.5.3...v0.5.4) - 2025-07-06

### Other

- fix release process

## [0.5.3](https://github.com/varnish-rs/varnish-rs/compare/v0.5.2...v0.5.3) - 2025-07-03

### Other

- fix URLs to point to correct github org ([#216](https://github.com/varnish-rs/varnish-rs/pull/216))

## [0.5.2](https://github.com/varnish-rs/varnish-rs/compare/v0.5.1...v0.5.2) - 2025-06-15

### Other

- automate publishing with Release-plz ([#212](https://github.com/varnish-rs/varnish-rs/pull/212))
- consolidate varnish-plus installation ([#215](https://github.com/varnish-rs/varnish-rs/pull/215))

# 0.5.0 (2025-06-02)
- Removed `package.metadata.libvarnishapi.version` from `varnish-sys` metadata. Use `DEP_VARNISHAPI_VERSION_NUMBER` env var available in your `build.rs` instead. In some cases you may want to save this version into some build output dir for subsequent use by the packaging scripts.

# 0.4.1 (2025-04-11)
- Allow VMODs to publish VSC metrics

# 0.4.0 (2025-03-26)
- In probe support, renamed `Request::URL` to `Request::Url`
- Refactored Workspace API:
  - Introduce `Workspace::vcl_string_builder`, `vcl_blob_builder`, and `slice_builder` instead of `reserve`
  - There is no longer any need to write NUL bytes to the end of the buffer
  - The returned buffers support `Write` trait, and can be inspected/modified what has been written so far
  - The buffer does not allow any access to "dirty" (unset) portion of the buffer
  - The buffer must be finalized with `finish()`, which returns `VCL_STRING`, `VCL_BLOB`, or `&[T]` depending on the builder used
- Add support for the non-UTF8 header values by using a `StrOrBytes` enum. This also fixes crashes when non-UTF8 headers are present.
- Remove `vsc` feature - all of its functionality is now available without any feature flags
- Rename `Stat` &rarr; `Metrics`, `Stats` &rarr; `MetricsReader`, `StatsBuilder` &rarr; `MetricsReaderBuilder`, and `Format` &rarr; `MetricsFormat`
- `MetricsReaderBuilder::patience` now returns `Self`
- For backends, rename `Serve` &rarr; `vcl::VclBackend`, `Transfer` &rarr; `vcl::VclResponse`
- Fix #167

# 0.3.0 (2024-12-12)

- Bump MSRV to 1.82.0
- Support for Varnish v6.0 LTS, but without filters, and without `vmod_be`, `vmod_vfp`, `vmod_vdp` examples
- Require all user functions that return `VCL_*` types to be `unsafe`

# 0.2.0 (2024-11-19)

- User functions can return `&CStr` as a return value or a `&'static CStr` error
- Support for safe fetch and delivery filter registration and automatic cleanup. See `vmod_vfp` and `vmod_vdp` examples.
- Rename `VSC` &rarr; `Stats`, `VSCBuilder` &rarr; `StatsBuilder`, and `VSCInternal` into `StatsImpl`
- Consolidate `Probe` and `CowProbe<'a>` into one `Probe<T>` struct with a generic `String` or `Cow<str>`.
- Rename `new` to `from_ptr` for `Buffer`, `Workspace`, `HttpHeaders`, `FetchProcCtx`, `DeliveryProcCtx`, and make them private. Only `Ctx::from_ptr` is public because it gets created by a macro-generated function.
- Make `txt::from_bytes` private - use other constructors instead
- Added `VclError::WsOutOfMemory` variant when `Workspace::alloc` fails
- Many changes to `Workspace` API:
  - All `Workspace` functions now return `VclError` rather than error strings
  - `alloc` was marked as `unsafe`
  - `alloc` now returns a `*mut c_void` instead of a `VclResult<&'a mut [u8]>`
  - `alloc` now panics if requested size is 0
  - Renamed `is_slice_allocated` to `contains`
  - Added allocation and copying functions:
    - `allocate(...) -> &mut [MaybeUninit<u8>]` (un-initialized memory)
    - `allocate_zeroed(...) -> &mut [u8]` (initialized memory)
    - `copy_blob(...) -> VCL_BLOB`
    - `copy_txt(...) -> txt`
  - Removed `copy_bytes` - use `copy_*` and `alloc_*` functions instead
  - Removed `copy_str` - use `copy_cstr` instead

# 0.1.0 (2024-11-12)

- Introduce a new, vastly improved system of generating boilerplate code using a procedural macro `#[varnish(vmod)]` by @nyurik
  - The macro will generate all the boilerplate code for a Varnish VMOD
  - The macro attribute must be used on a `mod` block that contains the VMOD functions
  - The macro can generate a markdown file, e.g. `#[varnish(docs = "README.md")]`
  - All examples have been [updated](https://github.com/varnish-rs/varnish-rs/commit/f0f0120d3fddbdad491ff80fccbfdd1930d24dc6) to use the new system
  - See [crate documentation](https://docs.rs/varnish/latest/varnish/) for more details
- `vtc!` macro has been replaced with `run_vtc_tests!("tests/*.vtc")`:
  - supports glob patterns
  - supports `VARNISHTEST_DURATION` env var, defaulting to "5s"
  - supports debug mode - keeps the temporary files and always prints the output: `run_vtc_tests!!("tests/*.vtc", true)`
- Multi-version support for `libvarnish` headers now allows the same code to be used with Varnish v7.4, v7.5, and v7.6
- Set MSRV to 1.77.0 - the minimum version of Rust required to use this crate
- Most FFI objects are public only if the user enables the `ffi` feature. This is to prevent users from using the FFI directly and to encourage them to use the safe Rust API.  SemVer guarantees that the public API will not change, but the FFI API may change without warning.
- Introduce `vsc` feature to enable the `varnish::vsc` module
- Renamed a few types for clarity and to be more consistent:
  - `COWProbe` struct to `CowProbe`
  - `COWRequest` struct to `CowRequest`
  - `HTTP` struct to `HttpHeaders`
  - `HTTPIter` struct to `HttpHeadersIter`
  - `VDPCtx` struct to `DeliveryProcCtx`
  - `VDP` trait to `DeliveryProcessor`
  - `VFPCtx` struct to `FetchProcCtx`
  - `VFP` trait to `FetchProcessor`
  - `Vsb` struct to `Buffer`
  - `Vsb::cat` function to `Buffer::write`
  - `WS` struct to `Workspace`
- Renamed auto-generated C enums to be more consistent and easier to use in Rust:
  - `enum VSL_tag_e` → `VslTag`, removing `SLT_` prefix on enum values, e.g. `SLT_Debug` -> `Debug`
  - `enum boc_state_e` → `BocState`, removing `BOS_` prefix on enum values, e.g. `BOS_INVALID` -> `Invalid`
  - `enum director_state_e` → `DirectorState`, removing `DIR_S_` prefix on enum values, e.g. `DIR_S_NULL` -> `Null`
  - `enum gethdr_e` → `GetHeader`, removing `HDR_` prefix on enum values, e.g. `HDR_REQ_TOP` -> `ReqTop`
  - `enum lbody_e` → `Body`, removing `LBODY_` prefix on enum values, e.g. `LBODY_SET_STRING` -> `SetString`
  - `enum sess_attr` → `SessionAttr`, removing `SA_` prefix on enum values, e.g. `SA_TRANSPORT` -> `Transport`
  - `enum task_prio` → `TaskPriority`, removing `TASK_QUEUE_` prefix on enum values, e.g. `BO` -> `TaskQueueBo`
  - `enum vas_e` → `Vas`, removing `VAS_` prefix on enum values, e.g. `VAS_WRONG` -> `Wrong`
  - `enum vcl_event_e` → `VclEvent`, removing `VCL_EVENT_` prefix on enum values, e.g. `VCL_EVENT_LOAD` -> `Load`
  - `enum vcl_func_call_e` → `VclFuncCall`, removing `VSUB_` prefix on enum values, e.g. `VSUB_STATIC` -> `Static`
  - `enum vcl_func_fail_e` → `VclFuncFail`, removing `VSUB_E_` prefix on enum values, e.g. `VSUB_E_OK` -> `Ok`
  - `enum vdp_action` → `VdpAction`, removing `VDP_` prefix on enum values, e.g. `VDP_NULL` -> `Null`
  - `enum vfp_status` → `VfpStatus`, removing `VFP_` prefix on enum values, e.g. `VFP_ERROR` -> `Error`

# 0.0.19 (2024-03-24)

- `vsc::Error` implements `std::Error`
- improve `vtc!()` debuggability
- use newer `bindgen`

# 0.0.18 (2024-03-19)

- adjust to Varnish 7.5.0

# 0.0.17 (2023-09-23)

- adjust to Varnish 7.4.0

# 0.0.16 (2023-03-19)

- fix `vsc` assert

# 0.0.15 (2023-03-19)

- Varnish 7.3 support
- Fix crash in `Backend` code due do wrong pointer cast
- Add `varnish::vsc`
- More docs
- `VFP::new()` and `VDP::new()` now take a `mut` ref to the context

# 0.0.14 (2023-02-20)

- `Backend::new()` get an extra argument: `has_probe`
- `Probe` is renamed `COWProbe`, and `Probe` now owns its `String`s

# 0.0.13 (2023-02-12)

- `cache_director.h` added to `varnish-sys`
- `generate_boilerplate!` now reads the `PYTHON` environment variable before falling
  back to `python3` to generate code
- `varnish-rs` reexports the VCL types needed to generate boilerplate code, so that
  vmods don't need to add `varnish-sys` to their `Cargo.toml` anymore.
- introduce `vcl::Backend` and co.
- `VCL_IP can be translated to `Option<std::net::SockAdd>` and back
- fix compilation issues on arm
- introduce `vcl::Error` and `vcl::Result`

# 0.0.12 (2022-11-23)

- ctx->handling is now hidden from us, so we use `VRT_fail`, at the cost of a string copy
- the JSON format in vmod_data changed slightly, adjust for that
- explicitly `drop` `Box::from_raw` results to silence `rustc`

# 0.0.11 (2022-06-16)

- fix generated `__fini` prototype

# 0.0.10 (2022-06-16)

- dumb vsb support (`vcl::vsb::Vsb`))
- probe support (`vcl::probe::Probe`)
- vmod object constructors must now return results
- `Intoresult` require the `Err()` to implement `ToString()`

# 0.0.9 (2022-05-01)

- adjust to Varnish 7.1.0

# 0.0.8 (2022-01-30)

- switch to a cargo workspace to speed up builds
- fix buffer size issue in VFPs
- do not copy workspace STRINGS into the workspace again
- fix generated code involving default STRING arguments
- C types now derive `Copy`, `Debug` and `Default`
- silence `clippy` for generated code
- expose `http_conn`
- introduce `HTTP::set_status()`, `HTTP::set_prototype()` and `HTTP::set_reason()`

# 0.0.7 (2021-12-26)

- fix a boilerplate issue when using options (extra comma)
- fix handling of option `STRING` parameters
- introduce delivery and fetch processors
- introduce `VPriv::take()`
- introduce `WS::copy_bytes_with_null()`
- `convert` accepts more types, including `Option<&std|String|&[u8]>`
- `example/vmod_vdp`
- `example/vmod_vfp`

# 0.0.6 (2021-12-23)

- `VARNISH_INCLUDE_PATHS` allows to build bindings in non-standard environments
- `vtc!` macro will also print `stderr` in case of failure
- introduce `Ctx::req_body()`

# 0.0.5 (2021-12-18)

- introduce `WS::reserve()` and `WS::release()`
- introduce `Ctx::log`
- `libvarnishapi` version in `varnish-sys` metadata
- more robust `IntoResult` implementation
- All VCL types are recognized (but not necessarily completely "rustified")
- vmod event support
- `example/vmod_event`

# 0.0.4 (2021-12-05)

- documentation starts getting a bit serious
- CI with GitHub actions
- simplify the vmod structure, `src/vmod.rs` disappears
- `example/vmod_timestamp`
- `example/vmod_infiniteloop`

# 0.0.3 (2021-12-01)

- docs can be built even without `libvarnishapi` installed
- fix vmod object support
- `example/vmod_object`

# 0.0.2 (2021-11-30)

- vmods can return a Result that will automatically call VRT_fail() if needed
- `example/vmod_error`
- `example/vmod_example`

# 0.0.1 (2021-11-28)

Initial release
