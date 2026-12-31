//! Parser takes in the token stream and generates the model structure.
//! The model describes the functions, objects, and events that should be exposed to Varnish.
//! The model should be thoroughly validated before generating the output, and is treated as the source of truth.

use std::collections::HashMap;

use darling::ast::NestedMeta;
use darling::FromMeta;
use proc_macro2::TokenStream;
use syn::ext::IdentExt as _;
use syn::punctuated::Punctuated;
use syn::token::Comma;
use syn::{
    Attribute, Fields, FnArg, Ident, ImplItem, Item, ItemEnum, ItemImpl, ItemMod, ReturnType,
    Signature, Type, Visibility,
};

use crate::errors::{error, Errors};
use crate::model::{
    EnumInfo, EnumVariantInfo, FuncInfo, FuncType, ObjInfo, OutputTy, ParamKind, ParamType,
    ParamTypeInfo, SharedTypes, VmodInfo, VmodParams,
};
use crate::names::Names;
use crate::parser_args::FuncStatus;
use crate::{parser_utils, ProcResult};

use varnish_sys::vcl::subroutine::VALID_RESTRICT_SCOPES;

pub fn tokens_to_model(args: TokenStream, item_mod: &mut ItemMod) -> ProcResult<VmodInfo> {
    let args = NestedMeta::parse_meta_list(args)?;
    let args = VmodParams::from_list(&args)?;
    let info = VmodInfo::parse(args, item_mod)?;
    Ok(info)
}

impl VmodInfo {
    /// Parse the `mod` item and generate the model of everything
    fn parse(params: VmodParams, item: &mut ItemMod) -> ProcResult<Self> {
        let mut errors = Errors::new();
        let mut funcs = Vec::<FuncInfo>::new();
        let mut objects = Vec::<ObjInfo>::new();
        let mut shared_types = SharedTypes::default();
        // Objects of all the `impl` blocks, even the ones in error
        let mut impl_names = Vec::<String>::new();

        if let Some((_, content)) = &mut item.content {
            // Functions can use an enum declared below them, so parse all the enums first
            let enums = parse_enums(content, &mut errors);
            for item in content {
                match item {
                    Item::Fn(fn_item) => {
                        // a function or an event handler
                        let func = FuncInfo::parse(
                            &enums,
                            &mut shared_types,
                            &mut fn_item.sig,
                            &fn_item.vis,
                            &mut fn_item.attrs,
                            false,
                        );
                        if let Some(func) = errors.on_err(func) {
                            funcs.push(func);
                        }
                    }
                    Item::Impl(impl_item) => {
                        // an object
                        let obj =
                            ObjInfo::parse(impl_item, &enums, &mut shared_types, &mut impl_names);
                        if let Some(obj) = errors.on_err(obj) {
                            objects.push(obj);
                        }
                    }
                    // enums are already parsed
                    Item::Use(_) | Item::Enum(_) => { /* ignore */ }
                    Item::Struct { .. } => {
                        errors.add(item, &err_msg_item_not_allowed("Structs"));
                    }
                    Item::Const(_) => {
                        errors.add(
                            item,
                            "Constants are not allowed in a `mod` tagged with `#[varnish::vmod]",
                        );
                    }
                    Item::Macro(_) => {
                        errors.add(
                            item,
                            "Macros are not allowed in a `mod` tagged with `#[varnish::vmod]",
                        );
                    }
                    Item::Mod(_) => {
                        errors.add(item, "Nested modules are not allowed in a `mod` tagged with `#[varnish::vmod]");
                    }
                    Item::Static(_) => {
                        errors.add(item, "Static variables are not allowed in a `mod` tagged with `#[varnish::vmod]");
                    }
                    Item::Trait(_) => {
                        errors.add(
                            item,
                            "Traits are not allowed in a `mod` tagged with `#[varnish::vmod]",
                        );
                    }
                    Item::TraitAlias(_) => {
                        errors.add(item, "Trait aliases are not allowed in a `mod` tagged with `#[varnish::vmod]");
                    }
                    Item::Type(_) => {
                        errors.add(
                            item,
                            "Type aliases are not allowed in a `mod` tagged with `#[varnish::vmod]",
                        );
                    }
                    Item::Union(_) => {
                        errors.add(
                            item,
                            "Unions are not allowed in a `mod` tagged with `#[varnish::vmod]",
                        );
                    }
                    _ => {
                        errors.add(item, "Only functions, enums and impl blocks are allowed inside a `mod` tagged with `#[varnish::vmod]`");
                    }
                }
            }
        }
        let info = Self {
            params,
            ident: item.ident.to_string(),
            docs: parser_utils::parse_doc_str(&item.attrs),
            shared_types,
            funcs,
            objects,
        };
        info.validate(item, &mut errors);
        errors.into_result()?;
        Ok(info)
    }

