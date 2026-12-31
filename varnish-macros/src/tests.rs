use std::fs::read_to_string;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use insta::{assert_snapshot, with_settings};
use proc_macro2::TokenStream;
use quote::quote;
use regex::{Captures, Regex};
use syn::{Data, DeriveInput, ItemMod, ItemStruct};

use crate::gen_docs::gen_doc_content;
use crate::generator::render_model_abi;
use crate::metrics::derive_vsc_metric;
use crate::parser::tokens_to_model;
use crate::parser_utils::remove_attr;
use crate::vtc_tests;

static RE_VARNISH_VER: LazyLock<Regex> = LazyLock::new(|| {
    // Use regex to remove "Varnish 7.5.0 eef25264e5ca5f96a77129308edb83ccf84cb1b1" and similar.
    // Also removes any pre-builds and other versions because we assume a double-quote at the end.
    Regex::new(r"Varnish (\d+\.|trunk )[-+. 0-9a-z]+").expect("Varnish version regex must be valid")
});

static RE_VRT_VER_CODE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(vrt_major: |vrt_minor: |VRT_MAJOR_VERSION == |VRT_MINOR_VERSION == )\d+")
        .expect("VRT version code regex must be valid")
});

static RE_VRT_VER_MSG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"version \d+\.\d+ \(from").expect("VRT version message regex must be valid")
});

