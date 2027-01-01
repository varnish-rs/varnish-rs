use std::fmt::{Display, Formatter};
use std::path::{Path, PathBuf};
use std::{env, fs};

use bindgen_helpers as bindgen;
use bindgen_helpers::{rustified_enum, Renamer};

static BINDINGS_FILE: &str = "bindings.for-docs";
static BINDINGS_FILE_VRT: &str = "bindings-vrt.for-docs";
static BINDINGS_FILE_VER: &str = "9.1.0";

/// Picks the checked-in bindings snapshot matching the active `full` feature state.
fn bindings_file() -> &'static str {
    if cfg!(feature = "full") {
        BINDINGS_FILE
    } else {
        BINDINGS_FILE_VRT
    }
}

struct VarnishInfo {
    bindings: PathBuf,
    varnish_paths: Vec<PathBuf>,
    version: String,
    pre_vcache: bool,
}

impl VarnishInfo {
    fn parse(bindings: PathBuf, varnish_paths: Vec<PathBuf>, version: String) -> Self {
        emit_version_cfgs(&version);
        Self {
            bindings,
            varnish_paths,
            pre_vcache: version != "trunk"
                && semver::Version::parse(&version).unwrap() < semver::Version::new(9, 1, 0),
            version,
        }
    }
}

fn emit_version_cfgs(version: &str) {
    if version == "trunk" {
        // Treat trunk at least as latest Varnish
        println!("cargo::rustc-cfg=varnishsys_91_sslcafile");
        println!("cargo::rustc-cfg=varnishsys_91_vdpinit");
        return;
    }
    let ver = semver::Version::parse(version)
        .unwrap_or_else(|_| panic!("varnishapi invalid version: {version}"));
    // Fail here with a clear message: older headers lack struct fields this crate sets.
    assert!(
        ver >= semver::Version::new(9, 0, 0),
        "Varnish {version} is not supported: varnish-sys {} needs Varnish 9.0 or newer. \
         For older Varnish versions, see https://github.com/varnish-rs/varnish-rs#requirements",
        env!("CARGO_PKG_VERSION"),
    );
    if ver >= semver::Version::new(9, 1, 0) {
        println!("cargo::rustc-cfg=varnishsys_91_sslcafile");
        println!("cargo::rustc-cfg=varnishsys_91_vdpinit");
    }
}

impl Display for VarnishInfo {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.version)
    }
}

fn main() {
    if let Some(info) = &detect_varnish() {
        generate_bindings(info);
    }
}

fn detect_varnish() -> Option<VarnishInfo> {
    // All varnishsys_* flags are used to enable some features that are not available in all versions.
    // The crate must compile for the oldest supported version with none of these flags enabled.
    // By convention, the version number is the first version where the feature is available.

    // 9.1 adds ssl_ca_file to vrt_endpoint
    println!("cargo::rustc-check-cfg=cfg(varnishsys_91_sslcafile)");
    // 9.1 drops the VDP entry when its init fails, so fini is never called with a NULL priv
    println!("cargo::rustc-check-cfg=cfg(varnishsys_91_vdpinit)");

    let bindings =
        PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR environment variable must be set"))
            .join("bindings.rs");

    println!("cargo:rerun-if-env-changed=VARNISH_INCLUDE_PATHS");
    let (varnish_paths, version) = find_include_dir(&bindings)?;

    println!("cargo::metadata=version_number={version}");

    Some(VarnishInfo::parse(bindings, varnish_paths, version))
}