    pub fn validate(&self, item: &ItemMod, errors: &mut Errors) {
        if self.count_funcs(|v| matches!(v.func_type, FuncType::Event)) > 1 {
            errors.add(
                &item,
                "More than one event handler found. Only one event handler is allowed",
            );
        }

        self.check_names(item, errors);
        let per_vcl_mut = self.count_args(|v| matches!(v.ty, ParamType::SharedPerVclMut));
        let per_vcl_ref = self.count_args(|v| matches!(v.ty, ParamType::SharedPerVclRef));
        if per_vcl_ref > 0 && per_vcl_mut == 0 {
            errors.add(
                &item,
                "#[shared_per_vcl] value has not been initialized. Add a `&mut Option<Box<...>>` param to an event handler or an object new() function",
            );
        }
        if self.funcs.is_empty() && self.objects.is_empty() && errors.is_empty() {
            // If another error is reported, most likely it was not added to funcs or objects, so we don't need to report this one
            errors.add(&self.ident, "No functions or objects found in this module");
        }
        if errors.is_empty() {
            // A function in error is not in the model, so its enums would wrongly look unused
            let used = self.enums();
            for item in item.content.iter().flat_map(|(_, items)| items) {
                if let Item::Enum(ItemEnum { ident, .. }) = item {
                    if !used.iter().any(|e| *ident == e.ident) {
                        errors.add(
                            ident,
                            "This enum is not used as an argument type by any function or method. Move it outside of this mod",
                        );
                    }
                }
            }
        }
    }

    /// Check the names that must be unique, in VCL and in the generated code
    fn check_names(&self, item: &ItemMod, errors: &mut Errors) {
        // Scope, VCL name, is it a constructor, description
        let mut vcl_names = Vec::<(&str, &str, bool, String)>::new();
        let mut code_names = HashMap::<String, (String, &Ident)>::new();
        let funcs = self.funcs.iter().map(|f| (None, f));
        let obj_funcs = self.objects.iter().flat_map(|o| {
            o.constructors
                .iter()
                .chain([&o.destructor])
                .chain(&o.funcs)
                .map(move |f| (Some(o.ident.as_str()), f))
        });
        for (obj, func) in funcs.chain(obj_funcs) {
            let kind = match func.func_type {
                FuncType::Function => "function",
                FuncType::Event => "event function",
                FuncType::Constructor => "constructor",
                FuncType::Destructor => "destructor",
                FuncType::Method => "method",
            };
            let names = Names::new(&self.ident);
            let (names, desc) = match obj {
                Some(obj) => (
                    names.to_obj(obj),
                    format!("`{obj}` {kind} `{}`", func.ident),
                ),
                None => (names, format!("{kind} `{}`", func.ident)),
            };
            let place = find_fn(item, obj, &func.ident).unwrap_or(&item.ident);

            // Functions and constructors share a namespace, each object has its own for its
            // methods. VCL can't call the others.
            let scope = match func.func_type {
                FuncType::Function | FuncType::Constructor => Some(""),
                FuncType::Method => obj,
                FuncType::Event | FuncType::Destructor => None,
            };
            if let Some(scope) = scope {
                let name = func.vcl_ident();
                let is_ctor = matches!(func.func_type, FuncType::Constructor);
                // The VCL compiler ignores the case of these names, and crashes if two are the same.
                // But with `vcl 4.0`, a function and a constructor can differ by case only.
                let prev = vcl_names.iter().find(|(s, n, ctor, _)| {
                    *s == scope
                        && if *ctor == is_ctor {
                            n.eq_ignore_ascii_case(name)
                        } else {
                            *n == name
                        }
                });
                if let Some((.., prev)) = prev {
                    errors.add(place, &format!("VCL name `{name}` collision: {prev} and {desc} have the same VCL name (VCL ignores case)"));
                    continue;
                }
                vcl_names.push((scope, name, is_ctor, desc.clone()));
            }
            let code_name = names.to_func(func.func_type, &func.ident).wrapper_fn_name();
            if let Some((prev, prev_place)) = code_names.insert(code_name, (desc.clone(), place)) {
                // The destructor is generated: point at the other one, which the user can rename
                let is_destructor = matches!(func.func_type, FuncType::Destructor);
                let place = if is_destructor { prev_place } else { place };
                errors.add(place, &format!("Name collision: {prev} and {desc} have the same name in the generated code. Rename one of them, `#[vcl_rename]` can keep its name in VCL"));
            }
        }
    }
}

