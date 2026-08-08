//! Derive macros for the node model: `DataNode` (a node's input-pin surface and pin
//! constructors) and `StaticOutputs` (a node's fixed output set). Split into its own
//! crate because proc-macro code must live in a `proc-macro = true` crate; the
//! `ir::InputPin`/`InputPinView` types they reference live in `compiler-backend::ir`
//! (reached through `::compiler_backend`, which works inside that crate too via
//! its `extern crate self as compiler_backend`).

use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::punctuated::Punctuated;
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
///   a struct literal, plus `None` for every optional pin, for exactly those
///   hand-written constructors: `dtn_fft_with_pins!({ label: None, output_sample_count })`;
/// - a `set_<field>` per `Option<InputPin<T>>` field, which is the only way such a
///   pin comes into being - so those names are field identifiers too;
/// - a `DECLARED_PIN_NAMES` const listing those same field-named pins, for a node
///   whose remaining pins are built from data and must not collide with them
///   (`DtnFullscreenPass` and `DtnGeometryPass`, reflecting a shader's interface).
///
/// See `136-DataNode Derive.md`, `135-Dtn Nodes and Compiler Phases.md` and
/// `108-Pin-Model Overhaul.md`.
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
    let no_fields = Punctuated::new();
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
    let injected_pins = with_pins_initializers(&pin_fields);
    let has_plain_pin = pin_fields
        .iter()
        .any(|(_, shape)| matches!(shape, PinShape::One));
    let declared_pin_names = declared_pin_names(&pin_fields);
    let pins = pin_enumeration(&pin_fields, Access::Shared);
    let pins_mut = pin_enumeration(&pin_fields, Access::Mutable);
    let setters = optional_pin_setters(fields);
    let label = label_body(fields);
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();

    // Without a plain pin to name, the `Default` would be a field-wise
    // `Default::default()` - duplicating `#[derive(Default)]`, or failing on a field
    // that has none. The macro has the weaker requirement of anything to inject,
    // since an optional pin contributes its `None` without needing a `Default`.
    let generated_default = if !has_plain_pin || has_data_node_flag(&input.attrs, "no_default") {
        quote! {}
    } else {
        generated_default(name, &input.generics, fields)
    };
    let with_pins_macro = if injected_pins.is_empty() {
        quote! {}
    } else {
        with_pins_macro(name, &injected_pins)
    };

    quote! {
        impl #impl_generics #name #ty_generics #where_clause {
            /// The name of every pin the struct declares as a field of its own -
            /// plain and optional alike, since both are named after their field.
            /// `Vec` pins are absent: their names are computed per element, from
            /// data the node only has at construction. So this is exactly the set
            /// a node building data-driven pins must not collide with.
            pub const DECLARED_PIN_NAMES: &'static [&'static str] = &[#( #declared_pin_names ),*];

            /// Every input pin, in field-declaration order (feeds `DataNode::input_pins`).
            pub(crate) fn input_pins_impl(&self) -> ::std::vec::Vec<&dyn ::compiler_backend::ir::InputPinView> {
                let mut pins: ::std::vec::Vec<&dyn ::compiler_backend::ir::InputPinView> = ::std::vec::Vec::new();
                #( #pins )*
                pins
            }
            /// Mutable counterpart of `input_pins_impl` (feeds `DataNode::input_pins_mut`).
            pub(crate) fn input_pins_mut_impl(&mut self) -> ::std::vec::Vec<&mut dyn ::compiler_backend::ir::InputPinView> {
                let mut pins: ::std::vec::Vec<&mut dyn ::compiler_backend::ir::InputPinView> = ::std::vec::Vec::new();
                #( #pins_mut )*
                pins
            }
            #( #setters )*
        }
        #generated_default
        #with_pins_macro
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
    .into()
}

/// Whether the enumeration being generated hands out shared or mutable pin views -
/// the two bodies differ only in the reference, the cast, and the `Vec` iterator.
enum Access {
    Shared,
    Mutable,
}

/// One push/extend per pin field, in declaration order.
fn pin_enumeration(
    pin_fields: &[(&syn::Ident, PinShape)],
    access: Access,
) -> Vec<proc_macro2::TokenStream> {
    let (reference, cast, vec_iter) = match access {
        Access::Shared => (
            quote!(&),
            quote!(&dyn ::compiler_backend::ir::InputPinView),
            quote!(iter),
        ),
        Access::Mutable => (
            quote!(&mut),
            quote!(&mut dyn ::compiler_backend::ir::InputPinView),
            quote!(iter_mut),
        ),
    };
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
}

