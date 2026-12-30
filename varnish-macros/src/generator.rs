//! The main generator for the varnish vmod.

use std::ffi::CString;
use std::fmt::Write as _;

use proc_macro2::TokenStream;
use quote::{quote, TokenStreamExt};
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};
use syn::{Item, ItemMod, Type};

use crate::gen_enums::EnumProcessor;
use crate::gen_func::FuncProcessor;
use crate::gen_objects::ObjProcessor;
use crate::model::{FuncInfo, ParamType, VmodInfo};
use crate::names::{ForceCstr, Names, ToIdent};

pub fn render_model(item_mod: ItemMod, info: &VmodInfo) -> TokenStream {
    // `varnish/full` forwards to `varnish-macros/full`, so this matches the vmod's own `varnish`
    // feature selection. The generated code also asserts it against `varnish-sys` at compile time.
    render_model_abi(item_mod, info, !cfg!(feature = "full"))
}

/// Same as [`render_model`], with the `$ABI` explicitly chosen instead of derived from the `full`
/// feature. `vrt == true` means `$ABI vrt`, `false` means `$ABI strict`.
pub fn render_model_abi(mut item_mod: ItemMod, info: &VmodInfo, vrt: bool) -> TokenStream {
    let output = Generator::render(info, vrt);
    item_mod
        .content
        .as_mut()
        .expect("vmod module must have content")
        .1
        .insert(0, Item::Verbatim(output));

    quote! { #item_mod }
}

#[derive(Debug, Default)]
pub struct Generator {
    pub names: Names,
    pub file_id: CString,
    pub functions: Vec<FuncProcessor>,
    pub objects: Vec<ObjProcessor>,
    pub enums: EnumProcessor,
    /// The `vmod_data.vrt_major`/`vrt_minor` values, and the matching JSON header
    /// `major`/`minor` fields (see [`gen_json`](Self::gen_json)). `(0, 0)` for `$ABI strict`
    /// (built with the `full` feature — checked via an exact `VMOD_ABI_Version` match), or the
    /// real `VRT_MAJOR_VERSION`/`VRT_MINOR_VERSION` for `$ABI vrt` (built without `full` —
    /// checked via a loose major/minor comparison instead).
    pub vrt_version: (u32, u32),
}

/// See also <https://varnish-cache.org/docs/7.6/reference/vmod.html>
impl Generator {
    pub fn render(vmod: &VmodInfo, vrt: bool) -> TokenStream {
        let vrt_version = if vrt {
            (
                varnish_sys::ffi::VRT_MAJOR_VERSION,
                varnish_sys::ffi::VRT_MINOR_VERSION,
            )
        } else {
            (0, 0)
        };
        let mut obj = Self {
            names: Names::new(&vmod.ident),
            file_id: Self::calc_file_id(vmod).force_cstr(),
            enums: EnumProcessor::from_info(&vmod.enums()),
            vrt_version,
            ..Self::default()
        };
        for info in &vmod.funcs {
            obj.functions.push(FuncProcessor::from_info(
                obj.names.to_func(info.func_type, &info.ident),
                info,
                &vmod.shared_types,
            ));
        }
        for info in &vmod.objects {
            obj.objects.push(ObjProcessor::from_info(
                obj.names.to_obj(&info.ident),
                info,
                &vmod.shared_types,
            ));
        }
        obj.render_generated_mod(vmod)
    }

    /// Use the entire data model parsed from sources to generate a hash.
    /// Should be somewhat consistent and unique for each set of functions.
    fn calc_file_id(info: &VmodInfo) -> String {
        Sha256::digest(format!("{info:?}").as_bytes())
            .into_iter()
            .fold(String::new(), |mut output, b| {
                let _ = write!(output, "{b:02x}");
                output
            })
    }

    fn gen_per_vcl_priv_struct(priv_structs: &mut Vec<TokenStream>, vmod: &VmodInfo) {
        if vmod.use_shared_per_vcl() {
            let ty = vmod.shared_types.get_per_vcl_ty();
            Self::gen_priv_struct(priv_structs, "PRIV_VCL_METHODS", ty, true);
        }
    }

    fn gen_priv_struct(
        tokens: &mut Vec<TokenStream>,
        name: &str,
        type_name: &str,
        is_vcl_state: bool,
    ) {
        let name = name.to_ident();
        // The type name is stored as a string, but we already validated we can parse it during the `parse` phase.
        let ty_ident = syn::parse_str::<Type>(type_name).expect("Unable to parse second time");
        let on_fini = if is_vcl_state {
            "on_fini_per_vcl".to_ident()
        } else {
            "on_fini".to_ident()
        };
        // Static methods to clean up the `vmod_priv` object's `T`
        let ty_name = type_name.force_cstr();
        tokens.push(quote! {
            static #name: vmod_priv_methods = vmod_priv_methods {
                magic: VMOD_PRIV_METHODS_MAGIC,
                type_: #ty_name.as_ptr(),
                fini: ::std::option::Option::Some(vmod_priv::#on_fini::<#ty_ident>),
            };
        });
    }

    fn iter_all_funcs(&self) -> impl Iterator<Item = &FuncProcessor> {
        self.functions
            .iter()
            .chain(self.objects.iter().flat_map(|o| o.funcs.iter()))
    }

    fn gen_json(&self) -> String {
        let mut header: Vec<Value> = vec!["$VMOD".into(), "2.0".into()];
        header.extend(vec![
            self.names.mod_name().into(),
            self.names.func_struct_name().into(),
            self.file_id
                .to_str()
                .expect("file_id must be valid UTF-8")
                .into(),
            // Ohh the irony, this string from VMOD_ABI_Version is the reason
            // why `varnish-sys` must exist. Without it, we could run bindgen
            // from the `varnish` crate directly.  Ohh well.
            //
            // FIXME: figure out a way to assert that the version string used by varnish_macro is the same
            //        as the value accessible by generated code from varnish::ffi::VMOD_ABI_Version.
            //        Currently it seems not possible to do a constant assert at compile time on b-str/c-str equality.
            varnish_sys::ffi::VMOD_ABI_Version
                .to_str()
                .expect("VMOD_ABI_Version must be valid UTF-8")
                .into(),
            self.vrt_version.0.to_string().into(),
            self.vrt_version.1.to_string().into(),
        ]);

        let mut json: Vec<Value> = vec![header.into()];
        json.push(json! {[ "$CPROTO", self.generate_proto() ]});

        for func in &self.functions {
            json.push(func.json.clone());
            if let Some(restrict) = &func.restrict_json {
                json.push(restrict.clone());
            }
        }

        for obj in &self.objects {
            for json_obj in &obj.json_objs {
                json.push(json_obj.clone());
            }
        }

        let mut json = serde_json::to_string_pretty(&json! {json})
            .expect("VMOD JSON serialization must succeed");
        // Wrap the JSON in a special format
        json = format!("VMOD_JSON_SPEC\u{2}\n{json}\n\u{3}");

        json
    }

    fn generate_proto(&self) -> String {
        let mut cproto = String::new();
        for obj in &self.objects {
            cproto.push_str(&obj.cproto_typedef_decl);
        }
        for func in self.iter_all_funcs() {
            cproto.push_str(&func.cproto_typedef_decl);
        }
        let _ = write!(cproto, "\nstruct {} {{\n", self.names.func_struct_name());
        for func in self.iter_all_funcs() {
            cproto.push_str(&func.cproto_typedef_init);
        }
        cproto.push_str(&self.enums.cproto_fields);
        let _ = write!(
            cproto,
            "}};\n\nstatic struct {struct_name} {struct_name};",
            struct_name = self.names.func_struct_name()
        );
        cproto
    }

    /// The struct shared with the VCL compiler. Must have the same fields as the C one, in the same
    /// order, see [`generate_proto`](Self::generate_proto).
    fn gen_exports(&self) -> TokenStream {
        let func_decls = self.iter_all_funcs().map(|f| &f.export_decl);
        let func_inits = self.iter_all_funcs().map(|f| &f.export_init);
        let enum_decls = &self.enums.export_decls;
        let enum_inits = &self.enums.export_inits;
        quote! {
            #[repr(C)]
            pub struct VmodExports {
                #(#func_decls,)*
                #(#enum_decls,)*
            }

            pub static VMOD_EXPORTS: VmodExports = VmodExports {
                #(#func_inits,)*
                #(#enum_inits,)*
            };
        }
    }

    /// A vrt vmod must not be able to reach the cache.h API. `varnish-macros` and `varnish-sys`
    /// features normally agree (both are driven by `varnish/full`), but a vmod could still
    /// enable `varnish-sys/full` directly, so check against the target-side bindings.
    fn gen_abi_guard(&self) -> TokenStream {
        if self.vrt_version == (0, 0) {
            return quote! {};
        }
        let msg = "this vmod declares `$ABI vrt` (`varnish` built without its `full` feature), \
                   but `varnish-sys` was built with `full`: enable `full` on `varnish`, \
                   or stop enabling it on `varnish-sys`";
        // The VRT version is baked in from the proc-macro's (host) `varnish-sys`, which could see
        // different Varnish headers than the vmod's own (target) one, e.g. when cross-compiling.
        let major = proc_macro2::Literal::u32_unsuffixed(self.vrt_version.0);
        let minor = proc_macro2::Literal::u32_unsuffixed(self.vrt_version.1);
        let version_msg = format!(
            "`$ABI vrt` version {}.{} (from the varnish-macros build) does not match \
             the vrt.h this vmod is compiled against",
            self.vrt_version.0, self.vrt_version.1
        );
        quote! {
            const _: () = assert!(!varnish::ffi::VARNISH_RS_FULL_ABI, #msg);
            const _: () = assert!(
                varnish::ffi::VRT_MAJOR_VERSION == #major
                    && varnish::ffi::VRT_MINOR_VERSION == #minor,
                #version_msg
            );
        }
    }

    fn render_generated_mod(&self, vmod: &VmodInfo) -> TokenStream {
        let vmod_name_data = self.names.data_struct_name().to_ident();
        let c_name = self.names.mod_name().force_cstr();
        let file_id = &self.file_id;
        let mut priv_structs = Vec::new();
        if vmod.count_args(|a| {
            matches!(
                a.ty,
                ParamType::SharedPerTaskMut | ParamType::SharedPerTaskRefCell
            )
        }) > 0
        {
            if let Some(s) = vmod.shared_types.shared_per_task_ty.as_ref() {
                Self::gen_priv_struct(&mut priv_structs, "PRIV_TASK_METHODS", s, false);
            }
        }
        Self::gen_per_vcl_priv_struct(&mut priv_structs, vmod);

        let functions = self.iter_all_funcs().map(|f| &f.wrapper_function_body);
        let json = &self.gen_json().force_cstr();
        let enum_conversions = &self.enums.conversions;
        let exports = self.gen_exports();

        // WARNING: This list must match the list in varnish-macros/src/lib.rs
        let mut use_ffi_items = quote![
            VCL_ACL,
            VCL_BACKEND,
            VCL_BLOB,
            VCL_BOOL,
            VCL_DURATION,
            VCL_INT,
            VCL_IP,
            VCL_PROBE,
            VCL_REAL,
            VCL_STRING,
            VCL_SUB,
            VCL_TIME,
            VCL_VOID,
            VMOD_ABI_Version,
            VclEvent,
            vmod_data,
            vmod_priv,
            vrt_ctx,
        ];
        if !self.enums.is_empty() {
            use_ffi_items.append_all(quote![VCL_ENUM,]);
        }
        use_ffi_items.append_all(quote![VMOD_PRIV_METHODS_MAGIC, vmod_priv_methods]);
        // WARNING: This list must match the list in varnish-macros/src/lib.rs

        let c_func_name = self.names.func_struct_name().force_cstr();
        let func_name = quote! { func_name: #c_func_name.as_ptr(), };
        // Unsuffixed, so `$ABI strict` output stays `vrt_major: 0` as before.
        let vrt_major = proc_macro2::Literal::u32_unsuffixed(self.vrt_version.0);
        let vrt_minor = proc_macro2::Literal::u32_unsuffixed(self.vrt_version.1);
        let abi_guard = self.gen_abi_guard();

        let vmod_data_extras = quote! {
            vcs: c"".as_ptr(),  // FIXME: value?
            version: c"".as_ptr(),  // FIXME: value?
        };

        quote!(
            #[allow(
                non_snake_case,
                unused_imports,
                unused_qualifications,
                unused_variables,
            )]
            #[allow(
                clippy::needless_question_mark,
                clippy::new_without_default,
            )]
            #[automatically_derived]
            mod varnish_generated {
                use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
                use std::ptr::null;
                use varnish::ffi::{#use_ffi_items};
                use varnish::vcl::{Ctx, IntoVCL, PerVclState, Workspace};
                // This hides the names of the prelude if the user's module has the same ones, so
                // all the generated code must use full paths, like `::std::option::Option::Some`
                use super::*;

                #( #priv_structs )*
                #( #enum_conversions )*
                #( #functions )*

                #exports

                // This name must be in the format `Vmod_{modulename}_Data`.
                #[allow(non_upper_case_globals)]
                #[no_mangle]
                pub static #vmod_name_data: vmod_data = vmod_data {
                    vrt_major: #vrt_major,
                    vrt_minor: #vrt_minor,
                    file_id: #file_id.as_ptr(),
                    name: #c_name.as_ptr(),
                    #func_name
                    func_len: ::std::mem::size_of::<VmodExports>() as c_int,
                    func: &VMOD_EXPORTS as *const _ as *const c_void,
                    abi: VMOD_ABI_Version.as_ptr(),
                    json: JSON.as_ptr(),
                    proto: null(),
                    #vmod_data_extras
                };

                const JSON: &CStr = #json;
                #abi_guard
            }
        )
    }
}

impl FuncInfo {
    pub fn use_shared_per_vcl(&self) -> bool {
        self.count_args(|v| {
            matches!(
                v.ty,
                ParamType::SharedPerVclMut | ParamType::FetchFilters | ParamType::DeliveryFilters
            )
        }) > 0
    }
}

impl VmodInfo {
    pub fn use_shared_per_vcl(&self) -> bool {
        self.count_funcs(|v| v.use_shared_per_vcl()) > 0
    }
}