/// Find where a function, or a method of `obj`, is declared. If there are several, it's the last one.
fn find_fn<'a>(item: &'a ItemMod, obj: Option<&str>, name: &str) -> Option<&'a Ident> {
    let mut found = None;
    for item in item.content.iter().flat_map(|(_, items)| items) {
        match (item, obj) {
            (Item::Fn(f), None) if f.sig.ident == name => found = Some(&f.sig.ident),
            (Item::Impl(i), Some(obj))
                if i.trait_.is_none()
                    && parser_utils::as_simple_ty(&i.self_ty).is_some_and(|t| t == obj) =>
            {
                for f in &i.items {
                    if let ImplItem::Fn(f) = f {
                        if f.sig.ident == name {
                            found = Some(&f.sig.ident);
                        }
                    }
                }
                // Any other `impl` block of this object is refused
                return found;
            }
            _ => {}
        }
    }
    found
}

fn err_msg_item_not_allowed(typ: &str) -> String {
    format!("{typ} are not allowed inside a `mod` tagged with `#[varnish::vmod]`.  Move it to an outer scope and keep just the `impl` block. Each object must have only one `impl` block.")
}

/// Parse all the enums of the `mod`
fn parse_enums(items: &mut [Item], errors: &mut Errors) -> Vec<EnumInfo> {
    let mut enums = Vec::<EnumInfo>::new();
    for item in items {
        if let Item::Enum(item) = item {
            let info = EnumInfo::parse(item, errors);
            if enums
                .iter()
                .any(|e| parser_utils::is_same_name(&item.ident, &e.ident))
            {
                errors.add(
                    &item.ident,
                    &format!(
                        "Enum `{}` is declared more than once. `#[varnish::vmod]` can't choose between them, even if they have a `#[cfg]`",
                        info.ident
                    ),
                );
            }
            enums.push(info);
        }
    }
    enums
}

impl EnumInfo {
    /// Parse an enum, all its variants are values of the VCL `ENUM`.
    /// The result can be used even if there were errors: this way, the functions using the enum are
    /// not reported too.
    fn parse(item: &mut ItemEnum, errors: &mut Errors) -> Self {
        if !matches!(item.vis, Visibility::Public(..)) {
            errors.add(
                &item.ident,
                "Only public enums are allowed inside a `mod` tagged with `#[varnish::vmod]`. Add `pub` or move this enum outside of this mod.",
            );
        }
        if !item.generics.params.is_empty() {
            errors.add(
                &item.generics.params,
                "Generics are not supported for enums inside a `mod` tagged with `#[varnish::vmod]`",
            );
        }
        if let Some(attr) = parser_utils::remove_attr(&mut item.attrs, "vcl_rename") {
            errors.add(
                &attr,
                "#[vcl_rename] is not allowed on enums, only on their variants",
            );
        }
        if item.variants.is_empty() {
            errors.add(&item.ident, "Enum must have at least one variant");
        }

        let mut variants = Vec::<EnumVariantInfo>::new();
        for variant in &mut item.variants {
            if !matches!(variant.fields, Fields::Unit) {
                errors.add(&variant.fields, "Enum variants must not have fields");
            }
            if let Some(attr) = parser_utils::find_attr(&variant.attrs, "cfg") {
                errors.add(
                    attr,
                    "#[cfg] is not allowed on enum variants: `#[varnish::vmod]` can't evaluate it, so it doesn't know if this variant exists",
                );
            }
            let vcl_name = parse_vcl_rename_attr(&mut variant.attrs, errors)
                .unwrap_or_else(|| variant.ident.unraw().to_string());
            if !is_vcl_enum_value(&vcl_name) {
                errors.add(
                    &variant.ident,
                    &format!("`{vcl_name}` can't be an enum value in VCL. Use #[vcl_rename(my_name)] to give this variant another name: an ASCII letter, followed by ASCII letters, digits or underscores (`include` is reserved)"),
                );
            }
            if let Some(other) = variants.iter().find(|v| v.vcl_name == vcl_name) {
                errors.add(
                    &variant.ident,
                    &format!(
                        "VCL name `{vcl_name}` collision: variants `{}` and `{}` have the same VCL name",
                        other.ident, variant.ident
                    ),
                );
            }
            variants.push(EnumVariantInfo {
                ident: variant.ident.to_string(),
                vcl_name,
                docs: parser_utils::parse_doc_str(&variant.attrs),
            });
        }

        Self {
            ident: item.ident.to_string(),
            docs: parser_utils::parse_doc_str(&item.attrs),
            variants,
        }
    }
}

