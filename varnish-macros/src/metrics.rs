use std::collections::BTreeMap;
use std::fmt::Display;
use std::mem::size_of;
use std::str::FromStr;
use std::sync::atomic::AtomicU64;

use proc_macro2::{Ident, Literal, TokenStream};
use quote::quote;
use serde::Serialize;
use syn::meta::ParseNestedMeta;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::token::Comma;
use syn::{Attribute, Data, DeriveInput, Field, Fields, Type};

use crate::errors::Errors;
use crate::parser_utils::{find_attr, has_attr, parse_doc_str};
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
    let name = &input.ident;

    if !has_repr_c(input) {
        return Err(syn::Error::new(
            name.span(),
            "VSC structs must be marked with #[repr(C)] for correct memory layout",
        )
        .into());
    }

    let fields = get_struct_fields(&input.data);
    validate_fields(fields)?;

    let metadata = generate_metadata_json(input, fields)?;
    let hashes = metadata
        .split('"')
        .skip(1) // Skip the first part which is before the first quote
        .map(|s| s.chars().take_while(|&c| c == '#').count() + 1)
        .max()
        .unwrap_or_default();
    let hashes = "#".repeat(hashes);
    let metadata = Literal::from_str(&format!("cr{hashes}\"{metadata}\"{hashes}"))
        .expect("generated raw string literal must be valid");
    Ok(quote! {
        unsafe impl varnish::VscMetric for #name {
            fn get_metadata() -> &'static std::ffi::CStr {
                #metadata
            }
        }
    })
}

pub fn get_struct_fields(data: &Data) -> &FieldList {
    // FIXME: use errors collection
    match data {
        Data::Struct(data) => match &data.fields {
            Fields::Named(fields) => &fields.named,
            _ => panic!("Only named fields are supported"),
        },
        _ => panic!("Only structs are supported"),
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
                // FIXME: use errors collection
                panic!("Field {name} must have either #[counter], #[gauge], or #[bitmap] attribute")
            }
            _ => {
                // FIXME: use errors collection
                panic!("Field {name} cannot have multiple metric type attributes (#[counter], #[gauge], #[bitmap])")
            }
        };

        let (oneliner, docs) = parse_oneliner_and_docs(&field.attrs);

        let (level, format) = parse_metric_attributes(
            field,
            match metric_type {
                MetricType::Counter => "counter",
                MetricType::Gauge => "gauge",
                MetricType::Bitmap => "bitmap",
            },
        )?;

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

#[expect(clippy::unnecessary_wraps)]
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
    if let Some(attrs) = find_attr(&field.attrs, metric_type) {
        // FIXME: parse_nested_meta() returns an error:
        //     "expected attribute arguments in parentheses ..."
        //   ignoring seems to work, but that's a strange approach and needs fixing
        let _ = attrs.parse_nested_meta(|meta| {
            if let Some(ident) = meta.path.get_ident() {
                if ident == "level" {
                    level = parse(ident, &meta, field)?;
                } else if ident == "format" {
                    if metric_type == "bitmap" {
                        let field_name = field.ident.as_ref().expect("struct field must have a name");
                        return Err(meta.error(format!(
                            "Field {field_name}: #[bitmap] does not support format attribute (always uses 'bitmap' format)"
                        )));
                    }
                    format = parse(ident, &meta, field)?;
                }
            }
            Ok(())
        });
    }
    Ok((level, format))
}

pub fn has_repr_c(input: &DeriveInput) -> bool {
    input.attrs.iter().any(|attr| {
        if !attr.path().is_ident("repr") {
            return false;
        }

        let Ok(meta) = attr.parse_args::<syn::Meta>() else {
            return false;
        };

        matches!(meta, syn::Meta::Path(path) if path.is_ident("C"))
    })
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
        let Ok(metrics) = generate_metrics(get_struct_fields(&input.data)) else {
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
            let Ok(json) = generate_metadata_json(input, get_struct_fields(&input.data)) else {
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
