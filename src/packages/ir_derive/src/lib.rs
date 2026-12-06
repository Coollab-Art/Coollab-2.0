//! Derive macros for the HirNode model: `HirNode` (a HirNode's input-pin surface and pin
//! constructors) and `StaticOutputs` (a HirNode's fixed output set). Split into its own
//! crate because proc-macro code must live in a `proc-macro = true` crate; the
//! `InputPin`/`InputPinView` types they reference live in `compiler::pin` and the
//! `HirNode`/`StaticOutputs` traits in `compiler::hir_graph` (reached through
//! `::compiler`, which works inside that crate too via its
//! `extern crate self as compiler`).

use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::punctuated::Punctuated;
use syn::{Data, DeriveInput, Fields, GenericArgument, PathArguments, Type, parse_macro_input};

/// Generates everything a HirNode needs beyond its own `expand_into`: its whole
/// `HirNode` and `InputPinGroup` impls, plus the pin constructors that keep a
/// pin's name equal to its field identifier.
///
/// The `HirNode` impl comes from scanning the struct's own fields. Pin fields -
/// `InputPin<T>`, `Option<InputPin<T>>` and `Vec<InputPin<T>>` - become the pin
/// enumeration; a `label` field becomes `label()` and `set_label()`
/// (`Option<String>` derefs, a plain `String` is always `Some`, no field means
/// no label and a `set_label` that swallows it); `output_pin_specs()`
/// delegates to an inherent `output_pin_specs_impl(&self)`, which `impl_ir_node!`
/// supplies for a single-output atomic and a multi-output or composite HirNode
/// writes itself.
///
/// A `Vec` whose *elements* pair a pin with per-element config (a binding with
/// its `@group(N) @binding(M)`, a color target with its state) declares where the pin lives
/// with `#[hir_node(pin_in = "field")]` - an attribute because a proc macro only
/// sees this struct's tokens and cannot look inside the element type for the
/// `InputPin` field. Mind the failure mode: a pin-holding `Vec` *without* the
/// attribute is silently not a pin field (indistinguishable from a plain config
/// `Vec`), so its pins never enumerate - which the editor and `input_pin(name)`
/// experience as the pins not existing. See `149-Bind Group Slots on Pins.md`.
///
/// A field whose pins depend on its value - an enum, each variant its own
/// pins - is marked `#[hir_node(pin_group)]`, its type deriving
/// `InputPinGroup`; its pins are named where it builds them.
///
/// So that no pin name is ever written by hand, it also generates:
/// - a `Default` naming each plain pin from its field identifier
///   (`color: InputPin::new("color")`), for any HirNode that has such a pin - opt
///   out with `#[hir_node(no_default)]` when another field has no `Default` of its
///   own or wants a non-default value;
/// - a pin field marked `#[hir_node(inherited_role = <InheritedRole expression>)]`
///   plays that role in both, which its graph forwards (`HirGraph::add_node`);
/// - a pin field of a ValueType whose encoding has a choice (a colour, an
///   image, a time) is built by `InputPin::new_accepting` with its
///   `#[hir_node(encodings = <AcceptedEncodings expression>)]`, which it
///   cannot be built without: `InputPin::new` refuses such a ValueType. A CPU
///   op's pin takes `#[hir_node(cpu_value_encodings)]`, what a value of its
///   ValueType holds (`InputPin::new_accepting_cpu_value`); a pin generic over
///   its ValueType `#[hir_node(part_encodings = ..)]`
///   (`InputPin::new_accepting_parts`). A pin reading stored data, not a value
///   nor a function it composes, adds `#[hir_node(storage = <StorageFormats expression>)]`
///   (`InputPin::with_storage`), baked at the producer's own resolution, or at the size another
///   of its pins receives with `#[hir_node(resolution_from = <field>)]`
///   (`ResolutionSource::FromInput`), a field of an `InputPin<DtyImageSize>` or none compiles;
/// - a `<snake_case_name>_with_pins!` macro injecting those same initializers into
///   a struct literal, plus `None` for every optional pin, for exactly those
///   hand-written constructors: `hir_fft_with_pins!({ label: None, output_bin_count })`.
///   A pin typed at construction (`InputPin<TypedAtConstruction>`) is left to the
///   literal, which knows its type: `InputPin::new_typed`;
/// - a `set_<field>` per `Option<InputPin<T>>` field, which is the only way such a
///   pin comes into being - so those names are field identifiers too. Opt out
///   with `#[hir_node(no_setter)]` on the field, for a pin the HirNode creates
///   itself together with whatever makes it meaningful;
/// - a `DECLARED_PIN_NAMES` const listing those same field-named pins, for a HirNode
///   whose remaining pins are built from data and must not collide with them
///   (`HirFullscreenPass` and `HirMeshPass`, reflecting a shader's interface).
///
/// Its `callees()` gathers those of each field marked `#[hir_node(callees)]`, of a type
/// implementing `HoldsCallees`: a `Callee`, a state's spec, a HirNode it holds to expand into.
/// A field holding one unmarked leaves it unbuilt when its caller expands.
///
/// With `#[hir_node(op = OpX)]` on an atomic whose fields map one for one onto
/// `OpX`'s, but its label, which names the op (`OpOrigin`) - same names, a pin onto the generated pin of the same data type,
/// any other field onto a field of its own type - it also derives the HirNode's
/// `Lower`, so codegen needs nothing written for it, and a field added to one
/// side only fails to compile. A field only the compiler reads (the type of an
/// output, which the op does not carry) is marked `#[hir_node(ir_only)]` and
/// left out. A HirNode whose lowering has logic implements `Lower` by hand, in
/// `codegen/lower.rs`.
///
/// See `136-DataNode Derive.md`, `135-Dtn Nodes and Compiler Phases.md` and
/// `108-Pin-Model Overhaul.md`.
#[proc_macro_derive(HirNode, attributes(hir_node))]
pub fn derive_hir_node(input: TokenStream) -> TokenStream {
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

    let pin_fields: Vec<(&syn::Field, PinShape)> = fields
        .iter()
        .filter_map(|field| Some((field, field_pin_shape(field)?)))
        .collect();
    let injected_pins = with_pins_initializers(&pin_fields);
    let has_plain_pin = pin_fields
        .iter()
        .any(|(_, shape)| matches!(shape, PinShape::One));
    let declared_pin_names = declared_pin_names(&pin_fields);
    let pins = pin_enumeration(&pin_fields, Access::Shared);
    let pins_mut = pin_enumeration(&pin_fields, Access::Mutable);
    let setters = optional_pin_setters(fields);
    let resolution_sources = verify_resolution_sources(fields);
    let label = label_body(fields);
    let set_label = set_label_body(fields);
    let callee_fields: Vec<&syn::Ident> = fields
        .iter()
        .filter(|field| has_hir_node_flag(&field.attrs, "callees"))
        .filter_map(|field| field.ident.as_ref())
        .collect();
    let callees = if callee_fields.is_empty() {
        quote! { ::std::vec::Vec::new() }
    } else {
        quote! {
            let mut callees = ::std::vec::Vec::new();
            #( ::compiler::hir_graph::HoldsCallees::add_callees(&self.#callee_fields, &mut callees); )*
            callees
        }
    };
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();

    // Without a plain pin to name, the `Default` would be a field-wise
    // `Default::default()` - duplicating `#[derive(Default)]`, or failing on a field
    // that has none. The macro has the weaker requirement of anything to inject,
    // since an optional pin contributes its `None` without needing a `Default`.
    let generated_default = if !has_plain_pin || has_hir_node_flag(&input.attrs, "no_default") {
        quote! {}
    } else {
        generated_default(name, &input.generics, fields)
    };
    let with_pins_macro = if injected_pins.is_empty() {
        quote! {}
    } else {
        with_pins_macro(name, &injected_pins)
    };
    let lowering = match op_path(&input.attrs) {
        Ok(Some(op)) => lowering_impl(name, &input.generics, fields, &op),
        Ok(None) => quote! {},
        Err(error) => error.to_compile_error(),
    };

    quote! {
        impl #impl_generics #name #ty_generics #where_clause {
            /// The name of every pin the struct declares as a field of its own -
            /// plain and optional alike, since both are named after their field.
            /// `Vec` pins are absent: their names are computed per element, from
            /// data the HirNode only has at construction. So this is exactly the set
            /// a HirNode building data-driven pins must not collide with.
            pub const DECLARED_PIN_NAMES: &'static [&'static str] = &[#( #declared_pin_names ),*];

            /// Every input pin, in field-declaration order (feeds `InputPinGroup::input_pins`).
            pub(crate) fn input_pins_impl(&self) -> ::std::vec::Vec<&dyn ::compiler::pin::InputPinView> {
                let mut pins: ::std::vec::Vec<&dyn ::compiler::pin::InputPinView> = ::std::vec::Vec::new();
                #( #pins )*
                pins
            }
            /// Mutable counterpart of `input_pins_impl` (feeds `InputPinGroup::input_pins_mut`).
            pub(crate) fn input_pins_mut_impl(&mut self) -> ::std::vec::Vec<&mut dyn ::compiler::pin::InputPinView> {
                let mut pins: ::std::vec::Vec<&mut dyn ::compiler::pin::InputPinView> = ::std::vec::Vec::new();
                #( #pins_mut )*
                pins
            }
            #( #setters )*
        }
        #resolution_sources
        #generated_default
        #with_pins_macro
        #lowering
        impl #impl_generics ::compiler::pin::InputPinGroup for #name #ty_generics #where_clause {
            fn input_pins(&self) -> ::std::vec::Vec<&dyn ::compiler::pin::InputPinView> {
                self.input_pins_impl()
            }
            fn input_pins_mut(&mut self) -> ::std::vec::Vec<&mut dyn ::compiler::pin::InputPinView> {
                self.input_pins_mut_impl()
            }
        }
        impl #impl_generics ::compiler::hir_graph::HirNode for #name #ty_generics #where_clause {
            fn label(&self) -> ::core::option::Option<&str> {
                #label
            }
            fn set_label(&mut self, label: ::std::string::String) {
                #set_label
            }
            fn output_pin_specs(&self) -> ::std::vec::Vec<::compiler::pin::OutputPinSpec> {
                self.output_pin_specs_impl()
            }
            fn callees(&self) -> ::std::vec::Vec<::compiler::Callee> {
                #callees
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
    pin_fields: &[(&syn::Field, PinShape)],
    access: Access,
) -> Vec<proc_macro2::TokenStream> {
    let (reference, cast, vec_iter, group_pins) = match access {
        Access::Shared => (
            quote!(&),
            quote!(&dyn ::compiler::pin::InputPinView),
            quote!(iter),
            quote!(input_pins),
        ),
        Access::Mutable => (
            quote!(&mut),
            quote!(&mut dyn ::compiler::pin::InputPinView),
            quote!(iter_mut),
            quote!(input_pins_mut),
        ),
    };
    pin_fields
        .iter()
        .map(|(field, shape)| (&field.ident, shape))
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
            PinShape::ManyNested { pin_field } => quote! {
                pins.extend(self.#field.#vec_iter().map(|element| #reference element.#pin_field as #cast));
            },
            PinShape::Group => quote! {
                pins.extend(::compiler::pin::InputPinGroup::#group_pins(#reference self.#field));
            },
        })
        .collect()
}

