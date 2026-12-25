//! `"{any.expression():spec}"` in text.

use proc_macro2::{Group, TokenStream, TokenTree};
use quote::{quote_spanned, ToTokens};
use syn::{Error, Expr, LitStr, Result};

/// The literal itself, or a `format!` when it has braces in it.
pub fn interpolate(literal: &LitStr) -> Result<TokenStream> {
    let source = literal.value();
    if !source.contains(['{', '}']) {
        return Ok(literal.to_token_stream());
    }
    let error = |message: &str| Error::new(literal.span(), message);
    let mut template = String::new();
    let mut values = Vec::new();
    let mut rest = source.as_str();
    while let Some(at) = rest.find(['{', '}']) {
        template.push_str(&rest[..at]);
        let brace = &rest[at..];
        if brace.starts_with("{{") || brace.starts_with("}}") {
            template.push_str(&brace[..2]);
            rest = &brace[2..];
            continue;
        }
        if brace.starts_with('}') {
            return Err(error("unmatched `}` in text; write `}}` for a brace"));
        }
        let hole = hole(&brace[1..])
            .ok_or_else(|| error("unclosed `{` in text; write `{{` for a brace"))?;
        if hole.expr.trim().is_empty() {
            return Err(error("empty `{}` in text; put an expression in the braces"));
        }
        let value: Expr = syn::parse_str(hole.expr).map_err(|e| {
            error(&format!(
                "`{{{}}}` in text is not an expression: {e}",
                hole.expr
            ))
        })?;
        // The tokens came from a string, so give them the string's location.
        values.push(respan(value.to_token_stream(), literal));
        template.push('{');
        template.push_str(hole.spec);
        template.push('}');
        rest = &brace[1 + hole.len..];
    }
    template.push_str(rest);
    if values.is_empty() {
        // Only doubled braces: the text is the literal with them single.
        let text = template.replace("{{", "{").replace("}}", "}");
        return Ok(LitStr::new(&text, literal.span()).to_token_stream());
    }
    let template = LitStr::new(&template, literal.span());
    Ok(quote_spanned!(literal.span()=> ::std::format!(#template #(, #values)*)))
}

struct Hole<'a> {
    expr: &'a str,
    /// The format spec with its `:`, or nothing.
    spec: &'a str,
    /// Bytes used, with the closing brace.
    len: usize,
}

fn hole(text: &str) -> Option<Hole<'_>> {
    let (mut depth, mut quoted, mut colon) = (0, false, None);
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' if quoted => {
                chars.next();
            }
            '"' => quoted = !quoted,
            _ if quoted => {}
            '}' if depth == 0 => {
                let end = colon.unwrap_or(at);
                return Some(Hole {
                    expr: &text[..end],
                    spec: &text[end..at],
                    len: at + 1,
                });
            }
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ':' if chars.peek().is_some_and(|(_, next)| *next == ':') => {
                chars.next();
            }
            ':' if depth == 0 && colon.is_none() => colon = Some(at),
            _ => {}
        }
    }
    None
}

fn respan(tokens: TokenStream, literal: &LitStr) -> TokenStream {
    tokens
        .into_iter()
        .map(|mut tree| {
            if let TokenTree::Group(group) = &tree {
                tree = Group::new(group.delimiter(), respan(group.stream(), literal)).into();
            }
            tree.set_span(literal.span());
            tree
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proc_macro2::Span;

    fn run(text: &str) -> String {
        match interpolate(&LitStr::new(text, Span::call_site())) {
            Ok(tokens) => tokens.to_string().replace(' ', ""),
            Err(error) => format!("error:{error}"),
        }
    }

    #[test]
    fn text_without_braces_is_untouched() {
        assert_eq!(run("a: b"), "\"a:b\"");
    }

    #[test]
    fn holes_take_expressions_and_specs() {
        assert_eq!(run("{a.b()}!"), "::std::format!(\"{}!\",a.b())");
        assert_eq!(run("{x:.1}%"), "::std::format!(\"{:.1}%\",x)");
        assert_eq!(run("{x:?}"), "::std::format!(\"{:?}\",x)");
        assert_eq!(run("{A::B}"), "::std::format!(\"{}\",A::B)");
        assert_eq!(run("{f(\"}:\")}"), "::std::format!(\"{}\",f(\"}:\"))");
        // Doubled braces alone need no `format!`.
        assert_eq!(run("{{x}}"), "\"{x}\"");
        assert_eq!(run("{{{x}}}"), "::std::format!(\"{{{}}}\",x)");
    }

    #[test]
    fn broken_holes_say_what_to_write() {
        assert!(run("{a").contains("unclosed `{`"));
        assert!(run("a}").contains("unmatched `}`"));
        assert!(run("{}").contains("empty `{}`"));
        assert!(run("{a b}").contains("is not an expression"));
    }
}
