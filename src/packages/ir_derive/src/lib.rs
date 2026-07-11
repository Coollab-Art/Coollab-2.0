//! Derive macro for the IR node pin sub-structs in `compiler-backend`. Split out
//! because proc-macro code must live in its own `proc-macro = true` crate; the
//! `ir::InputPin`/`InputPinView` types it references live in `compiler-backend::ir`.

use proc_macro::TokenStream;
use quote::quote;
use syn::{Data, DeriveInput, Fields, parse_macro_input};

/// Derives the pin enumeration for a node's `input_pins` sub-struct - every field
/// is an `ir::InputPin<T>` with a `dtype` marker. Generates `views()`/`views_mut()`
/// (the `Vec<&dyn InputPinView>` pair a node's `IrNodeView` impl delegates to) plus
/// a `Default` that names each pin from its field identifier (`color: InputPin::new("color")`),
/// so the pin names can't drift from the fields. See `108-Pin-Model Overhaul.md`.
/// Opt out of the generated `Default` with a struct-level `#[pins(manual_default)]`.
#[proc_macro_derive(IrInputPins, attributes(pins))]
pub fn derive_ir_input_pins(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let name = &input.ident;

    let Data::Struct(data) = &input.data else {
        return syn::Error::new_spanned(name, "IrInputPins can only be derived for structs")
            .to_compile_error()
            .into();
    };
    let Fields::Named(fields) = &data.fields else {
        return syn::Error::new_spanned(name, "IrInputPins requires named fields")
            .to_compile_error()
            .into();
    };
    let field_names: Vec<_> = fields.named.iter().map(|f| &f.ident).collect();

    let default_impl = if has_pins_flag(&input.attrs, "manual_default") {
        quote! {}
    } else {
        quote! {
            impl ::core::default::Default for #name {
                fn default() -> Self {
                    Self {
                        #( #field_names: crate::ir::InputPin::new(stringify!(#field_names)), )*
                    }
                }
            }
        }
    };

    quote! {
        impl #name {
            pub fn views(&self) -> ::std::vec::Vec<&dyn crate::ir::InputPinView> {
                ::std::vec![ #( &self.#field_names as &dyn crate::ir::InputPinView, )* ]
            }
            pub fn views_mut(&mut self) -> ::std::vec::Vec<&mut dyn crate::ir::InputPinView> {
                ::std::vec![ #( &mut self.#field_names as &mut dyn crate::ir::InputPinView, )* ]
            }
        }
        #default_impl
    }
    .into()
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
