//! Derive macros for the `runtime` crate. Split out because proc-macro code
//! must live in its own `proc-macro = true` crate; the traits they implement
//! live in `runtime`.

use proc_macro::TokenStream;
use proc_macro2::TokenTree;
use quote::{format_ident, quote};
use syn::{Data, DeriveInput, Fields, parse_macro_input};

/// Registers a Rust enum as a graph pin type: emits its `Dty{Name}` pin marker
/// at the enum's definition site, plus the `WithDataType`/`StaticPinKind` impls
/// (mapping to the erased `DataType::ENUM`) and the `TypedValue` impl making
/// the enum itself a typed constant. Requires `EnumValueBridge` - derive both.
/// Errors at compile time on a non-enum. See `124-Typed Enum Pins.md`.
#[proc_macro_derive(EnumDataType)]
pub fn derive_enum_data_type(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let name = &input.ident;
    if !matches!(input.data, Data::Enum(_)) {
        return syn::Error::new_spanned(name, "EnumDataType can only be derived for enums")
            .to_compile_error()
            .into();
    }
    let marker = format_ident!("Dty{}", name);
    let marker_doc = format!("Pin data-type marker for [`{name}`].");
    quote! {
        #[doc = #marker_doc]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub struct #marker;

        impl ::runtime::operations::prelude::WithDataType for #marker {
            fn data_type() -> ::runtime::operations::prelude::DataType {
                ::runtime::operations::prelude::DataType::ENUM
            }
        }

        impl ::runtime::operations::prelude::StaticPinKind for #marker {
            type Declaration = ::runtime::operations::prelude::NoEncodingChoice;
            fn pin_data_type() -> ::runtime::operations::prelude::DataType {
                ::runtime::operations::prelude::DataType::ENUM
            }
            fn editable_default() -> ::core::option::Option<(::slots::prelude::Value, ::slots::EditingSpec)> {
                ::core::option::Option::Some((
                    <#name as ::slots::prelude::EnumValueBridge>::default_value()?,
                    <#name as ::slots::prelude::EnumValueBridge>::editing_spec(),
                ))
            }
        }

        impl ::runtime::operations::prelude::TypedValue for #name {
            type DataType = #marker;
            fn into_value(self) -> ::slots::prelude::Value {
                <#name as ::slots::prelude::EnumValueBridge>::to_value(self)
            }
        }
    }
    .into()
}

