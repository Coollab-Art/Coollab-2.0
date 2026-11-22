//! Derive macro for the `slots` crate. Split out because proc-macro code
//! must live in its own `proc-macro = true` crate; the `EnumValueBridge` trait
//! it implements and the value types live in `slots`.

use proc_macro::TokenStream;
use quote::quote;
use syn::{Data, DeriveInput, Fields, parse_macro_input};

/// Derives `slots::EnumValueBridge` for a unit-only enum: generates
/// `NAME`/`variants`/`labels`/`label`/`from_label` from the type and variant names, plus
/// a `From<Enum> for Value` conversion (so `MyEnum::Variant.into()`
/// works). Errors at compile time on a non-enum or a variant with fields.
#[proc_macro_derive(EnumValueBridge)]
pub fn derive_enum_value_bridge(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let name = &input.ident;

    let Data::Enum(data_enum) = &input.data else {
        return syn::Error::new_spanned(name, "EnumValueBridge can only be derived for enums")
            .to_compile_error()
            .into();
    };

    let mut variants = Vec::new();
    for variant in &data_enum.variants {
        if !matches!(variant.fields, Fields::Unit) {
            return syn::Error::new_spanned(
                variant,
                "EnumValueBridge requires unit variants (no fields)",
            )
            .to_compile_error()
            .into();
        }
        variants.push(&variant.ident);
    }

    quote! {
        impl ::slots::EnumValueBridge for #name {
            const NAME: &'static str = stringify!(#name);
            fn variants() -> &'static [Self] {
                &[#(#name::#variants),*]
            }
            fn labels() -> &'static [&'static str] {
                &[#(stringify!(#variants)),*]
            }
            fn label(self) -> &'static str {
                match self {
                    #(#name::#variants => stringify!(#variants)),*
                }
            }
            fn from_label(label: &str) -> ::core::option::Option<Self> {
                match label {
                    #(stringify!(#variants) => ::core::option::Option::Some(#name::#variants),)*
                    _ => ::core::option::Option::None,
                }
            }
        }

        impl ::core::convert::From<#name> for ::slots::prelude::Value {
            fn from(value: #name) -> Self {
                <#name as ::slots::EnumValueBridge>::to_value(value)
            }
        }
    }
    .into()
}
