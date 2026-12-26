//! Turns the body of a `#[view]` into calls on `rndr_kit`'s builders.
//!
//! Only element positions and prop values are rewritten. Names keep the spans
//! they were written with, so hovering, completion and type errors land there.

use proc_macro2::{Group, Ident, Span, TokenStream, TokenTree};
use quote::{format_ident, quote, quote_spanned, ToTokens};
use syn::ext::IdentExt;
use syn::spanned::Spanned;
use syn::{
    Block, Error, Expr, ExprCall, ExprForLoop, ExprIf, ExprLit, ExprMatch, ExprStruct, Lit,
    LitFloat, Member, Stmt, Type, UnOp,
};

use crate::props::{self, Element, Holds, Kind, Props};
use crate::text::interpolate;

/// The new body. With mistakes in it the body is only their errors, plus the
/// rest of the view for the editor, so completion works in half-typed code.
pub fn body(block: &Block, action: Type) -> TokenStream {
    let mut lower = Lower {
        action,
        errors: Vec::new(),
        hints: Vec::new(),
    };
    let tokens = lower.block(block, None, &mut |l, e| l.whole_view(e));
    let Lower { errors, hints, .. } = lower;
    let hints = (!hints.is_empty()).then(|| in_editor(quote!({ #(let _ = #hints;)* })));
    if errors.is_empty() {
        return quote!({ #hints #tokens });
    }
    let errors = errors.iter().map(Error::to_compile_error);
    let view = in_editor(quote!({ let _ = #tokens; }));
    // Errors go last. They quote the typed name, and the editor matches positions
    // between two expansions in which that name has different lengths.
    quote!({ #hints #view #(#errors;)* ::core::unreachable!() })
}

/// Code that rust-analyzer sees and the compiler never does. The app's
/// crate does not declare `rust_analyzer` as a cfg, so the lint that checks
/// cfg names is allowed on a statement around it, which the cfg leaves in
/// place, rather than failing a `-D warnings` build.
fn in_editor(code: TokenStream) -> TokenStream {
    let span = Span::mixed_site();
    quote_spanned!(span=> #[allow(unexpected_cfgs)] let _ = { #[cfg(rust_analyzer)] #code };)
}

struct Lower {
    action: Type,
    errors: Vec<Error>,
    /// What a half-typed name could become. See [`in_editor`].
    hints: Vec<TokenStream>,
}

type Leaf<'a> = &'a mut dyn FnMut(&mut Lower, &Expr) -> TokenStream;

impl Lower {
    /// Record a mistake and carry on, so one build reports all of them. Returns
    /// a value that fits anywhere, to keep the rest valid for the editor.
    fn error(&mut self, at: impl ToTokens, message: impl std::fmt::Display) -> TokenStream {
        self.errors.push(Error::new_spanned(at, message));
        quote!(::core::unreachable!())
    }

    // ---- Branches -------------------------------------------------------

    /// Rewrite the value of every branch of `expr` with `leaf`. `empty` stands
    /// for a branch with no value; without it such a branch is a mistake.
    fn branches(&mut self, expr: &Expr, empty: Option<&TokenStream>, leaf: Leaf) -> TokenStream {
        match expr {
            Expr::If(ExprIf {
                cond,
                then_branch,
                else_branch,
                ..
            }) => {
                let then = self.block(then_branch, empty, leaf);
                let other = match (else_branch, empty) {
                    (Some((_, other)), _) => match &**other {
                        Expr::Block(b) => self.block(&b.block, empty, leaf),
                        chained => self.branches(chained, empty, leaf),
                    },
                    (None, Some(empty)) => quote!({ #empty }),
                    (None, None) => {
                        let missing = self.error(expr, "this `if` needs an `else` here");
                        quote!({ #missing })
                    }
                };
                quote!(if #cond #then else #other)
            }
            Expr::Match(ExprMatch { expr, arms, .. }) => {
                let arms: Vec<_> = arms
                    .iter()
                    .map(|arm| {
                        let (attrs, pat) = (&arm.attrs, &arm.pat);
                        let guard = arm.guard.as_ref().map(|(_, g)| quote!(if #g));
                        let body = self.branches(&arm.body, empty, leaf);
                        quote!(#(#attrs)* #pat #guard => { #body })
                    })
                    .collect();
                quote!(match #expr { #(#arms)* })
            }
            Expr::Block(b) if b.label.is_none() => self.block(&b.block, empty, leaf),
            Expr::Paren(p) if is_branch(&p.expr) => self.branches(&p.expr, empty, leaf),
            Expr::Tuple(t) if t.elems.is_empty() && empty.is_some() => empty.to_token_stream(),
            _ if diverges(expr) => expr.to_token_stream(),
            _ => leaf(self, expr),
        }
    }

    fn block(&mut self, block: &Block, empty: Option<&TokenStream>, leaf: Leaf) -> TokenStream {
        let Some((last, before)) = block.stmts.split_last() else {
            return match empty {
                Some(empty) => quote!({ #empty }),
                None => self.error(block, "expected a value in these braces"),
            };
        };
        let last = match last {
            Stmt::Expr(expr, None) => self.branches(expr, empty, leaf),
            Stmt::Expr(expr, Some(_)) if diverges(expr) => last.to_token_stream(),
            Stmt::Macro(_) => last.to_token_stream(),
            Stmt::Expr(_, Some(semi)) => {
                self.error(semi, "remove this `;` so the value before it is used")
            }
            _ => self.error(last, "expected a value after this"),
        };
        quote!({ #(#before)* #last })
    }

    // ---- Views ----------------------------------------------------------

    /// An element that is the whole view, or a whole branch of one.
    fn whole_view(&mut self, expr: &Expr) -> TokenStream {
        let (view, key) = self.element(expr);
        self.no_key(key);
        self.as_view(expr, view)
    }

    fn as_view(&self, expr: &Expr, view: TokenStream) -> TokenStream {
        let span = generated(expr.span());
        let action = at(self.action.to_token_stream(), span);
        quote_spanned!(span=> ::rndr_kit::IntoView::<#action>::into_view(#view))
    }

    fn no_key(&mut self, key: Option<Expr>) {
        if let Some(key) = key {
            self.error(key, "a `key` is only for the rows of a `for`");
        }
    }

    /// One element, and its `key` when it has one.
    fn element(&mut self, expr: &Expr) -> (TokenStream, Option<Expr>) {
        match expr {
            Expr::Struct(e) => match e.path.get_ident().and_then(builtin) {
                Some(element) if element.bare => {
                    let help = format!(
                        "`{0}` has no children; write `{0}` alone or `{0}(prop = value)`",
                        element.name
                    );
                    (self.error(&e.path, help), None)
                }
                Some(element) if element.first.is_none() => self.container(element, e),
                Some(element) => {
                    let first = element.first.unwrap_or_default();
                    let help = format!(
                        "`{0}` takes parentheses: `{0}(\"{first}\", prop = value)`",
                        element.name
                    );
                    (self.error(&e.path, help), None)
                }
                None => self.component(e),
            },
            Expr::Call(call) => self.call(call),
            Expr::Paren(p) => self.element(&p.expr),
            Expr::ForLoop(f) => {
                let help = "put this `for` in a container: `Column { rows: for .. { .. } }`";
                (self.error(f.for_token, help), None)
            }
            Expr::Lit(_) => {
                let help = "expected an element here; for text, write `Text(\"..\")`";
                (self.error(expr, help), None)
            }
            Expr::Path(path)
                if path
                    .path
                    .get_ident()
                    .and_then(builtin)
                    .is_some_and(|e| e.bare) =>
            {
                let element = path
                    .path
                    .get_ident()
                    .and_then(builtin)
                    .expect("checked above");
                (self.new_element(element, path, &TokenStream::new()), None)
            }
            Expr::Path(path) if path.path.get_ident().is_some() => {
                self.hints.push(quote!(::rndr_kit::#path));
                (expr.to_token_stream(), None)
            }
            _ => (expr.to_token_stream(), None),
        }
    }

    fn container(&mut self, element: &Element, e: &ExprStruct) -> (TokenStream, Option<Expr>) {
        let mut out = self.new_element(element, &e.path, &TokenStream::new());
        let mut key = None;
        let mut has_rows = false;
        let mut has_context = false;
        let mut seen: Vec<String> = Vec::new();
        if let Some(rest) = &e.rest {
            self.error(rest, format!("`{}` has no `..` base", element.name));
        }
        for field in &e.fields {
            let Member::Named(ident) = &field.member else {
                self.error(&field.member, "children have names, like `title: Text(..)`");
                continue;
            };
            let label = ident.unraw().to_string();
            if seen.contains(&label) {
                self.error(
                    ident,
                    format!("`{label}` is already used in this `{}`", element.name),
                );
                continue;
            }
            seen.push(label.clone());
            if label == "key" {
                key = Some(field.expr.clone());
            } else if let Some(kind) = props::kind(element.props, &label) {
                let value = self.value(kind, &field.expr);
                out.extend(quote!(.#ident(#value)));
            } else if let Some(help) = not_a_child(element, &label, &field.expr) {
                self.error(ident, help);
                self.hints.push(quote!(#out.#ident));
            } else {
                if field.colon_token.is_none() {
                    self.hints.push(quote!(#out.#ident));
                }
                let names = |expr: &Expr, name: &str| matches!(expr, Expr::Struct(s) if s.path.is_ident(name));
                let item = |expr: &Expr| {
                    called(expr, "SidebarItem")
                        || names(expr, "SidebarSection")
                        || is_branch(expr)
                        || matches!(expr, Expr::ForLoop(_))
                };
                // A function or method that builds a node, as recursion needs.
                let helper = |expr: &Expr| match expr {
                    Expr::MethodCall(_) => true,
                    Expr::Call(call) => matches!(&*call.func, Expr::Path(p)
                        if p.path.segments.last().is_some_and(|s| s.ident.to_string().starts_with(|c: char| c.is_lowercase()))),
                    _ => false,
                };
                let node = |expr: &Expr| {
                    called(expr, "TreeItem")
                        || names(expr, "TreeBranch")
                        || is_branch(expr)
                        || helper(expr)
                        || matches!(expr, Expr::ForLoop(_))
                };
                let help = match element.holds {
                    Holds::Tree if !node(&field.expr) => Some(format!(
                        "a `{}` holds `TreeItem(\"..\", value = ..)`s and `TreeBranch {{ label: .., value: .., .. }}`es, maybe under `if`, in a keyed `for` or from a function",
                        element.name
                    )),
                    Holds::Any | Holds::Rows | Holds::Tabs | Holds::Menu | Holds::Table | Holds::Sidebar
                        if called(&field.expr, "TreeItem") || names(&field.expr, "TreeBranch") =>
                    {
                        Some("a tree's node goes inside `Tree { .. }` or a `TreeBranch { .. }`".to_string())
                    }
                    Holds::MenuBar if !names(&field.expr, "Menu") && !is_branch(&field.expr) => Some(format!(
                        "a `{}` holds `Menu {{ label: \"File\", .. }}`s",
                        element.name
                    )),
                    Holds::Sidebar if element.name == "SidebarSection" && names(&field.expr, "SidebarSection") => {
                        Some("a `SidebarSection` goes directly in a `Sidebar`, not in another section".to_string())
                    }
                    Holds::Sidebar if !item(&field.expr) => Some(format!(
                        "a `{}` holds `SidebarItem(\"..\", value = ..)`s{}, maybe under `if` or a keyed `for`",
                        element.name,
                        if element.name == "Sidebar" { " and `SidebarSection { .. }`s" } else { "" }
                    )),
                    Holds::Any | Holds::Rows | Holds::Tabs | Holds::Menu | Holds::Table
                        if called(&field.expr, "SidebarItem") =>
                    {
                        Some("a `SidebarItem` goes inside `Sidebar { .. }` or a `SidebarSection { .. }`".to_string())
                    }
                    Holds::Any | Holds::Rows | Holds::Tabs | Holds::Menu | Holds::Table
                        if names(&field.expr, "SidebarSection") =>
                    {
                        Some("a `SidebarSection` goes inside `Sidebar { .. }`".to_string())
                    }
                    Holds::Tabs if !names(&field.expr, "Tab") && !is_branch(&field.expr) => {
                        Some(format!(
                            "each child of `{}` is a `Tab {{ label: .., value: .., .. }}`",
                            element.name
                        ))
                    }
                    Holds::Table
                        if !called(&field.expr, "TableColumn")
                            && !matches!(field.expr, Expr::ForLoop(_)) =>
                    {
                        Some(format!(
                            "a `{0}` holds `TableColumn(..)`s, then its rows: `{0} {{ name: TableColumn(\"Name\"), rows: for item in .. {{ Row {{ key: .., name: Text(..) }} }} }}`",
                            element.name
                        ))
                    }
                    Holds::Any | Holds::Rows | Holds::Tabs | Holds::Menu
                        if called(&field.expr, "TableColumn") =>
                    {
                        Some("a `TableColumn` goes inside `Table { .. }`".to_string())
                    }
                    Holds::Any | Holds::Rows if names(&field.expr, "Tab") => {
                        Some("a `Tab` goes inside `Tabs { .. }`".to_string())
                    }
                    Holds::Any if names(&field.expr, "Page") => Some(
                        "a `Page` goes in the `for` of `Pages { pages: for .. { Page { .. } } }`"
                            .to_string(),
                    ),
                    Holds::Menu if called(&field.expr, "ContextMenu") => Some(format!(
                        "a `ContextMenu` goes in the container it opens on, not in a `{}`",
                        element.name
                    )),
                    Holds::Menu
                        if !is_branch(&field.expr)
                            && !matches!(field.expr, Expr::ForLoop(_))
                            && !["MenuItem", "Divider", "Text", "Menu"]
                                .iter()
                                .any(|name| called(&field.expr, name)) =>
                    {
                        Some(format!(
                            "a `{}` holds `MenuItem(..)`, `Divider`, `Text(..)` headings and nested `Menu {{ .. }}`",
                            element.name
                        ))
                    }
                    Holds::Any | Holds::Rows | Holds::Tabs if called(&field.expr, "MenuItem") => {
                        Some("a `MenuItem` goes inside `Menu { .. }` or `ContextMenu { .. }`".to_string())
                    }
                    Holds::Any if called(&field.expr, "ContextMenu") && std::mem::replace(&mut has_context, true) => {
                        Some(format!("a `{}` has one `ContextMenu`", element.name))
                    }
                    Holds::Tabs | Holds::Rows if called(&field.expr, "ContextMenu") => {
                        Some(format!(
                            "a `ContextMenu` goes in the container it opens on, not in a `{}`",
                            element.name
                        ))
                    }
                    _ => None,
                };
                if let Some(help) = help {
                    self.error(ident, help);
                    continue;
                }
                if element.holds == Holds::Rows {
                    let rows = matches!(field.expr, Expr::ForLoop(_));
                    let help = if !rows {
                        Some(format!(
                            "a `{0}` holds one keyed `for`: `{0} {{ rows: for item in .. {{ .. }} }}`",
                            element.name
                        ))
                    } else if std::mem::replace(&mut has_rows, true) {
                        Some(format!("a `{}` holds only one `for`", element.name))
                    } else {
                        None
                    };
                    if let Some(help) = help {
                        self.error(ident, help);
                        has_rows = true; // One error is enough.
                        continue;
                    }
                }
                out.extend(self.child(&label, ident.span(), &field.expr));
            }
        }
        if element.holds == Holds::Rows && !has_rows {
            let help = format!(
                "a `{0}` needs its rows: `{0} {{ rows: for item in .. {{ .. }} }}`",
                element.name
            );
            self.error(&e.path, help);
        }
        (out, key)
    }

    /// States the action type, so a wrong event can't change what Rust infers
    /// for the elements around it.
    fn new_element(&self, e: &Element, name: &dyn ToTokens, first: &TokenStream) -> TokenStream {
        let span = generated(name.span());
        let action = e.sends.then(|| {
            let action = at(self.action.to_token_stream(), span);
            match e.infer {
                true => quote_spanned!(span=> ::<#action, _>),
                false => quote_spanned!(span=> ::<#action>),
            }
        });
        quote_spanned!(span=> ::rndr_kit::#name #action::new(#first))
    }

    fn child(&mut self, label: &str, span: Span, expr: &Expr) -> TokenStream {
        let name = syn::LitStr::new(label, span);
        if let Expr::ForLoop(f) = expr {
            let rows = self.rows(f);
            return quote!(.rows(#name, #rows));
        }
        if !is_branch(expr) {
            let (view, key) = self.element(expr);
            self.no_key(key);
            return quote!(.child(#name, #view));
        }
        if can_be_empty(expr) {
            let none = quote!(::core::option::Option::None);
            let view = self.branches(expr, Some(&none), &mut |l, e| {
                let view = l.whole_view(e);
                quote!(::core::option::Option::Some(#view))
            });
            quote!(.maybe(#name, #view))
        } else {
            let view = self.branches(expr, None, &mut |l, e| l.whole_view(e));
            quote!(.child(#name, #view))
        }
    }

    fn rows(&mut self, f: &ExprForLoop) -> TokenStream {
        // A name the row's own code can't see or shadow.
        let rows = Ident::new("rows", Span::mixed_site());
        let (label, pat, list) = (&f.label, &f.pat, &f.expr);
        let body = self.block(&f.body, Some(&TokenStream::new()), &mut |l, e| {
            let (view, key) = l.element(e);
            let Some(key) = key else {
                if !matches!(e, Expr::ForLoop(_) | Expr::Lit(_)) {
                    l.error(e, missing_key(e));
                }
                return TokenStream::new();
            };
            let key = quote_spanned!(key.span()=> ::rndr_kit::IntoKey::into_key(#key));
            let view = l.as_view(e, view);
            quote!(#rows.push(#key, #view);)
        });
        quote!({
            let mut #rows = ::rndr_kit::Rows::new();
            #label for #pat in #list #body
            #rows
        })
    }

    fn call(&mut self, call: &ExprCall) -> (TokenStream, Option<Expr>) {
        let name = match &*call.func {
            Expr::Path(p) => p.path.get_ident(),
            _ => None,
        };
        let Some(element) = name.and_then(builtin) else {
            // A function that returns a view. It has no named arguments, so
            // `prop = value` means a built-in element was meant.
            if let Some(Expr::Assign(prop)) = call.args.iter().find(|a| named(a).is_some()) {
                let typed = name.map(Ident::to_string).unwrap_or_default();
                let names = props::ELEMENTS.iter().map(|e| e.name);
                let help = match props::closest(&typed, names) {
                    Some(name) => format!("no element `{typed}`; did you mean `{name}`?"),
                    None if name.is_some() => format!(
                        "no element `{typed}`; your own components use braces: `{typed} {{ .. }}`"
                    ),
                    None => "only elements take `prop = value`".into(),
                };
                match name {
                    Some(name) => self.error(name, help),
                    None => self.error(prop, help),
                };
            }
            return (call.to_token_stream(), None);
        };
        let first = match element.first {
            Some(first) => first,
            None if element.bare => "",
            None => {
                let help = format!("`{0}` takes braces: `{0} {{ gap: 8, .. }}`", element.name);
                return (self.error(&call.func, help), None);
            }
        };
        let func = &call.func;
        let mut args = call.args.iter().peekable();
        // The first value is text, unless the element also takes it as a
        // prop by that name, which says how to read it.
        let first_kind = props::kind(element.props, first);
        let content = match args.next_if(|a| named(a).is_none() && !element.bare) {
            Some(content) => self.value(first_kind.unwrap_or(Kind::Text), content),
            None if element.bare => TokenStream::new(),
            None => {
                let name = element.name;
                self.error(
                    func,
                    format!("`{name}` starts with its {first}: `{name}(\"..\")`"),
                )
            }
        };
        let mut out = self.new_element(element, func, &content);
        let mut key = None;
        let mut seen: Vec<String> = first_kind.map(|_| first.to_string()).into_iter().collect();
        for arg in args {
            let Some((ident, value)) = named(arg) else {
                let help = if element.bare {
                    format!("`{}` takes only `prop = value`", element.name)
                } else {
                    format!(
                        "`{}` has one unnamed value, its {first}; name this one: `prop = value`",
                        element.name
                    )
                };
                self.error(arg, help);
                if let Expr::Path(typed) = arg {
                    self.hints.push(quote!(#out.#typed));
                }
                continue;
            };
            let label = ident.to_string();
            if seen.contains(&label) {
                self.error(ident, format!("`{label}` is already set"));
                continue;
            }
            seen.push(label.clone());
            if label == "key" {
                key = Some(value.clone());
            } else if let Some(kind) = props::kind(element.props, &label) {
                let value = self.value(kind, value);
                out.extend(quote!(.#ident(#value)));
            } else {
                self.error(ident, unknown_prop(element.name, element.props, &label));
                self.hints.push(quote!(#out.#ident));
            }
        }
        (out, key)
    }

    /// The app's own component: a struct literal, less its `key`.
    fn component(&mut self, e: &ExprStruct) -> (TokenStream, Option<Expr>) {
        let mut key = None;
        let mut fields = Vec::new();
        for field in &e.fields {
            let Member::Named(ident) = &field.member else {
                fields.push(field.to_token_stream());
                continue;
            };
            let label = ident.unraw().to_string();
            if label == "key" {
                key = Some(field.expr.clone());
            } else if label.starts_with("on_") {
                let value = self.value(Kind::Action, &field.expr);
                fields.push(quote!(#ident: #value));
            } else if is_builtin(&field.expr) {
                let view = self.whole_view(&field.expr);
                fields.push(quote!(#ident: #view));
            } else {
                fields.push(field.to_token_stream());
            }
        }
        let (path, rest) = (&e.path, &e.rest);
        let rest = e.dot2_token.map(|dots| quote!(#dots #rest));
        (quote!(#path { #(#fields,)* #rest }), key)
    }

    // ---- Prop values ----------------------------------------------------

    fn value(&mut self, kind: Kind, expr: &Expr) -> TokenStream {
        if let Expr::Path(path) = expr {
            if path.path.get_ident().is_some() && variant(expr).is_none() {
                let owner = match kind {
                    Kind::Action | Kind::Send => {
                        let action = &self.action;
                        Some(quote!(<#action>))
                    }
                    Kind::Size => Some(quote!(::rndr_kit::Size)),
                    Kind::Enum(name) => {
                        let name = format_ident!("{name}");
                        Some(quote!(::rndr_kit::#name))
                    }
                    _ => None,
                };
                self.hints.extend(owner.map(|owner| quote!(#owner::#path)));
            }
        }
        let branching = is_branch(expr);
        self.branches(expr, None, &mut |l, e| {
            let value = l.plain_value(kind, e);
            // Branches must agree on a type, and `&str` and `String` don't.
            match kind {
                Kind::Text if branching => {
                    quote_spanned!(e.span()=> ::rndr_kit::IntoText::into_text(#value))
                }
                Kind::Style if branching => {
                    quote_spanned!(e.span()=> ::rndr_kit::IntoStyle::into_style(#value))
                }
                _ => value,
            }
        })
    }

    fn plain_value(&mut self, kind: Kind, expr: &Expr) -> TokenStream {
        match kind {
            Kind::Plain => expr.to_token_stream(),
            Kind::Text => match expr {
                Expr::Lit(ExprLit {
                    lit: Lit::Str(text),
                    ..
                }) => match interpolate(text) {
                    Ok(tokens) => tokens,
                    Err(error) => {
                        self.errors.push(error);
                        TokenStream::new()
                    }
                },
                _ => expr.to_token_stream(),
            },
            Kind::Number => number(expr).unwrap_or_else(|| expr.to_token_stream()),
            Kind::Size => match number(expr) {
                Some(points) => quote_spanned!(expr.span()=> ::rndr_kit::Size::Px(#points)),
                None => prefixed(expr, &quote!(::rndr_kit::Size)),
            },
            Kind::Enum(name) => {
                let name = format_ident!("{name}");
                prefixed(expr, &quote!(::rndr_kit::#name))
            }
            Kind::Style => self.style(expr),
            Kind::Action => self.action(expr),
            Kind::Send => self.send(expr),
        }
    }

    fn style(&mut self, expr: &Expr) -> TokenStream {
        match expr {
            Expr::Array(list) => {
                let items: Vec<_> = list
                    .elems
                    .iter()
                    .map(|e| self.branches(e, None, &mut |l, e| l.style(e)))
                    .collect();
                quote_spanned!(expr.span()=> [#(#items),*])
            }
            Expr::Struct(e) if e.path.is_ident("Style") => {
                let path = &e.path;
                let mut out = quote!(::rndr_kit::#path::new());
                if let Some(rest) = &e.rest {
                    let help = "stack styles in an array instead: `[BASE, Style { .. }]`";
                    self.error(rest, help);
                }
                for field in &e.fields {
                    let member = &field.member;
                    let label = member.to_token_stream().to_string();
                    if let Some(kind) = props::kind(props::STYLE, &label) {
                        let value = self.value(kind, &field.expr);
                        out.extend(quote!(.#member(#value)));
                    } else {
                        self.error(member, unknown_prop("Style", props::STYLE, &label));
                        self.hints.push(quote!(#out.#member));
                    }
                }
                out
            }
            _ => expr.to_token_stream(),
        }
    }

    /// Whether `expr` is the action type itself, as with `struct Add;`, so
    /// `Add`, `Add(1)` and `Add { .. }` are values of it and not variants.
    fn names_action(&self, expr: &Expr) -> bool {
        let named = match expr {
            Expr::Path(p) => p.path.get_ident(),
            Expr::Call(call) => match &*call.func {
                Expr::Path(p) => p.path.get_ident(),
                _ => None,
            },
            Expr::Struct(e) => e.path.get_ident(),
            _ => None,
        };
        let Type::Path(action) = &self.action else {
            return false;
        };
        let last = action.path.segments.last().map(|s| &s.ident);
        named.is_some() && named == last
    }

    /// `Save`, `Open(id)` or `Rename { id }` as a variant of the action enum.
    fn action(&mut self, expr: &Expr) -> TokenStream {
        if self.names_action(expr) {
            return expr.to_token_stream();
        }
        let action = &self.action;
        let Expr::Struct(e) = expr else {
            return prefixed(expr, &quote!(<#action>));
        };
        let Some(name) = e.path.get_ident() else {
            return expr.to_token_stream();
        };
        // `<Type>::Variant { .. }` is unstable, so this one needs the enum's name.
        let mut path = match action {
            Type::Path(p) if p.qself.is_none() && !p.path.segments[0].ident.eq("Self") => {
                p.path.clone()
            }
            _ => {
                let help = "name the enum here, or in the return type: `-> View<YourAction>`";
                return self.error(name, help);
            }
        };
        if let Some(last) = path.segments.last_mut() {
            last.arguments = syn::PathArguments::None;
        }
        let (fields, dots, rest) = (&e.fields, &e.dot2_token, &e.rest);
        quote_spanned!(expr.span()=> #path::#name { #fields #dots #rest })
    }

    /// `Rename` is a function of the event's value. `Rename(id)` holds `id` and
    /// appends the value. A closure's result can use bare variants.
    fn send(&mut self, expr: &Expr) -> TokenStream {
        if self.names_action(expr) {
            return expr.to_token_stream();
        }
        let action = self.action.clone();
        let prefix = quote!(<#action>);
        match expr {
            Expr::Closure(closure) => {
                let mut closure = closure.clone();
                let body = self.value(Kind::Action, &closure.body);
                *closure.body = Expr::Verbatim(body);
                closure.to_token_stream()
            }
            Expr::Call(call) if variant(&call.func).is_some() => {
                let func = prefixed(&call.func, &prefix);
                let held: Vec<_> = (0..call.args.len())
                    .map(|i| Ident::new(&format!("held{i}"), Span::mixed_site()))
                    .collect();
                let args = call.args.iter();
                let value = Ident::new("value", Span::mixed_site());
                quote_spanned!(expr.span()=> {
                    #(let #held = #args;)*
                    move |#value| #func(#(::rndr_kit::again(&#held),)* #value)
                })
            }
            _ => prefixed(expr, &prefix),
        }
    }
}

// ---- Reading expressions ------------------------------------------------

fn builtin(name: &Ident) -> Option<&'static Element> {
    props::element(&name.to_string())
}

fn is_builtin(expr: &Expr) -> bool {
    match expr {
        Expr::Struct(e) => e.path.get_ident().and_then(builtin).is_some(),
        Expr::Call(call) => match &*call.func {
            Expr::Path(p) => p.path.get_ident().and_then(builtin).is_some(),
            _ => false,
        },
        Expr::Path(p) => p.path.get_ident().and_then(builtin).is_some_and(|e| e.bare),
        _ => false,
    }
}

fn is_branch(expr: &Expr) -> bool {
    match expr {
        Expr::If(_) | Expr::Match(_) => true,
        Expr::Block(b) => b.label.is_none(),
        Expr::Paren(p) => is_branch(&p.expr),
        _ => false,
    }
}

fn can_be_empty(expr: &Expr) -> bool {
    let block = |b: &Block| match b.stmts.last() {
        None => true,
        Some(Stmt::Expr(e, None)) => can_be_empty(e),
        Some(_) => false,
    };
    match expr {
        Expr::If(e) => {
            block(&e.then_branch)
                || e.else_branch
                    .as_ref()
                    .is_none_or(|(_, other)| can_be_empty(other))
        }
        Expr::Match(e) => e.arms.iter().any(|arm| can_be_empty(&arm.body)),
        Expr::Block(b) => block(&b.block),
        Expr::Paren(p) => can_be_empty(&p.expr),
        Expr::Tuple(t) => t.elems.is_empty(),
        _ => false,
    }
}

fn diverges(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Return(_) | Expr::Continue(_) | Expr::Break(_) | Expr::Macro(_)
    )
}

/// `prop = value` in a call.
fn named(arg: &Expr) -> Option<(&Ident, &Expr)> {
    match arg {
        Expr::Assign(assign) => match &*assign.left {
            Expr::Path(p) => p.path.get_ident().map(|name| (name, &*assign.right)),
            _ => None,
        },
        _ => None,
    }
}

/// A bare `Variant`. `CONSTANTS`, `variables` and `Full::Paths` are not.
fn variant(expr: &Expr) -> Option<&Ident> {
    let Expr::Path(path) = expr else { return None };
    let ident = path.path.get_ident()?;
    let name = ident.to_string();
    let constant = name.len() > 1 && !name.contains(|c: char| c.is_lowercase());
    (name.starts_with(|c: char| c.is_uppercase()) && !constant).then_some(ident)
}

/// The place of `span`, marked as written by the macro.
fn generated(span: Span) -> Span {
    Span::mixed_site().located_at(span)
}

/// `tokens` as if written at `span`, so errors about them point there.
fn at(tokens: TokenStream, span: Span) -> TokenStream {
    let place = |mut tree: TokenTree| {
        if let TokenTree::Group(group) = &tree {
            tree = Group::new(group.delimiter(), at(group.stream(), span)).into();
        }
        tree.set_span(span);
        tree
    };
    tokens.into_iter().map(place).collect()
}

/// `Variant` or `Variant(..)` with the enum put back in front.
fn prefixed(expr: &Expr, prefix: &TokenStream) -> TokenStream {
    if let Some(name) = variant(expr) {
        // The user's own span: rustc blames `#[view]` for a callback marked as
        // generated.
        let span = name.span();
        let prefix = at(prefix.clone(), span);
        return quote_spanned!(span=> #prefix::#name);
    }
    if let Expr::Call(call) = expr {
        if variant(&call.func).is_some() {
            let (func, args) = (prefixed(&call.func, prefix), &call.args);
            return quote_spanned!(expr.span()=> #func(#args));
        }
    }
    expr.to_token_stream()
}

/// A numeric literal as `f32`.
fn number(expr: &Expr) -> Option<TokenStream> {
    match expr {
        Expr::Lit(ExprLit { lit, .. }) => match lit {
            Lit::Int(n) if n.suffix().is_empty() => {
                let float = LitFloat::new(&format!("{}f32", n.base10_digits()), n.span());
                Some(float.to_token_stream())
            }
            Lit::Float(n) => Some(n.to_token_stream()),
            _ => None,
        },
        Expr::Unary(e) if matches!(e.op, UnOp::Neg(_)) => {
            let positive = number(&e.expr)?;
            Some(quote_spanned!(expr.span()=> -#positive))
        }
        _ => None,
    }
}

// ---- Messages -----------------------------------------------------------

fn unknown_prop(owner: &str, props: Props, typed: &str) -> String {
    match props::suggest_prop(props, typed) {
        Some(near) => format!("`{owner}` has no `{typed}`; did you mean `{near}`?"),
        None => {
            let all: Vec<_> = props.iter().map(|(n, _)| format!("`{n}`")).collect();
            format!("`{owner}` has no `{typed}`; it has {}", all.join(", "))
        }
    }
}

/// A container field that is neither a prop nor able to be a child.
/// Whether `expr` is the element `name`, in any of its forms.
fn called(expr: &Expr, name: &str) -> bool {
    match expr {
        Expr::Struct(s) => s.path.is_ident(name),
        Expr::Call(call) => matches!(&*call.func, Expr::Path(p) if p.path.is_ident(name)),
        Expr::Path(p) => p.path.is_ident(name),
        _ => false,
    }
}

fn not_a_child(element: &Element, label: &str, expr: &Expr) -> Option<String> {
    if is_builtin(expr) {
        return None;
    }
    let literal = matches!(expr, Expr::Lit(_)) || number(expr).is_some();
    if literal {
        if let Expr::Lit(ExprLit {
            lit: Lit::Str(_), ..
        }) = expr
        {
            if props::suggest_prop(element.props, label).is_none() {
                return Some(format!(
                    "`{label}` needs an element; for text, write `{label}: Text(\"..\")`"
                ));
            }
        }
        return Some(unknown_prop(element.name, element.props, label));
    }
    // A unit struct can be a component, so only a near miss counts.
    variant(expr)?;
    props::suggest_prop(element.props, label)?;
    Some(unknown_prop(element.name, element.props, label))
}

fn missing_key(row: &Expr) -> String {
    let how = match row {
        Expr::Call(_) | Expr::Path(_) if is_builtin(row) => "add `key = item.id`",
        Expr::Struct(_) => "add `key: item.id`",
        _ => "wrap it: `Row { key: item.id, row: .. }`",
    };
    format!("each row of a `for` needs a `key`, so it keeps its state when the list changes; {how}")
}
