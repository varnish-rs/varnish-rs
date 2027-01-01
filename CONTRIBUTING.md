# Before pushing

Run `CI=true just ci-test-latest` before every push — it mirrors the "latest"
CI job (build, fmt, clippy, test, doctest) with warnings-as-errors, including
the `cargo doc` pass that catches broken rustdoc intra-doc links. Plain
`cargo build`/`clippy`/`test` won't catch a broken link or most warnings on
their own, since they don't run with `-D warnings` or build docs.

If your change touches code that also builds without the `full` feature (anything
not behind `#[cfg(feature = "full")]`), also run `just check-vrt-abi`: it is a
separate CI job, not part of `ci-test-latest`. It also checks that the vrt examples
only import symbols declared in `vrt.h`/`vrt_obj.h` (`just check-vrt-symbols`).

If your change touches anything behind a version-gated
`#[cfg(varnishsys_*)]`, also run `just ci-test-all-versions` (requires
Docker). A single local Varnish install only exercises one cfg combination —
e.g. an import used on Varnish 9.1+ but unused (and thus a hard error in CI)
on 9.0 won't show up otherwise.

CI's macOS job runs `just build` and `just test`; without a Mac, you can't
reproduce it. If it's the only failure and your
diff doesn't plausibly touch platform-specific code, rerun it
(`gh run rerun --failed`) before spending time investigating — it may just be
a flake.

# Testing

There are two types of tests in this project:

## `trybuild` tests
[trybuild](https://docs.rs/trybuild/latest/trybuild/) tests, which verify that the macro code can be compiled, or when there is a problem, the compiler errors are properly reported. The test cases are in `varnish/tests`. These must compile: `pass/*.rs` and `pass_no_snapshot/*.rs`, `pass_full/*.rs` with the `full` feature, `pass_ffi/*.rs` with the `ffi` feature, and `pass_vrt/*.rs` without `full`. These should fail: `fail/*.rs`, `fail_vrt/*.rs` without `full`, and `fail_full/*.rs` with it. The expected errors are in the `.stderr` files next to them. To update the expected output, run `just bless`.

## `insta` tests
[insta](https://insta.rs/docs/cli/) tests, which verify that the macros produce the correct output when used correctly, and also that the output is stable. The test uses the same `pass`, `pass_full` and `pass_ffi` files, and the expected output is in the `varnish/snapshots<version>/*.snap` files. The test runner must be part of the crate itself due to it being proc-macro, so it is located in `varnish-macros/src/tests.rs`. To update the snapshots, use the same `just bless` command. Make sure to install insta first.

## Debugging Macro-Generated Code

The simplest way to observe generated code is to examine `varnish/snapshots*/*@code.snap` files. They contain code generated from the `varnish/tests/pass/*.rs` files. Additionally, the model file describes intermediate parse result of the test file, json files shows the data given to the Varnish vmod compiler, and docs contain the generated documentation.

For a more in-depth look, use `cargo expand` command.  You will need to run `cargo install cargo-expand` to install it first. You can copy/paste the expanded code into the same file, removing some boilerplate before and after the expanded code, and then run `cargo check` to see the errors.  Note that some expansions cannot be compiled - e.g. anything expanded from `format!` or `panic!` - so you may need compare the generated code with the original, and keep all the original parts for anything unrelated to the generated code.

Note that the test cases in `varnish/tests` will not work with cargo expand unless you make it part of the regular compilation. For example, let's say we want to debug `varnish/tests/pass/object.rs`.  Modify `varnish/tests/compile.rs` like this:

```rust
#[path = "pass/object.rs"]
mod try_to_build;
```

Once you have done that, you can run the following command to save generated code to a file:

```shell
cargo expand -p varnish --test compile --tests try_to_build > varnish/tests/pass/object.expanded.rs
```

Delete the top 2 lines with `mod try_to_build {` and the last `}`,  and reformat `object.expanded.rs`  before comparing it with `object.rs` to see the resulting code.  Now, modify the `path` in the `compile.rs` to point to the expanded file, and you should be able to run `cargo check --tests` to see the errors.

# Using Docker

Docker allows multiple Varnish versions on the same machine.  To use it, run `just docker-run` with an optional version number.  On the first run, it will build the image, install necessary dependencies, and start the container.  The container will have the git root directory mounted as `/app`, so you can run `cargo build` and `cargo test` as usual. All work is preserved in the `docker/.cache/<version>`, so restarting container would not need re-install everything.

# Building VMODs on macOS

VMODs reference symbols (`VRT_*`, `VSL*`, `WS_*`, `BS_*`, ...) that live in the `varnishd` executable rather than in `libvarnishapi`. On Linux these resolve at `dlopen` time against the host process's flat namespace; macOS uses a two-level namespace and requires every symbol be resolved at link time. The workaround is to pass `-undefined,dynamic_lookup` to the linker.

This repo's `.cargo/config.toml` already sets this for in-tree builds (workspace + examples). Downstream VMOD crates need the same snippet in their own `.cargo/config.toml`:

```toml
[target.'cfg(target_os = "macos")']
rustflags = ["-C", "link-arg=-Wl,-undefined,dynamic_lookup"]
```

Install Varnish via Homebrew (`brew install varnish`). `just build` and `just test` work on macOS; `just install-varnish` is Debian-specific.