/// What `_with_pins!` injects: each plain pin named from its field identifier, so the
/// two can't drift, and each optional pin as `None` - the only state one can start in,
/// since its `set_<field>` is the only way it comes into being. `Vec` pins are absent;
/// their contents come from the data the constructor is holding, and so is a pin typed at
/// construction, whose type only the constructor knows.
fn with_pins_initializers(pin_fields: &[(&syn::Field, PinShape)]) -> Vec<proc_macro2::TokenStream> {
    pin_fields
        .iter()
        .filter_map(|(field, shape)| match shape {
            PinShape::One if is_typed_at_construction(&field.ty) => None,
            PinShape::One => Some(plain_pin_initializer(field)),
            PinShape::Optional => {
                let ident = &field.ident;
                Some(quote! { #ident: ::core::option::Option::None })
            }
            PinShape::Many | PinShape::ManyNested { .. } | PinShape::Group => None,
        })
        .collect()
}

/// A plain pin's field initializer: named from its field identifier, playing
/// the role its `inherited_role` attribute gives, if any.
fn plain_pin_initializer(field: &syn::Field) -> proc_macro2::TokenStream {
    let ident = &field.ident;
    let pin = match fresh_pin(field) {
        Ok(pin) => pin,
        Err(error) => return error.to_compile_error(),
    };
    match hir_node_value(&field.attrs, "inherited_role") {
        Ok(Some(role)) => quote! { #ident: #pin.with_role(::slots::Role::Inherited(#role)) },
        Ok(None) => quote! { #ident: #pin },
        Err(error) => error.to_compile_error(),
    }
}

/// A fresh pin of `field`, named from its identifier, accepting what its
/// `encodings`, `part_encodings` or `cpu_value_encodings` attribute says, if
/// any, and requiring the storage its `storage` and `resolution_from` attributes say, if any.
fn fresh_pin(field: &syn::Field) -> syn::Result<proc_macro2::TokenStream> {
    let ident = &field.ident;
    let encodings = hir_node_value(&field.attrs, "encodings")?;
    let part_encodings = hir_node_value(&field.attrs, "part_encodings")?;
    let cpu_value_encodings = has_hir_node_flag(&field.attrs, "cpu_value_encodings");
    let pin = match (encodings, part_encodings, cpu_value_encodings) {
        (None, None, false) => quote! { ::compiler::pin::InputPin::new(stringify!(#ident)) },
        (Some(encodings), None, false) => {
            quote! { ::compiler::pin::InputPin::new_accepting(stringify!(#ident), #encodings) }
        }
        (None, Some(encodings), false) => {
            quote! { ::compiler::pin::InputPin::new_accepting_parts(stringify!(#ident), #encodings) }
        }
        (None, None, true) => {
            quote! { ::compiler::pin::InputPin::new_accepting_cpu_value(stringify!(#ident)) }
        }
        _ => {
            return Err(syn::Error::new_spanned(
                field,
                "a pin takes one of `encodings`, `part_encodings` and `cpu_value_encodings`",
            ));
        }
    };
    let resolution = match resolution_from(field)? {
        Some(source) => quote! {
            ::slots::ResolutionSource::FromInput(::slots::SlotId::normalized_from(stringify!(#source)))
        },
        None => quote! { ::slots::ResolutionSource::Native },
    };
    Ok(match hir_node_value(&field.attrs, "storage")? {
        Some(formats) => quote! {
            #pin.with_storage(::slots::StorageRequirement::new(#formats, #resolution))
        },
        None => pin,
    })
}

/// The field a pin's `#[hir_node(resolution_from = <field>)]` names, if any.
fn resolution_from(field: &syn::Field) -> syn::Result<Option<syn::Ident>> {
    let Some(source) = hir_node_value(&field.attrs, "resolution_from")? else {
        return Ok(None);
    };
    match &source {
        syn::Expr::Path(path) if path.path.get_ident().is_some() => {
            Ok(path.path.get_ident().cloned())
        }
        _ => Err(syn::Error::new_spanned(
            source,
            "`resolution_from` names a field of the HirNode",
        )),
    }
}

/// A compile error for each pin whose `resolution_from` names no field of an
/// `InputPin<DtyImageSize>` (or an `Option` of one), or which requires no storage: a bake
/// could not find the size it is told to take.
fn verify_resolution_sources(
    fields: &Punctuated<syn::Field, syn::token::Comma>,
) -> proc_macro2::TokenStream {
    let mut errors = proc_macro2::TokenStream::new();
    for field in fields {
        let source = match resolution_from(field) {
            Ok(Some(source)) => source,
            Ok(None) => continue,
            Err(error) => {
                errors.extend(error.to_compile_error());
                continue;
            }
        };
        if !matches!(hir_node_value(&field.attrs, "storage"), Ok(Some(_))) {
            errors.extend(
                syn::Error::new_spanned(&source, "`resolution_from` goes with a `storage`")
                    .to_compile_error(),
            );
        }
        let is_image_size = (fields.iter())
            .find(|sibling| sibling.ident.as_ref() == Some(&source))
            .is_some_and(|sibling| is_image_size_pin(&sibling.ty));
        if !is_image_size {
            errors.extend(
                syn::Error::new_spanned(
                    &source,
                    "`resolution_from` names no field of an `InputPin<DtyImageSize>`",
                )
                .to_compile_error(),
            );
        }
    }
    errors
}

/// An `InputPin<DtyImageSize>`, or an `Option` of one.
fn is_image_size_pin(ty: &Type) -> bool {
    let pin = match pin_shape(ty) {
        Some(PinShape::One) => Some(ty),
        Some(PinShape::Optional) => inner_generic_argument(ty),
        Some(PinShape::Many | PinShape::ManyNested { .. } | PinShape::Group) | None => None,
    };
    pin.and_then(inner_generic_argument)
        .and_then(last_segment_ident)
        .as_deref()
        == Some("DtyImageSize")
}

/// The expression of a `#[hir_node(<name> = ..)]` attribute, if present.
fn hir_node_value(attrs: &[syn::Attribute], name: &str) -> syn::Result<Option<syn::Expr>> {
    attribute_value(attrs, "hir_node", name)
}

/// The expression of a `#[<attribute>(<name> = ..)]` attribute, if present;
/// its other keys skipped.
fn attribute_value(
    attrs: &[syn::Attribute],
    attribute: &str,
    name: &str,
) -> syn::Result<Option<syn::Expr>> {
    let mut found = None;
    for attr in attrs {
        if !attr.path().is_ident(attribute) {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident(name) {
                found = Some(meta.value()?.parse()?);
            } else if meta.input.peek(syn::Token![=]) {
                // Another flag's value (`pin_in = ".."`): skip it.
                let _: syn::Expr = meta.value()?.parse()?;
            }
            Ok(())
        })?;
    }
    Ok(found)
}

/// The field identifier of every pin named after one, for `DECLARED_PIN_NAMES`.
fn declared_pin_names(pin_fields: &[(&syn::Field, PinShape)]) -> Vec<proc_macro2::TokenStream> {
    pin_fields
        .iter()
        .filter(|(_, shape)| matches!(shape, PinShape::One | PinShape::Optional))
        .map(|(field, _)| {
            let ident = &field.ident;
            quote! { stringify!(#ident) }
        })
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
            Some(PinShape::One) => plain_pin_initializer(field),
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
            // The HirNode brings this pin into being itself, alongside whatever
            // makes it meaningful - a free setter would let the two desync.
            if has_hir_node_flag(&field.attrs, "no_setter") {
                return None;
            }
            let inner = optional_pin_inner_type(&field.ty)?;
            let pin = match fresh_pin(field) {
                Ok(pin) => pin,
                Err(error) => return Some(error.to_compile_error()),
            };
            let setter = format_ident!("set_{}", ident);
            let doc = format!(
                "Adds the `{ident}` pin, wired to `producer`. While it is absent the \
                 pin does not exist and the fallback applies."
            );
            Some(quote! {
                #[doc = #doc]
                pub fn #setter<P: ::compiler::pin::ConnectInto<#inner>>(
                    &mut self,
                    producer: P,
                ) -> P::Output {
                    let mut pin = #pin;
                    let result = pin.connect(producer);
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
        #[allow(
            unused_macros,
            reason = "generated for every node, but only the nodes some code builds with explicit pins use it"
        )]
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

/// The `OpX` of a `#[hir_node(op = OpX)]` attribute, if present.
fn op_path(attrs: &[syn::Attribute]) -> syn::Result<Option<syn::Path>> {
    match hir_node_value(attrs, "op")? {
        None => Ok(None),
        Some(syn::Expr::Path(op)) => Ok(Some(op.path)),
        Some(other) => Err(syn::Error::new_spanned(other, "expected `op = OpX`")),
    }
}

/// `Lower` for a HirNode mapping field for field onto `op`: each pin lowered to
/// the op's pin of the same name, every other field but its label - which
/// becomes the op's origin - cloned into it. A field
/// the two do not share, or share with different types, is a compile error.
/// The `Operation` variant is the op's name without its `Op` prefix.
fn lowering_impl(
    name: &syn::Ident,
    generics: &syn::Generics,
    fields: &Punctuated<syn::Field, syn::token::Comma>,
    op: &syn::Path,
) -> proc_macro2::TokenStream {
    let Some(variant) = op.segments.last().and_then(|segment| {
        let variant = segment.ident.to_string().strip_prefix("Op")?.to_owned();
        Some(format_ident!("{}", variant))
    }) else {
        return syn::Error::new_spanned(op, "the op's name must start with `Op`")
            .to_compile_error();
    };
    let mut initializers = Vec::new();
    for field in fields {
        let Some(ident) = &field.ident else { continue };
        // Its label names the op (`OpOrigin`), not one of its fields.
        if has_hir_node_flag(&field.attrs, "ir_only") || ident == "label" {
            continue;
        }
        let value = match field_pin_shape(field) {
            Some(PinShape::One) => quote! { codegen.lower_pin(&self.#ident)? },
            Some(PinShape::Optional) => quote! { codegen.lower_optional_pin(&self.#ident)? },
            Some(PinShape::Many) => quote! { codegen.lower_pins(&self.#ident)? },
            Some(PinShape::ManyNested { .. } | PinShape::Group) => {
                return syn::Error::new_spanned(
                    field,
                    "a node with `pin_in` or `pin_group` pins has logic of its own: implement `Lower` by hand",
                )
                .to_compile_error();
            }
            None => quote! { ::core::clone::Clone::clone(&self.#ident) },
        };
        initializers.push(quote! { #ident: #value });
    }
    let (impl_generics, ty_generics, where_clause) = generics.split_for_impl();
    quote! {
        impl #impl_generics ::compiler::ir::Lower for #name #ty_generics #where_clause {
            fn lowers_to(&self) -> ::compiler::ir::LowersTo {
                ::compiler::ir::LowersTo::Operation
            }
            fn lower(
                &self,
                codegen: &mut ::compiler::ir::Codegen<'_>,
            ) -> ::utils::Result<::compiler::ir::GeneratedNode> {
                let operation = #op { #( #initializers, )* };
                let origin = ::runtime::operations::prelude::OpOrigin {
                    label: ::compiler::hir_graph::HirNode::label(self)
                        .map(::std::borrow::ToOwned::to_owned),
                };
                ::core::result::Result::Ok(codegen.add_operation(
                    ::runtime::operations::prelude::Operation::#variant(operation),
                    origin,
                ))
            }
        }
    }
}

/// `HirNode::label`'s body, from the `label` field's type: an `Option<String>`
/// derefs, a plain `String` is always `Some`, and a HirNode without the field has
/// no label.
fn label_body(fields: &Punctuated<syn::Field, syn::token::Comma>) -> proc_macro2::TokenStream {
    match label_is_optional(fields) {
        Some(true) => quote! { self.label.as_deref() },
        Some(false) => quote! { ::core::option::Option::Some(&self.label) },
        None => quote! { ::core::option::Option::None },
    }
}

/// `HirNode::set_label`'s body, mirroring `label_body`. A HirNode without the
/// field swallows the label rather than refusing it: it has no identity to
/// name, so there is nothing for a caller to do differently.
fn set_label_body(fields: &Punctuated<syn::Field, syn::token::Comma>) -> proc_macro2::TokenStream {
    match label_is_optional(fields) {
        Some(true) => quote! { self.label = ::core::option::Option::Some(label); },
        Some(false) => quote! { self.label = label; },
        None => quote! { let _ = label; },
    }
}

/// Whether the `label` field is an `Option`, `None` when there is no such field.
fn label_is_optional(fields: &Punctuated<syn::Field, syn::token::Comma>) -> Option<bool> {
    let label = fields
        .iter()
        .find(|field| field.ident.as_ref().is_some_and(|ident| ident == "label"))?;
    Some(last_segment_ident(&label.ty).as_deref() == Some("Option"))
}

/// Generates the three impls a HirNode's fixed output set needs - `StaticOutputs`,
/// `ErasedOutputs` and `AddressedOutputs` - from the struct's fields alone, so a
/// name, a data type and an output slot are each declared exactly once: the
/// field's identifier, its type, its position. Every field must be an
/// `OutputPin<Dty*>` (anything implementing `StaticOutputPin`).
///
/// Field naming matches `HirNode`'s input pins: the pin's name *is* the field
/// identifier, so the two can never drift. A field of a ValueType whose encoding has
/// a choice declares what it produces with `#[output(encoding = <ProducedEncoding
/// expression>)]`, stored data with its format (`ProducedEncoding::stored`).
/// Reach these through
/// `impl_ir_node!`'s multi-output form for an atomic HirNode; a composite with a
/// fixed output set derives this and builds the struct itself in `expand_into`.
///
/// See `142-Typed Multi-Output Nodes.md`.
#[proc_macro_derive(StaticOutputs, attributes(output))]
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
        let produces = match attribute_value(&field.attrs, "output", "encoding") {
            Ok(Some(encoding)) => quote! { .producing(#encoding) },
            Ok(None) => quote! {},
            Err(error) => return error.to_compile_error().into(),
        };
        descriptors.push(quote! {
            ::compiler::pin::OutputPinSpec::new(
                stringify!(#ident),
                <#ty as ::compiler::pin::StaticOutputPin>::data_type(),
            )
            #produces
        });
        addressed_fields.push(quote! {
            #ident: <#ty as ::compiler::pin::StaticOutputPin>::at(
                ::compiler::pin::OutputPinAddress { node, output: #output },
            )
        });
        erased.push(quote! {
            (
                stringify!(#ident).to_owned(),
                ::compiler::pin::IntoOutputPin::into_output_pin(self.#ident),
            )
        });
    }

    quote! {
        impl ::compiler::hir_graph::StaticOutputs for #name {
            fn descriptors() -> ::std::vec::Vec<::compiler::pin::OutputPinSpec> {
                ::std::vec![#( #descriptors ),*]
            }
            fn at_node(node: ::compiler::pin::NodeIndex) -> Self {
                Self { #( #addressed_fields, )* }
            }
        }

        impl ::compiler::hir_graph::ErasedOutputs for #name {
            fn erase(self) -> ::utils::Result<::compiler::pin::OutputPins> {
                ::core::result::Result::Ok(
                    ::compiler::pin::OutputPins::new(::std::vec![#( #erased ),*]),
                )
            }
        }

        /// Generic over the HirNode: rebuilding the handle needs only the address,
        /// since every output sits at a slot of the one HirNode.
        impl<N> ::compiler::hir_graph::AddressedOutputs<N> for #name {
            type Handle = Self;
            fn at_address(
                index: ::compiler::pin::NodeIndex,
                _node: &N,
            ) -> Self::Handle {
                <Self as ::compiler::hir_graph::StaticOutputs>::at_node(index)
            }
        }
    }
    .into()
}

/// Implements `InputPinGroup` for an enum: each variant's pins are its
/// `InputPin` and `Option<InputPin>` fields, in declaration order; its other
/// fields are config, but a field of another pin shape is refused, rather
/// than silently not enumerated.
#[proc_macro_derive(InputPinGroup)]
pub fn derive_input_pin_group(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let name = &input.ident;
    let Data::Enum(data) = &input.data else {
        return syn::Error::new_spanned(name, "this derive only applies to enums")
            .to_compile_error()
            .into();
    };
    let arms = |cast: proc_macro2::TokenStream| -> Vec<proc_macro2::TokenStream> {
        data.variants
            .iter()
            .map(|variant| {
                let variant_name = &variant.ident;
                let mut pins: Vec<&syn::Ident> = Vec::new();
                let mut items: Vec<proc_macro2::TokenStream> = Vec::new();
                for field in &variant.fields {
                    let Some(pin) = field.ident.as_ref() else {
                        continue;
                    };
                    match field_pin_shape(field) {
                        Some(PinShape::One) => {
                            pins.push(pin);
                            items.push(quote!(::std::iter::once(#pin as #cast)));
                        }
                        Some(PinShape::Optional) => {
                            pins.push(pin);
                            items.push(quote!(#pin.into_iter().map(|pin| pin as #cast)));
                        }
                        Some(_) => {
                            return syn::Error::new_spanned(
                                field,
                                "a pin group takes `InputPin` and `Option<InputPin>` fields only",
                            )
                            .to_compile_error();
                        }
                        None => {}
                    }
                }
                match &variant.fields {
                    Fields::Named(_) => quote! {
                        Self::#variant_name { #( #pins, )* .. } => ::std::iter::empty::<#cast>()
                            #( .chain(#items) )*
                            .collect(),
                    },
                    Fields::Unit => quote! {
                        Self::#variant_name => ::std::vec::Vec::new(),
                    },
                    Fields::Unnamed(_) => syn::Error::new_spanned(
                        variant,
                        "this derive requires named fields or none",
                    )
                    .to_compile_error(),
                }
            })
            .collect()
    };
    let shared = arms(quote!(&dyn ::compiler::pin::InputPinView));
    let mutable = arms(quote!(&mut dyn ::compiler::pin::InputPinView));
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    quote! {
        impl #impl_generics ::compiler::pin::InputPinGroup for #name #ty_generics #where_clause {
            fn input_pins(&self) -> ::std::vec::Vec<&dyn ::compiler::pin::InputPinView> {
                match self { #( #shared )* }
            }
            fn input_pins_mut(&mut self) -> ::std::vec::Vec<&mut dyn ::compiler::pin::InputPinView> {
                match self { #( #mutable )* }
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
    /// A `Vec` of elements each pairing a pin with per-element config; `pin_field`
    /// is the element field holding the `InputPin`, named by
    /// `#[hir_node(pin_in = "...")]` (the macro can't see the element type's fields).
    ManyNested {
        pin_field: syn::Ident,
    },
    /// A value holding pins of its own, marked `#[hir_node(pin_group)]`,
    /// whose type implements `InputPinGroup`.
    Group,
}

/// `pin_shape` plus the field's attributes: `pin_in` and `pin_group` override
/// the type-shape scan, since a `Vec<Element>` or an enum is otherwise
/// indistinguishable from plain config.
fn field_pin_shape(field: &syn::Field) -> Option<PinShape> {
    if let Some(pin_field) = nested_pin_field(&field.attrs) {
        return Some(PinShape::ManyNested { pin_field });
    }
    if has_hir_node_flag(&field.attrs, "pin_group") {
        return Some(PinShape::Group);
    }
    pin_shape(&field.ty)
}

fn pin_shape(ty: &Type) -> Option<PinShape> {
    match last_segment_ident(ty)?.as_str() {
        "InputPin" => Some(PinShape::One),
        "Option" if inner_type_is_pin(ty) => Some(PinShape::Optional),
        "Vec" if inner_type_is_pin(ty) => Some(PinShape::Many),
        _ => None,
    }
}

/// The `pin_in = "field"` value of a `#[hir_node(..)]` attribute, if present.
fn nested_pin_field(attrs: &[syn::Attribute]) -> Option<syn::Ident> {
    let mut found = None;
    for attr in attrs {
        if !attr.path().is_ident("hir_node") {
            continue;
        }
        let _ = attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("pin_in") {
                let value: syn::LitStr = meta.value()?.parse()?;
                found = Some(format_ident!("{}", value.value()));
            }
            Ok(())
        });
    }
    found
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

/// An `InputPin<TypedAtConstruction>`.
fn is_typed_at_construction(ty: &Type) -> bool {
    inner_generic_argument(ty)
        .and_then(last_segment_ident)
        .as_deref()
        == Some("TypedAtConstruction")
}

/// Whether a `Vec<_>` / `Option<_>` wraps an `InputPin`.
fn inner_type_is_pin(ty: &Type) -> bool {
    inner_generic_argument(ty)
        .and_then(last_segment_ident)
        .as_deref()
        == Some("InputPin")
}

fn has_hir_node_flag(attrs: &[syn::Attribute], flag: &str) -> bool {
    attrs.iter().any(|attr| {
        if !attr.path().is_ident("hir_node") {
            return false;
        }
        let mut found = false;
        let _ = attr.parse_nested_meta(|meta| {
            if meta.path.is_ident(flag) {
                found = true;
            } else if meta.input.peek(syn::Token![=]) {
                // Another flag's value (`op = OpX`): skip it, or the flags
                // after it go unread.
                let _: syn::Expr = meta.value()?.parse()?;
            }
            Ok(())
        });
        found
    })
}

/// `HirFlatColorImage` -> `hir_flat_color_image`, for the generated macro's name.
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
