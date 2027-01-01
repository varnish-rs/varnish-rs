# varnish-macros — proc-macro crate

See also: [workspace root](../AGENTS.md) · [varnish-sys](../varnish-sys/AGENTS.md) · [test fixtures](../varnish/tests/AGENTS.md)

`[lib] proc-macro = true`. Sole public surface VMOD authors touch (via `varnish::{vmod, run_vtc_tests, VscMetric}`). Three entry points, all in `src/lib.rs`:

- `#[vmod]` — main macro. Turns a `mod` into a full VMOD: functions, objects/impls, events, restrict scopes, shared state.
- `#[derive(VscMetric)]` (attrs `counter`, `gauge`, `bitmap`) — derives VSC metric structs.
- `run_vtc_tests!("glob")` — generates one `#[test]` per matching `.vtc` file.

`build.rs` reads `DEP_VARNISHAPI_VERSION_NUMBER` (from `varnish-sys`'s `links = "varnishapi"`), sets the `VARNISHAPI_VERSION_NUMBER` env var — couples codegen to installed Varnish version.

## Pipeline model

```
TokenStream (attr args, ItemMod)
  → parser::tokens_to_model        (darling parses #[vmod(docs=...)] etc)
  → model::VmodInfo                (validated, source of truth)
  → generator::render_model        (Item::Verbatim inserted into original module)
  → quote! → TokenStream
```

## src/ map

- `lib.rs` — 3 macro entry points + full `#[vmod]` attribute reference in doc comments (`#[event]`, `#[restrict(...)]`, `#[shared_per_task]`, `#[shared_per_vcl]`, `#[vcl_name]`, `#[default]`, `#[required]`, `#[vcl_rename]`, `docs = "..."`).
- `parser.rs` — `tokens_to_model`: walks `ItemMod`, rejects disallowed items (structs/consts/macros/nested mods/statics/traits/type aliases outside allowed shape, enums not used as an argument type), builds `VmodInfo`.
- `parser_args.rs` — function-signature parsing (`FuncStatus`, arg kinds, dedup checks, shared-state detection).
- `parser_utils.rs` — low-level `syn` helpers (`remove_attr`, `has_attr`, `find_attr`, type-shape checks).
- `model.rs` — validated data model: `VmodInfo`, `ObjInfo`, `FuncInfo`, `VmodParams{docs}`, `ParamType`. Treat as source of truth.
- `generator.rs` — `render_model`, top-level codegen driver.
- `gen_func.rs` (largest) — per-function/method wrapper + C proto/JSON generation.
- `gen_objects.rs` — per-object (impl block) codegen, delegates to `gen_func.rs`.
- `gen_enums.rs` — `ENUM` arguments: one `enum_<value>` pointer per value in the C struct and in `VmodExports` (same order in both), `TryFrom<VCL_ENUM>` for each enum. It compares these pointers, like `VENUM()` in C, not the strings.
- `gen_docs.rs` — writes markdown doc file when `#[vmod(docs = "…")]` set (build-time side effect).
- `metrics.rs` — `derive_vsc_metric` impl.
- `names.rs` — centralized identifier generation (`Names` struct).
- `errors.rs` — `Errors` accumulator, combines `syn::Error`s.
- `vtc_tests.rs` — `run_vtc_tests!` generator: glob → `#[test]` fns, collision-suffixes names (`vtc_foo_bar`, `vtc_foo_bar_1`).
- `tests.rs` (`#[cfg(test)]`) — the actual test harness. **Lives inside crate** because proc-macro crates can't export non-macro fns for external test binaries to call.
- `snapshots/*.snap` — insta snapshots, but only for `run_vtc_tests!` expansion tests (collision/error/no_matches/invalid_glob/populated) and `sanitize_ident` unit test.

## Key deps

`darling` parses `#[vmod(...)]` into `VmodParams` (currently only supports `docs` — new args go through darling in `parser.rs`). There is deliberately no `abi` arg: see `full` below. `syn`/`proc-macro2`/`quote` for AST+codegen. `prettyplease` used **only in tests** (`tests.rs`) to pretty-print generated code before snapshotting. `serde_json`/`sha2` for VCC JSON blob + CString hashing at codegen time. `glob` for `run_vtc_tests!` discovery. `varnish-sys` supplies `VALID_RESTRICT_SCOPES`.

`full` feature (default-on) forwards `varnish-sys/full`, and is enabled by `varnish/full`, so it mirrors the vmod's own `varnish` feature selection. Two uses:
- It decides the `$ABI`: with `full` → `$ABI strict` (`vmod_data.vrt_major/minor` = 0), without → `$ABI vrt` (real `VRT_MAJOR/MINOR_VERSION`, see `render_model` in `generator.rs`). vrt-mode output also contains a `const` assert against `varnish::ffi::VARNISH_RS_FULL_ABI`, so a vmod enabling `varnish-sys/full` directly without `varnish/full` fails to compile instead of declaring `$ABI vrt` while using `cache.h` layouts. `ParamTy::unavailable_reason` rejects `full`-only arg/return types (`SocketAddr`, `Probe`, ...) with a clear error; `FetchFilters`/`DeliveryFilters` get the same check in their own `ParamType::parse` branches. Covered by `varnish/tests/fail_vrt/`.
- It keeps the host-side (proc-macro) `varnish-sys` feature set identical to the target-side one, letting cargo build `varnish-sys` once in dev builds (release still builds a host copy, because of cargo's default `build-override`). Don't depend on `varnish-sys` with different features here.

## Testing — two systems, see [varnish/tests/AGENTS.md](../varnish/tests/AGENTS.md) for the fixture side

1. `src/tests.rs` (insta): reads real fixtures from `varnish/tests/{pass,pass_full,pass_ffi}/*.rs` (cross-crate!), runs parser/generator directly, snapshots 4 outputs per fixture (`@model`, `@docs`, `@code`, `@json`) into `varnish/snapshots<VARNISHAPI_VERSION>/` — one dir per supported Varnish version. Fixtures always render as `$ABI strict` regardless of this crate's features; `parse_vrt_abi` renders one inline vmod as `$ABI vrt` (`abi_vrt@*.snap`, VRT numbers not redacted — stable per Varnish release).
2. `varnish/tests/compile.rs` (trybuild, lives in `varnish` crate): `fail/*.rs` + `.stderr` compile-fail (`fail_vrt/*.rs` only without `full`), `pass/*.rs` and `pass_no_snapshot/*.rs` compile-pass in both modes, `pass_full/*.rs` only with `full`, `pass_ffi/*.rs` only with `ffi` (same fixtures reused above, except `pass_no_snapshot`).

**Update snapshots**: `just bless` (wraps `cargo insta test --accept --unreferenced=ignore -p varnish-macros -p varnish` + `TRYBUILD=overwrite`).

## Gotchas

- Any codegen change touches insta snapshots under `varnish/snapshots*` — expect large diffs. `varnish/snapshots*` has more entries than this, but only `snapshotstrunk` and one `snapshotsX.Y.0` per supported Varnish minor version are real directories holding actual snapshot data — every other entry is a symlink to the `X.Y.0` directory of its minor version (see [varnish/tests/AGENTS.md](../varnish/tests/AGENTS.md)), so you don't need to bless each one separately per patch release.
- The generated module must not see the names of the user's module, so never add `use super::*` to it: an enum or an import called `Result` or `std` would hide the one that the generated code means, and our `Workspace` would hide theirs. Refer to the user's items as `super::name`. For a type that they wrote, use `parse_user_type()`, and wrap the expression that contains it in `with_user_names()` (both in `names.rs`). `enum_names.rs` and `shared_names.rs` in `varnish/tests/pass_no_snapshot` check it.
- Debug generated code with `cargo expand` (see root CONTRIBUTING.md for the exact recipe).
- `run_vtc_tests!` needs `CARGO_MANIFEST_DIR` at compile time — errors outside cargo build.
- Breaking macro API changes ripple into every downstream VMOD example — run `just semver` (cargo-semver-checks).
- No subdirectory here is complex enough for its own AGENTS.md — everything flat under `src/`.
