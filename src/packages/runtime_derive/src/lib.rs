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

/// Implements `InputPins` from the fields, in their order: every field whose
/// type names an `InputPin` or an `UntypedInputPin` (bare, or in an `Option`
/// or a `Vec`), and every field marked `#[input_pins]`, a type holding pins of
/// its own (which derives `InputPins` too). On an enum, the fields of the
/// variant it holds.
#[proc_macro_derive(InputPins, attributes(input_pins))]
pub fn derive_input_pins(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let name = &input.ident;
    let (impl_generics, type_generics, where_clause) = input.generics.split_for_impl();
    let body = match &input.data {
        Data::Struct(data) => {
            let pushes = pin_fields(&data.fields).map(|(index, field)| {
                let member = match &field.ident {
                    Some(ident) => quote!(#ident),
                    None => {
                        let index = syn::Index::from(index);
                        quote!(#index)
                    }
                };
                quote! { ::runtime::operations::prelude::InputPins::push_inputs(&self.#member, inputs); }
            });
            quote! { #(#pushes)* }
        }
        Data::Enum(data) => {
            let arms = data.variants.iter().map(|variant| {
                let variant_name = &variant.ident;
                let pins: Vec<usize> = pin_fields(&variant.fields).map(|(index, _)| index).collect();
                let binding = |index: usize| {
                    if pins.contains(&index) {
                        let binding = format_ident!("field_{index}");
                        quote!(#binding)
                    } else {
                        quote!(_)
                    }
                };
                let pattern = match &variant.fields {
                    Fields::Named(fields) => {
                        let fields = fields.named.iter().enumerate().map(|(index, field)| {
                            let name = &field.ident;
                            let binding = binding(index);
                            quote!(#name: #binding)
                        });
                        quote! { { #(#fields),* } }
                    }
                    Fields::Unnamed(fields) => {
                        let bindings = (0..fields.unnamed.len()).map(binding);
                        quote! { ( #(#bindings),* ) }
                    }
                    Fields::Unit => quote! {},
                };
                let pushes = pins.iter().map(|&index| {
                    let binding = format_ident!("field_{index}");
                    quote! { ::runtime::operations::prelude::InputPins::push_inputs(#binding, inputs); }
                });
                quote! { Self::#variant_name #pattern => { #(#pushes)* } }
            });
            quote! { match self { #(#arms)* } }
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
                #body
            }
        }
    }
    .into()
}

/// The fields `InputPins` reads, with their position.
fn pin_fields(fields: &Fields) -> impl Iterator<Item = (usize, &syn::Field)> {
    fields.iter().enumerate().filter(|(_, field)| {
        let marked = field
            .attrs
            .iter()
            .any(|attribute| attribute.path().is_ident("input_pins"));
        let ty = &field.ty;
        marked || names_a_pin(quote!(#ty))
    })
}

fn names_a_pin(tokens: proc_macro2::TokenStream) -> bool {
    tokens.into_iter().any(|token| match token {
        TokenTree::Ident(ident) => ident == "InputPin" || ident == "UntypedInputPin",
        TokenTree::Group(group) => names_a_pin(group.stream()),
        TokenTree::Punct(_) | TokenTree::Literal(_) => false,
    })
}
