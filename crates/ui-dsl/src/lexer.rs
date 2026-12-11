/// Zero-copy / low-overhead lexical token for a single streamed OpenUI Lang line.
#[derive(Debug, Clone, PartialEq)]
pub enum Token<'a> {
    Directive(&'a str),   // @state, @compute, @action, @meta
    StatePtr(&'a str),    // $query, $min_price, $/nested/ptr
    Ident(&'a str),       // root, Split, sidebar, min_price
    StringLit(String),    // "..." or '...' with escapes unescaped
    Number(f64),          // 0.28, -50, 500
    LParen,               // (
    RParen,               // )
    LBracket,             // [
    RBracket,             // ]
    LBrace,               // {
    RBrace,               // }
    Comma,                // ,
    Colon,                // :
    Equals,               // =
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpannedToken<'a> {
    pub token: Token<'a>,
    pub offset: usize,
}

#[derive(Debug, Clone)]
pub struct LexOutput<'a> {
    pub tokens: Vec<SpannedToken<'a>>,
    pub autofixed_unclosed_string: bool,
}

/// Tokenizes a single line of OpenUI Lang with automatic EOL string healing.
pub fn lex_line(input: &str) -> LexOutput<'_> {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut tokens = Vec::with_capacity(16);
    let mut autofixed_unclosed_string = false;

    while i < len {
        let b = bytes[i];
        match b {
            b' ' | b'\t' | b'\r' | b'\n' => {
                i += 1;
            }
            b'#' => {
                // Comment to end of line (unless inside string, which is handled below)
                break;
            }
            b'/' if i + 1 < len && bytes[i + 1] == b'/' => {
                // `//` line comment
                break;
            }
            b'(' => {
                tokens.push(SpannedToken {
                    token: Token::LParen,
                    offset: i,
                });
                i += 1;
            }
            b')' => {
                tokens.push(SpannedToken {
                    token: Token::RParen,
                    offset: i,
                });
                i += 1;
            }
            b'[' => {
                tokens.push(SpannedToken {
                    token: Token::LBracket,
                    offset: i,
                });
                i += 1;
            }
            b']' => {
                tokens.push(SpannedToken {
                    token: Token::RBracket,
                    offset: i,
                });
                i += 1;
            }
            b'{' => {
                tokens.push(SpannedToken {
                    token: Token::LBrace,
                    offset: i,
                });
                i += 1;
            }
            b'}' => {
                tokens.push(SpannedToken {
                    token: Token::RBrace,
                    offset: i,
                });
                i += 1;
            }
            b',' => {
                tokens.push(SpannedToken {
                    token: Token::Comma,
                    offset: i,
                });
                i += 1;
            }
            b':' => {
                tokens.push(SpannedToken {
                    token: Token::Colon,
                    offset: i,
                });
                i += 1;
            }
            b'=' => {
                tokens.push(SpannedToken {
                    token: Token::Equals,
                    offset: i,
                });
                i += 1;
            }
            b'@' => {
                let start = i + 1;
                i = start;
                while i < len && is_ident_continue(bytes[i]) {
                    i += 1;
                }
                tokens.push(SpannedToken {
                    token: Token::Directive(&input[start..i]),
                    offset: start - 1,
                });
            }
            b'$' => {
                let start = i + 1;
                i = start;
                loop {
                    if i < len && (is_ident_continue(bytes[i]) || bytes[i] == b'/' || bytes[i] == b'.') {
                        i += 1;
                        continue;
                    }
                    // `$rows[0].name`: a numeric index stays in the pointer
                    let digits = bytes[(i + 1).min(len)..].iter().take_while(|c| c.is_ascii_digit()).count();
                    if i < len && bytes[i] == b'[' && digits > 0 && bytes.get(i + 1 + digits) == Some(&b']') {
                        i += digits + 2;
                        continue;
                    }
                    break;
                }
                tokens.push(SpannedToken {
                    token: Token::StatePtr(&input[start..i]),
                    offset: start - 1,
                });
            }
            b'"' | b'\'' => {
                let quote = b;
                let offset = i;
                i += 1;
                let mut buf = String::new();
                let mut closed = false;
                while i < len {
                    let ch_b = bytes[i];
                    if ch_b == b'\\' && i + 1 < len {
                        let esc = bytes[i + 1];
                        match esc {
                            b'n' => buf.push('\n'),
                            b't' => buf.push('\t'),
                            b'r' => buf.push('\r'),
                            b'"' => buf.push('"'),
                            b'\'' => buf.push('\''),
                            b'\\' => buf.push('\\'),
                            _ => {
                                buf.push('\\');
                                buf.push(esc as char);
                            }
                        }
                        i += 2;
                    } else if ch_b == quote {
                        closed = true;
                        i += 1;
                        break;
                    } else {
                        let ch = input[i..].chars().next().unwrap_or(' ');
                        buf.push(ch);
                        i += ch.len_utf8();
                    }
                }
                if !closed {
                    autofixed_unclosed_string = true;
                }
                tokens.push(SpannedToken {
                    token: Token::StringLit(buf),
                    offset,
                });
            }
            b'-' | b'0'..=b'9'
                if b.is_ascii_digit() || (b == b'-' && i + 1 < len && bytes[i + 1].is_ascii_digit()) =>
            {
                let start = i;
                if bytes[i] == b'-' {
                    i += 1;
                }
                while i < len && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                if i < len && bytes[i] == b'.' && (i + 1 >= len || bytes[i + 1] != b'.') {
                    i += 1;
                    while i < len && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                if i < len && (bytes[i] == b'e' || bytes[i] == b'E') {
                    i += 1;
                    if i < len && (bytes[i] == b'+' || bytes[i] == b'-') {
                        i += 1;
                    }
                    while i < len && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                let num = input[start..i].parse::<f64>().unwrap_or(0.0);
                tokens.push(SpannedToken {
                    token: Token::Number(num),
                    offset: start,
                });
            }
            _ if is_ident_start(b) => {
                let start = i;
                i += 1;
                while i < len && is_ident_continue(bytes[i]) {
                    i += 1;
                }
                tokens.push(SpannedToken {
                    token: Token::Ident(&input[start..i]),
                    offset: start,
                });
            }
            _ => {
                // Skip unexpected single byte/UTF-8 char cleanly so self-healing parser continues
                let ch = input[i..].chars().next().unwrap_or(' ');
                i += ch.len_utf8();
            }
        }
    }

    LexOutput {
        tokens,
        autofixed_unclosed_string,
    }
}

#[inline]
const fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

#[inline]
const fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

/// Scans a raw JavaScript `@compute` expression to extract free identifiers as reactive dependencies.
pub fn extract_js_dependencies(expr: &str) -> Vec<String> {
    const JS_RESERVED: &[&str] = &[
        "true", "false", "null", "undefined", "NaN", "Infinity", "Math", "Number", "String",
        "Boolean", "Array", "Object", "JSON", "Date", "return", "const", "let", "var", "if",
        "else", "new", "typeof", "in", "of", "function", "filter", "map", "reduce", "find",
        "some", "every", "includes", "toLowerCase", "toUpperCase", "trim", "slice", "sort",
        "concat", "join", "split", "length", "round", "floor", "ceil", "abs", "min", "max",
        "toFixed", "startsWith", "endsWith", "indexOf", "keys", "values", "entries",
    ];

    let bytes = expr.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut candidates = Vec::new();
    let mut arrow_params = Vec::new();

    // First pass: detect simple arrow parameter names (`r =>`, `(a, b) =>`) so we exclude bound locals.
    while i < len {
        if i + 1 < len && bytes[i] == b'=' && bytes[i + 1] == b'>' {
            // Walk left to extract identifier or `(a, b)`
            let mut left = i;
            while left > 0 && bytes[left - 1].is_ascii_whitespace() {
                left -= 1;
            }
            if left > 0 && bytes[left - 1] == b')' {
                let mut open = left - 1;
                while open > 0 && bytes[open] != b'(' {
                    open -= 1;
                }
                for part in expr[open + 1..left - 1].split(',') {
                    let p = part.trim();
                    if !p.is_empty() {
                        arrow_params.push(p.to_string());
                    }
                }
            } else {
                let end = left;
                while left > 0 && is_ident_continue(bytes[left - 1]) {
                    left -= 1;
                }
                if left < end {
                    arrow_params.push(expr[left..end].to_string());
                }
            }
            i += 2;
        } else {
            i += 1;
        }
    }

    i = 0;
    while i < len {
        let b = bytes[i];
        if b == b'"' || b == b'\'' || b == b'`' {
            let q = b;
            i += 1;
            while i < len {
                if bytes[i] == b'\\' {
                    i += 2;
                } else if bytes[i] == q {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        // Check if preceded by `.` (property access like `r.price`, not a top-level state key)
        let preceded_by_dot = {
            let mut k = i;
            while k > 0 && bytes[k - 1].is_ascii_whitespace() {
                k -= 1;
            }
            k > 0 && bytes[k - 1] == b'.'
        };

        if b == b'$' || is_ident_start(b) {
            let dollar = b == b'$';
            let start = if dollar { i + 1 } else { i };
            i = start;
            while i < len && is_ident_continue(bytes[i]) {
                i += 1;
            }
            if !preceded_by_dot && start < i {
                let ident = &expr[start..i];
                // `$min` names a workspace value even when `min` is also a JavaScript method.
                if (dollar || !JS_RESERVED.contains(&ident))
                    && !arrow_params.iter().any(|p| p == ident)
                    && !candidates.iter().any(|c| c == ident)
                {
                    candidates.push(ident.to_string());
                }
            }
        } else {
            let ch = expr[i..].chars().next().unwrap_or(' ');
            i += ch.len_utf8();
        }
    }

    candidates
}
