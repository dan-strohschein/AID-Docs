//! Tokenizer with a light preprocessor.
//!
//! Comments are dropped, but a `//` or `/* */` block that ends on the line
//! just before a token is attached to it (the declaration's description).
//! `#define`/`#include` become directive tokens; `#if` chains are walked:
//! every branch is kept when it leaves the brace depth unchanged (so calls
//! in either branch are seen), and later branches are skipped when the first
//! one opens or closes a brace (the usual "two headers, one body" pattern).
//! `#if 0` branches are always skipped.

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Ident,
    Num,
    Str,
    Punct,
    /// `#define NAME value` (object-like only; `value` may be empty).
    Define { name: String, value: String },
    /// `#include "path"` / `#include <path>`.
    Include(String),
}

#[derive(Clone, Debug)]
pub struct Token {
    pub kind: Kind,
    pub text: String,
    pub line: usize,
    /// Comment block ending on the previous line.
    pub doc: Option<Vec<String>>,
}

impl Token {
    pub fn is(&self, s: &str) -> bool {
        matches!(self.kind, Kind::Ident | Kind::Punct) && self.text == s
    }
    pub fn ident(&self) -> Option<&str> {
        (self.kind == Kind::Ident).then_some(self.text.as_str())
    }
}

const PUNCT3: [&str; 3] = ["<<=", "...", "->*"];
// `>>` is deliberately absent: it would break `A<B<C>>`.
const PUNCT2: [&str; 18] = ["::", "->", "<=", "==", "!=", "&&", "||", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<"];

struct Cond {
    depth_at_if: i32,
    /// Skip tokens until the matching #endif.
    skip_rest: bool,
    /// Currently inside a skipped branch.
    skipping: bool,
    /// Depth at the end of the first branch (restored after skipped branches).
    depth_after_first: Option<i32>,
}

pub fn lex(src: &str) -> Vec<Token> {
    let b: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let mut line = 1;
    let mut at_line_start = true;
    let mut depth: i32 = 0;
    let mut conds: Vec<Cond> = Vec::new();
    let mut doc: Vec<String> = Vec::new();
    let mut doc_end_line = 0usize;
    let skipping = |conds: &Vec<Cond>| conds.iter().any(|c| c.skipping);

    while i < b.len() {
        let c = b[i];
        if c == '\n' {
            line += 1;
            i += 1;
            at_line_start = true;
            continue;
        }
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        // Comments.
        if c == '/' && b.get(i + 1) == Some(&'/') {
            let start = i + 2;
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
            let text: String = b[start..i].iter().collect();
            let text = text.trim_start_matches('/').trim_start_matches('!').trim().to_string();
            if !skipping(&conds) {
                if doc_end_line + 1 != line || !at_line_start {
                    doc.clear();
                }
                if at_line_start {
                    doc.push(text);
                    doc_end_line = line;
                }
            }
            continue;
        }
        if c == '/' && b.get(i + 1) == Some(&'*') {
            let start_line = line;
            let start = i + 2;
            i += 2;
            while i + 1 < b.len() && !(b[i] == '*' && b[i + 1] == '/') {
                if b[i] == '\n' {
                    line += 1;
                }
                i += 1;
            }
            let text: String = b[start..i.min(b.len())].iter().collect();
            i = (i + 2).min(b.len());
            if !skipping(&conds) && at_line_start {
                if doc_end_line + 1 != start_line {
                    doc.clear();
                }
                for l in text.lines() {
                    let l = l.trim().trim_start_matches('*').trim();
                    doc.push(l.to_string());
                }
                doc_end_line = line;
            }
            continue;
        }
        // Preprocessor.
        if c == '#' && at_line_start {
            let start = i + 1;
            let mut text = String::new();
            i = start;
            while i < b.len() && b[i] != '\n' {
                if b[i] == '\\' && b.get(i + 1) == Some(&'\n') {
                    text.push(' ');
                    i += 2;
                    line += 1;
                    continue;
                }
                if b[i] == '/' && b.get(i + 1) == Some(&'/') {
                    while i < b.len() && b[i] != '\n' {
                        i += 1;
                    }
                    break;
                }
                text.push(b[i]);
                i += 1;
            }
            let text = text.trim();
            let (dir, rest) = text.split_once(|c: char| c.is_whitespace()).unwrap_or((text, ""));
            let rest = rest.trim();
            match dir {
                "if" | "ifdef" | "ifndef" => {
                    let zero = dir == "if" && rest == "0";
                    let parent_skip = skipping(&conds);
                    conds.push(Cond { depth_at_if: depth, skip_rest: false, skipping: zero || parent_skip, depth_after_first: None });
                }
                "elif" | "else" | "elifdef" | "elifndef" => {
                    let parent_skip = conds.len() > 1 && conds[..conds.len() - 1].iter().any(|c| c.skipping);
                    if let Some(cnd) = conds.last_mut() {
                        if cnd.depth_after_first.is_none() {
                            cnd.depth_after_first = Some(depth);
                        }
                        if !cnd.skipping && depth != cnd.depth_at_if {
                            cnd.skip_rest = true;
                        }
                        // `#if 0 ... #else`: the else branch is live.
                        cnd.skipping = parent_skip || cnd.skip_rest;
                    }
                }
                "endif" => {
                    if let Some(cnd) = conds.pop() {
                        if cnd.skip_rest {
                            if let Some(d) = cnd.depth_after_first {
                                depth = d;
                            }
                        }
                    }
                }
                "define" if !skipping(&conds) => {
                    let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                    let after = &rest[name.len()..];
                    if !name.is_empty() && !after.starts_with('(') {
                        let d = take_doc(&mut doc, doc_end_line, line);
                        out.push(Token { kind: Kind::Define { name: name.clone(), value: after.trim().to_string() }, text: name, line, doc: d });
                    }
                }
                "include" if !skipping(&conds) => {
                    let p = rest.trim_matches(|c| c == '"' || c == '<' || c == '>').to_string();
                    out.push(Token { kind: Kind::Include(p.clone()), text: p, line, doc: None });
                }
                _ => {}
            }
            doc.clear();
            continue;
        }
        at_line_start = false;
        if skipping(&conds) {
            // Still lex strings so a quote in skipped code can't derail us.
            if c == '"' {
                i += 1;
                while i < b.len() && b[i] != '"' && b[i] != '\n' {
                    if b[i] == '\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            i += 1;
            continue;
        }
        let tok_line = line;
        let (kind, text) = if c.is_alphabetic() || c == '_' {
            let s = i;
            while i < b.len() && (b[i].is_alphanumeric() || b[i] == '_') {
                i += 1;
            }
            (Kind::Ident, b[s..i].iter().collect::<String>())
        } else if c.is_ascii_digit() || (c == '.' && b.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let s = i;
            while i < b.len() {
                let d = b[i];
                let exp_sign = (d == '+' || d == '-') && matches!(b[i - 1], 'e' | 'E') && !b[s..i].iter().any(|c| *c == 'x' || *c == 'X');
                if d.is_alphanumeric() || d == '.' || d == '_' || exp_sign {
                    i += 1;
                } else {
                    break;
                }
            }
            (Kind::Num, b[s..i].iter().collect())
        } else if c == '"' {
            let s = i + 1;
            i += 1;
            while i < b.len() && b[i] != '"' && b[i] != '\n' {
                if b[i] == '\\' {
                    i += 1;
                }
                i += 1;
            }
            let t: String = b[s..i.min(b.len())].iter().collect();
            i += 1;
            (Kind::Str, t)
        } else if c == '\'' {
            let s = i;
            i += 1;
            while i < b.len() && b[i] != '\'' && b[i] != '\n' {
                if b[i] == '\\' {
                    i += 1;
                }
                i += 1;
            }
            i += 1;
            (Kind::Num, b[s..i.min(b.len())].iter().collect())
        } else {
            let rest: String = b[i..(i + 3).min(b.len())].iter().collect();
            let p = PUNCT3
                .iter()
                .find(|p| rest.starts_with(**p))
                .or_else(|| PUNCT2.iter().find(|p| rest.starts_with(**p)))
                .map(|p| p.to_string())
                .unwrap_or_else(|| c.to_string());
            i += p.chars().count();
            (Kind::Punct, p)
        };
        if kind == Kind::Punct {
            if text == "{" {
                depth += 1;
            } else if text == "}" {
                depth -= 1;
            }
        }
        let d = take_doc(&mut doc, doc_end_line, tok_line);
        out.push(Token { kind, text, line: tok_line, doc: d });
    }
    out
}

fn take_doc(doc: &mut Vec<String>, end: usize, line: usize) -> Option<Vec<String>> {
    if doc.is_empty() {
        return None;
    }
    let d = std::mem::take(doc);
    (end + 1 == line).then_some(d)
}
