//! `#[by_module]`, for `impl` blocks outside the file of their type.
//!
//! rustc optimizes a module at a time and redoes the modules an edit touches,
//! but it counts a method to the module of the *type* it is on, wherever it
//! is written. All of `App`'s screens, some 40 files, were one unit that way,
//! and a line in any of them had all of them optimized again: 13 s.
//!
//! A function counts to the module it is written in, even inside a method. So
//! this turns
//!
//! ```ignore
//! fn tab_bar(&mut self, ui: &mut Ui) { self.tabs(ui) }
//! ```
//!
//! into
//!
//! ```ignore
//! fn tab_bar(&mut self, ui: &mut Ui) {
//!     fn __tab_bar(__self: &mut App, ui: &mut Ui) { __self.tabs(ui) }
//!     __tab_bar(self, ui)
//! }
//! ```
//!
//! Methods it can't write that way stay as they are, which costs nothing but
//! that they are compiled with their type: those without `self`, with
//! generics, `impl` or a `where`, and those returning something borrowed (a
//! function's result can't take its lifetime from `self`). So do short ones,
//! to be inlined as ever.

use proc_macro::{Delimiter, Group, Ident, Punct, Spacing, Span, TokenStream, TokenTree};

/// Methods with fewer tokens than this stay as they are.
const SHORT: usize = 60;

/// Has the methods of this `impl` compiled with the file they are in rather
/// than with their type's (see the crate's documentation).
#[proc_macro_attribute]
pub fn by_module(_: TokenStream, item: TokenStream) -> TokenStream {
    let mut tokens: Vec<TokenTree> = item.into_iter().collect();
    let Some(TokenTree::Group(body)) = tokens.pop() else { return error("by_module goes on an impl block") };
    let ty = match &tokens[..] {
        [.., TokenTree::Ident(i), TokenTree::Ident(ty)] if i.to_string() == "impl" => ty.clone(),
        _ => return error("by_module takes `impl Type { .. }`, without generics or a trait"),
    };
    let items = items(body.stream().into_iter().collect());
    let out: TokenStream = items.into_iter().flat_map(|i| outlined(&i, &ty).unwrap_or_else(|| i.into_iter().collect())).collect();
    let mut out = Group::new(Delimiter::Brace, out);
    out.set_span(body.span());
    tokens.push(out.into());
    tokens.into_iter().collect()
}

fn error(text: &str) -> TokenStream {
    format!("compile_error!({text:?});").parse().unwrap()
}

/// The block's items: each ends with its braces or a `;`.
fn items(tokens: Vec<TokenTree>) -> Vec<Vec<TokenTree>> {
    let mut out = vec![vec![]];
    for t in tokens {
        let ends = match &t {
            TokenTree::Group(g) => g.delimiter() == Delimiter::Brace,
            TokenTree::Punct(p) => p.as_char() == ';',
            _ => false,
        };
        out.last_mut().unwrap().push(t);
        if ends {
            out.push(vec![]);
        }
    }
    out
}

fn is(t: &TokenTree, text: &str) -> bool {
    match t {
        TokenTree::Ident(i) => i.to_string() == text,
        TokenTree::Punct(p) => text.len() == 1 && text.starts_with(p.as_char()),
        _ => false,
    }
}

/// How many tokens there are, those in groups counted.
fn count(tokens: TokenStream) -> usize {
    tokens.into_iter().map(|t| if let TokenTree::Group(g) = t { 1 + count(g.stream()) } else { 1 }).sum()
}

/// Whether `word` is among the tokens, those in groups too.
fn has(tokens: TokenStream, word: &str) -> bool {
    tokens.into_iter().any(|t| if let TokenTree::Group(g) = &t { has(g.stream(), word) } else { is(&t, word) })
}

