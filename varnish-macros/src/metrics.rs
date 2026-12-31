use std::collections::BTreeMap;
use std::fmt::Display;
use std::mem::size_of;
use std::str::FromStr;
use std::sync::atomic::AtomicU64;

use proc_macro2::{Ident, Literal, TokenStream};
use quote::{quote, ToTokens};
use serde::Serialize;
use syn::meta::ParseNestedMeta;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::token::Comma;
use syn::{Attribute, Data, DeriveInput, Field, Fields, Meta, Type};

use crate::errors::{error, Errors};
use crate::parser_utils::{has_attr, parse_doc_str};
use crate::ProcResult;

type FieldList = Punctuated<Field, Comma>;

#[derive(Serialize, Clone)]
enum CType {
    #[serde(rename = "uint64_t")]
    Uint64,
}

impl CType {
    const fn size(&self) -> usize {
        match self {
            CType::Uint64 => size_of::<AtomicU64>(),
        }
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "lowercase")]
enum MetricType {
    Counter,
    Gauge,
    Bitmap,
}

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "lowercase")]
enum Level {
    #[default]
    Info,
    Diag,
    Debug,
}

impl FromStr for Level {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "info" => Ok(Level::Info),
            "diag" => Ok(Level::Diag),
            "debug" => Ok(Level::Debug),
            _ => Err(format!(
                "Invalid level value '{s}'. Must be one of: info, diag, debug"
            )),
        }
    }
}

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "lowercase")]
enum Format {
    #[default]
    Integer,
    Bitmap,
    Duration,
    Bytes,
}

impl FromStr for Format {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "integer" => Ok(Format::Integer),
            "duration" => Ok(Format::Duration),
            "bytes" => Ok(Format::Bytes),
            _ => Err(format!(
                // TODO: can s come from an untrusted source? If so, we should not include it
                "Invalid format value '{s}'. Must be one of: integer, duration, bytes"
            )),
        }
    }
}

#[derive(Serialize, Clone)]
struct VscMetricDef {
    pub name: String,
    #[serde(rename = "type")]
    pub metric_type: MetricType,
    pub ctype: CType,
    pub level: Level,
    pub oneliner: String, // "Counts the number of X", etc
    pub format: Format,
    pub docs: String,
    pub index: Option<usize>,
}

#[derive(Serialize)]
struct VscMetadata {
    version: &'static str,
    name: String,
    oneliner: String,
    order: u32,
    docs: String,
    elements: usize,
    // Using BTreeMap to ensure the order of elements
    elem: BTreeMap<String, VscMetricDef>,
}

pub fn derive_vsc_metric(input: &DeriveInput) -> ProcResult<TokenStream> {
    let fields = get_struct_fields(input)?;
    let mut errors = Errors::new();
    errors.on_err(check_repr(input));
    errors.on_err(validate_fields(fields));
    let metadata = errors
        .on_err(generate_metadata_json(input, fields))
        .unwrap_or_default();
    errors.into_result()?;

    let hashes = metadata
        .split('"')
        .skip(1) // Skip the first part which is before the first quote
        .map(|s| s.chars().take_while(|&c| c == '#').count() + 1)
        .max()
        .unwrap_or_default();
    let hashes = "#".repeat(hashes);
    let metadata = Literal::from_str(&format!("cr{hashes}\"{metadata}\"{hashes}"))
        .expect("generated raw string literal must be valid");
    Ok(impl_vsc_metric(input, &metadata))
}

/// Also used when the derive fails: without the impl, the code using the struct would get errors
/// of its own about the missing trait
pub fn impl_vsc_metric(input: &DeriveInput, metadata: &impl ToTokens) -> TokenStream {
    let name = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    quote! {
        unsafe impl #impl_generics varnish::VscMetric for #name #ty_generics #where_clause {
            fn get_metadata() -> &'static std::ffi::CStr {
                #metadata
            }
        }
    }
}

pub fn get_struct_fields(input: &DeriveInput) -> ProcResult<&FieldList> {
    match &input.data {
        Data::Struct(data) => match &data.fields {
            Fields::Named(fields) => Ok(&fields.named),
            _ => Err(error(&input.ident, "Only named fields are supported").into()),
        },
        _ => Err(error(&input.ident, "Only structs are supported").into()),
    }
}

