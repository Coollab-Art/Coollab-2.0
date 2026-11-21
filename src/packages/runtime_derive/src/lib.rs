//! Derive macros for the `runtime` crate. Split out because proc-macro code
//! must live in its own `proc-macro = true` crate; the traits they implement
//! live in `runtime`.

use proc_macro::TokenStream;
use proc_macro2::TokenTree;
use quote::{format_ident, quote};
use syn::{Data, DeriveInput, Fields, parse_macro_input};

/// Registers a Rust enum as a graph pin type: emits its `Dty{Name}` pin marker
/// at the enum's definition site, plus the `WithDataType`/`PinKind` impls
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

        impl ::runtime::operations::prelude::PinKind for #marker {
            type Stored = ();
            fn data_type_of(_: &()) -> ::runtime::operations::prelude::DataType {
                ::runtime::operations::prelude::DataType::ENUM
            }
            fn editable_default(
                _: &(),
            ) -> ::core::option::Option<(::slots::prelude::Value, ::slots::EditingSpec)> {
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
/// holding pins of its own (which derives `InputPins` too). Its
/// configuration, what keys it beside its inputs' keys: every other field
/// but those saying where it sits - its `label`, the functions it calls (a
/// field whose type names a `FunctionId`: their output keys say what they
/// computed) and the fields marked `#[not_keyed]` - and of its pins, their
/// shape alone, never what they are plugged into. A field whose type has no
/// `Hash` names the function hashing it, `#[keyed_by(hash_floats)]`. On an
/// enum, the fields of the variant it holds.
#[proc_macro_derive(InputPins, attributes(input_pins, not_keyed, keyed_by))]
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
                hash_field(field, quote!(&#member))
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
/// where the op sits, the shape of pins, the field itself otherwise.
fn hash_field(field: &syn::Field, value: proc_macro2::TokenStream) -> proc_macro2::TokenStream {
    let ty = &field.ty;
    let is_label = field.ident.as_ref().is_some_and(|ident| ident == "label");
    if is_label || has_attribute(field, "not_keyed") || names_any(quote!(#ty), &["FunctionId"]) {
        quote! {}
    } else if is_pins(field) {
        quote! { ::runtime::operations::prelude::InputPins::hash_configuration(#value, hasher); }
    } else if let Some(attribute) =
        (field.attrs.iter()).find(|attribute| attribute.path().is_ident("keyed_by"))
    {
        match attribute.parse_args::<syn::Path>() {
            Ok(function) => quote! { #function(#value, hasher); },
            Err(error) => error.to_compile_error(),
        }
    } else {
        quote! { ::std::hash::Hash::hash(#value, hasher); }
    }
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