fn generate_bindings(info: &VarnishInfo) {
    let mut ren = Renamer::default();
    rustified_enum!(ren, "VSL_tag_e" => "VslTag", remove: "SLT_"); // SLT_Debug
    rustified_enum!(ren, "boc_state_e" => "BocState", remove: "BOS_"); // BOS_INVALID
    rustified_enum!(ren, "director_state_e" => "DirectorState", remove: "DIR_S_", "HDRS" => "Headers"); // DIR_S_NULL
    rustified_enum!(ren, "gethdr_e" => "GetHeader", remove: "HDR_"); // HDR_REQ_TOP
    rustified_enum!(ren, "sess_attr" => "SessionAttr", remove: "SA_"); // SA_TRANSPORT
    rustified_enum!(ren, "lbody_e" => "Body", remove: "LBODY_"); // LBODY_SET_STRING
    rustified_enum!(ren, "task_prio" => "TaskPriority", remove: "TASK_QUEUE_"); // TASK_QUEUE_BO
    rustified_enum!(ren, "vas_e" => "Vas", remove: "VAS_"); // VAS_WRONG
    rustified_enum!(ren, "vcl_event_e" => "VclEvent", remove: "V(CL|DI)_EVENT_"); // VCL_EVENT_LOAD
    rustified_enum!(ren, "vcl_func_call_e" => "VclFuncCall", remove: "VSUB_"); // VSUB_STATIC
    rustified_enum!(ren, "vcl_func_fail_e" => "VclFuncFail", remove: "VSUB_E_"); // VSUB_E_OK
    rustified_enum!(ren, "vdp_action" => "VdpAction", remove: "VDP_"); // VDP_NULL
    rustified_enum!(ren, "vfp_status" => "VfpStatus", remove: "VFP_"); // VFP_ERROR

    println!("cargo::rustc-link-lib=varnishapi");
    println!("cargo::rerun-if-changed=c_code/wrapper.h");
    let full_abi_define = cfg!(feature = "full").then_some("-DVARNISH_RS_FULL_ABI".to_string());
    let mut bindings_builder = bindgen::Builder::default()
        .header("c_code/wrapper.h")
        .blocklist_item("FP_.*")
        .blocklist_item("FILE")
        // These libc runtime symbols get pulled in transitively from system headers with
        // ABI-mismatched signatures (e.g. `size_t` params as `c_ulong` instead of `usize`),
        // which rustc's `suspicious_runtime_symbol_definitions` lint now rejects. We don't
        // call any of them through these bindings — std already provides them.
        .blocklist_function("memcpy|memmove|memset|memcmp|strlen|bcmp")
        .parse_callbacks(Box::new(bindgen::CargoCallbacks::new()))
        // clang >= 23 implicitly declares libc builtins (strncpy, memchr, ...) with a predefined
        // `__size_t` sugar type that bindgen renders as an opaque `__BindgenOpaqueArray8<[u8; 8]>`.
        // Without builtins, clang uses the real `size_t` typedef, which bindgen maps to `usize`.
        .clang_arg("-fno-builtin")
        .clang_args(
            full_abi_define
                .into_iter()
                .chain(info.varnish_paths.iter().map(|i| {
                    format!(
                        "-I{}",
                        i.to_str()
                            .expect("varnish include path must be valid UTF-8")
                    )
                })),
        )
        .ctypes_prefix("::std::ffi")
        .derive_copy(true)
        .derive_debug(true)
        .derive_default(true)
        .generate_cstr(true)
        //
        // These two types are set to `c_void`, which is not copyable.
        // Plus the new wrapped empty type might be pointless... or not?
        .type_alias("VCL_VOID")
        .type_alias("VCL_INSTANCE")
        .new_type_alias("VCL_.*")
        .new_type_alias("vtim_.*") // VCL_DURATION = vtim_dur = f64
        //
        // FIXME: some enums should probably be done as rustified_enum (exhaustive)
        .rustified_non_exhaustive_enum(ren.get_regex_str())
        .parse_callbacks(Box::new(ren));

    if info.pre_vcache {
        bindings_builder = bindings_builder.clang_args(["-DPRE_VCACHE"]);
    }

    let bindings = bindings_builder
        .generate()
        .expect("Unable to generate bindings");

    // Write the bindings to the $OUT_DIR/bindings.rs file.
    bindings
        .write_to_file(&info.bindings)
        .expect("Couldn't write bindings!");

    // Compare generated file to the checked-in bindings snapshot matching the active
    // `full` feature state, and if they differ, raise a warning.
    let bindings_file = bindings_file();
    let generated =
        fs::read_to_string(&info.bindings).expect("failed to read generated bindings file");
    let checked_in = fs::read_to_string(bindings_file).unwrap_or_default();
    if generated != checked_in {
        println!(
            "cargo::warning=Generated bindings from Varnish {info} differ from checked-in {bindings_file}. Update with   cp {} varnish-sys/{bindings_file}",
            info.bindings.display()
        );
    } else if BINDINGS_FILE_VER != info.version {
        println!(
            r#"cargo::warning=Generated bindings **version** from Varnish {info} differ from checked-in {bindings_file}. Update `build.rs` file with   BINDINGS_FILE_VER = "{info}""#
        );
    }
}

/// Reads the version from `#define VMOD_ABI_Version "Varnish 9.1.0 <commit>"` in `vmod_abi.h`.
fn version_from_headers(dir: &Path) -> Option<String> {
    let header = fs::read_to_string(dir.join("vmod_abi.h")).ok()?;
    let (_, rest) = header.split_once("#define VMOD_ABI_Version \"Varnish ")?;
    let version = rest.split_whitespace().next()?;
    (version == "trunk" || semver::Version::parse(version).is_ok()).then(|| version.to_string())
}

fn find_include_dir(out_path: &PathBuf) -> Option<(Vec<PathBuf>, String)> {
    if let Ok(s) = env::var("VARNISH_INCLUDE_PATHS") {
        // An empty path would give a bare `-I`, which swallows the next argument of clang
        let paths = s.split(':').filter(|p| !p.is_empty());
        let paths: Vec<PathBuf> = paths.map(PathBuf::from).collect();
        let version = paths.iter().find_map(|p| version_from_headers(p)).unwrap_or_else(|| {
            println!("cargo::warning=No Varnish version found in VARNISH_INCLUDE_PATHS='{s}', assuming the latest supported one, {BINDINGS_FILE_VER}");
            BINDINGS_FILE_VER.into()
        });
        return Some((paths, version));
    }

    let pkg = pkg_config::Config::new();
    match pkg.probe("varnishapi") {
        Ok(l) => Some((l.include_paths, l.version)),
        Err(e) => {
            // See https://docs.rs/about/builds#detecting-docsrs
            if env::var("DOCS_RS").is_ok() {
                let bindings_file = bindings_file();
                eprintln!("libvarnish not found, using saved bindings for the doc.rs: {e}");
                fs::copy(bindings_file, out_path)
                    .expect("failed to copy bindings file for docs.rs");
                println!("cargo::metadata=version_number={BINDINGS_FILE_VER}");
                // detect_varnish() short-circuits when this returns None, so
                // VarnishInfo::parse never runs. Emit the version cfgs here so
                // the checked-in bindings.for-docs (Varnish BINDINGS_FILE_VER)
                // is compiled with matching #[cfg(varnishsys_*)] gates.
                emit_version_cfgs(BINDINGS_FILE_VER);
                None
            } else {
                // FIXME: we should give a URL describing how to install varnishapi
                // I tried to find it, but failed to find a clear URL for this.
                panic!("pkg_config failed to find varnishapi, make sure it is installed: {e:?}");
            }
        }
    }
}
