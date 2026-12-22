use crate::Kind::{self, *};

#[derive(Debug, Clone, Copy)]
pub(crate) struct Lexeme<'s> {
    pub kind: Kind,
    pub start: usize,
    pub text: &'s str,
}

pub(crate) fn lex(mut source: &str) -> Vec<Lexeme<'_>> {
    let mut tokens = Vec::new();
    let mut start = 0;
    let mut quotes = Vec::new();
    while !source.is_empty() {
        let (kind, len) = match next(source) {
            (QuoteClose, _) if quotes.last() == Some(&ExpressionOpen) => (RParen, 1),
            pair => pair,
        };
        match kind {
            QuoteOpen | ExpressionOpen => quotes.push(kind),
            QuoteClose | ExpressionClose => {
                quotes.pop();
            }
            _ => {}
        }
        let (text, rest) = source.split_at(len);
        tokens.push(Lexeme { kind, start, text });
        start += len;
        source = rest;
    }
    tokens.push(Lexeme {
        kind: Eof,
        start,
        text: "",
    });
    tokens
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
fn name(s: &str) -> usize {
    if !s.starts_with(|c: char| word(c) && !c.is_ascii_digit()) {
        return 0;
    }
    s.len() - s.trim_start_matches(word).len()
}
fn digits(s: &str) -> usize {
    s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len()
}
fn space(c: char) -> bool {
    matches!(c, ' ' | '\r' | '\n' | '\t' | '\x0c')
}

fn next(s: &str) -> (Kind, usize) {
    let c = s.chars().next().unwrap();
    if space(c) {
        return (Space, s.len() - s.trim_start_matches(space).len());
    }
    if c == '#' {
        return (Comment, s.find(['\r', '\n']).unwrap_or(s.len()));
    }
    for prefix in ["base64", "hex"] {
        if let Some(tail) = s.strip_prefix(prefix).filter(|tail| tail.starts_with('"')) {
            let (kind, len) = string(tail);
            return (
                if kind == StringLit {
                    ByteLiteral
                } else {
                    Invalid
                },
                prefix.len() + len,
            );
        }
    }
    if c == '"' {
        return string(s);
    }
    if let Some(rest) = s.strip_prefix("_:") {
        let n = rest.len() - rest.trim_start_matches(word).len();
        if n > 0 {
            return (Blank, 2 + n);
        }
    }
    if matches!(c, '?' | '$') {
        let n = name(&s[1..]);
        if n > 0 {
            return (if c == '?' { Var } else { Capture }, 1 + n);
        }
    }
    let base = name(s);
    let mut n = base;
    while let Some(rest) = s[n..].strip_prefix("::") {
        let part = name(rest);
        if part == 0 {
            break;
        }
        n += 2 + part;
    }
    if n > base {
        return (Path, n);
    }
    if n > 0 {
        return (
            match &s[..n] {
                "true" | "false" => Bool,
                "namespace" => NamespaceKw,
                "import" => ImportKw,
                "as" => As,
                "from" => From,
                "graph" => GraphKw,
                "pattern" => PatternKw,
                "in" => In,
                "implies" => Implies,
                _ => Name,
            },
            n,
        );
    }
    if c.is_ascii_digit() {
        let mut n = digits(s);
        if s[n..].starts_with('.') && digits(&s[n + 1..]) > 0 {
            n += 1 + digits(&s[n + 1..])
        }
        if s[n..].starts_with(['e', 'E']) {
            let at = n + 1 + usize::from(s[n + 1..].starts_with(['+', '-']));
            let len = digits(&s[at..]);
            if len > 0 {
                n = at + len
            }
        }
        return (Number, n);
    }
    if c == '<'
        && let Some(len) = iri(s)
    {
        return (Iri, len);
    }
    for (op, k) in [
        ("<<(", QuoteOpen),
        (")>>", QuoteClose),
        ("<<", ExpressionOpen),
        (">>", ExpressionClose),
        ("::", Scope),
        ("^^", Datatype),
        ("==", Compare),
        ("!=", Compare),
        ("<=", Compare),
        (">=", Compare),
        ("<:", Compare),
        ("...", Ellipsis),
        ("..", Range),
        ("=>", FatArrow),
        ("->", Arrow),
    ] {
        if s.starts_with(op) {
            return (k, op.len());
        }
    }
    (
        match c {
            '(' => LParen,
            ')' => RParen,
            '{' => LBrace,
            '}' => RBrace,
            '[' => LBracket,
            ']' => RBracket,
            ',' => Comma,
            ';' => Semi,
            ':' => Colon,
            '.' => Dot,
            '=' => Equal,
            '<' | '>' => Compare,
            '!' => Bang,
            '+' => Plus,
            '-' => Minus,
            '*' => Star,
            '/' => Slash,
            '@' => At,
            '^' => Caret,
            '|' => Pipe,
            '&' => Amp,
            '?' => Question,
            _ => Invalid,
        },
        c.len_utf8(),
    )
}

fn iri(s: &str) -> Option<usize> {
    let mut scheme = true;
    for (i, c) in s.char_indices().skip(1) {
        if i == 1 && !c.is_ascii_alphabetic() {
            return None;
        }
        if scheme {
            if c == ':' {
                scheme = false
            } else if !c.is_ascii_alphanumeric() && !matches!(c, '+' | '-' | '.') {
                return None;
            }
        } else if c == '>' {
            return Some(i + 1);
        } else if c <= ' ' || "<\"{}|^\\".contains(c) {
            return None;
        }
    }
    None
}

fn string(s: &str) -> (Kind, usize) {
    let mut chars = s.char_indices().skip(1);
    let mut valid = true;
    while let Some((i, c)) = chars.next() {
        match c {
            '"' if !valid => return (Invalid, i + 1),
            '"' => return localized(s, i + 1),
            '\r' | '\n' => return (Invalid, i),
            '\\' => match chars.next() {
                Some((_, 'u')) => {
                    for _ in 0..4 {
                        if !chars
                            .clone()
                            .next()
                            .is_some_and(|(_, x)| x.is_ascii_hexdigit())
                        {
                            valid = false;
                            break;
                        }
                        chars.next();
                    }
                }
                Some((_, '"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't')) => (),
                _ => valid = false,
            },
            _ if c < ' ' => valid = false,
            _ => (),
        }
    }
    (Invalid, s.len())
}

fn localized(s: &str, n: usize) -> (Kind, usize) {
    let bytes = s.as_bytes();
    if bytes.get(n) != Some(&b'@') || !bytes.get(n + 1).is_some_and(u8::is_ascii_alphabetic) {
        return (StringLit, n);
    }
    let mut i = n + 1;
    while bytes.get(i).is_some_and(u8::is_ascii_alphabetic) {
        i += 1
    }
    while bytes.get(i) == Some(&b'-') && bytes.get(i + 1).is_some_and(u8::is_ascii_alphanumeric) {
        i += 1;
        while bytes.get(i).is_some_and(u8::is_ascii_alphanumeric) {
            i += 1
        }
    }
    if s[i..].starts_with("--ltr") || s[i..].starts_with("--rtl") {
        i += 5
    }
    (Localized, i)
}
