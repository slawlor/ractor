// Copyright (c) Sean Lawlor
//
// This source code is licensed under both the MIT license found in the
// LICENSE-MIT file in the root directory of this source tree.

//! Code generation from parsed IR for `RactorClusterMessage`.
//!
//! Internal generated variables use `__` prefix to avoid collisions with
//! user-chosen field names in named (struct-style) variants.

use proc_macro2::{Span, TokenStream};
use proc_macro_crate::{crate_name, FoundCrate};
use quote::{format_ident, quote, ToTokens};
use syn::{AngleBracketedGenericArguments, Ident, Path};

use crate::ir::{FieldStyle, ParsedEnum, ParsedVariant, VariantKind};

/// Resolve the path to the `ractor` crate, respecting renamed dependencies.
pub(crate) fn resolve_ractor_path() -> Path {
    resolve_ractor_path_with(|| crate_name("ractor"))
}

fn resolve_ractor_path_with<E>(find_crate: impl FnOnce() -> Result<FoundCrate, E>) -> Path {
    match find_crate() {
        Ok(FoundCrate::Itself) => syn::parse_quote!(crate),
        Ok(FoundCrate::Name(name)) => {
            let sanitized = name.replace('-', "_");
            let crate_ident = match sanitized.as_str() {
                "crate" | "self" | "super" | "Self" => {
                    return syn::parse_quote!(::ractor);
                }
                _ => syn::parse_str::<syn::Ident>(&sanitized)
                    .unwrap_or_else(|_| syn::Ident::new_raw(&sanitized, Span::call_site())),
            };
            syn::parse_quote!(::#crate_ident)
        }
        Err(_) => syn::parse_quote!(::ractor),
    }
}

/// Generate the full `impl ractor::Message for ...` block from a parsed enum.
pub(crate) fn expand_cluster_message(parsed: &ParsedEnum) -> TokenStream {
    let ractor = resolve_ractor_path();
    let name = &parsed.ident;
    let (impl_generics, ty_generics, where_clause) = parsed.generics.split_for_impl();

    let serialized_variants: Vec<_> = parsed
        .variants
        .iter()
        .map(|v| gen_serialize_arm(&ractor, v))
        .collect();

    let casts: Vec<_> = parsed
        .variants
        .iter()
        .filter(|v| matches!(v.kind, VariantKind::Cast))
        .map(|v| gen_cast_deserialize_arm(&ractor, v))
        .collect();

    let calls: Vec<_> = parsed
        .variants
        .iter()
        .filter(|v| matches!(v.kind, VariantKind::Call { .. }))
        .map(|v| gen_call_deserialize_arm(&ractor, v))
        .collect();

    quote! {
        impl #impl_generics #ractor::Message for #name #ty_generics #where_clause {
            fn serializable() -> bool {
                // Network serializable message
                true
            }

            fn serialize(self) -> ::core::result::Result<#ractor::message::SerializedMessage, #ractor::message::BoxedDowncastErr> {
                use #ractor::BytesConvertable;
                match self {
                    #( #serialized_variants ),*
                }
            }

            fn deserialize(bytes: #ractor::message::SerializedMessage) -> ::core::result::Result<Self, #ractor::message::BoxedDowncastErr> {
                use #ractor::BytesConvertable;
                match bytes {
                    #ractor::message::SerializedMessage::Cast {variant: __variant, args: __args, metadata: __metadata} => {
                        match __variant.as_str() {
                            #(#casts,)*
                            _ => {
                                // unknown CAST type
                                ::core::result::Result::Err(#ractor::message::BoxedDowncastErr)
                            }
                        }
                    }
                    #ractor::message::SerializedMessage::Call {variant: __variant, args: __args, reply: __reply, metadata: __metadata} => {
                        match __variant.as_str() {
                            #(#calls,)*
                            _ => {
                                // unknown CALL type
                                ::core::result::Result::Err(#ractor::message::BoxedDowncastErr)
                            }
                        }
                    }
                    _ => {
                        // call-reply isn't supported here
                        ::core::result::Result::Err(#ractor::message::BoxedDowncastErr)
                    }
                }
            }
        }
    }
}

/// Build a full ordered list of identifiers by inserting `port_ident` at `port_index`
/// among the data field identifiers.
fn build_ordered_bindings(
    data_fields: &[(Ident, syn::Type)],
    port_ident: &Ident,
    port_index: usize,
) -> Vec<Ident> {
    let total = data_fields.len() + 1;
    let mut result = Vec::with_capacity(total);
    let mut data_idx = 0;
    for i in 0..total {
        if i == port_index {
            result.push(port_ident.clone());
        } else {
            result.push(data_fields[data_idx].0.clone());
            data_idx += 1;
        }
    }
    result
}