/// What `_with_pins!` injects: each plain pin named from its field identifier, so the
/// two can't drift, and each optional pin as `None` - the only state one can start in,
/// since its `set_<field>` is the only way it comes into being. `Vec` pins are absent;
/// their contents come from the data the constructor is holding.
fn with_pins_initializers(pin_fields: &[(&syn::Ident, PinShape)]) -> Vec<proc_macro2::TokenStream> {
    pin_fields
        .iter()
        .filter_map(|(field, shape)| match shape {
            PinShape::One => {
                Some(quote! { #field: ::compiler_backend::ir::InputPin::new(stringify!(#field)) })
            }
            PinShape::Optional => Some(quote! { #field: ::core::option::Option::None }),
            PinShape::Many => None,
        })
        .collect()
}

/// The field identifier of every pin named after one, for `DECLARED_PIN_NAMES`.
fn declared_pin_names(pin_fields: &[(&syn::Ident, PinShape)]) -> Vec<proc_macro2::TokenStream> {
    pin_fields
        .iter()
        .filter(|(_, shape)| !matches!(shape, PinShape::Many))
        .map(|(field, _)| quote! { stringify!(#field) })
        .collect()
}

/// A `Default` naming every plain pin from its field identifier; every other field
/// takes its own `Default`.
fn generated_default(
    name: &syn::Ident,
    generics: &syn::Generics,
    fields: &Punctuated<syn::Field, syn::token::Comma>,
) -> proc_macro2::TokenStream {
    let (impl_generics, ty_generics, where_clause) = generics.split_for_impl();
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
}

/// One `set_<field>` per optional pin - the only way such a pin comes into
/// existence, so its name is the field identifier here too.
fn optional_pin_setters(
    fields: &Punctuated<syn::Field, syn::token::Comma>,
) -> Vec<proc_macro2::TokenStream> {
    fields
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
        .collect()
}

/// Injects the named pins into a struct literal whose other fields the caller
/// writes. The given tokens are splatted verbatim - so field-init shorthand and
/// arbitrary expressions both work - and the injected fields go first, so a
/// trailing comma in the caller's list is optional either way.
fn with_pins_macro(
    name: &syn::Ident,
    named_pins: &[proc_macro2::TokenStream],
) -> proc_macro2::TokenStream {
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
}

/// `DataNode::label`'s body, from the `label` field's type: an `Option<String>`
/// derefs, a plain `String` is always `Some`, and a node without the field has
/// no label.
fn label_body(fields: &Punctuated<syn::Field, syn::token::Comma>) -> proc_macro2::TokenStream {
    let label = fields
        .iter()
        .find(|field| field.ident.as_ref().is_some_and(|ident| ident == "label"));
    match label.map(|field| last_segment_ident(&field.ty).as_deref() == Some("Option")) {
        Some(true) => quote! { self.label.as_deref() },
        Some(false) => quote! { ::core::option::Option::Some(&self.label) },
        None => quote! { ::core::option::Option::None },
    }
}

/// Generates the three impls a node's fixed output set needs - `StaticOutputs`,
/// `ErasedOutputs` and `AddressedOutputs` - from the struct's fields alone, so a
/// name, a data type and an output slot are each declared exactly once: the
/// field's identifier, its type, its position. Every field must be an
/// `OutputPin<Dty*>` (anything implementing `StaticOutputPin`).
///
/// Field naming matches `DataNode`'s input pins: the pin's name *is* the field
/// identifier, so the two can never drift. Reach these through
/// `impl_ir_node!`'s multi-output form for an atomic node; a composite with a
/// fixed output set derives this and builds the struct itself in `expand_into`.
///
/// See `142-Typed Multi-Output Nodes.md`.
#[proc_macro_derive(StaticOutputs)]
pub fn derive_static_outputs(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let name = &input.ident;

    let Data::Struct(data) = &input.data else {
        return syn::Error::new_spanned(name, "this derive only applies to structs")
            .to_compile_error()
            .into();
    };
    let Fields::Named(fields) = &data.fields else {
        return syn::Error::new_spanned(name, "this derive requires named fields")
            .to_compile_error()
            .into();
    };
    // Nothing needs a generic outputs struct yet, and supporting one means
    // merging the struct's parameters with `AddressedOutputs`' own `N`.
    if !input.generics.params.is_empty() {
        return syn::Error::new_spanned(&input.generics, "a generic outputs struct is unsupported")
            .to_compile_error()
            .into();
    }

    let mut descriptors = Vec::new();
    let mut addressed_fields = Vec::new();
    let mut erased = Vec::new();
    for (output, field) in fields.named.iter().enumerate() {
        let ident = &field.ident;
        let ty = &field.ty;
        descriptors.push(quote! {
            ::compiler_backend::ir::OutputPinSpec::new(
                stringify!(#ident),
                <#ty as ::compiler_backend::ir::StaticOutputPin>::DATA_TYPE,
            )
        });
        addressed_fields.push(quote! {
            #ident: <#ty as ::compiler_backend::ir::StaticOutputPin>::at(
                ::compiler_backend::ir::OutputPinAddress { node, output: #output },
            )
        });
        erased.push(quote! {
            (
                stringify!(#ident).to_owned(),
                ::compiler_backend::ir::IntoOutputPin::into_output_pin(self.#ident),
            )
        });
    }

    quote! {
        impl ::compiler_backend::ir::StaticOutputs for #name {
            fn descriptors() -> ::std::vec::Vec<::compiler_backend::ir::OutputPinSpec> {
                ::std::vec![#( #descriptors ),*]
            }
            fn at_node(node: ::compiler_backend::ir::NodeIndex) -> Self {
                Self { #( #addressed_fields, )* }
            }
        }

        impl ::compiler_backend::ir::ErasedOutputs for #name {
            fn erase(self) -> ::utils::Result<::compiler_backend::ir::OutputPins> {
                ::core::result::Result::Ok(
                    ::compiler_backend::ir::OutputPins::new(::std::vec![#( #erased ),*]),
                )
            }
        }

        /// Generic over the node: rebuilding the handle needs only the address,
        /// since every output sits at a slot of the one node.
        impl<N> ::compiler_backend::ir::AddressedOutputs<N> for #name {
            type Handle = Self;
            fn at_address(
                index: ::compiler_backend::ir::NodeIndex,
                _node: &N,
            ) -> Self::Handle {
                <Self as ::compiler_backend::ir::StaticOutputs>::at_node(index)
            }
        }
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