static RE_VRT_VER_JSON: LazyLock<Regex> = LazyLock::new(|| {
    // The `$VMOD` JSON header: major and minor follow the (already redacted) Varnish version.
    Regex::new(r#"("Varnish \(version\) \(hash\)",\s*)"\d+",(\s*)"\d+""#)
        .expect("VRT version JSON regex must be valid")
});

/// Replace the VRT major/minor numbers of a `$ABI vrt` rendering with `N`.
/// Must run after the [`RE_VARNISH_VER`] replacement, which the JSON case anchors on.
fn redact_vrt_version(s: &str) -> String {
    let s = RE_VRT_VER_CODE.replace_all(s, "${1}N");
    let s = RE_VRT_VER_MSG.replace_all(&s, "version N.N (from");
    RE_VRT_VER_JSON
        .replace_all(&s, r#"${1}"N",${2}"N""#)
        .into_owned()
}

static RE_GLOB_POS: LazyLock<Regex> = LazyLock::new(|| {
    // Glob pattern error positions are absolute (include CARGO_MANIFEST_DIR length), so they
    // differ between machines. Normalize to "near position N:" for stable snapshots.
    Regex::new(r"near position \d+:").expect("glob position regex must be valid")
});

static RE_STR_BLOB: LazyLock<Regex> = LazyLock::new(|| {
    // Use regex to remove "const JSON: &CStr = c\"...\";"  and  "const cproto: &CStr = c\"...\";"
    Regex::new(r#"const ([a-zA-Z0-9_]+): &CStr = c"([^\n]+)";\n"#)
        .expect("CStr constant regex must be valid")
});

/// Read the content of the `../../varnish/tests/pass` directory that should also pass full compilation tests,
/// parse them and create snapshots of the model and the generated code.
#[test]
fn parse_pass_tests() {
    run_parse_tests("../varnish/tests/pass/*.rs");
}

/// `pass_full` fixtures use types the parser rejects without `full` (probes, `SocketAddr`, filters).
#[cfg(feature = "full")]
#[test]
fn parse_pass_full_tests() {
    run_parse_tests("../varnish/tests/pass_full/*.rs");
}

#[test]
fn parse_pass_ffi_tests() {
    run_parse_tests("../varnish/tests/pass_ffi/*.rs");
}

#[test]
fn run_vtc_tests_macro_expansion() {
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let cases: &[(&str, TokenStream)] = &[
        ("populated", quote! { "tests/vtc_fixtures/*.vtc" }),
        (
            "populated_debug",
            quote! { "tests/vtc_fixtures/*.vtc", true },
        ),
        (
            "no_matches",
            quote! { "tests/vtc_fixtures/*.does_not_exist" },
        ),
        ("parse_error", quote! { 42 }),
        ("invalid_glob", quote! { "tests/[unclosed_bracket" }),
        ("collision", quote! { "tests/vtc_fixtures_collision/*.vtc" }),
    ];
    with_settings!({ omit_expression => true, prepend_module_to_snapshot => false }, {
        for (name, input) in cases {
            let tokens = vtc_tests::generate(input.clone());
            // Substitute the manifest dir before formatting, not after: its real length varies
            // between checkouts and would otherwise perturb prettyplease's line-wrapping
            // decisions, making the snapshot depend on where the repo happens to be cloned.
            let raw = tokens.to_string().replace(manifest_dir, "{MANIFEST_DIR}");
            let rendered = render_tokens(&raw);
            let rendered = RE_GLOB_POS.replace_all(&rendered, "near position N:").into_owned();
            assert_snapshot!(*name, rendered);
        }
    });
}

fn render_tokens(src: &str) -> String {
    match syn::parse_file(src) {
        Ok(file) => prettyplease::unparse(&file),
        Err(_) => src.to_string(),
    }
}

/// `$ABI vrt` rendering, i.e. what a vmod built without the `full` feature gets.
/// `vrt_major`/`vrt_minor` are deliberately not redacted on releases, where they're stable. On
/// trunk they move without notice, so they are redacted there (see [`redact_vrt_version`]).
#[test]
fn parse_vrt_abi() {
    let version = env!("VARNISHAPI_VERSION_NUMBER");
    let snapshot_path = format!("../../varnish/snapshots{version}");
    with_settings!({ snapshot_path => snapshot_path, omit_expression => true, prepend_module_to_snapshot => false }, {
        let item: ItemMod = syn::parse_quote! {
            mod abi_vrt {
                pub fn scalar_fn(x: i64) -> i64 {
                    x
                }

                pub fn echo(s: &str) -> String {
                    s.to_string()
                }
            }
        };
        test("abi_vrt", quote! {}, item, true);
    });
}

#[test]
fn restrict_error_uses_vcl_name() {
    let mut item: ItemMod = syn::parse_quote! {
        mod restricted {
            #[restrict(client)]
            #[vcl_rename(bar)]
            pub fn foo() {}
        }
    };
    let Ok(info) = tokens_to_model(quote! {}, &mut item) else {
        panic!("model must parse");
    };
    let code = render_model_abi(item, &info, false).to_string();
    assert!(code.contains("'bar' is only allowed in: client"), "{code}");
}

fn run_parse_tests(path: &str) {
    let version = env!("VARNISHAPI_VERSION_NUMBER");
    let snapshot_path = format!("../../varnish/snapshots{version}");
    with_settings!({ snapshot_path => snapshot_path, omit_expression => true, prepend_module_to_snapshot => false }, {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path);
        for file in glob::glob(path.to_str().expect("test path must be valid UTF-8")).expect("test path glob must be valid") {
            test_file(&file.expect("test file path must be accessible"));
        }
    });
}

fn test_file(filepath: &Path) {
    let file = filepath
        .to_str()
        .expect("test file path must be valid UTF-8");
    eprintln!("Processing file: {file}");
    let src = read_to_string(filepath).expect("unable to read file");
    let syntax = syn::parse_file(&src).expect("unable to parse file");
    let mut has_vmod = false;
    let mut has_metrics = false;
    for item in syntax.items {
        if let syn::Item::Mod(mut item) = item {
            assert!(!has_vmod, "Multiple vmod modules found in {file}");
            has_vmod = true;
            let arg = remove_attr(&mut item.attrs, "vmod").expect("vmod attribute must be present");
            // `args` here must mirror exactly what `#[proc_macro_attribute] fn vmod(args, ...)`
            // receives for real: just the tokens inside `#[vmod(...)]`'s parens (empty for a
            // bare `#[vmod]`), not the attribute itself.
            let args = match &arg.meta {
                syn::Meta::List(list) => list.tokens.clone(),
                _ => TokenStream::new(),
            };
            let name = format!(
                "{}_{}",
                filepath
                    .file_stem()
                    .expect("test file must have a name")
                    .to_string_lossy(),
                item.ident
            );
            test(&name, args, item, false);
        } else if let syn::Item::Struct(item) = item {
            // Check if this has #[derive(VscMetric)]
            for attr in &item.attrs {
                // Check for derive attribute
                if let syn::Meta::List(meta_list) = &attr.meta {
                    if meta_list.path.is_ident("derive") {
                        let tokens = meta_list.tokens.to_string();
                        if tokens.contains("VscMetric") {
                            assert!(!has_metrics, "Multiple VscMetric structs found in {file}");
                            has_metrics = true;
                            let name = format!(
                                "{}_{}",
                                filepath
                                    .file_stem()
                                    .expect("test file must have a name")
                                    .to_string_lossy(),
                                item.ident
                            );
                            test_metric(&name, item);
                            break;
                        }
                    }
                }
            }
        }
    }
    assert!(
        has_vmod || has_metrics,
        "No vmod modules or derive(VscMetric) found in file {file}"
    );
}

fn test_metric(name: &str, item: ItemStruct) {
    let ItemStruct {
        attrs,
        vis,
        struct_token,
        ident,
        generics,
        fields,
        semi_token,
    } = item;

    let input = DeriveInput {
        attrs,
        vis,
        ident,
        generics,
        data: Data::Struct(syn::DataStruct {
            struct_token,
            fields,
            semi_token,
        }),
    };

    let Ok(code) = derive_vsc_metric(&input).map_err(|err| {
        // On error, save the error output as a snapshot and return early.
        let err = err.into_compile_error();
        with_settings!({ snapshot_suffix => "error" }, { assert_snapshot!(name, err) });
    }) else {
        return;
    };
    let code = parse_gen_code(name, &code.to_string());
    with_settings!({ snapshot_suffix => "code" }, { assert_snapshot!(name, code) });
}

/// Render with `vrt == false` (`$ABI strict`, the `full` build) unless testing `$ABI vrt` explicitly,
/// so snapshots don't depend on which features the test itself is built with.
fn test(name: &str, args: TokenStream, mut item_mod: ItemMod, vrt: bool) {
    let Ok(info) = tokens_to_model(args, &mut item_mod).map_err(|err| {
        // On error, save the error output as a snapshot and return early.
        let err = err.into_compile_error();
        with_settings!({ snapshot_suffix => "error" }, { assert_snapshot!(name, err) });
    }) else {
        return;
    };

    with_settings!({ snapshot_suffix => "model" }, { assert_snapshot!(name, format!("{info:#?}")) });
    with_settings!({ snapshot_suffix => "docs" }, { assert_snapshot!(name, gen_doc_content(&info)) });

    let file = render_model_abi(item_mod, &info, vrt).to_string();
    let generated = parse_gen_code(name, &file);

    let mut code = RE_VARNISH_VER
        .replace_all(&generated, "Varnish (version) (hash)")
        .to_string();
    // trunk's VRT version moves without notice, a release's doesn't
    let redact_vrt = vrt && env!("VARNISHAPI_VERSION_NUMBER") == "trunk";

    // Extract a JSON and cproto strings, and remove them from the original to avoid recording it twice
    let replacement = |caps: &Captures| -> String {
        let func = caps
            .get(1)
            .expect("regex capture group 1 must exist")
            .as_str()
            .to_string();
        let value = caps
            .get(2)
            .expect("regex capture group 2 must exist")
            .as_str()
            .to_string();

        let value = &value
            .replace("\\\"", "\"")
            .replace("\\u{2}", "\u{2}")
            .replace("\\u{3}", "\u{3}")
            .replace("\\\\", "\\")
            // this is a bit of a hack because the double-escaping gets somewhat incorrectly parsed
            .replace("\\n", "\n");
        let value = &if redact_vrt {
            redact_vrt_version(value)
        } else {
            value.clone()
        };

        let func_lower = func.to_lowercase();
        with_settings!({ snapshot_suffix => &func_lower }, { assert_snapshot!(name, value) });

        format!("const {func}: &CStr = c\"(moved to @{func_lower}.snap files)\";\n")
    };

    code = RE_STR_BLOB
        .replace_all(code.as_str(), &replacement)
        .to_string();
    if redact_vrt {
        code = redact_vrt_version(&code);
    }

    with_settings!({ snapshot_suffix => "code" }, { assert_snapshot!(name, code) });
}

fn parse_gen_code(name: &str, file: &str) -> String {
    let parsed = match syn::parse_file(file) {
        Ok(v) => v,
        Err(e) => {
            // We still save the generated code, but fail the test. Allows easier error debugging.
            with_settings!({ snapshot_suffix => "code" }, { assert_snapshot!(name, file) });
            panic!("Failed to parse generated code in test {name}: {e}");
        }
    };

    prettyplease::unparse(&parsed)
}

#[test]
fn redact_vrt_version_cases() {
    let code = "vrt_major: 22,\nvrt_minor: 2,\nvarnish::ffi::VRT_MAJOR_VERSION == 22\n&& varnish::ffi::VRT_MINOR_VERSION == 2,\n\"`$ABI vrt` version 22.2 (from the varnish-macros build)";
    assert_eq!(
        redact_vrt_version(code),
        "vrt_major: N,\nvrt_minor: N,\nvarnish::ffi::VRT_MAJOR_VERSION == N\n&& varnish::ffi::VRT_MINOR_VERSION == N,\n\"`$ABI vrt` version N.N (from the varnish-macros build)"
    );
    let json = "    \"Varnish (version) (hash)\",\n    \"22\",\n    \"2\"\n  ],";
    assert_eq!(
        redact_vrt_version(json),
        "    \"Varnish (version) (hash)\",\n    \"N\",\n    \"N\"\n  ],"
    );
    // No special case for 0: `$ABI strict` output is kept intact by never calling this on it
    assert_eq!(redact_vrt_version("vrt_major: 0,"), "vrt_major: N,");
}
