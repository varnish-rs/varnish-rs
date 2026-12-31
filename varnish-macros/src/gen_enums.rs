//! Code to generate the enums of a VMOD.
//!
//! The VCL compiler turns the `foo` value of an `ENUM` argument into `*Vmod_vmod_name_Func.enum_foo`,
//! so the struct with the function pointers must have one `VCL_ENUM *enum_foo` field per value,
//! shared by all the enums having that value.
//!
//! That struct is a copy of the `VMOD_EXPORTS` static, so a value is always the same pointer, and
//! this is what the conversions compare, like `VENUM(foo)` does in C. Nothing reads the string.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use proc_macro2::{Ident, TokenStream};
use quote::{format_ident, quote};

use crate::model::EnumInfo;
use crate::names::{ForceCstr as _, ToIdent as _};

#[derive(Debug, Default)]
pub struct EnumProcessor {
    /// Fields for the `struct Vmod_vmod_name_Func { ... }` C code, after the function pointers
    pub cproto_fields: String,
    /// The same fields in the Rust struct: `enum_foo: &'static VCL_ENUM`
    pub export_decls: Vec<TokenStream>,
    /// `enum_foo: &VCL_ENUM(c"foo".as_ptr())`
    pub export_inits: Vec<TokenStream>,
    /// `impl TryFrom<VCL_ENUM> for super::MyEnum { ... }`
    pub conversions: Vec<TokenStream>,
}

impl EnumProcessor {
    pub fn from_info(enums: &[&EnumInfo]) -> Self {
        let mut obj = Self::default();
        let values: BTreeSet<_> = enums.iter().flat_map(|e| e.vcl_names()).collect();
        for value in values {
            let field = field_ident(value);
            let c_value = value.force_cstr();
            let _ = writeln!(obj.cproto_fields, "  VCL_ENUM *{field};");
            obj.export_decls.push(quote! { #field: &'static VCL_ENUM });
            obj.export_inits
                .push(quote! { #field: &VCL_ENUM(#c_value.as_ptr()) });
        }
        obj.conversions = enums.iter().map(|e| Self::gen_conversion(e)).collect();
        obj
    }

    pub fn is_empty(&self) -> bool {
        self.conversions.is_empty()
    }

    fn gen_conversion(info: &EnumInfo) -> TokenStream {
        let ident = info.ident.to_ident();
        let fields = info.variants.iter().map(|v| field_ident(&v.vcl_name));
        let variants = info.variants.iter().map(|v| v.ident.to_ident());
        let msg = format!("unknown value for enum `{}`", info.ident);
        quote! {
            impl ::std::convert::TryFrom<VCL_ENUM> for super::#ident {
                type Error = ::varnish::vcl::VclError;
                // Not `Self::Error`, it is ambiguous if the enum has an `Error` variant
                fn try_from(__value: VCL_ENUM) -> ::std::result::Result<Self, ::varnish::vcl::VclError> {
                    #(
                        if __value.0 == VMOD_EXPORTS.#fields.0 {
                            return ::std::result::Result::Ok(Self::#variants);
                        }
                    )*
                    ::std::result::Result::Err(#msg.into())
                }
            }
        }
    }
}

/// The field of a value in the struct shared with the VCL compiler
fn field_ident(value: &str) -> Ident {
    format_ident!("enum_{value}")
}