/// Check if `name` can be the value of an `ENUM`: an identifier for the VCL compiler, that can also
/// be a part of a C one. `include` is the only reserved word: VCC includes a file wherever it is.
fn is_vcl_enum_value(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && name != "include"
}

impl ObjInfo {
    /// Parse an `impl` block and treat all public functions as object methods
    fn parse(
        item_impl: &mut ItemImpl,
        enums: &[EnumInfo],
        shared_types: &mut SharedTypes,
        impl_names: &mut Vec<String>,
    ) -> ProcResult<Self> {
        let mut errors = Errors::new();
        let ident = parser_utils::as_simple_ty(item_impl.self_ty.as_ref()).map(ToString::to_string);

        // Return at once if this block isn't for an object: any other error would be about objects,
        // and only confuse
        if item_impl.trait_.is_some() {
            Err(error(
                &item_impl.impl_token,
                "Trait impls are not allowed inside a `mod` tagged with `#[varnish::vmod]`. Move this `impl` block outside of this mod",
            ))?;
        }
        if EnumInfo::find(enums, &item_impl.self_ty).is_some() {
            Err(error(
                &item_impl.self_ty,
                "An enum declared inside this mod can't be an object. Move this `impl` block outside of this mod",
            ))?;
        }
        if let Some(ident) = &ident {
            if impl_names.contains(ident) {
                Err(error(
                    &item_impl.self_ty,
                    &format!("Object `{ident}` has more than one `impl` block. Put all its functions in the first one, even if the blocks have a `#[cfg]`"),
                ))?;
            }
            impl_names.push(ident.clone());
        }

        // Add only one error per object impl declaration
        if !item_impl.generics.params.is_empty() {
            errors.add(
                &item_impl.generics.params,
                "Generics are not supported for object impls",
            );
        } else if ident.is_none() {
            errors.add(
                &item_impl.self_ty,
                "Expected a simple type for object. If the object is defined elsewhere, use `use` to import it.",
            );
        }

        if let Some(attr) = parser_utils::remove_attr(&mut item_impl.attrs, "vcl_rename") {
            errors.add(&attr, "#[vcl_rename] is not allowed on impl blocks");
        }

        let mut funcs = Vec::new();
        let mut constructors = Vec::new();
        for item in &mut item_impl.items {
            if let ImplItem::Fn(fn_item) = item {
                let Some(func) = errors.on_err(FuncInfo::parse(
                    enums,
                    shared_types,
                    &mut fn_item.sig,
                    &fn_item.vis,
                    &mut fn_item.attrs,
                    true,
                )) else {
                    continue;
                };
                if matches!(func.func_type, FuncType::Constructor) {
                    constructors.push(func);
                } else {
                    funcs.push(func);
                }
            }
        }

        if constructors.is_empty() {
            errors.add(
                &item_impl.self_ty,
                "Object must have a constructor (a public method returning `Self` or `Result<Self, _>`)",
            );
        }

        errors.into_result()?;
        Ok(Self {
            ident: ident.expect("ident err already reported"),
            docs: parser_utils::parse_doc_str(&item_impl.attrs),
            constructors,
            destructor: FuncInfo {
                func_type: FuncType::Destructor,
                ident: "_fini".to_string(),
                vcl_name: None,
                docs: String::new(),
                has_optional_args: false,
                args: Vec::new(),
                output_ty: OutputTy::Default,
                out_result: false,
                restrict: Vec::new(),
            },
            funcs,
        })
    }
}

fn sig_returns_self(sig: &Signature) -> bool {
    let ty: &Type = match &sig.output {
        ReturnType::Type(_, ty) => ty.as_ref(),
        ReturnType::Default => return false,
    };
    let inner = parser_utils::as_result_type(ty).unwrap_or(ty);
    parser_utils::as_simple_ty(inner).is_some_and(|id| id == "Self")
}