/// The method with its body in a function of its own, or None if it is to
/// stay as it is.
fn outlined(method: &[TokenTree], ty: &Ident) -> Option<TokenStream> {
    let at = method.iter().position(|t| is(t, "fn"))?;
    // (`const`, `async` and `unsafe` ones stay: only `pub` comes before.)
    if method[..at].iter().any(|t| ["const", "async", "unsafe", "extern"].iter().any(|w| is(t, w))) {
        return None;
    }
    let (TokenTree::Ident(name), TokenTree::Group(params), TokenTree::Group(body)) = (method.get(at + 1)?, method.get(at + 2)?, method.last()?) else { return None };
    let returns = &method[at + 3..method.len() - 1];
    let borrows = |t: &TokenTree| ["&", "'", "impl", "where"].iter().any(|w| has(t.clone().into(), w));
    if body.delimiter() != Delimiter::Brace || returns.iter().any(borrows) || has(params.stream(), "impl") || has(body.stream(), "impl") || count(body.stream()) < SHORT {
        return None;
    }
    let mut params = split(params.stream()).into_iter();
    let receiver = receiver(&params.next()?, ty)?;

    let word = |text: &str| TokenTree::from(Ident::new(text, Span::call_site()));
    let punct = |c: char| TokenTree::from(Punct::new(c, Spacing::Alone));
    let group = |d: Delimiter, s: TokenStream| TokenTree::from(Group::new(d, s));
    // The method's own parameters are plain names, for it to pass them on.
    let (mut outer, mut inner, mut passed) = (vec![], receiver, vec![word("self")]);
    for (n, p) in params.enumerate() {
        let colon = p.iter().position(|t| is(t, ":"))?;
        let name = match &p[..colon] {
            [TokenTree::Ident(i)] => i.clone(),
            [m, TokenTree::Ident(i)] if is(m, "mut") => i.clone(),
            _ => Ident::new(&format!("__{n}"), Span::call_site()),
        };
        outer.push(punct(','));
        outer.push(name.clone().into());
        outer.extend(p[colon..].iter().cloned());
        inner.push(punct(','));
        inner.extend(p);
        passed.extend([punct(','), name.into()]);
    }
    let function = TokenTree::from(Ident::new(&format!("__{name}"), name.span()));
    let mut its_body = Group::new(Delimiter::Brace, renamed(body.stream(), ty));
    its_body.set_span(body.span());
    let mut code = vec![word("fn"), function.clone(), group(Delimiter::Parenthesis, inner.into_iter().collect())];
    code.extend(returns.iter().cloned());
    code.extend([its_body.into(), function, group(Delimiter::Parenthesis, passed.into_iter().collect())]);

    let TokenTree::Group(params) = &method[at + 2] else { return None };
    let own = split(params.stream()).into_iter().next()?.into_iter().map(|t| if is(&t, "mut") && !is(&method_first(params), "&") { None } else { Some(t) });
    let mut out: Vec<TokenTree> = method[..at + 2].to_vec();
    out.push(group(Delimiter::Parenthesis, own.flatten().chain(outer).collect()));
    out.extend(returns.iter().cloned());
    out.push(group(Delimiter::Brace, code.into_iter().collect()));
    Some(out.into_iter().collect())
}

fn method_first(params: &Group) -> TokenTree {
    params.stream().into_iter().next().expect("a receiver")
}

/// `&mut self` as the function's first parameter: `__self: &mut Type`. None
/// if it isn't a plain `self`.
fn receiver(param: &[TokenTree], ty: &Ident) -> Option<Vec<TokenTree>> {
    let me = param.last().filter(|t| is(t, "self"))?;
    let name = TokenTree::from(Ident::new("__self", me.span()));
    let colon = TokenTree::from(Punct::new(':', Spacing::Alone));
    let before = &param[..param.len() - 1];
    Some(match before {
        [] => vec![name, colon, ty.clone().into()],
        [m] if is(m, "mut") => vec![m.clone(), name, colon, ty.clone().into()],
        [r] if is(r, "&") => vec![name, colon, r.clone(), ty.clone().into()],
        [r, m] if is(r, "&") && is(m, "mut") => vec![name, colon, r.clone(), m.clone(), ty.clone().into()],
        _ => return None,
    })
}

/// The parameters, split at the commas outside `<>`.
fn split(tokens: TokenStream) -> Vec<Vec<TokenTree>> {
    let (mut out, mut depth, mut dash) = (vec![vec![]], 0i32, false);
    for t in tokens {
        if let TokenTree::Punct(p) = &t {
            match p.as_char() {
                '<' => depth += 1,
                // (Not the arrow of a `Fn() -> T`.)
                '>' if !dash => depth -= 1,
                ',' if depth == 0 => {
                    out.push(vec![]);
                    continue;
                }
                _ => {}
            }
        }
        dash = is(&t, "-");
        out.last_mut().unwrap().push(t);
    }
    out.retain(|p| !p.is_empty());
    out
}

/// The body with `self` and `Self` as the function has them. The `self` of a
/// path (`use a::{self, b}`, `self::c`) is a module and stays.
fn renamed(tokens: TokenStream, ty: &Ident) -> TokenStream {
    let mut tokens = tokens.into_iter().peekable();
    let (mut out, mut importing) = (vec![], false);
    while let Some(t) = tokens.next() {
        importing = (importing || is(&t, "use")) && !is(&t, ";");
        out.push(match t {
            t if importing => t,
            TokenTree::Group(g) => {
                let mut to = Group::new(g.delimiter(), renamed(g.stream(), ty));
                to.set_span(g.span());
                to.into()
            }
            TokenTree::Ident(i) if i.to_string() == "self" && !tokens.peek().is_some_and(|n| is(n, ":")) => Ident::new("__self", i.span()).into(),
            TokenTree::Ident(i) if i.to_string() == "Self" => Ident::new(&ty.to_string(), i.span()).into(),
            t => t,
        });
    }
    out.into_iter().collect()
}