/// Implements `InputPins` from the fields, in their order. Its pins: every
/// field whose type names an `InputPin` or an `UntypedInputPin` (bare, or in
/// an `Option` or a `Vec`), and every field marked `#[input_pins]`, a type
/// deriving `InputPins` too: one holding pins of its own, or a callee beside
/// its configuration (a switcher's `Clip`). Its
/// configuration, what keys it beside its inputs' keys: every other field
/// but the functions it calls, marked `#[callee]` (their output keys say
/// what they computed), and the fields marked `#[not_keyed]` (where it sits:
/// a call's site) - and of its pins, their shape alone, never
/// what they are plugged into. A field whose type has no `Hash` names the
/// function hashing it, `#[keyed_by(hash_floats)]`. On an enum, the fields of
/// the variant it holds.
///
/// A callee is a `DataFunctionId`, bare or in an `Option` or a `Vec`: a field
/// naming one otherwise is refused, as is one not marked, so nothing it holds
/// beside it is dropped from the configuration, nor a callee keyed by its id.
/// A callee with configuration beside it goes in a type of its own, deriving
/// `InputPins`, in a field marked `#[input_pins]`.
#[proc_macro_derive(InputPins, attributes(input_pins, not_keyed, keyed_by, callee))]
pub fn derive_input_pins(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let name = &input.ident;
    let (impl_generics, type_generics, where_clause) = input.generics.split_for_impl();
    let (push_body, hash_body) = match &input.data {
        Data::Struct(data) => {
            let member = |index: usize, field: &syn::Field| match &field.ident {
                Some(ident) => quote!(self.#ident),
                None => {
                    let index = syn::Index::from(index);
                    quote!(self.#index)
                }
            };
            let pushes = (data.fields.iter().enumerate())
                .filter(|(_, field)| is_pins(field))
                .map(|(index, field)| {
                    let member = member(index, field);
                    quote! { ::runtime::operations::prelude::InputPins::push_inputs(&#member, inputs); }
                });
            let hashes = data.fields.iter().enumerate().map(|(index, field)| {
                let member = member(index, field);
                hash_field(field, quote!(&#member)).unwrap_or_else(syn::Error::into_compile_error)
            });
            (quote! { #(#pushes)* }, quote! { #(#hashes)* })
        }
        Data::Enum(data) => {
            let pattern = |variant: &syn::Variant| {
                let bindings =
                    (0..variant.fields.len()).map(|index| format_ident!("field_{index}"));
                match &variant.fields {
                    Fields::Named(fields) => {
                        let fields = fields.named.iter().zip(bindings).map(|(field, binding)| {
                            let name = &field.ident;
                            quote!(#name: #binding)
                        });
                        quote! { { #(#fields),* } }
                    }
                    Fields::Unnamed(_) => quote! { ( #(#bindings),* ) },
                    Fields::Unit => quote! {},
                }
            };
            let push_arms = data.variants.iter().map(|variant| {
                let variant_name = &variant.ident;
                let pattern = pattern(variant);
                let pushes = (variant.fields.iter().enumerate())
                    .filter(|(_, field)| is_pins(field))
                    .map(|(index, _)| {
                        let binding = format_ident!("field_{index}");
                        quote! { ::runtime::operations::prelude::InputPins::push_inputs(#binding, inputs); }
                    });
                quote! { #[allow(unused_variables)] Self::#variant_name #pattern => { #(#pushes)* } }
            });
            let hash_arms = data.variants.iter().map(|variant| {
                let variant_name = &variant.ident;
                let pattern = pattern(variant);
                let hashes = variant.fields.iter().enumerate().map(|(index, field)| {
                    let binding = format_ident!("field_{index}");
                    hash_field(field, quote!(#binding))
                        .unwrap_or_else(syn::Error::into_compile_error)
                });
                quote! { #[allow(unused_variables)] Self::#variant_name #pattern => { #(#hashes)* } }
            });
            (
                quote! { match self { #(#push_arms)* } },
                quote! {
                    ::std::hash::Hash::hash(&::std::mem::discriminant(self), hasher);
                    match self { #(#hash_arms)* }
                },
            )
        }
        Data::Union(_) => {
            return syn::Error::new_spanned(name, "InputPins cannot be derived for a union")
                .to_compile_error()
                .into();
        }
    };
    quote! {
        impl #impl_generics ::runtime::operations::prelude::InputPins for #name #type_generics #where_clause {
            fn push_inputs(&self, inputs: &mut ::std::vec::Vec<::runtime::operations::prelude::Operand>) {
                #push_body
            }

            fn hash_configuration<H: ::std::hash::Hasher>(&self, hasher: &mut H) {
                #hash_body
            }
        }
    }
    .into()
}

/// Whether `InputPins` reads the field as pins.
fn is_pins(field: &syn::Field) -> bool {
    let ty = &field.ty;
    has_attribute(field, "input_pins") || names_any(quote!(#ty), &["InputPin", "UntypedInputPin"])
}

/// What hashes the field, `value`, into its op's configuration: nothing for
/// where the op sits, the shape of pins, the field itself otherwise. Refuses
/// a callee not marked `#[callee]`, and a field so marked holding more than
/// callees.
fn hash_field(
    field: &syn::Field,
    value: proc_macro2::TokenStream,
) -> syn::Result<proc_macro2::TokenStream> {
    let ty = &field.ty;
    let refused = |message| Err(syn::Error::new_spanned(field, message));
    match (
        has_attribute(field, "callee"),
        names_any(quote!(#ty), &["DataFunctionId"]),
    ) {
        (true, _) if is_callee_type(ty) => return Ok(quote! {}),
        (true, _) => {
            return refused(
                "a `#[callee]` field holds a `DataFunctionId`, bare or in an `Option` or a `Vec`",
            );
        }
        (false, true) => {
            return refused(
                "a field naming a `DataFunctionId` is a callee: mark it `#[callee]`, and hold the `DataFunctionId` alone (bare, or in an `Option` or a `Vec`)",
            );
        }
        (false, false) => {}
    }
    Ok(if has_attribute(field, "not_keyed") {
        quote! {}
    } else if is_pins(field) {
        quote! { ::runtime::operations::prelude::InputPins::hash_configuration(#value, hasher); }
    } else if let Some(attribute) =
        (field.attrs.iter()).find(|attribute| attribute.path().is_ident("keyed_by"))
    {
        let function = attribute.parse_args::<syn::Path>()?;
        quote! { #function(#value, hasher); }
    } else {
        quote! { ::std::hash::Hash::hash(#value, hasher); }
    })
}

/// Whether `ty` is a `DataFunctionId`, bare or in an `Option` or a `Vec`.
fn is_callee_type(ty: &syn::Type) -> bool {
    let last_segment = |ty: &syn::Type| match ty {
        syn::Type::Path(path) if path.qself.is_none() => path.path.segments.last().cloned(),
        _ => None,
    };
    let Some(segment) = last_segment(ty) else {
        return false;
    };
    if segment.ident == "DataFunctionId" {
        return segment.arguments.is_none();
    }
    let syn::PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return false;
    };
    let [syn::GenericArgument::Type(inner)] = Vec::from_iter(&arguments.args)[..] else {
        return false;
    };
    (segment.ident == "Option" || segment.ident == "Vec")
        && last_segment(inner)
            .is_some_and(|inner| inner.ident == "DataFunctionId" && inner.arguments.is_none())
}

fn has_attribute(field: &syn::Field, name: &str) -> bool {
    (field.attrs.iter()).any(|attribute| attribute.path().is_ident(name))
}

fn names_any(tokens: proc_macro2::TokenStream, names: &[&str]) -> bool {
    tokens.into_iter().any(|token| match token {
        TokenTree::Ident(ident) => names.iter().any(|name| ident == name),
        TokenTree::Group(group) => names_any(group.stream(), names),
        TokenTree::Punct(_) | TokenTree::Literal(_) => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_callee(ty: &str) -> bool {
        is_callee_type(&syn::parse_str(ty).unwrap())
    }

    /// A callee field holds its functions alone: anything beside them would
    /// be dropped from the configuration with them.
    #[test]
    fn a_callee_is_a_function_id_bare_or_in_an_option_or_a_vec() {
        for callee in [
            "DataFunctionId",
            "Option<DataFunctionId>",
            "Vec<DataFunctionId>",
            "crate::DataFunctionId",
        ] {
            assert!(is_callee(callee), "{callee}");
        }
        for other in [
            "Vec<(DataFunctionId, Encoding)>",
            "Option<Vec<DataFunctionId>>",
            "HashMap<DataFunctionId, Encoding>",
            "StateDeclaration",
            "Encoding",
        ] {
            assert!(!is_callee(other), "{other}");
        }
    }
}
