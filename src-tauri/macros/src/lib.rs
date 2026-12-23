//! `#[command]`: a Tauri command that runs inside its caller's trace.
//!
//! Tauri spawns each async command onto its runtime itself, so a tokio task-local set around the
//! invoke never reaches the command's body, and tokio's spawn hooks are unstable. Instead this
//! attribute adds a `crate::telemetry::Caller` argument, which reads the `traceparent` header the
//! window sends with every call, and runs the body inside it. Every engine command, request or
//! tool call the body makes then records as a child of the window's call.
//!
//! The function keeps its signature and stays a `#[tauri::command]`: its body moves to an inner
//! function with the same parameters and return type, so `?`, `return` and borrowed arguments such
//! as `State<'_, T>` work as they did. An async body's future is boxed, so the command's own future
//! stays small however much state the body holds.

use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::{FnArg, ItemFn, Pat, parse_macro_input, spanned::Spanned};

#[proc_macro_attribute]
pub fn command(attr: TokenStream, item: TokenStream) -> TokenStream {
    let attr = proc_macro2::TokenStream::from(attr);
    let outer = parse_macro_input!(item as ItemFn);
    match expand(attr, outer) {
        Ok(tokens) => tokens.into(),
        Err(e) => e.to_compile_error().into(),
    }
}

fn expand(attr: proc_macro2::TokenStream, outer: ItemFn) -> syn::Result<proc_macro2::TokenStream> {
    let ItemFn { attrs, vis, sig, block } = outer;
    // The inner function takes the parameters as written; the outer one binds them to plain names
    // (Tauri reads each argument by its name, so those stay) and passes them through.
    let mut inner_sig = sig.clone();
    inner_sig.ident = format_ident!("__quayside_{}", sig.ident);
    let mut outer_sig = sig.clone();
    let mut passed = Vec::new();
    for input in outer_sig.inputs.iter_mut() {
        match input {
            FnArg::Typed(arg) => match &*arg.pat {
                Pat::Ident(ident) => {
                    let name = ident.ident.clone();
                    // `mut` belongs to the inner function, where the body uses it.
                    *arg.pat = syn::parse_quote!(#name);
                    passed.push(name);
                }
                other => return Err(syn::Error::new(other.span(), "#[command] needs plain argument names, like `engine: EngineKind`.")),
            },
            FnArg::Receiver(r) => return Err(syn::Error::new(r.span(), "#[command] goes on free functions, not methods.")),
        }
    }
    outer_sig.inputs.push(syn::parse_quote!(__quayside_caller: crate::telemetry::Caller));
    let inner_name = &inner_sig.ident;
    let call = quote!(#inner_name(#(#passed),*));
    // Boxed, so the future Tauri builds on the main thread holds a pointer rather than the body's
    // state. That thread's stack is 1 MB on Windows: wrapping each body by value roughly doubled the
    // larger commands' futures, and 0.8.1 overflowed it as the window's first calls arrived.
    let run = if sig.asyncness.is_some() {
        quote!(__quayside_caller.run(::std::boxed::Box::pin(#call)).await)
    } else {
        quote!(__quayside_caller.sync(move || #call))
    };
    Ok(quote! {
        #[tauri::command(#attr)]
        #(#attrs)*
        // The caller is an argument this attribute adds, not one the command chose.
        #[allow(clippy::too_many_arguments)]
        #vis #outer_sig {
            #[allow(clippy::too_many_arguments)]
            #inner_sig #block
            #run
        }
    })
}
