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
//! as `State<'_, T>` work as they did. The command also gets a span of its own, the backend's side
//! of the window's call, whose outcome comes from its `Result` when it returns one. `Caller::run`
//! boxes an async body's future, so the command's own future stays small however much state the
//! body holds.
//!
//! A synchronous command runs off the main thread (`#[tauri::command(async)]`), so it can't freeze
//! the window. `#[command(main_thread)]` keeps one there, in the order its calls arrive.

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
    let ItemFn { attrs, vis, sig, block, .. } = outer;
    // Tauri runs a plain `fn` command on the main thread, where anything slow (a file read, a
    // process, a lock) freezes the window. So a synchronous command runs on Tauri's async runtime
    // unless it's marked `main_thread`, which only calls whose order matters (keystrokes to a
    // terminal) or that drive the window itself should be.
    let main_thread = attr.to_string().trim() == "main_thread";
    let attr = match (main_thread, sig.asyncness.is_some(), attr.is_empty()) {
        (true, true, _) => {
            return Err(syn::Error::new(sig.asyncness.span(), "`main_thread` is for synchronous commands; an async one already runs off the main thread."));
        }
        (true, false, _) => proc_macro2::TokenStream::new(),
        (false, false, true) => quote!(async),
        (false, false, false) => quote!(#attr, async),
        (false, true, _) => attr,
    };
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
    let name = sig.ident.to_string();
    let call = quote!(#inner_name(#(#passed),*));
    // A `Result` gives the command's span its outcome; anything else counts as success.
    let fallible = match &sig.output {
        syn::ReturnType::Type(_, ty) => matches!(&**ty, syn::Type::Path(p) if p.path.segments.last().is_some_and(|s| s.ident.to_string().ends_with("Result"))),
        syn::ReturnType::Default => false,
    };
    let run = match (sig.asyncness.is_some(), fallible) {
        (true, true) => quote!(__quayside_caller.run(#name, #call).await),
        (true, false) => quote!(__quayside_caller.run_plain(#name, #call).await),
        (false, true) => quote!(__quayside_caller.sync(#name, move || #call)),
        (false, false) => quote!(__quayside_caller.sync_plain(#name, move || #call)),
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
