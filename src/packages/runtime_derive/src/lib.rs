//! Derive macro for the `runtime` crate. Split out because proc-macro code
//! must live in its own `proc-macro = true` crate; the pin traits it
//! implements live in `runtime`.

use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::{Data, DeriveInput, parse_macro_input};

/// Registers a Rust enum as a graph pin type: emits its `Dty{Name}` pin marker
/// at the enum's definition site, plus the `WithDataType`/`PinKind` impls
/// (mapping to the erased `DataType::Enum`) and the `TypedValue` impl making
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
            const DATA_TYPE: ::runtime::operations::prelude::DataType =
                ::runtime::operations::prelude::DataType::Enum;
        }

        impl ::runtime::operations::prelude::PinKind for #marker {
            type Stored = ();
            fn data_type_of(_: &()) -> ::runtime::operations::prelude::DataType {
                ::runtime::operations::prelude::DataType::Enum
            }
            fn default_metadata(_: &()) -> ::core::option::Option<::values::prelude::ValueMetadata> {
                <#name as ::values::prelude::EnumValueBridge>::dropdown_metadata()
                    .map(::values::prelude::ValueMetadata::Enum)
            }
        }

        impl ::runtime::operations::prelude::TypedValue for #name {
            type DataType = #marker;
            fn into_value(self) -> ::values::prelude::Value {
                <#name as ::values::prelude::EnumValueBridge>::to_value(self)
            }
        }
    }
    .into()
}