pub fn validate_fields(fields: &FieldList) -> ProcResult<()> {
    let mut errors = Errors::new();
    for field in fields {
        match &field.ty {
            Type::Path(path) => {
                let is_atomic_u64 = path
                    .path
                    .segments
                    .last()
                    .is_some_and(|seg| seg.ident == "AtomicU64");

                if !is_atomic_u64 {
                    let field_name = field
                        .ident
                        .as_ref()
                        .map(ToString::to_string)
                        .expect("struct field must have a name");
                    errors.push(syn::Error::new(
                        Spanned::span(field),
                        format!("Field {field_name} must be of type AtomicU64"),
                    ));
                }
            }
            _ => {
                errors.push(syn::Error::new(
                    Spanned::span(field),
                    "Field types must be of type AtomicU64",
                ));
            }
        }
    }
    Ok(errors.into_result()?)
}

/// Split a doc comment into its first line, the oneliner, and the long description: the other
/// lines, joined by `\n` and with their inner blank lines, as Varnish's vsctool.py does for the
/// built-in counters.
fn parse_oneliner_and_docs(attrs: &[Attribute]) -> (String, String) {
    let doc_str = parse_doc_str(attrs);
    let (oneliner, docs) = doc_str.split_once('\n').unwrap_or((&doc_str, ""));
    (oneliner.to_string(), docs.trim_matches('\n').to_string())
}

fn generate_metrics(fields: &FieldList) -> ProcResult<BTreeMap<String, VscMetricDef>> {
    let mut offset = 0;
    let mut result = BTreeMap::new();
    let mut errors = Errors::new();

    for field in fields {
        let name = field
            .ident
            .as_ref()
            .expect("struct field must have a name")
            .to_string();

        let has_counter = has_attr(&field.attrs, "counter");
        let has_gauge = has_attr(&field.attrs, "gauge");
        let has_bitmap = has_attr(&field.attrs, "bitmap");
        let metric_type = match (has_counter, has_gauge, has_bitmap) {
            (true, false, false) => MetricType::Counter,
            (false, true, false) => MetricType::Gauge,
            (false, false, true) => MetricType::Bitmap,
            (false, false, false) => {
                errors.add(
                    &field.ident,
                    &format!(
                        "Field {name} must have either #[counter], #[gauge], or #[bitmap] attribute"
                    ),
                );
                continue;
            }
            _ => {
                errors.add(
                    &field.ident,
                    &format!("Field {name} cannot have multiple metric type attributes (#[counter], #[gauge], #[bitmap])"),
                );
                continue;
            }
        };

        let (oneliner, docs) = parse_oneliner_and_docs(&field.attrs);

        let Some((level, format)) = errors.on_err(parse_metric_attributes(
            field,
            match metric_type {
                MetricType::Counter => "counter",
                MetricType::Gauge => "gauge",
                MetricType::Bitmap => "bitmap",
            },
        )) else {
            continue;
        };

        let ctype = CType::Uint64;
        let index = Some(offset);
        offset += ctype.size();

        result.insert(
            name.clone(),
            VscMetricDef {
                name,
                metric_type,
                ctype,
                level,
                oneliner,
                format,
                docs,
                index,
            },
        );
    }

    errors.into_result()?;
    Ok(result)
}

pub fn generate_metadata_json(input: &DeriveInput, fields: &FieldList) -> ProcResult<String> {
    let name = &input.ident;
    let metrics = generate_metrics(fields)?;
    let (mut oneliner, docs) = parse_oneliner_and_docs(&input.attrs);
    if oneliner.is_empty() {
        oneliner = format!("{name} statistics");
    }

    let metadata = VscMetadata {
        version: "1",
        name: name.to_string(),
        oneliner,
        order: 100,
        docs,
        elements: metrics.len(),
        elem: metrics,
    };

    Ok(
        serde_json::to_string(&metadata)
            .map_err(|e| syn::Error::new(name.span(), e.to_string()))?,
    )
}

fn parse_metric_attributes(field: &Field, metric_type: &str) -> ProcResult<(Level, Format)> {
    /// Helper function to parse the attribute value
    fn parse<T: FromStr>(id: &Ident, meta: &ParseNestedMeta, field: &Field) -> Result<T, syn::Error>
    where
        <T as FromStr>::Err: Display,
    {
        let value = meta.value()?.parse::<syn::LitStr>()?.value();
        T::from_str(&value).map_err(|e| {
            meta.error(format!(
                "Invalid {id} value for field {}: {e}",
                field.ident.as_ref().expect("struct field must have a name")
            ))
        })
    }

    let mut level = Level::default();
    let mut format = if metric_type == "bitmap" {
        Format::Bitmap
    } else {
        Format::default()
    };
    let attrs = field.attrs.iter();
    for attr in attrs.filter(|a| a.path().is_ident(metric_type)) {
        // A bare `#[counter]` has no arguments to parse
        if !matches!(attr.meta, Meta::Path(_)) {
            attr.parse_nested_meta(|meta| {
                let field_name = field.ident.as_ref().expect("struct field must have a name");
                let is_bitmap = metric_type == "bitmap";
                match meta.path.get_ident() {
                    Some(id) if id == "level" => level = parse(id, &meta, field)?,
                    Some(id) if id == "format" && is_bitmap => {
                        return Err(meta.error(format!(
                            "Field {field_name}: #[bitmap] does not support format attribute (always uses 'bitmap' format)"
                        )));
                    }
                    Some(id) if id == "format" => format = parse(id, &meta, field)?,
                    _ => {
                        let expected = if is_bitmap {
                            "`level`"
                        } else {
                            "`level` or `format`"
                        };
                        return Err(meta.error(format!(
                            "Field {field_name}: unknown #[{metric_type}] argument, expected {expected}"
                        )));
                    }
                }
                Ok(())
            })?;
        }
    }
    Ok((level, format))
}