/// Generate a serialization match arm for one variant.
fn gen_serialize_arm(ractor: &Path, variant: &ParsedVariant) -> impl ToTokens {
    let name = &variant.ident;
    let variant_name = &variant.variant_tag;
    let fields = &variant.data_fields;

    match &variant.kind {
        VariantKind::Cast => {
            if fields.is_empty() {
                let pattern = match &variant.field_style {
                    FieldStyle::Tuple => quote! { Self::#name },
                    FieldStyle::Named => quote! { Self::#name {} },
                };
                quote! {
                    #pattern => {
                        ::core::result::Result::Ok(#ractor::message::SerializedMessage::Cast {
                            variant: #variant_name.to_string(),
                            args: ::std::vec::Vec::new(),
                            metadata: ::core::option::Option::None,
                        })
                    }
                }
            } else {
                let field_names: Vec<_> = fields.iter().map(|(a, _)| a).collect();
                let packed = fields
                    .iter()
                    .map(|(field, ty)| pack_args(ractor, field, ty));
                let pattern = match &variant.field_style {
                    FieldStyle::Tuple => quote! { Self::#name(#(#field_names),*) },
                    FieldStyle::Named => quote! { Self::#name { #(#field_names),* } },
                };
                quote! {
                    #pattern => {
                        let mut __data = ::std::vec::Vec::new();
                        #(#packed ;)*
                        ::core::result::Result::Ok(#ractor::message::SerializedMessage::Cast {
                            variant: #variant_name.to_string(),
                            args: __data,
                            metadata: ::core::option::Option::None,
                        })
                    }
                }
            }
        }
        VariantKind::Call {
            reply_port_generic_args,
            reply_port_field_name,
            reply_port_index,
        } => {
            let port = reply_port_field_name;
            let target_port = gen_serialize_port(ractor, port, reply_port_generic_args);

            let pattern = match &variant.field_style {
                FieldStyle::Tuple => {
                    let all = build_ordered_bindings(fields, port, *reply_port_index);
                    quote! { Self::#name(#(#all),*) }
                }
                FieldStyle::Named => {
                    let data_names: Vec<_> = fields.iter().map(|(a, _)| a).collect();
                    quote! { Self::#name { #(#data_names,)* #port } }
                }
            };

            if fields.is_empty() {
                quote! {
                    #pattern => {
                        let __target_port = #target_port;
                        ::core::result::Result::Ok(#ractor::message::SerializedMessage::Call {
                            variant: #variant_name.to_string(),
                            args: ::std::vec::Vec::new(),
                            reply: __target_port,
                            metadata: ::core::option::Option::None,
                        })
                    }
                }
            } else {
                let packed = fields
                    .iter()
                    .map(|(field, ty)| pack_args(ractor, field, ty));
                quote! {
                    #pattern => {
                        let mut __data = ::std::vec::Vec::new();
                        #(#packed;)*
                        let __target_port = #target_port;
                        ::core::result::Result::Ok(#ractor::message::SerializedMessage::Call {
                            variant: #variant_name.to_string(),
                            args: __data,
                            reply: __target_port,
                            metadata: ::core::option::Option::None,
                        })
                    }
                }
            }
        }
    }
}

