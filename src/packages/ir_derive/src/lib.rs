//! Derive macro for a node's input-pin surface. Split into its own crate because
//! proc-macro code must live in a `proc-macro = true` crate; the
//! `ir::InputPin`/`InputPinView` types it references live in `compiler-backend::ir`
//! (reached through `::compiler_backend`, which works inside that crate too via
//! its `extern crate self as compiler_backend`).

use proc_macro::TokenStream;
use quote::quote;
use syn::{Data, DeriveInput, Fields, GenericArgument, PathArguments, Type, parse_macro_input};

/// Derives a node's input-pin enumeration by scanning the node struct's own
/// fields for pin types - `InputPin<T>`, `Option<InputPin<T>>` and
/// `Vec<InputPin<T>>`; every other field is skipped. It applies to any node,
/// atomic or composite. Generates the inherent `input_pins_impl()` /
/// `input_pins_mut_impl()` pair a node's `DataNode` impl delegates to, plus a
/// `Default` that names each plain pin from its field identifier
/// (`color: InputPin::new("color")`) so those names can't drift from the fields.
///
/// **An `Option` pin field defaults to `None` because `None` means the pin does
/// not *exist*** - not that it exists unconnected (that is an `InputPin` whose
/// `from` is `None`). An absent pin is skipped in the enumeration and lets
/// codegen fall back to the input's identity, whereas a present-but-unplugged
/// one is a codegen *error* - so defaulting to `Some(InputPin::new(field))`
/// would turn every optional pin into a required one. Such a pin is created by
/// the node's own `set_*` method, which names it; that name is usually the field
/// ident but deliberately isn't always (`DtnRenderPass`'s
/// `depth_stencil_attachment` field is the pin `"depth"`, matching its output
/// pin). `Vec` pin fields default to empty for the same reason, and their names
/// can't come from the field at all - there are N of them, named per element
/// (positionally, or after the shader binding / layout field each one fills).
///
/// `label()` and `output_pins()` stay hand-written: they genuinely vary per node
/// (some nodes have no label, a composite's label is not an `Option<String>`
/// field, and a dynamic-output node computes its outputs), so generating them
/// would cost more attributes than the delegation lines it saves. Hence the name:
/// this derive covers the *input* pins only.
///
/// Opt out of the generated `Default` with a struct-level `#[pins(manual_default)]`.
/// See `135-Dtn Nodes and Compiler Phases.md` and `108-Pin-Model Overhaul.md`.
#[proc_macro_derive(InputPins, attributes(pins))]
pub fn derive_input_pins(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let name = &input.ident;

    let Data::Struct(data) = &input.data else {
        return syn::Error::new_spanned(name, "InputPins can only be derived for structs")
            .to_compile_error()
            .into();
    };
    let Fields::Named(fields) = &data.fields else {
        return syn::Error::new_spanned(name, "InputPins requires named fields")
            .to_compile_error()
            .into();
    };

    let pin_fields: Vec<(&syn::Ident, PinShape)> = fields
        .named
        .iter()
        .filter_map(|field| Some((field.ident.as_ref()?, pin_shape(&field.ty)?)))
        .collect();

    // One push/extend per pin field, in declaration order. The shared/mutable
    // pair differs only in the reference, the cast, and the `Vec` iterator.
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

    let default_impl = if has_pins_flag(&input.attrs, "manual_default") {
        quote! {}
    } else {
        let field_defaults = fields.named.iter().map(|field| {
            let ident = &field.ident;
            match pin_shape(&field.ty) {
                // The pin is named after its field, so the two can't drift.
                Some(PinShape::One) => quote! {
                    #ident: ::compiler_backend::ir::InputPin::new(stringify!(#ident))
                },
                _ => quote! { #ident: ::core::default::Default::default() },
            }
        });
        quote! {
            impl ::core::default::Default for #name {
                fn default() -> Self {
                    Self { #( #field_defaults, )* }
                }
            }
        }
    };

    quote! {
        impl #name {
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
        }
        #default_impl
    }
    .into()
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

fn has_pins_flag(attrs: &[syn::Attribute], flag: &str) -> bool {
    attrs.iter().any(|attr| {
        if !attr.path().is_ident("pins") {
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
