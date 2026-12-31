//! The data model is the validated result of parsing user code.
//! Once fully parsed and vetted, the data model is used to generate the Varnish VMOD code.

// darling 0.24's `FromMeta` codegen for an `Option<T>` field emits a
// `_darling::export::Option<T>` declaration in a module-level anonymous const,
// which trips `unused_qualifications`; item-level `#[allow]` can't reach it.
#![allow(unused_qualifications)]

use std::iter::once;

use darling::FromMeta;

/// Represents the entire VMOD. A single instance of this struct is parsed for each VMOD.
#[derive(Debug, Default)]
pub struct VmodInfo {
    pub params: VmodParams,
    pub ident: String,
    pub docs: String,
    pub funcs: Vec<FuncInfo>,
    pub objects: Vec<ObjInfo>,
    pub shared_types: SharedTypes,
}

impl VmodInfo {
    fn iter_all_funcs(&self) -> impl Iterator<Item = &FuncInfo> {
        self.funcs.iter().chain(self.objects.iter().flat_map(|o| {
            o.constructors
                .iter()
                .chain(o.funcs.iter())
                .chain(once(&o.destructor))
        }))
    }

    pub fn count_funcs<F: FnMut(&&FuncInfo) -> bool>(&self, filter: F) -> usize {
        self.iter_all_funcs().filter(filter).count()
    }

    pub fn count_args<F: Copy + Fn(&&ParamTypeInfo) -> bool>(&self, filter: F) -> usize {
        self.iter_all_funcs().map(|f| f.count_args(filter)).sum()
    }

    /// The enums used as argument types, without duplicates, in order of first use
    pub fn enums(&self) -> Vec<&EnumInfo> {
        let mut enums = Vec::<&EnumInfo>::new();
        for arg in self.iter_all_funcs().flat_map(|f| &f.args) {
            if let ParamType::Value(ParamInfo {
                ty_info: ParamTy::Enum(info),
                ..
            }) = &arg.ty
            {
                if !enums.iter().any(|e| e.ident == info.ident) {
                    enums.push(info);
                }
            }
        }
        enums
    }
}

/// Represents the shared types used by multiple functions. Each of these types is unique per VMOD.
#[derive(Debug, Default)]
pub struct SharedTypes {
    pub shared_per_task_ty: Option<String>,
    pub shared_per_vcl_ty: Option<String>,
}

impl SharedTypes {
    pub fn get_per_task_ty(&self) -> &str {
        self.shared_per_task_ty.as_deref().unwrap_or("()")
    }

    pub fn get_per_vcl_ty(&self) -> &str {
        self.shared_per_vcl_ty.as_deref().unwrap_or("()")
    }
}

/// Represents the parameters inside the `#[vmod(....)]` attribute itself.
#[derive(Default, Debug, FromMeta)]
#[darling(default)]
pub struct VmodParams {
    pub docs: Option<String>,
}

/// Represents the object information parsed from an `impl` block.
#[derive(Debug)]
pub struct ObjInfo {
    pub ident: String,
    pub docs: String,
    pub constructors: Vec<FuncInfo>,
    pub destructor: FuncInfo,
    pub funcs: Vec<FuncInfo>,
}

/// Represents an enum declared in the `mod`. VCL sees it as an `ENUM` argument.
#[derive(Debug, Clone)]
pub struct EnumInfo {
    pub ident: String,
    pub docs: String,
    pub variants: Vec<EnumVariantInfo>,
}

/// Represents one of the values of an [`EnumInfo`].
#[derive(Debug, Clone)]
pub struct EnumVariantInfo {
    pub ident: String,
    /// The VCL-visible name: `ident`, unless overridden with `#[vcl_rename]`
    pub vcl_name: String,
    pub docs: String,
}

/// Represents the function information parsed from a function or method.
#[derive(Debug)]
pub struct FuncInfo {
    pub func_type: FuncType,
    pub ident: String,
    /// Overrides the VCL-visible name; `None` means use `ident`
    pub vcl_name: Option<String>,
    pub docs: String,
    pub has_optional_args: bool,
    pub args: Vec<ParamTypeInfo>,
    pub output_ty: OutputTy,
    pub out_result: bool,
    pub restrict: Vec<String>,
}

impl FuncInfo {
    pub fn count_args<F: Fn(&&ParamTypeInfo) -> bool>(&self, filter: F) -> usize {
        self.args.iter().filter(filter).count()
    }

    pub fn vcl_ident(&self) -> &str {
        self.vcl_name.as_deref().unwrap_or(&self.ident)
    }

    /// Is this a method taking `this: Option<&Self>`?
    pub fn takes_optional_self(&self) -> bool {
        matches!(
            self.args.first(),
            Some(ParamTypeInfo {
                ty: ParamType::OptionalSelfType,
                ..
            })
        )
    }
}

impl ObjInfo {
    /// Can VCL skip the constructor of this object? All its methods must expect it, and an object
    /// without methods keeps the default.
    pub fn null_ok(&self) -> bool {
        !self.funcs.is_empty() && self.funcs.iter().all(FuncInfo::takes_optional_self)
    }
}

