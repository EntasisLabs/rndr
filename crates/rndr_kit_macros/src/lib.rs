//! `#[view]`: write a tree the way it looks, in ordinary Rust syntax.
//!
//! Use it through `rndr_kit`, which documents the elements.
#![deny(missing_docs)]

mod lower;
mod props;
mod text;

use proc_macro2::TokenStream;
use quote::{quote, ToTokens};
use syn::{GenericArgument, ItemFn, PathArguments, ReturnType, Type};

/// Describe a view: `fn name(..) -> View<Action>` whose body ends in an element.
///
/// - Containers use braces: `Column { gap: 8, title: Text("Hi") }`. A field is
///   a prop when the element has one by that name, and a named child otherwise.
/// - Leaves use a call: `Button("Save", on_press = Save)`. The first argument
///   is the text; the rest are `prop = value`.
/// - `if`, `match` and `for` go where a child does. An `if` with no `else`
///   shows nothing. Every row of a `for` has a `key`.
/// - `"{self.count} items"` accepts any expression, plus `{{` for a brace.
/// - `Save` and `Open(id)` in an event are variants of the view's action enum.
///   Events that carry a value append it, so `on_change = Rename(id)` sends
///   `Rename(id, text)`.
/// - Enum props drop the prefix (`align: Center`), and `8` works for points.
/// - Any other `Name { .. }` is your own `UiComponent`.
///
/// Conditions, patterns, `let`s and every other value are left as written.
#[proc_macro_attribute]
pub fn view(
    attr: proc_macro::TokenStream,
    item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    expand(attr.into(), item.into()).into()
}

fn expand(attr: TokenStream, item: TokenStream) -> TokenStream {
    let function: ItemFn = match syn::parse2(item.clone()) {
        Ok(function) => function,
        Err(error) => {
            let error = error.to_compile_error();
            return quote!(#error #item);
        }
    };
    let result = if attr.is_empty() {
        action_of(&function).map(|action| lower::body(&function.block, action))
    } else {
        Err(syn::Error::new_spanned(
            attr,
            "`#[view]` takes no arguments",
        ))
    };
    // Keep the signature when the body is wrong, so the only error is the real one.
    let body = result.unwrap_or_else(|error| {
        let error = error.to_compile_error();
        quote!({ #error; ::core::unreachable!() })
    });
    let ItemFn {
        attrs, vis, sig, ..
    } = function;
    quote!(#(#attrs)* #vis #sig #body)
}

/// `Action` in `-> View<Action>`.
fn action_of(function: &ItemFn) -> syn::Result<Type> {
    const HELP: &str = "a `#[view]` function returns `View<YourAction>`";
    let ReturnType::Type(_, ty) = &function.sig.output else {
        return Err(syn::Error::new_spanned(&function.sig.ident, HELP));
    };
    if let Type::Path(path) = &**ty {
        if let Some(last) = path.path.segments.last().filter(|s| s.ident == "View") {
            if let PathArguments::AngleBracketed(args) = &last.arguments {
                if let Some(GenericArgument::Type(action)) = args.args.first() {
                    return Ok(action.clone());
                }
            }
        }
    }
    Err(syn::Error::new_spanned(ty.to_token_stream(), HELP))
}
