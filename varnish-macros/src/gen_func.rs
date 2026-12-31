//! Generates functions, methods, and events code for the Varnish VMOD.

use std::fmt::Write as _;

use proc_macro2::{Ident, TokenStream};
use quote::{format_ident, quote};
use serde_json::{json, Value};

use crate::model::FuncType::{Constructor, Destructor, Event, Function, Method};
use crate::model::{FuncInfo, OutputTy, ParamKind, ParamTy, ParamType, ParamTypeInfo, SharedTypes};
use crate::names::{parse_user_type, with_user_names, Names, ToIdent};

#[derive(Debug, Default)]
pub struct FuncProcessor {
    names: Names,

    /// For fn with optional args, the name of the struct that holds all arguments, i.e. `arg_vmod_simple_void_to_void`
    opt_args_ty_name: String,

    /// Rust wrapper steps before calling user fn, e.g. create temp vars from C values. `[ {let ctx = &mut ctx; }, {let __var1 = args.foo;} ]`
    func_pre_call: Vec<TokenStream>,
    /// Arguments as passed to the user function from the Rust wrapper: `[ {&ctx}, {__var1;} ]`
    func_call_vars: Vec<TokenStream>,
    /// Rust wrapper steps to be executed after the user function call even if it fails, e.g. releasing ownership of shared objects.
    func_always_after_call: Vec<TokenStream>,
    /// Rust wrapper requires `__ctx`
    func_needs_ctx: bool,

    /// C function list of arguments for funcs with no optional args, e.g. `["VCL_INT", "VCL_STRING"]`
    cproto_wrapper_args: Vec<&'static str>,
    /// For optional arguments, params to go into the C header, i.e. `[ {c_char valid_arg0}, {VCL_INT arg1} ]`
    cproto_opt_arg_decl: Vec<String>,
    /// For optional arguments, params to go into `args` struct, i.e. `[ {valid_arg0: c_char}, {arg1: VCL_INT} ]`
    opt_args_arg_decl: Vec<TokenStream>,
    /// Args to the export "C" function. Similar to `opt_args_arg_decl`, i.e. `[ {ctx: *mut vrt_ctx}, {arg0: VCL_INT} ]`
    wrap_fn_arg_decl: Vec<TokenStream>,
    /// Corresponding strings to be added to C declaration, matching `wrap_fn_arg_decl`
    cproto_fn_arg_decl: Vec<String>,

    /// List of arguments as published in the JSON, with up to six values each e.g. `[[INT, ...], [STRING]]`
    /// Order:  `[VCC_type, vcl_name, c_name, default_value, spec, is_optional]`
    /// Any arg after the first one is optional - `NULL`, and all trailing `NULLs` should be removed.
    args_json: Vec<Value>,

    /// `-> c_output_type` or empty if the export "C" function returns nothing
    wrap_fn_output: TokenStream,
    /// VCL types as used in the .c and .h files, e.g. `VCL_INT`, `VCL_STRING`, `VCL_VOID`, ...
    output_hdr: String,
    /// VCC types as used in the .vcc file, e.g. `INT`, `STRING`, `VOID`, ...
    output_vcc: String,

    /// `typedef VCL_VOID td_vmod_simple_void_to_void(VRT_CTX, VCL_STRING, ...);` C code
    pub cproto_typedef_decl: String,
    /// `td_vmod_simple_void_to_void *f_void_to_void;` - part of the `struct Vmod_something { ... }` C code
    pub cproto_typedef_init: String,

    /// `vmod_c_void_to_void: Option<unsafe extern "C" fn(c_args) -> c_output_type>`
    pub export_decl: TokenStream,
    /// `vmod_c_void_to_void: Some(vmod_c_void_to_void)`
    pub export_init: TokenStream,
    /// Full body of the export "C" function
    pub wrapper_function_body: TokenStream,
    /// JSON blob for the function
    pub json: Value,
    /// `["$RESTRICT", [...]]` element placed after `json` in the parent array; `None` if unrestricted
    pub restrict_json: Option<Value>,
}

