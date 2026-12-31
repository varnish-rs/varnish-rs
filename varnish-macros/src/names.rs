//! A module to generate names for the generated code.

use std::ffi::CString;
use std::fmt::Display;

use proc_macro2::{Ident, TokenStream};
use quote::{format_ident, quote, IdentFragment};
use syn::visit_mut::{self, VisitMut};
use syn::{Path, Type};

use crate::model::{FuncInfo, FuncType};

/// A struct to generate all types of names for the generated code.
/// An instance of this struct is held by each type of items - modules, functions/methods, and objects.
#[derive(Debug, Default)]
pub struct Names {
    /// Name of the user's `mod`
    module: String,
    /// In case this is an object, its name
    object: Option<String>,
    /// In case this is a function, its name
    function: Option<(FuncType, String)>,
}

impl Names {
    pub fn new(mod_name: &str) -> Self {
        Self {
            module: mod_name.to_string(),
            object: None,
            function: None,
        }
    }

    pub fn to_obj(&self, obj_name: &str) -> Self {
        assert!(self.object.is_none());
        assert!(self.function.is_none());
        Self {
            module: self.module.clone(),
            object: Some(obj_name.to_string()),
            function: None,
        }
    }

    pub fn to_func(&self, func_type: FuncType, fn_name: &str) -> Self {
        assert!(self.function.is_none());
        Self {
            module: self.module.clone(),
            object: self.object.clone(),
            function: Some((func_type, fn_name.to_string())),
        }
    }

    pub fn mod_name(&self) -> &str {
        &self.module
    }

    pub fn obj_name(&self) -> &str {
        self.object.as_ref().expect("object name is not set")
    }

    pub fn fn_name(&self) -> &str {
        let (ty, name) = self.function.as_ref().expect("function is not set");
        match *ty {
            FuncType::Destructor => "_fini",
            _ => name.as_str(),
        }
    }

    pub fn fn_name_user(&self) -> &str {
        self.function
            .as_ref()
            .expect("function is not set")
            .1
            .as_str()
    }

    pub fn fn_callable_name(&self, info: &FuncInfo) -> TokenStream {
        let name = self.fn_name_user().to_ident();
        match info.func_type {
            FuncType::Constructor => self.assoc_fn_name(),
            // Without a `self` receiver, a method is called like a constructor
            FuncType::Method if info.takes_optional_self() => self.assoc_fn_name(),
            FuncType::Method => quote! { __obj.#name },
            _ => quote! { super::#name },
        }
    }

    /// Path to an associated function of the object: a constructor, or a method without `self`
    fn assoc_fn_name(&self) -> TokenStream {
        let obj = self.obj_access();
        let name = self.fn_name_user().to_ident();
        quote! { #obj::#name }
    }

    pub fn obj_access(&self) -> TokenStream {
        let name = self.obj_name().to_ident();
        quote! { super::#name }
    }

    pub fn func_struct_name(&self) -> String {
        format!("Vmod_vmod_{}_Func", self.module)
    }

    pub fn data_struct_name(&self) -> String {
        format!("Vmod_{}_Data", self.module)
    }

    pub fn struct_obj_name(&self) -> String {
        format!("struct vmod_{}_{}", self.module, self.obj_name())
    }

    pub fn wrapper_fn_name(&self) -> String {
        let (underscore, obj_name) = self.obj_name_parts();
        format!("vmod_c{underscore}{obj_name}_{}", self.fn_name())
        // format!("vmod_wrapper{underscore}{obj_name}_{}", self.fn_name())
    }

    pub fn arg_struct_name(&self) -> String {
        let (underscore, obj_name) = self.obj_name_parts();
        format!(
            "arg_vmod_{}{underscore}{obj_name}_{}",
            self.module,
            self.fn_name()
        )
    }

    /// Name of a function argument in the generated C and Rust code.
    ///
    /// The prefix is there because a good name in VCL can be a keyword in Rust (`type`) or in C
    /// (`default`), a macro of the C compiler (`linux`), or the `valid_*` flag of another argument.
    pub fn arg_name(vcl_name: &str) -> String {
        format!("arg_{vcl_name}")
    }

    pub fn typedef_name(&self) -> String {
        let (underscore, obj_name) = self.obj_name_parts();
        format!(
            "td_vmod_{}{underscore}{obj_name}_{}",
            self.module,
            self.fn_name()
        )
    }

    pub fn f_fn_name(&self) -> String {
        let (underscore, obj_name) = self.obj_name_parts();
        format!("f{underscore}{obj_name}_{}", self.fn_name())
    }

    // Helper utils

    fn obj_name_parts(&self) -> (&str, &str) {
        let underscore = self.object.as_ref().map_or("", |_| "_");
        let obj_name = self.object.as_ref().map_or("", |v| v.as_str());
        (underscore, obj_name)
    }
}

/// Give `expr` access to the names of the user's module, because it contains a type that the user
/// wrote, like the one of a `#[shared_per_task]` argument. Get this type from `parse_user_type()`.
///
/// The generated module must not import these names for all its code. If the user has an enum called
/// `Result`, it would hide the one that the generated code means. And if they share an object of
/// their own type `Workspace`, the import of `varnish::vcl::Workspace` would hide it: the object
/// would be freed as the wrong type, without any compilation error.
///
/// In `expr`, all the other names need a full path: `::std::boxed::Box`, `self::PRIV_TASK_METHODS`.
pub fn with_user_names(expr: &TokenStream) -> TokenStream {
    quote! { { use super::*; #expr } }
}

/// Parse a type that the user wrote, for an expression given to `with_user_names()`.
///
/// The generated module is inside of the user's one, so a relative path isn't the same from there:
/// their `self::T` is `super::T`, and their `super::T` is `super::super::T`.
pub fn parse_user_type(ty: &str) -> Type {
    let mut ty = syn::parse_str(ty).expect("the parser has already parsed this type");
    AdaptRelativePaths.visit_type_mut(&mut ty);
    ty
}

struct AdaptRelativePaths;

impl VisitMut for AdaptRelativePaths {
    fn visit_path_mut(&mut self, path: &mut Path) {
        if path.leading_colon.is_none() {
            let first = path.segments[0].ident.clone();
            if first == "self" {
                path.segments[0].ident = Ident::new("super", first.span());
            } else if first == "super" {
                path.segments.insert(0, first.into());
            }
        }
        visit_mut::visit_path_mut(self, path);
    }
}

pub trait ForceCstr {
    fn force_cstr(&self) -> CString;
}

impl ForceCstr for String {
    fn force_cstr(&self) -> CString {
        CString::new(self.as_str()).expect("String must not contain null bytes")
    }
}

impl ForceCstr for str {
    fn force_cstr(&self) -> CString {
        CString::new(self).expect("str must not contain null bytes")
    }
}

pub trait ToIdent {
    fn to_ident(&self) -> Ident;
}

impl<T: Display + IdentFragment> ToIdent for T {
    fn to_ident(&self) -> Ident {
        format_ident!("{self}")
    }
}
