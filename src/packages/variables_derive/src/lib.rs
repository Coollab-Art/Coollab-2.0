//! Derive macro for the `variables` crate. Split out because proc-macro code
//! must live in its own `proc-macro = true` crate; the trait it implements and
//! all other variable types live in `variables`.

use proc_macro::TokenStream;
use quote::quote;
use syn::{parse_macro_input, Data, DeriveInput, Fields};

/// Derives `variables::EnumVariableBridge` for a unit-only enum: generates
/// `variants`/`label`/`from_label` from the variant names. Errors at compile
/// time on a non-enum or a variant with fields.
#[proc_macro_derive(EnumVariableBridge)]
pub fn derive_enum_variable_bridge(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let name = &input.ident;

    let Data::Enum(data_enum) = &input.data else {
        return syn::Error::new_spanned(name, "EnumVariableBridge can only be derived for enums")
            .to_compile_error()
            .into();
    };

    let mut variants = Vec::new();
    for variant in &data_enum.variants {
        if !matches!(variant.fields, Fields::Unit) {
            return syn::Error::new_spanned(
                variant,
                "EnumVariableBridge requires unit variants (no fields)",
            )
            .to_compile_error()
            .into();
        }
        variants.push(&variant.ident);
    }

    quote! {
        impl ::variables::EnumVariableBridge for #name {
            fn variants() -> &'static [Self] {
                &[#(#name::#variants),*]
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
    }
    .into()
}
