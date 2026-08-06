//! Derive macros generating a node's `DataNode` impl and pin constructors. Split into its own
//! crate because proc-macro code must live in a `proc-macro = true` crate; the
//! `ir::InputPin`/`InputPinView` types it references live in `compiler-backend::ir`
//! (reached through `::compiler_backend`, which works inside that crate too via
//! its `extern crate self as compiler_backend`).

use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::{Data, DeriveInput, Fields, GenericArgument, PathArguments, Type, parse_macro_input};

/// Generates everything a node needs beyond its own `expand_into`: the whole
/// `DataNode` impl, plus the pin constructors that keep a pin's name equal to its
/// field identifier.
///
/// The `DataNode` impl comes from scanning the struct's own fields. Pin fields -
/// `InputPin<T>`, `Option<InputPin<T>>` and `Vec<InputPin<T>>` - become the pin
/// enumeration; a `label` field becomes `label()` (`Option<String>` derefs, a
/// plain `String` is always `Some`, no field means no label); `output_pin_specs()`
/// delegates to an inherent `output_pin_specs_impl(&self)`, which `impl_ir_node!`
/// supplies for a single-output atomic and a multi-output or composite node
/// writes itself.
///
/// So that no pin name is ever written by hand, it also generates:
/// - a `Default` naming each plain pin from its field identifier
///   (`color: InputPin::new("color")`), for any node that has such a pin - opt
///   out with `#[data_node(no_default)]` when another field has no `Default` of its
///   own or wants a non-default value;
/// - a `<snake_case_name>_with_pins!` macro injecting those same initializers into
///   a struct literal, for exactly those hand-written constructors:
///   `dtn_fft_with_pins!({ label: None, output_sample_count })`;
/// - a `set_<field>` per `Option<InputPin<T>>` field, which is the only way such a
///   pin comes into being - so those names are field idents too.
///
/// See `135-Dtn Nodes and Compiler Phases.md` and `108-Pin-Model Overhaul.md`.
#[proc_macro_derive(DataNode, attributes(data_node))]
pub fn derive_data_node(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let name = &input.ident;

    let Data::Struct(data) = &input.data else {
        return syn::Error::new_spanned(name, "this derive only applies to structs")
            .to_compile_error()
            .into();
    };
    // A unit struct (a source with neither pins nor a label) is the degenerate
    // case: no fields to scan, so every generated body is the empty one.
    let no_fields = syn::punctuated::Punctuated::new();
    let fields = match &data.fields {
        Fields::Named(fields) => &fields.named,
        Fields::Unit => &no_fields,
        Fields::Unnamed(_) => {
            return syn::Error::new_spanned(name, "this derive requires named fields")
                .to_compile_error()
                .into();
        }
    };

    let pin_fields: Vec<(&syn::Ident, PinShape)> = fields
        .iter()
        .filter_map(|field| Some((field.ident.as_ref()?, pin_shape(&field.ty)?)))
        .collect();

    // One push/extend per pin field, in declaration order. The shared/mutable
    // pair differs only in the reference, the cast, and the iterator/method.
    let collect = |reference: proc_macro2::TokenStream,
                   cast: proc_macro2::TokenStream,
                   vec_iter: proc_macro2::TokenStream|
     -> Vec<proc_macro2::TokenStream> {
        pin_fields
            .iter()
            .map(|(field, shape)| match shape {
                PinShape::One => quote! { pins.push(#reference self.#field as #cast); },
                PinShape::Optional => quote! {
                    if let Some(pin) = #reference self.#field {
                        pins.push(pin as #cast);
                    }
                },
                PinShape::Many => quote! {
                    pins.extend(self.#field.#vec_iter().map(|pin| pin as #cast));
                },
            })
            .collect()
    };
    let pushes = collect(
        quote!(&),
        quote!(&dyn ::compiler_backend::ir::InputPinView),
        quote!(iter),
    );
    let pushes_mut = collect(
        quote!(&mut),
        quote!(&mut dyn ::compiler_backend::ir::InputPinView),
        quote!(iter_mut),
    );

    // Each plain pin named from its field ident, so the two can't drift. Shared
    // by the generated `Default` and the `_with_pins!` macro.
    let named_pins: Vec<proc_macro2::TokenStream> = pin_fields
        .iter()
        .filter(|(_, shape)| matches!(shape, PinShape::One))
        .map(|(field, _)| {
            quote! { #field: ::compiler_backend::ir::InputPin::new(stringify!(#field)) }
        })
        .collect();

    // One `set_<field>` per optional pin, which is how such a pin comes into
    // existence at all - so its name is the field ident here too, and no optional
    // pin's setter is hand-written.
    let optional_pin_setters: Vec<proc_macro2::TokenStream> = fields
        .iter()
        .filter_map(|field| {
            let ident = field.ident.as_ref()?;
            let inner = optional_pin_inner_type(&field.ty)?;
            let setter = format_ident!("set_{}", ident);
            let doc = format!(
                "Adds the `{ident}` pin, wired to `producer`. While it is absent the \
                 pin does not exist and the fallback applies."
            );
            Some(quote! {
                #[doc = #doc]
                pub fn #setter<P: ::compiler_backend::ir::ConnectInto<#inner>>(
                    &mut self,
                    producer: P,
                ) -> P::Output {
                    let (pin, result) =
                        ::compiler_backend::ir::connected_pin(stringify!(#ident), producer);
                    self.#ident = ::core::option::Option::Some(pin);
                    result
                }
            })
        })
        .collect();

    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();

    let has_fixed_pin = pin_fields
        .iter()
        .any(|(_, shape)| matches!(shape, PinShape::One));
    let default_impl = if !has_fixed_pin || has_data_node_flag(&input.attrs, "no_default") {
        quote! {}
    } else {
        let field_defaults = fields.iter().map(|field| {
            let ident = &field.ident;
            match pin_shape(&field.ty) {
                Some(PinShape::One) => {
                    quote! { #ident: ::compiler_backend::ir::InputPin::new(stringify!(#ident)) }
                }
                _ => quote! { #ident: ::core::default::Default::default() },
            }
        });
        quote! {
            impl #impl_generics ::core::default::Default for #name #ty_generics #where_clause {
                fn default() -> Self {
                    Self { #( #field_defaults, )* }
                }
            }
        }
    };

    // Injects the named pins into a struct literal whose other fields the caller
    // writes. The given tokens are splatted verbatim - so field-init shorthand
    // and arbitrary expressions both work - and the injected fields go first, so
    // a trailing comma in the caller's list is optional either way.
    let with_pins_macro = {
        let macro_name = format_ident!("{}_with_pins", to_snake_case(&name.to_string()));
        quote! {
            #[allow(unused_macros)]
            macro_rules! #macro_name {
                ({ $($given:tt)* }) => {
                    #name {
                        #( #named_pins, )*
                        $($given)*
                    }
                };
            }
        }
    };

    let data_node_impl = {
        let label = label_body(fields);
        quote! {
            impl #impl_generics ::compiler_backend::ir::DataNode for #name #ty_generics #where_clause {
                fn label(&self) -> ::core::option::Option<&str> {
                    #label
                }
                fn input_pins(&self) -> ::std::vec::Vec<&dyn ::compiler_backend::ir::InputPinView> {
                    self.input_pins_impl()
                }
                fn input_pins_mut(&mut self) -> ::std::vec::Vec<&mut dyn ::compiler_backend::ir::InputPinView> {
                    self.input_pins_mut_impl()
                }
                fn output_pin_specs(&self) -> ::std::vec::Vec<::compiler_backend::ir::OutputPinSpec> {
                    self.output_pin_specs_impl()
                }
            }
        }
    };

    quote! {
        impl #impl_generics #name #ty_generics #where_clause {
            /// Every input pin, in field-declaration order (feeds `DataNode::input_pins`).
            pub fn input_pins_impl(&self) -> ::std::vec::Vec<&dyn ::compiler_backend::ir::InputPinView> {
                let mut pins: ::std::vec::Vec<&dyn ::compiler_backend::ir::InputPinView> = ::std::vec::Vec::new();
                #( #pushes )*
                pins
            }
            /// Mutable counterpart of `input_pins_impl` (feeds `DataNode::input_pins_mut`).
            pub fn input_pins_mut_impl(&mut self) -> ::std::vec::Vec<&mut dyn ::compiler_backend::ir::InputPinView> {
                let mut pins: ::std::vec::Vec<&mut dyn ::compiler_backend::ir::InputPinView> = ::std::vec::Vec::new();
                #( #pushes_mut )*
                pins
            }
            #( #optional_pin_setters )*
        }
        #default_impl
        #with_pins_macro
        #data_node_impl
    }
    .into()
}

/// `DataNode::label`'s body, from the `label` field's type: an `Option<String>`
/// derefs, a plain `String` is always `Some`, and a node without the field has
/// no label.
fn label_body(
    fields: &syn::punctuated::Punctuated<syn::Field, syn::token::Comma>,
) -> proc_macro2::TokenStream {
    let label = fields
        .iter()
        .find(|field| field.ident.as_ref().is_some_and(|ident| ident == "label"));
    match label.map(|field| last_segment_ident(&field.ty).as_deref() == Some("Option")) {
        Some(true) => quote! { self.label.as_deref() },
        Some(false) => quote! { ::core::option::Option::Some(&self.label) },
        None => quote! { ::core::option::Option::None },
    }
}

/// How many pins a field holds, or `None` when the field isn't a pin at all.
enum PinShape {
    One,
    Optional,
    Many,
}

fn pin_shape(ty: &Type) -> Option<PinShape> {
    match last_segment_ident(ty)?.as_str() {
        "InputPin" => Some(PinShape::One),
        "Option" if inner_type_is_pin(ty) => Some(PinShape::Optional),
        "Vec" if inner_type_is_pin(ty) => Some(PinShape::Many),
        _ => None,
    }
}

fn last_segment_ident(ty: &Type) -> Option<String> {
    let Type::Path(path) = ty else { return None };
    Some(path.path.segments.last()?.ident.to_string())
}

/// The `T` of an `Option<InputPin<T>>` field, for its generated setter's bound.
fn optional_pin_inner_type(ty: &Type) -> Option<&Type> {
    if !matches!(pin_shape(ty), Some(PinShape::Optional)) {
        return None;
    }
    inner_generic_argument(inner_generic_argument(ty)?)
}

/// The single type argument of a `Wrapper<T>`.
fn inner_generic_argument(ty: &Type) -> Option<&Type> {
    let Type::Path(path) = ty else { return None };
    let PathArguments::AngleBracketed(args) = &path.path.segments.last()?.arguments else {
        return None;
    };
    args.args.iter().find_map(|arg| match arg {
        GenericArgument::Type(inner) => Some(inner),
        _ => None,
    })
}

/// Whether a `Vec<_>` / `Option<_>` wraps an `InputPin`.
fn inner_type_is_pin(ty: &Type) -> bool {
    let Type::Path(path) = ty else { return false };
    let Some(segment) = path.path.segments.last() else {
        return false;
    };
    let PathArguments::AngleBracketed(args) = &segment.arguments else {
        return false;
    };
    args.args.iter().any(|arg| {
        matches!(arg, GenericArgument::Type(inner)
            if last_segment_ident(inner).as_deref() == Some("InputPin"))
    })
}

fn has_data_node_flag(attrs: &[syn::Attribute], flag: &str) -> bool {
    attrs.iter().any(|attr| {
        if !attr.path().is_ident("data_node") {
            return false;
        }
        let mut found = false;
        let _ = attr.parse_nested_meta(|meta| {
            if meta.path.is_ident(flag) {
                found = true;
            }
            Ok(())
        });
        found
    })
}

/// `DtnFlatColorImage` -> `dtn_flat_color_image`, for the generated macro's name.
fn to_snake_case(name: &str) -> String {
    let mut out = String::new();
    for (index, character) in name.char_indices() {
        if character.is_uppercase() {
            if index != 0 {
                out.push('_');
            }
            out.extend(character.to_lowercase());
        } else {
            out.push(character);
        }
    }
    out
}