/// What kind of function is this?
#[derive(Debug, Clone, Copy, Default)]
pub enum FuncType {
    #[default]
    Function,
    Constructor,
    Destructor,
    Method,
    Event,
}

impl FuncType {
    pub fn to_vcc_type(self) -> &'static str {
        match self {
            Self::Function => "$FUNC",
            Self::Constructor => "$INIT",
            Self::Destructor => "$FINI",
            Self::Method => "$METHOD",
            Self::Event => "$EVENT",
        }
    }
}

/// Represents the information about a single function argument.
#[derive(Debug)]
pub struct ParamTypeInfo {
    /// Name of the argument in VCL and in the docs: `type` for `r#type`.
    /// The generated code uses [`Names::arg_name`](crate::names::Names::arg_name) instead.
    pub ident: String,
    pub docs: String,
    pub ty: ParamType,
}

/// Represents the type of the function argument.
#[derive(Debug, Clone)]
pub enum ParamType {
    /// An argument representing Varnish context (`VRT_CTX`) wrapper
    Context { is_mut: bool },
    /// An argument representing Varnish Workspace wrapper
    Workspace { is_mut: bool },
    /// For object methods, the first argument is always a reference to the object
    SelfType,
    /// Same, as `this: Option<&Self>`: `None` if VCL skipped the constructor
    OptionalSelfType,
    /// An argument is an event type
    Event,
    /// A `&str` or `&CStr` argument automatically passed for object creation representing a VCL name.
    VclName(ParamInfo),
    /// An argument `&mut Option<Box<T>>` representing any Rust name and type shared across tasks (i.e. `PRIV_TASK`)
    SharedPerTaskMut,
    /// A readonly argument `Option<&T>` representing any Rust name and type shared across tasks (i.e. `PRIV_TASK`)
    SharedPerTaskRef,
    /// A reentrant argument `&RefCell<Option<T>>` for shared per-task state.
    /// Unlike `SharedPerTaskMut`, the value stays in per-task storage during sub calls,
    /// so nested VCL subroutine calls can also access it. Auto-initialized on first use.
    SharedPerTaskRefCell,
    /// A readonly argument `Option<&T>` representing any Rust name and type shared across VCL load (i.e. `PRIV_VCL`)
    SharedPerVclRef,
    /// A mutable argument `&mut Option<Box<T>>` representing any Rust name and type shared across VCL load (i.e. `PRIV_VCL`)
    SharedPerVclMut,
    /// An argument is a fetch filter registry
    FetchFilters,
    /// An argument is a delivery filter registry
    DeliveryFilters,
    /// An argument representing a basic VCL type
    Value(ParamInfo),
}

#[derive(Debug, Clone)]
pub enum ParamKind {
    /// Type is declared without the `Option<...>`
    Regular,
    /// Type is declared with the `Option<...>`
    Optional,
    /// Type is declared with the `Option<...>`, but has a `#[required]` attribute.
    /// This means it must be present when calling the function, but it could be `NULL`.
    Required,
}

/// Represents the information about the common function argument types
#[derive(Debug, Clone)]
pub struct ParamInfo {
    pub kind: ParamKind,
    pub default: serde_json::Value,
    pub ty_info: ParamTy,
}

impl ParamInfo {
    /// The default value for the VCL compiler: C code like `10` or `"foo"`, except for an `ENUM`
    /// where it is the bare name of a value
    pub fn default_vcl(&self) -> Option<String> {
        match (&self.ty_info, &self.default) {
            (_, serde_json::Value::Null) => None,
            (ParamTy::Enum(_), serde_json::Value::String(name)) => Some(name.clone()),
            (_, value) => Some(value.to_string()),
        }
    }
}

/// Represents the common function argument types. These could also be returned, except for `Enum`.
#[derive(Debug, Clone)]
pub enum ParamTy {
    Acl,
    Bool,
    BackendRef,
    Blob,
    Duration,
    F64,
    I64,
    SystemTime,
    Probe, // FIXME: can probes be returned?
    ProbeCow,
    SocketAddr,
    Str,
    CStr,
    Sub,
    Enum(EnumInfo),
    VclType(&'static str),
}

impl ParamTy {
    pub fn to_vcc_type(&self) -> &'static str {
        match self {
            Self::Acl => "ACL",
            Self::Bool => "BOOL",
            Self::BackendRef => "BACKEND",
            Self::Blob => "BLOB",
            Self::Duration => "DURATION",
            Self::F64 => "REAL",
            Self::I64 => "INT",
            Self::SystemTime => "TIME",
            Self::Probe | Self::ProbeCow => "PROBE",
            Self::SocketAddr => "IP",
            Self::Str | Self::CStr => "STRING",
            Self::Sub => "SUB",
            Self::Enum(_) => "ENUM",
            Self::VclType(ty) => &ty[4..],
        }
    }

    /// Same as [`to_vcc_type`](Self::to_vcc_type), with the values of an `ENUM`: `ENUM {foo, bar}`
    pub fn to_vcc_doc(&self) -> String {
        match self {
            Self::Enum(info) => format!("ENUM {{{}}}", info.vcl_names().join(", ")),
            _ => self.to_vcc_type().into(),
        }
    }