impl FuncInfo {
    /// Parse a function or a method signature
    fn parse(
        enums: &[EnumInfo],
        shared_types: &mut SharedTypes,
        signature: &mut Signature,
        vis: &Visibility,
        attrs: &mut Vec<Attribute>,
        is_object: bool,
    ) -> ProcResult<Self> {
        let mut errors = Errors::new();

        if !matches!(vis, Visibility::Public(..)) {
            errors.add(
                signature, // cannot use `vis` because it might be `Inherited`
                "Only public functions and impl blocks are allowed inside a `mod` tagged with `#[varnish::vmod]`. Add `pub` or move this function outside of this mod.",
            );
        } else if signature.asyncness.is_some() {
            errors.add(signature, "async functions are not supported");
        }

        let restrict = parse_restricted_attr(attrs, &mut errors);
        let vcl_rename = parse_vcl_rename_attr(attrs, &mut errors);

        let func_type = if let Some(attr) = parser_utils::remove_attr(attrs, "event") {
            if is_object {
                errors.add(
                    &attr.meta,
                    "Event functions are not supported for object methods",
                );
            }
            if !restrict.is_empty() {
                errors.add(signature, "#[restrict] is not allowed on event functions");
            }
            if vcl_rename.is_some() {
                errors.add(signature, "#[vcl_rename] is not allowed on event functions");
            }
            FuncType::Event
        } else if is_object {
            if sig_returns_self(signature) {
                if !restrict.is_empty() {
                    errors.add(signature, "#[restrict] is not allowed on constructors");
                }
                FuncType::Constructor
            } else {
                FuncType::Method
            }
        } else {
            FuncType::Function
        };

        let output = match &signature.output {
            ReturnType::Default => Ok((OutputTy::Default, false)),
            ReturnType::Type(_, ty) => {
                let ok_ty = parser_utils::as_result_type(ty);
                OutputTy::parse(ok_ty.unwrap_or(ty), func_type).map(|ty| (ty, ok_ty.is_some()))
            }
        };
        let output = errors.on_err(output);
        // Without `&self`, this may be a constructor whose return type wasn't recognized
        // (`Option<Self>`): errors about its arguments would only confuse
        let skip_args = output.is_none()
            && matches!(func_type, FuncType::Method)
            && !matches!(signature.inputs.first(), Some(FnArg::Receiver(_)));

        let mut status = FuncStatus::new(func_type, enums);
        let mut args = Vec::new();

        if !skip_args {
            for (idx, arg) in signature.inputs.iter_mut().enumerate() {
                let arg = ParamTypeInfo::parse(shared_types, &mut status, idx, arg);
                if let Some(arg) = errors.on_err(arg) {
                    args.push(arg);
                }
            }
        }

        let has_optional_args = args.iter().any(
            |arg| matches!(&arg.ty, ParamType::Value(v) if matches!(v.kind, ParamKind::Optional)),
        );

        if let Some((output_ty, _)) = &output {
            let is_unsafe = matches!(signature.safety, syn::Safety::Unsafe(_));
            let out_vcl = output_ty.requires_unsafe();
            if is_unsafe && !out_vcl {
                errors.add(signature, "functions and methods must not be tagged as `unsafe` unless they return a VCL_* type");
            } else if out_vcl && !is_unsafe {
                errors.add(
                    signature,
                    "functions and methods that return a VCL_* type must be tagged as `unsafe`",
                );
            }
        }

        errors.into_result()?;
        let (output_ty, out_result) = output.expect("output err already reported");
        Ok(Self {
            func_type,
            ident: signature.ident.to_string(),
            vcl_name: vcl_rename,
            docs: parser_utils::parse_doc_str(attrs),
            has_optional_args,
            output_ty,
            out_result,
            args,
            restrict,
        })
    }
}

fn parse_restricted_attr(attrs: &mut Vec<Attribute>, errors: &mut Errors) -> Vec<String> {
    let Some(attr) = parser_utils::remove_attr(attrs, "restrict") else {
        return Vec::new();
    };
    let scopes = match attr.parse_args_with(Punctuated::<Ident, Comma>::parse_terminated) {
        Ok(v) => v,
        Err(e) => {
            errors.add(&attr, &format!("#[restrict] parse error: {e}"));
            return Vec::new();
        }
    };
    if scopes.is_empty() {
        errors.add(&attr, "#[restrict] requires at least one scope argument");
        return Vec::new();
    }
    let mut result = Vec::new();
    for scope in scopes {
        let name = scope.to_string();
        if VALID_RESTRICT_SCOPES.contains(&name.as_str()) {
            result.push(name);
        } else {
            errors.add(
                &scope,
                &format!(
                    "Invalid scope '{name}'. Valid scopes: {}",
                    VALID_RESTRICT_SCOPES.join(", ")
                ),
            );
        }
    }
    result
}

fn parse_vcl_rename_attr(attrs: &mut Vec<Attribute>, errors: &mut Errors) -> Option<String> {
    let attr = parser_utils::remove_attr(attrs, "vcl_rename")?;
    match attr.parse_args_with(Ident::parse_any) {
        // `parse_any` because a Rust keyword can be a fine name in VCL, but it takes `_` too
        Ok(ident) if ident != "_" => Some(ident.unraw().to_string()),
        _ => {
            errors.add(
                &attr,
                "#[vcl_rename] expects a single identifier argument, e.g. #[vcl_rename(my_name)]",
            );
            None
        }
    }
}