/// Varnish only aligns the counters on 8 bytes
const MAX_ALIGN: usize = 8;

/// Require `repr(C)`, and refuse an alignment that Varnish doesn't provide
fn check_repr(input: &DeriveInput) -> ProcResult<()> {
    let mut has_c = false;
    let mut errors = Errors::new();
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("repr")) {
        for meta in attr.parse_args_with(Punctuated::<Meta, Comma>::parse_terminated)? {
            if meta.path().is_ident("C") {
                has_c = true;
            } else if let Meta::List(list) = &meta {
                // rustc reports an invalid `align`
                let align = list
                    .parse_args::<syn::LitInt>()
                    .and_then(|n| n.base10_parse::<usize>());
                if list.path.is_ident("align") && align.is_ok_and(|n| n > MAX_ALIGN) {
                    errors.add(
                        &list.path,
                        "VSC structs can't be aligned on more than 8 bytes: Varnish doesn't align the counters further",
                    );
                }
            }
        }
    }
    if !has_c {
        errors.add(
            &input.ident,
            "VSC structs must be marked with #[repr(C)] for correct memory layout",
        );
    }
    Ok(errors.into_result()?)
}

#[cfg(test)]
mod tests {
    use serde_json::Value;
    use syn::{parse_quote, DeriveInput};

    use super::{generate_metadata_json, generate_metrics, get_struct_fields};

    #[test]
    fn field_docs_keep_every_line() {
        let input: DeriveInput = parse_quote! {
            struct Stats {
                /// Short description
                ///
                /// First paragraph, line one,
                /// first paragraph, line two.
                ///
                /// Second paragraph.
                #[counter]
                paragraphs: AtomicU64,

                /// Short description
                /// directly followed
                /// by two more lines.
                #[counter]
                no_blank_line: AtomicU64,

                /// Short description
                #[counter]
                oneliner_only: AtomicU64,

                #[counter]
                undocumented: AtomicU64,
            }
        };
        let Ok(metrics) = get_struct_fields(&input).and_then(generate_metrics) else {
            panic!("generate_metrics() failed");
        };
        // (oneliner, docs)
        let texts = |name: &str| (metrics[name].oneliner.as_str(), metrics[name].docs.as_str());
        assert_eq!(
            texts("paragraphs"),
            (
                "Short description",
                "First paragraph, line one,\nfirst paragraph, line two.\n\nSecond paragraph."
            )
        );
        assert_eq!(
            texts("no_blank_line"),
            ("Short description", "directly followed\nby two more lines.")
        );
        assert_eq!(texts("oneliner_only"), ("Short description", ""));
        assert_eq!(texts("undocumented"), ("", ""));
    }

    #[test]
    fn segment_docs_come_from_the_struct() {
        // (oneliner, docs)
        let texts = |input: &DeriveInput| {
            let Ok(json) =
                get_struct_fields(input).and_then(|fields| generate_metadata_json(input, fields))
            else {
                panic!("generate_metadata_json() failed");
            };
            let json: Value = serde_json::from_str(&json).expect("metadata must be valid JSON");
            let text = |key: &str| json[key].as_str().expect("must be a string").to_string();
            (text("oneliner"), text("docs"))
        };

        let documented: DeriveInput = parse_quote! {
            /// Requests seen by the VMOD
            ///
            /// One segment per object,
            /// each with its own name.
            struct Stats {
                /// Not about the segment
                #[counter]
                hits: AtomicU64,
            }
        };
        assert_eq!(
            texts(&documented),
            (
                "Requests seen by the VMOD".to_string(),
                "One segment per object,\neach with its own name.".to_string()
            )
        );

        let undocumented: DeriveInput = parse_quote! {
            struct Stats {
                /// Not about the segment
                #[counter]
                hits: AtomicU64,
            }
        };
        assert_eq!(
            texts(&undocumented),
            ("Stats statistics".to_string(), String::new())
        );
    }
}