    pub fn to_c_type(&self) -> &'static str {
        // ATTENTION: Each VCL_* type here must also be listed in the `use varnish::...`
        //            statement in the `varnish-macros/src/generator.rs` file.
        match self {
            Self::Acl => "VCL_ACL",
            Self::Bool => "VCL_BOOL",
            Self::BackendRef => "VCL_BACKEND",
            Self::Blob => "VCL_BLOB",
            Self::Duration => "VCL_DURATION",
            Self::F64 => "VCL_REAL",
            Self::I64 => "VCL_INT",
            Self::SystemTime => "VCL_TIME",
            Self::Probe | Self::ProbeCow => "VCL_PROBE",
            Self::SocketAddr => "VCL_IP",
            Self::Str | Self::CStr => "VCL_STRING",
            Self::Sub => "VCL_SUB",
            Self::Enum(_) => "VCL_ENUM",
            Self::VclType(ty) => ty,
        }
    }

    /// User MUST use some types with `Option`
    pub fn must_be_optional(&self) -> bool {
        match self {
            Self::Acl
            | Self::Bool
            | Self::Blob
            | Self::CStr
            | Self::Duration
            | Self::F64
            | Self::I64
            | Self::SystemTime
            | Self::Str
            | Self::Sub
            | Self::Enum(_)
            | Self::VclType(_) => false,
            Self::BackendRef | Self::Probe | Self::ProbeCow | Self::SocketAddr => true,
        }
    }

    /// Rust name of the types whose conversions only exist with the `full` feature of `varnish`,
    /// `None` for the types available in every build.
    pub fn full_only_rust_name(&self) -> Option<&'static str> {
        match self {
            Self::BackendRef => Some("BackendRef"),
            Self::Probe => Some("Probe"),
            Self::ProbeCow => Some("CowProbe"),
            Self::SocketAddr => Some("SocketAddr"),
            // No wildcard: a new type must be classified here.
            Self::Acl
            | Self::Bool
            | Self::Blob
            | Self::Duration
            | Self::F64
            | Self::I64
            | Self::SystemTime
            | Self::Str
            | Self::CStr
            | Self::Sub
            | Self::Enum(_)
            | Self::VclType(_) => None,
        }
    }

    /// Compile error message if this type can't be used in the current (`full` or vrt-only) build.
    pub fn unavailable_reason(&self) -> Option<String> {
        if cfg!(feature = "full") {
            return None;
        }
        self.full_only_rust_name().map(|rust_ty| {
            format!(
                "`{rust_ty}` (VCL `{}`) requires the `full` feature of the `varnish` crate",
                self.to_vcc_type()
            )
        })
    }

    /// Some VCL->Rust conversions require `TryFrom` instead of `From`,
    /// e.g. if `&CStr` contains invalid UTF-8 characters and cannot be converted to `&str`,
    /// or if a `VCL_DURATION` is negative and cannot be converted to `Duration`.
    pub fn use_try_from(&self) -> bool {
        match self {
            Self::Acl
            | Self::Bool
            | Self::BackendRef
            | Self::Blob
            | Self::CStr
            | Self::F64
            | Self::I64
            | Self::SystemTime
            | Self::SocketAddr
            | Self::Sub
            | Self::VclType(_) => false,
            // `Probe` and `ProbeCow` hold durations
            Self::Duration | Self::Probe | Self::ProbeCow | Self::Str | Self::Enum(_) => true,
        }
    }
}

impl EnumInfo {
    pub fn vcl_names(&self) -> Vec<&str> {
        self.variants.iter().map(|v| v.vcl_name.as_str()).collect()
    }
}

/// Represents all return types of functions.
#[derive(Debug, Clone)]
pub enum OutputTy {
    Default, // Nothing is returned
    SelfType,
    ParamType(ParamTy),
    String,
    VclType(String), // Raw VCL type, stored as original "VCL_..." string
}

impl OutputTy {
    pub fn to_vcc_type(&self) -> String {
        match self {
            // Self is returned by obj constructors which are void in VCC
            Self::Default | Self::SelfType => "VOID".into(),
            Self::ParamType(ty) => ty.to_vcc_type().into(),
            Self::String => "STRING".into(),
            Self::VclType(ty) => ty[4..].to_string(), // remove "VCL_" prefix
        }
    }

    pub fn to_c_type(&self) -> String {
        // ATTENTION: Each VCL_* type here must also be listed in the `use varnish::...`
        //            statement in the `varnish-macros/src/generator.rs` file.
        match self {
            Self::ParamType(ty) => ty.to_c_type().into(),
            Self::String => "VCL_STRING".into(),
            Self::SelfType | Self::Default => "VCL_VOID".into(),
            Self::VclType(ty) => ty.into(),
        }
    }

    pub fn requires_unsafe(&self) -> bool {
        match self {
            Self::VclType(_ty) => true,
            Self::ParamType(ty) => matches!(ty, ParamTy::VclType(_)),
            _ => false,
        }
    }
}