/// Generate a deserialization match arm for a cast variant.
fn gen_cast_deserialize_arm(ractor: &Path, variant: &ParsedVariant) -> impl ToTokens {
    let name = &variant.ident;
    let variant_name = &variant.variant_tag;
    let fields = &variant.data_fields;

    if fields.is_empty() {
        let construct = match &variant.field_style {
            FieldStyle::Tuple => quote! { Self::#name },
            FieldStyle::Named => quote! { Self::#name {} },
        };
        quote! {
            #variant_name => {
                if __args.is_empty() {
                    ::core::result::Result::Ok(#construct)
                } else {
                    ::core::result::Result::Err(#ractor::message::BoxedDowncastErr)
                }
            }
        }
    } else {
        let field_names: Vec<_> = fields.iter().map(|(a, _)| a).collect();
        let unpacked = fields
            .iter()
            .map(|(field, ty)| unpack_arg(ractor, field, ty));
        let construct = match &variant.field_style {
            FieldStyle::Tuple => quote! { Self::#name(#(#field_names),*) },
            FieldStyle::Named => quote! { Self::#name { #(#field_names),* } },
        };
        quote! {
            #variant_name => {
                let mut __ptr = 0usize;
                #(#unpacked;)*
                if __ptr == __args.len() {
                    ::core::result::Result::Ok(#construct)
                } else {
                    ::core::result::Result::Err(#ractor::message::BoxedDowncastErr)
                }
            }
        }
    }
}

/// Generate a deserialization match arm for a call (RPC) variant.
fn gen_call_deserialize_arm(ractor: &Path, variant: &ParsedVariant) -> impl ToTokens {
    let name = &variant.ident;
    let variant_name = &variant.variant_tag;
    let fields = &variant.data_fields;

    let (reply_port_generic_args, reply_port_field_name, reply_port_index) = match &variant.kind {
        VariantKind::Call {
            reply_port_generic_args,
            reply_port_field_name,
            reply_port_index,
        } => (
            reply_port_generic_args,
            reply_port_field_name,
            *reply_port_index,
        ),
        VariantKind::Cast => unreachable!("gen_call_deserialize_arm called on cast variant"),
    };

    let target_port =
        gen_deserialize_port(ractor, &format_ident!("__reply"), reply_port_generic_args);

    let construct = match &variant.field_style {
        FieldStyle::Tuple => {
            let target_port_ident = format_ident!("__target_port");
            let all = build_ordered_bindings(fields, &target_port_ident, reply_port_index);
            quote! { Self::#name(#(#all),*) }
        }
        FieldStyle::Named => {
            let data_names: Vec<_> = fields.iter().map(|(a, _)| a).collect();
            let port_field = reply_port_field_name;
            quote! { Self::#name { #(#data_names,)* #port_field: __target_port } }
        }
    };

    if fields.is_empty() {
        quote! {
            #variant_name => {
                if __args.is_empty() {
                    let __target_port = #target_port;
                    ::core::result::Result::Ok(#construct)
                } else {
                    ::core::result::Result::Err(#ractor::message::BoxedDowncastErr)
                }
            }
        }
    } else {
        let unpacked = fields
            .iter()
            .map(|(field, ty)| unpack_arg(ractor, field, ty));
        quote! {
            #variant_name => {
                let mut __ptr = 0usize;
                #(#unpacked;)*
                if __ptr == __args.len() {
                    let __target_port = #target_port;
                    ::core::result::Result::Ok(#construct)
                } else {
                    ::core::result::Result::Err(#ractor::message::BoxedDowncastErr)
                }
            }
        }
    }
}

/// Generate per-field serialization code.
fn pack_args(ractor: &Path, field: &Ident, target_type: &syn::Type) -> impl ToTokens {
    quote! {
        {
            let __arg_data = <#target_type as #ractor::BytesConvertable>::into_bytes(#field);
            let __arg_len = <u64 as ::core::convert::TryFrom<usize>>::try_from(__arg_data.len())
                .map_err(|_| #ractor::message::BoxedDowncastErr)?
                .to_be_bytes();
            let __additional = ::core::mem::size_of::<u64>()
                .checked_add(__arg_data.len())
                .ok_or(#ractor::message::BoxedDowncastErr)?;
            __data
                .try_reserve(__additional)
                .map_err(|_| #ractor::message::BoxedDowncastErr)?;
            __data.extend(__arg_len);
            __data.extend(__arg_data);
        }
    }
}

/// Generate per-field deserialization code.
fn unpack_arg(ractor: &Path, field: &Ident, target_type: &syn::Type) -> impl ToTokens {
    quote! {
        let #field = {
            let __len_end = __ptr
                .checked_add(::core::mem::size_of::<u64>())
                .ok_or(#ractor::message::BoxedDowncastErr)?;
            let mut __len_bytes = [0u8; 8];
            let __encoded_len = __args
                .get(__ptr..__len_end)
                .ok_or(#ractor::message::BoxedDowncastErr)?;
            __len_bytes.copy_from_slice(__encoded_len);
            let __len = <usize as ::core::convert::TryFrom<u64>>::try_from(
                u64::from_be_bytes(__len_bytes)
            )
                .map_err(|_| #ractor::message::BoxedDowncastErr)?;

            let __data_end = __len_end
                .checked_add(__len)
                .ok_or(#ractor::message::BoxedDowncastErr)?;
            let __data_bytes = __args
                .get(__len_end..__data_end)
                .ok_or(#ractor::message::BoxedDowncastErr)?
                .to_vec();
            let __t_result = ::std::panic::catch_unwind(::std::panic::AssertUnwindSafe(|| {
                <#target_type as #ractor::BytesConvertable>::from_bytes(__data_bytes)
            }))
                .map_err(|_| #ractor::message::BoxedDowncastErr)?;
            __ptr = __data_end;
            __t_result
        };
    }
}

/// Generate reply port bridge: typed → binary (for serialization).
fn gen_serialize_port(
    ractor: &Path,
    the_port: &Ident,
    target_type: &AngleBracketedGenericArguments,
) -> impl ToTokens {
    let generic_args = &target_type.args;
    quote! {
        {
            let (__tx, __rx) = #ractor::concurrency::oneshot();
            let mut __port = #the_port;
            let __o_timeout = __port.get_timeout();
            #ractor::concurrency::spawn(async move {
                let __wait = async {
                    let mut __rx = __rx;
                    let __closed = __port.closed();
                    let mut __closed = ::core::pin::pin!(__closed);
                    ::core::future::poll_fn(|__cx| {
                        if let ::core::task::Poll::Ready(__res) =
                            ::core::future::Future::poll(::core::pin::Pin::new(&mut __rx), __cx)
                        {
                            return ::core::task::Poll::Ready(__res.ok());
                        }
                        if ::core::future::Future::poll(__closed.as_mut(), __cx).is_ready() {
                            return ::core::task::Poll::Ready(::core::option::Option::None);
                        }
                        ::core::task::Poll::Pending
                    })
                    .await
                };
                let __received = match __o_timeout {
                    ::core::option::Option::Some(__timeout) => {
                        match #ractor::concurrency::timeout(__timeout, __wait).await {
                            ::core::result::Result::Ok(__v) => __v,
                            ::core::result::Result::Err(_) => ::core::option::Option::None,
                        }
                    }
                    ::core::option::Option::None => __wait.await,
                };
                if let ::core::option::Option::Some(__result) = __received {
                    if let ::core::result::Result::Ok(__typed_result) = ::std::panic::catch_unwind(
                        ::std::panic::AssertUnwindSafe(|| {
                            <#generic_args as #ractor::BytesConvertable>::from_bytes(__result)
                        })
                    ) {
                        let _ = __port.send(__typed_result);
                    }
                }
            });
            if let ::core::option::Option::Some(__timeout) = __o_timeout {
                #ractor::RpcReplyPort::<_>::from((__tx, __timeout))
            } else {
                #ractor::RpcReplyPort::<_>::from(__tx)
            }
        }
    }
}

/// Generate reply port bridge: binary → typed (for deserialization).
fn gen_deserialize_port(
    ractor: &Path,
    the_port: &Ident,
    port_type: &AngleBracketedGenericArguments,
) -> impl ToTokens {
    let generic_args = &port_type.args;
    quote! {
        {
            let (__tx, __rx) = #ractor::concurrency::oneshot::#port_type();
            let mut __port = #the_port;
            let __o_timeout = __port.get_timeout();
            #ractor::concurrency::spawn(async move {
                let __wait = async {
                    let mut __rx = __rx;
                    let __closed = __port.closed();
                    let mut __closed = ::core::pin::pin!(__closed);
                    ::core::future::poll_fn(|__cx| {
                        if let ::core::task::Poll::Ready(__res) =
                            ::core::future::Future::poll(::core::pin::Pin::new(&mut __rx), __cx)
                        {
                            return ::core::task::Poll::Ready(__res.ok());
                        }
                        if ::core::future::Future::poll(__closed.as_mut(), __cx).is_ready() {
                            return ::core::task::Poll::Ready(::core::option::Option::None);
                        }
                        ::core::task::Poll::Pending
                    })
                    .await
                };
                let __received = match __o_timeout {
                    ::core::option::Option::Some(__timeout) => {
                        match #ractor::concurrency::timeout(__timeout, __wait).await {
                            ::core::result::Result::Ok(__v) => __v,
                            ::core::result::Result::Err(_) => ::core::option::Option::None,
                        }
                    }
                    ::core::option::Option::None => __wait.await,
                };
                if let ::core::option::Option::Some(__result) = __received {
                    if let ::core::result::Result::Ok(__bytes) = ::std::panic::catch_unwind(
                        ::std::panic::AssertUnwindSafe(|| {
                            <#generic_args as #ractor::BytesConvertable>::into_bytes(__result)
                        })
                    ) {
                        let _ = __port.send(__bytes);
                    }
                }
            });
            if let ::core::option::Option::Some(__timeout) = __o_timeout {
                #ractor::RpcReplyPort::<_>::from((__tx, __timeout))
            } else {
                #ractor::RpcReplyPort::<_>::from(__tx)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_renamed_and_keyword_ractor_paths() {
        let path = resolve_ractor_path_with(|| Ok::<_, ()>(FoundCrate::Name("my-ractor".into())));
        assert_eq!(path.to_token_stream().to_string(), ":: my_ractor");

        let kw = resolve_ractor_path_with(|| Ok::<_, ()>(FoundCrate::Name("match".into())));
        assert_eq!(kw.to_token_stream().to_string(), ":: r#match");

        let itself = resolve_ractor_path_with(|| Ok::<_, ()>(FoundCrate::Itself));
        assert_eq!(itself.to_token_stream().to_string(), "crate");

        let fallback = resolve_ractor_path_with(|| Err::<FoundCrate, _>(()));
        assert_eq!(fallback.to_token_stream().to_string(), ":: ractor");
    }
}