impl FuncProcessor {
    pub fn from_info(names: Names, info: &FuncInfo, shared_types: &SharedTypes) -> Self {
        let mut obj = Self {
            opt_args_ty_name: if info.has_optional_args {
                names.arg_struct_name()
            } else {
                String::new()
            },
            names,
            ..Default::default()
        };
        obj.init(info, shared_types);
        obj
    }

    fn init(&mut self, info: &FuncInfo, shared_types: &SharedTypes) {
        if matches!(info.func_type, Destructor) {
            // VCC only calls `$FINI` for an object that was created, `NULL_OK` or not
            self.func_pre_call
                .push(quote! { drop(Box::from_raw(*__objp)); *__objp = ::std::ptr::null_mut(); });
        } else {
            self.wrap_fn_arg_decl.push(quote! { __ctx: *mut vrt_ctx });
            self.cproto_fn_arg_decl.push("VRT_CTX".to_string());
        }
        if matches!(info.func_type, Constructor | Destructor) {
            let obj_name = self.names.obj_access();
            self.wrap_fn_arg_decl
                .push(quote! { __objp: *mut *mut #obj_name });
            self.cproto_fn_arg_decl
                .push(format!("{} **", self.names.struct_obj_name()));
        }
        if matches!(info.func_type, Constructor) {
            self.wrap_fn_arg_decl
                .push(quote! { __vcl_name: *const c_char });
            self.cproto_fn_arg_decl.push("const char *".to_string());
        }
        if matches!(info.func_type, Method) {
            let obj_name = self.names.obj_access();
            self.wrap_fn_arg_decl
                .push(quote! { __obj: *const #obj_name });
            self.cproto_fn_arg_decl
                .push(format!("{} *", self.names.struct_obj_name()));
        }
        if matches!(info.func_type, Event) {
            self.wrap_fn_arg_decl.push(quote! { __vp: *mut vmod_priv });
            self.wrap_fn_arg_decl.push(quote! { __ev: VclEvent });
        }
        if info.has_optional_args {
            self.func_pre_call
                .push(quote! { let __args = __args.as_ref().expect("optional args pointer must not be null"); });
            let ty = self.opt_args_ty_name.to_ident();
            self.wrap_fn_arg_decl.push(quote! { __args: *const #ty });
        }
        if info.use_shared_per_vcl() {
            let arg_name = "__vp".to_ident();
            let arg_value = Self::get_arg_value(info, &arg_name);
            let shared_ty = parse_user_type(shared_types.get_per_vcl_ty());
            self.add_wrapper_arg(info, quote! { #arg_name: *mut vmod_priv });
            let take = with_user_names(&quote! { (* #arg_value).take_per_vcl::<#shared_ty>() });
            self.func_pre_call
                .push(quote! { let mut __obj_per_vcl = #take; });
            self.func_always_after_call.push(quote! {
                // Release ownership back to Varnish
                (* #arg_value).put(__obj_per_vcl, &PRIV_VCL_METHODS);
            });
            let json = Self::arg_to_json("__vp", "__vp", false, "PRIV_VCL", None, Value::Null);
            self.args_json.push(json);
            self.add_cproto_arg(info, "struct vmod_priv *", "__vp");
        }

        for arg in &info.args {
            self.do_fn_param(info, arg, shared_types);
        }
        self.do_fn_return(info);

        let wrapper_fn_name = self.names.wrapper_fn_name().to_ident();
        let signature = self.get_wrapper_fn_sig(false);

        self.export_decl = quote! { #wrapper_fn_name: Option< #signature > };
        self.export_init = quote! { #wrapper_fn_name: Some(#wrapper_fn_name) };
        self.wrapper_function_body = self.gen_callback_fn(info);
        (self.cproto_typedef_init, self.cproto_typedef_decl) = self.gen_cproto(info);
        self.json = self.json_func(info);
        self.restrict_json = if info.restrict.is_empty() {
            None
        } else {
            Some(json! { ["$RESTRICT", info.restrict] })
        };
    }

    /// per-function part of $CPROTO - returns typedef init (part of common struct) and declaration code
    fn gen_cproto(&self, info: &FuncInfo) -> (String, String) {
        let (td_name, decl) = match &info.func_type {
            Function | Constructor | Destructor | Method => {
                let mut decl = "\n".to_string();
                if info.has_optional_args {
                    // This corresponds to the Rust declaration created in `gen_callback_fn`
                    // struct arg_vmod_example_captain_obvious {
                    //    char    valid_arg_n;
                    //    VCL_INT arg_n;
                    // };
                    // typedef VCL_STRING td_vmod_example_captain_obvious(VRT_CTX, struct arg_vmod_example_captain_obvious*);
                    let _ = writeln!(decl, "struct {} {{", self.opt_args_ty_name);
                    for arg in &self.cproto_opt_arg_decl {
                        let _ = writeln!(decl, "  {arg};");
                    }
                    let _ = writeln!(decl, "}};\n");
                }

                let _ = write!(
                    decl,
                    "typedef {} {}(",
                    self.output_hdr,
                    self.names.typedef_name()
                );

                for (idx, arg) in self.cproto_fn_arg_decl.iter().enumerate() {
                    if idx != 0 {
                        decl.push(',');
                    }
                    decl.push_str("\n    ");
                    decl.push_str(arg);
                }

                if info.has_optional_args {
                    let _ = write!(decl, ",\n    struct {} *", self.opt_args_ty_name);
                } else {
                    for arg in &self.cproto_wrapper_args {
                        let _ = write!(decl, ",\n    {arg}");
                    }
                }
                let _ = writeln!(decl, "\n);");

                (self.names.typedef_name(), decl)
            }
            Event => ("vmod_event_f".to_string(), String::new()),
        };

        (format!("  {td_name} *{};\n", self.names.f_fn_name()), decl)
    }

    #[expect(clippy::too_many_lines)]
    fn do_fn_param(
        &mut self,
        func_info: &FuncInfo,
        arg_info: &ParamTypeInfo,
        shared_types: &SharedTypes,
    ) {
        let c_name = Names::arg_name(&arg_info.ident);
        let arg_name_ident = c_name.to_ident();
        let arg_value = Self::get_arg_value(func_info, &arg_name_ident);

        match &arg_info.ty {
            ParamType::Context { is_mut } => {
                self.func_needs_ctx = true;
                self.func_call_vars.push(if *is_mut {
                    quote! { &mut __ctx }
                } else {
                    quote! { &__ctx }
                });
            }
            ParamType::Workspace { is_mut } => {
                self.func_needs_ctx = true;
                self.func_call_vars.push(if *is_mut {
                    quote! { &mut __ctx.ws }
                } else {
                    quote! { &__ctx.ws }
                });
            }
            ParamType::SelfType => {
                self.func_pre_call
                    .push(quote! { let __obj = __obj.as_ref().expect("object pointer must not be null"); });
            }
            ParamType::OptionalSelfType => {
                self.func_call_vars.push(quote! { __obj.as_ref() });
            }
            ParamType::Event => {
                self.func_call_vars.push(quote! { __ev });
                let json = Self::arg_to_json(&c_name, &c_name, false, "EVENT", None, Value::Null);
                self.args_json.push(json);
            }
            ParamType::VclName(pi) => {
                let arg_value = quote! { VCL_STRING(__vcl_name) };
                let input_expr = if pi.ty_info.use_try_from() {
                    quote! { #arg_value.try_into()? }
                } else {
                    quote! { #arg_value.into() }
                };
                self.func_call_vars.push(quote! { #input_expr });
            }
            ParamType::SharedPerTaskRef => {
                self.add_wrapper_arg(func_info, quote! { #arg_name_ident: *const vmod_priv });
                self.func_call_vars.push(quote! {
                    #arg_value
                        .as_ref()
                        .and_then(|v| v.get_ref())
                });
                let json =
                    Self::arg_to_json(&c_name, &c_name, false, "PRIV_TASK", None, Value::Null);
                self.args_json.push(json);
                self.add_cproto_arg(func_info, "struct vmod_priv *", &c_name);
            }
            ParamType::SharedPerTaskMut => {
                self.add_wrapper_arg(func_info, quote! { #arg_name_ident: *mut vmod_priv });
                let temp_var = format_ident!("__obj_per_task");
                // Without this type, the compiler would accept an object that isn't the one that
                // `PRIV_TASK_METHODS` frees
                let shared_ty = parse_user_type(shared_types.get_per_task_ty());
                let take = with_user_names(&quote! { (* #arg_value).take::<#shared_ty>() });
                self.func_pre_call
                    .push(quote! { let mut #temp_var = #take; });
                self.func_call_vars.push(quote! { &mut #temp_var });
                self.func_always_after_call.push(quote! {
                    // Release ownership back to Varnish
                    if let Some(obj) = #temp_var {
                        (* #arg_value).put(obj, &PRIV_TASK_METHODS);
                    }
                });

                let json =
                    Self::arg_to_json(&c_name, &c_name, false, "PRIV_TASK", None, Value::Null);
                self.args_json.push(json);
                self.add_cproto_arg(func_info, "struct vmod_priv *", &c_name);
            }
            ParamType::SharedPerTaskRefCell => {
                self.add_wrapper_arg(func_info, quote! { #arg_name_ident: *mut vmod_priv });
                let temp_var = format_ident!("__refcell_per_task");
                // shared_per_task_ty stores "RefCell<Option<T>>" for this variant
                let refcell_ty = parse_user_type(shared_types.get_per_task_ty());
                let get_or_init = with_user_names(&quote! {
                    // Auto-initialize on first call; stays in storage for reentrant sub calls
                    if (* #arg_value).get_ref::<#refcell_ty>().is_none() {
                        (* #arg_value).put(
                            ::std::boxed::Box::new(<#refcell_ty as ::std::default::Default>::default()),
                            &self::PRIV_TASK_METHODS,
                        );
                    }
                    (* #arg_value)
                        .get_ref::<#refcell_ty>()
                        .expect("vmod_priv RefCell was just initialized")
                });
                self.func_pre_call
                    .push(quote! { let #temp_var = #get_or_init; });
                self.func_call_vars.push(quote! { #temp_var });

                let json =
                    Self::arg_to_json(&c_name, &c_name, false, "PRIV_TASK", None, Value::Null);
                self.args_json.push(json);
                self.add_cproto_arg(func_info, "struct vmod_priv *", &c_name);
            }
            ParamType::SharedPerVclRef => {
                self.add_wrapper_arg(func_info, quote! { #arg_name_ident: *const vmod_priv });
                // defensive programming: *vmod_priv should never be NULL,
                // but might as well just treat it as None rather than crashing - its readonly anyway
                self.func_call_vars.push(quote! {
                    #arg_value
                        .as_ref()
                        .and_then::<&PerVclState<_>, _>(|v| v.get_ref())
                        .and_then(|v| v.get_user_data())
                });
                let json =
                    Self::arg_to_json(&c_name, &c_name, false, "PRIV_VCL", None, Value::Null);
                self.args_json.push(json);
                self.add_cproto_arg(func_info, "struct vmod_priv *", &c_name);
            }
            ParamType::SharedPerVclMut => {
                self.func_call_vars
                    .push(quote! { &mut __obj_per_vcl.user_data });
            }
            ParamType::DeliveryFilters => {
                self.func_needs_ctx = true;
                self.func_call_vars.push(
                    quote! { &mut __ctx.raw.delivery_filters(&mut __obj_per_vcl.delivery_filters) },
                );
            }
            ParamType::FetchFilters => {
                self.func_needs_ctx = true;
                self.func_call_vars.push(
                    quote! { &mut __ctx.raw.fetch_filters(&mut __obj_per_vcl.fetch_filters) },
                );
            }
            ParamType::Value(pi) => {
                // Convert all other C arg types into a Rust arg, and pass it to the user's function
                let mut input_expr = if pi.ty_info.use_try_from() {
                    quote! { #arg_value.try_into()? }
                } else {
                    quote! { #arg_value.into() }
                };
                if matches!(pi.kind, ParamKind::Optional) {
                    if matches!(pi.ty_info, ParamTy::Enum(_)) {
                        // The conversion to `Option<T>` can't be implemented in the user's crate
                        // because of the orphan rule
                        input_expr = quote! { Some(#input_expr) };
                    }
                    let arg_valid = format_ident!("valid_{c_name}");
                    // If VCL omits an argument that has a default, VCC passes the default, but
                    // still leaves the `valid_` flag at 0
                    if pi.default.is_null() {
                        let is_arg_valid = quote! { __args.#arg_valid != 0 };
                        input_expr = quote! { if #is_arg_valid { #input_expr } else { None } };
                    }
                    self.add_wrapper_arg(func_info, quote! { #arg_valid: c_char });
                    self.cproto_opt_arg_decl.push(format!("char {arg_valid}"));
                }

                let c_type = pi.ty_info.to_c_type().to_ident();
                self.add_wrapper_arg(func_info, quote! { #arg_name_ident: #c_type });
                self.func_call_vars.push(quote! { #input_expr });

                let json = Self::arg_to_json(
                    &arg_info.ident,
                    &c_name,
                    matches!(pi.kind, ParamKind::Optional),
                    pi.ty_info.to_vcc_type(),
                    pi.default_vcl(),
                    match &pi.ty_info {
                        ParamTy::Enum(info) => info.vcl_names().into(),
                        _ => Value::Null,
                    },
                );
                self.args_json.push(json);
                self.add_cproto_arg(func_info, pi.ty_info.to_c_type(), &c_name);
            }
        }
    }

    /// Access to the input value, either from the args struct or directly
    fn get_arg_value(func_info: &FuncInfo, arg_name_ident: &Ident) -> TokenStream {
        if func_info.has_optional_args {
            quote! { __args.#arg_name_ident }
        } else {
            quote! { #arg_name_ident }
        }
    }

    fn add_wrapper_arg(&mut self, func_info: &FuncInfo, code: TokenStream) {
        // Events do not modify their signature
        if matches!(func_info.func_type, Function | Constructor | Method) {
            if func_info.has_optional_args {
                self.opt_args_arg_decl.push(code);
            } else {
                self.wrap_fn_arg_decl.push(code);
            }
        }
    }

    fn add_cproto_arg(&mut self, func_info: &FuncInfo, ctype: &'static str, arg_name: &str) {
        if func_info.has_optional_args {
            self.cproto_opt_arg_decl.push(format!("{ctype} {arg_name}"));
        } else {
            self.cproto_wrapper_args.push(ctype);
        }
    }

    /// `vcl_name` is for calls like `vmod.func(vcl_name=1)`, `c_name` is the name of the member in
    /// the C struct of optional arguments. VCC expects the C name in both for `PRIV_*` arguments,
    /// which VCL can't set.
    fn arg_to_json(
        vcl_name: &str,
        c_name: &str,
        is_optional_arg: bool,
        vcc_type: &str,
        default: Option<String>,
        spec: Value,
    ) -> Value {
        // JSON data for each argument:
        //   [VCC_type, vcl_name, c_name, default_value, spec, is_optional]
        // The default value is C code, except for an `ENUM` where it is one of the values.
        // The spec is the list of the values of an `ENUM`.
        let mut json_arg: Vec<Value> = vec![
            vcc_type.into(),
            vcl_name.into(),
            c_name.into(),
            default.into(),
            spec,
        ];

        if is_optional_arg {
            json_arg.push(true.into());
        } else {
            // trim all NULLs from the end of json_arg list
            while let Some(Value::Null) = json_arg.last() {
                json_arg.pop();
            }
        }

        json_arg.into()
    }

    fn do_fn_return(&mut self, info: &FuncInfo) {
        if matches!(info.func_type, Event) {
            // Rust event functions do not return value, but their C wrappers must return an int,
            // which is what `vmod_event_f` says, not a `VCL_INT`
            self.output_hdr = "int".to_string();
            self.wrap_fn_output = quote! { -> c_int };
            return;
        }
        let ty = &info.output_ty;
        self.output_hdr = ty.to_c_type();
        self.wrap_fn_output = if self.output_hdr == "VCL_VOID" {
            quote! {}
        } else {
            let ident = self.output_hdr.to_ident();
            if matches!(ty, OutputTy::VclType(_)) {
                // The user can return types that the generated code doesn't import
                quote! { -> super::#ident }
            } else {
                quote! { -> #ident }
            }
        };
        self.output_vcc = ty.to_vcc_type();
    }

    fn json_func(&self, info: &FuncInfo) -> Value {
        let callback_fn = format!(
            "{}.{}",
            self.names.func_struct_name(),
            self.names.f_fn_name()
        );
        let args_struct_cproto = if info.has_optional_args {
            format!("struct {}", self.opt_args_ty_name)
        } else {
            String::new()
        };
        let mut decl: Vec<Value> = vec![
            vec![self.output_vcc.clone()].into(),
            callback_fn.clone().into(),
            args_struct_cproto.into(),
        ];
        decl.extend(self.args_json.iter().cloned());

        match info.func_type {
            Function | Method => {
                let vcl_name = info
                    .vcl_name
                    .as_deref()
                    .unwrap_or_else(|| self.names.fn_name());
                json! { [ info.func_type.to_vcc_type(), vcl_name, decl ] }
            }
            Constructor | Destructor => {
                json! { [ info.func_type.to_vcc_type(), decl ] }
            }
            Event => {
                json! { [ info.func_type.to_vcc_type(), callback_fn ] }
            }
        }
    }

    /// Generate the closure that handles the error of a wrapper function
    fn gen_error_handler(&self, info: &FuncInfo) -> TokenStream {
        if matches!(info.func_type, Event) {
            // Only `Load` may call `VRT_fail()`, and only `Load` and `Warm` may fail
            return quote! { |err| __ctx.event_error(__ev, err) };
        }
        let error_value = if self.output_hdr == "VCL_VOID" {
            quote! {}
        } else {
            quote! { Default::default() }
        };
        quote! {
            |err| {
                __ctx.fail(err);
                #error_value
            }
        }
    }

    /// Generate an extern "C" wrapper function that calls user's Rust function
    fn gen_callback_fn(&self, info: &FuncInfo) -> TokenStream {
        let opt_param_struct = self.gen_opt_param_struct(info);
        let signature = self.get_wrapper_fn_sig(true);
        let restrict_check = self.gen_restrict_check(info);
        let func_pre_call = &self.func_pre_call;
        let func_always_after_call = &self.func_always_after_call;
        let mut needs_ctx = self.func_needs_ctx;

        let is_void = self.output_hdr == "VCL_VOID";
        let mut func_steps = Vec::new();

        let mut result_stmt = if matches!(info.func_type, Destructor) {
            quote! {}
        } else {
            let user_fn_name = self.names.fn_callable_name(info);
            let var_args = &self.func_call_vars;

            let mut func_call = quote! { #user_fn_name(#(#var_args),*) };
            if info.out_result {
                func_call.extend(quote! { ? });
            }

            if matches!(info.func_type, Event) {
                // Ignore the result of the event function, override it with 0
                func_steps.push(quote! { #func_call; });
                func_call = quote! { 0 }
            } else if !is_void && !matches!(info.output_ty, OutputTy::VclType(_)) {
                needs_ctx = true;
                func_call = quote! { #func_call.into_vcl(&mut __ctx.ws)? };
            }

            if matches!(info.func_type, Constructor) {
                func_steps.push(quote! {
                    let __result = Box::new( #func_call );
                    *__objp = Box::into_raw(__result);
                });
                func_call = quote! {};
            }

            func_call
        };

        let result = if self.func_may_fail(info) {
            if result_stmt.is_empty() {
                result_stmt = quote! { () };
            }
            let lambda = quote! {
                let mut __call_user_func = || -> Result<_, ::varnish::vcl::VclError> {
                    #(#func_steps)*
                    Ok( #result_stmt )
                }
            };
            let res = if func_always_after_call.is_empty() {
                quote! { #lambda; __call_user_func() }
            } else {
                quote! {
                    #lambda;
                    let __result = __call_user_func();
                    #(#func_always_after_call)*
                    __result
                }
            };
            needs_ctx = true;
            let on_error = self.gen_error_handler(info);
            quote! {
                #res.unwrap_or_else(#on_error)
            }
        } else if func_always_after_call.is_empty() {
            quote! {
                #(#func_steps)*
                #result_stmt
            }
        } else if result_stmt.is_empty() {
            quote! {
                #(#func_steps)*
                #(#func_always_after_call)*
            }
        } else {
            quote! {
                #(#func_steps)*
                let __result = #result_stmt;
                #(#func_always_after_call)*
                __result
            }
        };
        let create_ctx = if needs_ctx {
            quote! { let mut __ctx = Ctx::from_ptr(__ctx); }
        } else {
            quote! {}
        };

        quote! {
            #opt_param_struct
            #signature {
                #restrict_check
                #create_ctx
                #(#func_pre_call)*
                #result
            }
        }
    }

    fn gen_restrict_check(&self, info: &FuncInfo) -> TokenStream {
        if info.restrict.is_empty() || matches!(info.func_type, Destructor | Event) {
            return quote! {};
        }
        let mask_terms: Vec<TokenStream> = info
            .restrict
            .iter()
            .map(|s| {
                let const_name = format_ident!(
                    "{}",
                    varnish_sys::vcl::subroutine::bitmask_const_name(s)
                        .expect("invalid scope — should have been caught by parse_restrict_attr")
                );
                quote! { ::varnish::vcl::subroutine::bitmask::#const_name }
            })
            .collect();
        let mask_expr = mask_terms
            .into_iter()
            .reduce(|a, b| quote! { #a | #b })
            .unwrap();
        let fn_name = info.vcl_ident();
        let scope_list = info.restrict.join(", ");
        let err_msg = format!("'{fn_name}' is only allowed in: {scope_list}");
        let return_stmt = if self.output_hdr == "VCL_VOID" {
            quote! { return; }
        } else {
            quote! { return Default::default(); }
        };
        quote! {
            if !__ctx.is_null() && (*__ctx).method & (#mask_expr) as c_uint == 0 {
                Ctx::from_ptr(__ctx).fail(#err_msg);
                #return_stmt
            }
        }
    }

    /// Will be true if the wrapper uses `try_from`, or the user function returns a `Result<T, E>`, or the output may fail conversion to a VCL type
    fn func_may_fail(&self, info: &FuncInfo) -> bool {
        info.args.iter().any(|arg| matches!(&arg.ty, ParamType::VclName(p) | ParamType::Value(p) if p.ty_info.use_try_from()))
            || info.out_result
            || (self.output_hdr != "VCL_VOID"
                && !matches!(info.output_ty, OutputTy::Default | OutputTy::VclType(_)))
    }

    /// Get the signature of the wrapper function:  `unsafe extern "C" fn name(ctx: *mut vrt_ctx, ...) -> VCL_STRING`
    /// If `with_fn_name` is true, the function name is included in the signature
    fn get_wrapper_fn_sig(&self, with_fn_name: bool) -> TokenStream {
        let fn_name = with_fn_name.then(|| self.names.wrapper_fn_name().to_ident());
        let fn_args = &self.wrap_fn_arg_decl;
        let fn_output = &self.wrap_fn_output;
        quote! { unsafe extern "C" fn #fn_name(#(#fn_args),*) #fn_output }
    }

    /// Get the Rust args struct in case optional arguments are being used
    fn gen_opt_param_struct(&self, info: &FuncInfo) -> TokenStream {
        if info.has_optional_args {
            let opt_args_ty_name = self.opt_args_ty_name.to_ident();
            let opt_args_arg_decl = &self.opt_args_arg_decl;
            quote! {
                #[repr(C)]
                struct #opt_args_ty_name {
                    #(#opt_args_arg_decl,)*
                }
            }
        } else {
            quote! {}
        }
    }
}
