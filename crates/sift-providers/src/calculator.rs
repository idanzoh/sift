//! Inline calculator: arithmetic, precedence, unary minus, implicit multiplication, percent
//! semantics (`15% of 200`, `200 + 10%`), functions, constants, base literals and base
//! conversions. The parser is purely local and never panics on arbitrary input.

use sift_core::model::{
    ActionKind, IconRef, PreviewData, ResultAction, ResultCategory, ResultItem,
};
use sift_core::provider::{ProviderContext, ResultProvider};
use sift_core::SearchQuery;

use crate::util::{encode_payload, format_number, format_sig, parse_number};

pub const PROVIDER_ID: &str = "calculator";

const MAX_INPUT_CHARS: usize = 512;

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Caret,
    Percent,
    Bang,
    LParen,
    RParen,
    Sqrt,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalcError {
    Incomplete,
    Syntax,
    DivideByZero,
    Domain(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Num(f64),
    Neg(Box<Node>),
    Percent(Box<Node>),
    Fact(Box<Node>),
    Sqrt(Box<Node>),
    Func(String, Box<Node>),
    Pow(Box<Node>, Box<Node>),
    Add(Box<Node>, Box<Node>),
    Sub(Box<Node>, Box<Node>),
    Mul(Box<Node>, Box<Node>),
    Div(Box<Node>, Box<Node>),
    Mod(Box<Node>, Box<Node>),
    Of(Box<Node>, Box<Node>),
}

/// Preprocess whole-word operator phrases (`divided by`, `square root of`, `squared`, …) into
/// symbols while leaving identifiers like `sin`, `pi`, `deg` intact.
fn preprocess(input: &str) -> String {
    #[derive(Clone)]
    enum Piece {
        Word { original: String, lower: String },
        Sep(String),
    }

    fn next_words(
        pieces: &[Piece],
        start: usize,
        count: usize,
    ) -> Option<Vec<(usize, String, String)>> {
        let mut found: Vec<(usize, String, String)> = Vec::new();
        let mut idx = start + 1;
        while idx < pieces.len() && found.len() < count {
            match &pieces[idx] {
                Piece::Sep(sep) => {
                    if !sep.chars().all(char::is_whitespace) {
                        return None;
                    }
                }
                Piece::Word { original, lower } => {
                    found.push((idx, original.clone(), lower.clone()));
                }
            }
            idx += 1;
        }
        (found.len() == count).then_some(found)
    }

    let mut pieces: Vec<Piece> = Vec::new();
    let mut current = String::new();
    let mut current_is_word: Option<bool> = None;
    for ch in input.chars() {
        let is_word = ch.is_alphabetic();
        match current_is_word {
            Some(kind) if kind == is_word => current.push(ch),
            Some(kind) => {
                let taken = std::mem::take(&mut current);
                if kind {
                    pieces.push(Piece::Word {
                        original: taken,
                        lower: String::new(),
                    });
                } else {
                    pieces.push(Piece::Sep(taken));
                }
                current.push(ch);
                current_is_word = Some(is_word);
            }
            None => {
                current.push(ch);
                current_is_word = Some(is_word);
            }
        }
    }
    if !current.is_empty() {
        if current_is_word.unwrap_or(false) {
            pieces.push(Piece::Word {
                original: current,
                lower: String::new(),
            });
        } else {
            pieces.push(Piece::Sep(current));
        }
    }
    for piece in &mut pieces {
        if let Piece::Word { original, lower } = piece {
            *lower = original.to_lowercase();
        }
    }

    let mut out = String::new();
    let mut i = 0usize;
    while i < pieces.len() {
        match &pieces[i] {
            Piece::Sep(sep) => {
                out.push_str(sep);
                i += 1;
            }
            Piece::Word { original, lower } => {
                let w = lower.as_str();
                if w == "divided" {
                    if let Some(words) = next_words(&pieces, i, 1) {
                        if words[0].2 == "by" {
                            out.push_str(" / ");
                            i = words[0].0 + 1;
                            continue;
                        }
                    }
                } else if w == "square" {
                    if let Some(words) = next_words(&pieces, i, 3) {
                        if words[0].2 == "root" && words[1].2 == "of" {
                            out.push_str(" √ ");
                            i = words[2].0 + 1;
                            continue;
                        }
                    }
                    if let Some(words) = next_words(&pieces, i, 2) {
                        if words[0].2 == "root" {
                            out.push_str(" √ ");
                            i = words[1].0 + 1;
                            continue;
                        }
                    }
                } else if w == "to" {
                    if let Some(words) = next_words(&pieces, i, 4) {
                        if words[0].2 == "the" && words[1].2 == "power" && words[2].2 == "of" {
                            out.push_str(" ^ ");
                            i = words[3].0 + 1;
                            continue;
                        }
                    }
                } else if w == "squared" {
                    out.push_str(" ^ 2 ");
                    i += 1;
                    continue;
                } else if w == "cubed" {
                    out.push_str(" ^ 3 ");
                    i += 1;
                    continue;
                } else if w == "times" || w == "x" {
                    out.push_str(" * ");
                    i += 1;
                    continue;
                } else if w == "plus" {
                    out.push_str(" + ");
                    i += 1;
                    continue;
                } else if w == "minus" {
                    out.push_str(" - ");
                    i += 1;
                    continue;
                } else if w == "percent" {
                    out.push_str(" % ");
                    i += 1;
                    continue;
                } else if w == "divided" || w == "over" {
                    out.push_str(" / ");
                    i += 1;
                    continue;
                }
                out.push_str(original);
                i += 1;
            }
        }
    }
    out
}

fn tokenize(input: &str) -> Result<Vec<Tok>, CalcError> {
    let chars: Vec<char> = preprocess(input).chars().collect();
    let mut toks = Vec::new();
    let mut i = 0usize;
    let n = chars.len();
    while i < n {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        match ch {
            '+' => {
                toks.push(Tok::Plus);
                i += 1;
            }
            '-' | '−' | '–' => {
                toks.push(Tok::Minus);
                i += 1;
            }
            '*' | '×' | '·' => {
                if ch == '*' && i + 1 < n && chars[i + 1] == '*' {
                    toks.push(Tok::Caret);
                    i += 2;
                } else {
                    toks.push(Tok::Star);
                    i += 1;
                }
            }
            '/' | '÷' => {
                toks.push(Tok::Slash);
                i += 1;
            }
            '^' => {
                toks.push(Tok::Caret);
                i += 1;
            }
            '%' => {
                toks.push(Tok::Percent);
                i += 1;
            }
            '!' => {
                toks.push(Tok::Bang);
                i += 1;
            }
            '(' | '[' | '{' => {
                toks.push(Tok::LParen);
                i += 1;
            }
            ')' | ']' | '}' => {
                toks.push(Tok::RParen);
                i += 1;
            }
            '√' => {
                toks.push(Tok::Sqrt);
                i += 1;
            }
            'π' | 'Π' => {
                toks.push(Tok::Ident("pi".into()));
                i += 1;
            }
            '²' => {
                toks.push(Tok::Caret);
                toks.push(Tok::Num(2.0));
                i += 1;
            }
            '³' => {
                toks.push(Tok::Caret);
                toks.push(Tok::Num(3.0));
                i += 1;
            }
            '°' => {
                toks.push(Tok::Ident("deg".into()));
                i += 1;
            }
            c if c.is_ascii_digit() || (c == '.' && i + 1 < n && chars[i + 1].is_ascii_digit()) => {
                // Base-prefixed integer literals.
                if c == '0'
                    && i + 1 < n
                    && matches!(chars[i + 1], 'x' | 'X' | 'b' | 'B' | 'o' | 'O')
                {
                    let radix = match chars[i + 1].to_ascii_lowercase() {
                        'x' => 16,
                        'b' => 2,
                        _ => 8,
                    };
                    let mut j = i + 2;
                    let mut digits = String::new();
                    while j < n && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                        let valid = chars[j].is_digit(radix) || chars[j] == '_';
                        if !valid {
                            break;
                        }
                        if chars[j] != '_' {
                            digits.push(chars[j]);
                        }
                        j += 1;
                    }
                    if !digits.is_empty() {
                        if let Ok(v) = u64::from_str_radix(&digits, radix) {
                            toks.push(Tok::Num(v as f64));
                            i = j;
                            continue;
                        }
                    }
                    return Err(CalcError::Syntax);
                }
                let start = i;
                let mut seen_dot = false;
                while i < n {
                    let c2 = chars[i];
                    if c2.is_ascii_digit() || c2 == '_' {
                        i += 1;
                    } else if c2 == ',' || c2 == '.' {
                        if c2 == '.' && seen_dot {
                            break;
                        }
                        if c2 == '.' {
                            seen_dot = true;
                        }
                        i += 1;
                    } else {
                        break;
                    }
                }
                // Scientific notation only when followed by digits.
                if i < n && (chars[i] == 'e' || chars[i] == 'E') {
                    let mut j = i + 1;
                    if j < n && (chars[j] == '+' || chars[j] == '-') {
                        j += 1;
                    }
                    if j < n && chars[j].is_ascii_digit() {
                        while j < n && chars[j].is_ascii_digit() {
                            j += 1;
                        }
                        i = j;
                    }
                }
                let raw: String = chars[start..i].iter().collect();
                let value = parse_number(&raw).ok_or(CalcError::Syntax)?;
                toks.push(Tok::Num(value));
            }
            c if c.is_alphabetic() => {
                let start = i;
                while i < n && (chars[i].is_alphabetic() || chars[i] == '_') {
                    i += 1;
                }
                let mut word: String = chars[start..i].iter().collect::<String>().to_lowercase();
                if word == "log" && i < n && chars[i].is_ascii_digit() {
                    let digit_start = i;
                    while i < n && chars[i].is_ascii_digit() {
                        i += 1;
                    }
                    let suffix: String = chars[digit_start..i].iter().collect();
                    if suffix == "2" || suffix == "10" {
                        word.push_str(&suffix);
                    } else {
                        i = digit_start;
                    }
                }
                toks.push(Tok::Ident(word));
            }
            _ => return Err(CalcError::Syntax),
        }
    }
    Ok(toks)
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn next(&mut self) -> Option<Tok> {
        let tok = self.toks.get(self.pos).cloned();
        if tok.is_some() {
            self.pos += 1;
        }
        tok
    }

    fn starts_factor(&self) -> bool {
        matches!(
            self.peek(),
            Some(Tok::Num(_)) | Some(Tok::Ident(_)) | Some(Tok::LParen) | Some(Tok::Sqrt)
        )
    }

    fn parse_expr(&mut self) -> Result<Node, CalcError> {
        self.depth += 1;
        if self.depth > 128 {
            self.depth -= 1;
            return Err(CalcError::Syntax);
        }
        let result = self.parse_add();
        self.depth -= 1;
        result
    }

    fn parse_add(&mut self) -> Result<Node, CalcError> {
        let mut lhs = self.parse_mul()?;
        loop {
            match self.peek() {
                Some(Tok::Plus) => {
                    self.pos += 1;
                    let rhs = self.parse_mul().map_err(incomplete_or)?;
                    lhs = Node::Add(Box::new(lhs), Box::new(rhs));
                }
                Some(Tok::Minus) => {
                    self.pos += 1;
                    let rhs = self.parse_mul().map_err(incomplete_or)?;
                    lhs = Node::Sub(Box::new(lhs), Box::new(rhs));
                }
                _ => break,
            }
        }
        Ok(lhs)
    }

    fn parse_mul(&mut self) -> Result<Node, CalcError> {
        let mut lhs = self.parse_unary()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Star) => Some("mul"),
                Some(Tok::Slash) => Some("div"),
                Some(Tok::Ident(w)) if w == "of" => Some("of"),
                Some(Tok::Ident(w)) if w == "mod" => Some("mod"),
                _ => None,
            };
            if let Some(op) = op {
                self.pos += 1;
                let rhs = self.parse_unary().map_err(incomplete_or)?;
                lhs = match op {
                    "mul" | "of" => Node::Of(Box::new(lhs), Box::new(rhs)),
                    "div" => Node::Div(Box::new(lhs), Box::new(rhs)),
                    _ => Node::Mod(Box::new(lhs), Box::new(rhs)),
                };
                continue;
            }
            // Implicit multiplication: `2(3+4)`, `2π`, `2 sqrt(9)`, `(1+2)(3+4)`.
            if self.starts_factor() {
                // Avoid treating a lone number followed by a number as multiplication? It's
                // harmless (`2 3` → 6) and keeps the rule simple.
                let rhs = self.parse_unary()?;
                lhs = Node::Mul(Box::new(lhs), Box::new(rhs));
                continue;
            }
            break;
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<Node, CalcError> {
        match self.peek() {
            Some(Tok::Minus) => {
                self.pos += 1;
                let inner = self.parse_unary().map_err(incomplete_or)?;
                Ok(Node::Neg(Box::new(inner)))
            }
            Some(Tok::Plus) => {
                self.pos += 1;
                self.parse_unary()
            }
            Some(Tok::Sqrt) => {
                self.pos += 1;
                let inner = self.parse_unary().map_err(incomplete_or)?;
                Ok(Node::Sqrt(Box::new(inner)))
            }
            _ => self.parse_power(),
        }
    }

    fn parse_power(&mut self) -> Result<Node, CalcError> {
        let base = self.parse_postfix()?;
        if matches!(self.peek(), Some(Tok::Caret)) {
            self.pos += 1;
            let exp = self.parse_unary().map_err(incomplete_or)?;
            Ok(Node::Pow(Box::new(base), Box::new(exp)))
        } else {
            Ok(base)
        }
    }

    fn parse_postfix(&mut self) -> Result<Node, CalcError> {
        let mut node = self.parse_primary()?;
        loop {
            match self.peek() {
                Some(Tok::Percent) => {
                    self.pos += 1;
                    node = Node::Percent(Box::new(node));
                }
                Some(Tok::Bang) => {
                    self.pos += 1;
                    node = Node::Fact(Box::new(node));
                }
                Some(Tok::Ident(w)) if w == "squared" => {
                    self.pos += 1;
                    node = Node::Pow(Box::new(node), Box::new(Node::Num(2.0)));
                }
                _ => break,
            }
        }
        Ok(node)
    }

    fn parse_primary(&mut self) -> Result<Node, CalcError> {
        let Some(tok) = self.next() else {
            return Err(CalcError::Incomplete);
        };
        match tok {
            Tok::Num(v) => Ok(Node::Num(v)),
            Tok::LParen => {
                let inner = self.parse_expr()?;
                match self.next() {
                    Some(Tok::RParen) => Ok(inner),
                    None => Err(CalcError::Incomplete),
                    _ => Err(CalcError::Syntax),
                }
            }
            Tok::Ident(word) => {
                if let Some(value) = constant(&word) {
                    return Ok(Node::Num(value));
                }
                if is_function(&word) {
                    let arg = if matches!(self.peek(), Some(Tok::LParen)) {
                        self.pos += 1;
                        let inner = self.parse_expr()?;
                        match self.next() {
                            Some(Tok::RParen) => inner,
                            None => return Err(CalcError::Incomplete),
                            _ => return Err(CalcError::Syntax),
                        }
                    } else {
                        self.parse_unary().map_err(incomplete_or)?
                    };
                    return Ok(Node::Func(word, Box::new(arg)));
                }
                Err(CalcError::Syntax)
            }
            Tok::Sqrt => {
                let inner = self.parse_unary().map_err(incomplete_or)?;
                Ok(Node::Sqrt(Box::new(inner)))
            }
            _ => Err(CalcError::Syntax),
        }
    }
}

fn incomplete_or(err: CalcError) -> CalcError {
    match err {
        CalcError::Syntax => CalcError::Incomplete,
        other => other,
    }
}

fn constant(word: &str) -> Option<f64> {
    match word {
        "pi" => Some(std::f64::consts::PI),
        "e" => Some(std::f64::consts::E),
        "tau" => Some(std::f64::consts::TAU),
        "deg" | "degree" | "degrees" => Some(std::f64::consts::PI / 180.0),
        "rad" | "radian" | "radians" => Some(1.0),
        _ => None,
    }
}

fn is_function(word: &str) -> bool {
    matches!(
        word,
        "sin"
            | "cos"
            | "tan"
            | "asin"
            | "acos"
            | "atan"
            | "sinh"
            | "cosh"
            | "tanh"
            | "log"
            | "log10"
            | "ln"
            | "log2"
            | "sqrt"
            | "cbrt"
            | "abs"
            | "exp"
            | "floor"
            | "ceil"
            | "round"
            | "fact"
            | "factorial"
    )
}

pub fn parse(input: &str) -> Result<Node, CalcError> {
    if input.chars().count() > MAX_INPUT_CHARS {
        return Err(CalcError::Syntax);
    }
    let cleaned = clean_expression(input);
    let toks = tokenize(&cleaned)?;
    if toks.is_empty() {
        return Err(CalcError::Incomplete);
    }
    let mut parser = Parser {
        toks,
        pos: 0,
        depth: 0,
    };
    let node = parser.parse_expr()?;
    if parser.pos != parser.toks.len() {
        return Err(CalcError::Syntax);
    }
    Ok(node)
}

fn factorial(n: f64) -> Result<f64, CalcError> {
    if n < 0.0 || n.fract() != 0.0 || n > 170.0 {
        return Err(CalcError::Domain(
            "factorial is only defined for integers 0..=170".into(),
        ));
    }
    let mut acc = 1.0f64;
    let count = n as u32;
    for k in 2..=count {
        acc *= k as f64;
    }
    Ok(acc)
}

pub fn eval(node: &Node) -> Result<f64, CalcError> {
    let value = match node {
        Node::Num(v) => *v,
        Node::Neg(inner) => -eval(inner)?,
        Node::Percent(inner) => eval(inner)? / 100.0,
        Node::Fact(inner) => factorial(eval(inner)?)?,
        Node::Sqrt(inner) => {
            let v = eval(inner)?;
            if v < 0.0 {
                return Err(CalcError::Domain("square root of a negative number".into()));
            }
            v.sqrt()
        }
        Node::Func(name, inner) => {
            let v = eval(inner)?;
            match name.as_str() {
                "sin" => v.sin(),
                "cos" => v.cos(),
                "tan" => v.tan(),
                "asin" => {
                    if !(-1.0..=1.0).contains(&v) {
                        return Err(CalcError::Domain("asin domain".into()));
                    }
                    v.asin()
                }
                "acos" => {
                    if !(-1.0..=1.0).contains(&v) {
                        return Err(CalcError::Domain("acos domain".into()));
                    }
                    v.acos()
                }
                "atan" => v.atan(),
                "sinh" => v.sinh(),
                "cosh" => v.cosh(),
                "tanh" => v.tanh(),
                "log" | "log10" => {
                    if v <= 0.0 {
                        return Err(CalcError::Domain("log domain".into()));
                    }
                    v.log10()
                }
                "ln" => {
                    if v <= 0.0 {
                        return Err(CalcError::Domain("ln domain".into()));
                    }
                    v.ln()
                }
                "log2" => {
                    if v <= 0.0 {
                        return Err(CalcError::Domain("log2 domain".into()));
                    }
                    v.log2()
                }
                "sqrt" => {
                    if v < 0.0 {
                        return Err(CalcError::Domain("square root of a negative number".into()));
                    }
                    v.sqrt()
                }
                "cbrt" => v.cbrt(),
                "abs" => v.abs(),
                "exp" => v.exp(),
                "floor" => v.floor(),
                "ceil" => v.ceil(),
                "round" => v.round(),
                "fact" | "factorial" => factorial(v)?,
                _ => return Err(CalcError::Syntax),
            }
        }
        Node::Pow(base, exp) => {
            let b = eval(base)?;
            let e = eval(exp)?;
            if b == 0.0 && e < 0.0 {
                return Err(CalcError::DivideByZero);
            }
            if b < 0.0 && e.fract() != 0.0 {
                return Err(CalcError::Domain(
                    "negative base with fractional exponent".into(),
                ));
            }
            b.powf(e)
        }
        Node::Add(l, r) => {
            let lv = eval(l)?;
            let rv = eval(r)?;
            if matches!(**r, Node::Percent(_)) {
                lv + lv * rv
            } else {
                lv + rv
            }
        }
        Node::Sub(l, r) => {
            let lv = eval(l)?;
            let rv = eval(r)?;
            if matches!(**r, Node::Percent(_)) {
                lv - lv * rv
            } else {
                lv - rv
            }
        }
        Node::Mul(l, r) | Node::Of(l, r) => eval(l)? * eval(r)?,
        Node::Div(l, r) => {
            let rv = eval(r)?;
            if rv == 0.0 {
                return Err(CalcError::DivideByZero);
            }
            eval(l)? / rv
        }
        Node::Mod(l, r) => {
            let rv = eval(r)?;
            if rv == 0.0 {
                return Err(CalcError::DivideByZero);
            }
            eval(l)? % rv
        }
    };
    if value.is_nan() || value.is_infinite() {
        return Err(CalcError::Domain("result is not a finite number".into()));
    }
    Ok(value)
}

/// Evaluate a full expression string.
pub fn evaluate(input: &str) -> Result<f64, CalcError> {
    let node = parse(input)?;
    eval(&node)
}

fn is_phone_like(input: &str) -> bool {
    let trimmed = input.trim();
    if !trimmed.starts_with('+') {
        return false;
    }
    let rest = &trimmed[1..];
    let digits = rest.chars().filter(|c| c.is_ascii_digit()).count();
    digits >= 7
        && rest
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, ' ' | '-' | '(' | ')' | '.'))
}

fn is_date_like(input: &str) -> bool {
    let trimmed = input.trim();
    let parts: Vec<&str> = trimmed.split('/').collect();
    if parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    {
        return true;
    }
    let parts: Vec<&str> = trimmed.split('-').collect();
    if parts.len() == 3
        && parts[0].len() == 4
        && parts[1].len() <= 2
        && parts[2].len() <= 2
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    {
        return true;
    }
    // Bare version strings (`26.1.2`) and bare numbers have no math signal anyway.
    false
}

fn looks_mathematical(input: &str) -> bool {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_INPUT_CHARS {
        return false;
    }
    let lower = trimmed.to_lowercase();
    if is_phone_like(trimmed) || is_date_like(trimmed) {
        return false;
    }
    let has_digit = trimmed.chars().any(|c| c.is_ascii_digit());
    let has_op = trimmed.chars().any(|c| {
        matches!(
            c,
            '+' | '-'
                | '*'
                | '/'
                | '^'
                | '!'
                | '%'
                | '('
                | ')'
                | '×'
                | '÷'
                | '−'
                | '√'
                | 'π'
                | '²'
                | '³'
        )
    });
    let word_tokens = || {
        lower
            .split(|c: char| !c.is_alphanumeric())
            .filter(|t| !t.is_empty())
    };
    let signal_words = [
        "sqrt",
        "sin",
        "cos",
        "tan",
        "asin",
        "acos",
        "atan",
        "sinh",
        "cosh",
        "tanh",
        "log",
        "ln",
        "log2",
        "pi",
        "tau",
        "times",
        "plus",
        "minus",
        "divided",
        "squared",
        "cubed",
        "percent",
        "of",
        "mod",
        "abs",
        "floor",
        "ceil",
        "round",
        "exp",
        "fact",
        "factorial",
        "root",
        "deg",
        "degrees",
        "rad",
        "radians",
        "cbrt",
    ];
    let has_word_signal = word_tokens().any(|t| signal_words.contains(&t));
    let has_base_prefix = lower.contains("0x") || lower.contains("0b") || lower.contains("0o");
    if !(has_op || has_word_signal || has_base_prefix) {
        return false;
    }
    if !has_digit {
        // Allow `sin(pi)`, `√pi` style constant-only expressions, but not bare `pi`.
        let has_pi_or_e = word_tokens().any(|t| t == "pi" || t == "tau")
            || lower.contains("π")
            || word_tokens().any(|t| t == "e" && (lower.contains("ln") || lower.contains("log")));
        let has_func = word_tokens().any(|t| {
            matches!(
                t,
                "sin"
                    | "cos"
                    | "tan"
                    | "ln"
                    | "log"
                    | "log2"
                    | "exp"
                    | "sqrt"
                    | "abs"
                    | "round"
                    | "floor"
                    | "ceil"
            )
        }) || lower.contains('√');
        if !(has_pi_or_e && has_func) {
            return false;
        }
    }
    true
}

fn is_ambiguous_ratio(input: &str) -> bool {
    let trimmed = input.trim();
    let parts: Vec<&str> = trimmed.split('/').collect();
    if parts.len() != 2 {
        return false;
    }
    let Some(a) = parts[0].trim().parse::<i64>().ok() else {
        return false;
    };
    let Some(b) = parts[1].trim().parse::<i64>().ok() else {
        return false;
    };
    (1..=31).contains(&a)
        && (1..=31).contains(&b)
        && !trimmed.contains(' ')
        && !trimmed.contains('.')
}

#[derive(Debug, Clone, PartialEq)]
pub struct EvalOutcome {
    pub value: f64,
    pub display: String,
    pub copy: String,
    pub expression: String,
}

fn base_name(name: &str) -> Option<u32> {
    match name {
        "decimal" | "dec" | "base 10" | "base10" => Some(10),
        "hex" | "hexadecimal" | "base 16" | "base16" => Some(16),
        "binary" | "bin" | "base 2" | "base2" => Some(2),
        "octal" | "oct" | "base 8" | "base8" => Some(8),
        _ => None,
    }
}

fn parse_integer_literal(s: &str) -> Option<u64> {
    let t = s.trim().replace('_', "");
    let lower = t.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("0x") {
        u64::from_str_radix(rest, 16).ok()
    } else if let Some(rest) = lower.strip_prefix("0b") {
        u64::from_str_radix(rest, 2).ok()
    } else if let Some(rest) = lower.strip_prefix("0o") {
        u64::from_str_radix(rest, 8).ok()
    } else {
        t.parse::<u64>().ok()
    }
}

fn try_base_conversion(input: &str) -> Option<(String, String, String)> {
    let lower = input.to_lowercase();
    for sep in [" in ", " to ", " as "] {
        if let Some(idx) = lower.rfind(sep) {
            let left = input[..idx].trim();
            let right = input[idx + sep.len()..].trim().to_lowercase();
            let radix = base_name(&right)?;
            let value = parse_integer_literal(left)?;
            let (display, base_label) = match radix {
                16 => (format!("0x{value:X}"), "hexadecimal"),
                2 => (format!("0b{value:b}"), "binary"),
                8 => (format!("0o{value:o}"), "octal"),
                _ => (format!("{value}"), "decimal"),
            };
            return Some((
                display,
                format!("{left} in {base_label}"),
                base_label.to_string(),
            ));
        }
    }
    None
}

fn action_copy(text: &str, title: &str, primary: bool) -> ResultAction {
    let action_id = format!("sp.copy:{}", encode_payload(text));
    ResultAction {
        id: action_id.clone(),
        title: title.to_string(),
        kind: ActionKind::CopyText {
            text: text.to_string(),
        },
        shortcut: if primary { Some("Enter".into()) } else { None },
        is_primary: primary,
    }
}

fn open_calculator_action() -> ResultAction {
    ResultAction {
        id: "sp.calc.open".into(),
        title: "Open in Calculator".into(),
        kind: ActionKind::RunCommand {
            program: "calc.exe".into(),
            args: Vec::new(),
        },
        shortcut: None,
        is_primary: false,
    }
}

fn arithmetic_item(_expression: &str, outcome: &EvalOutcome, score: f32) -> ResultItem {
    let id = format!("calc:{}", encode_payload(&outcome.copy));
    let mut item = ResultItem::new(
        id,
        outcome.display.clone(),
        ResultCategory::Calculation,
        IconRef::Symbol {
            name: "calculator".into(),
        },
        score,
        PROVIDER_ID,
    )
    .with_subtitle(format!("= {}", outcome.expression))
    .with_action(action_copy(&outcome.copy, "Copy Result", true))
    .with_action(open_calculator_action())
    .with_metadata("kind", "calculation")
    .with_metadata("expression", outcome.expression.clone())
    .with_metadata("result", outcome.display.clone())
    .with_metadata("copy", outcome.copy.clone());
    item.badge = Some("Calculator".into());
    item.preview = PreviewData::Calculation {
        expression: outcome.expression.clone(),
        result: outcome.display.clone(),
    };
    item
}

fn error_item(expression: &str, message: &str, score: f32) -> ResultItem {
    let id = format!("calc-error:{}", encode_payload(expression));
    let mut item = ResultItem::new(
        id,
        message,
        ResultCategory::Calculation,
        IconRef::Symbol {
            name: "calculator".into(),
        },
        score,
        PROVIDER_ID,
    )
    .with_subtitle(format!("= {}", expression))
    .with_metadata("kind", "calculation")
    .with_metadata("error", message);
    item.badge = Some("Calculator".into());
    item.preview = PreviewData::Calculation {
        expression: expression.to_string(),
        result: message.to_string(),
    };
    item
}

pub struct CalculatorProvider;

impl Default for CalculatorProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl CalculatorProvider {
    pub fn new() -> Self {
        Self
    }
}

/// Strip an optional leading `=` or `calculate ` prefix; returns the expression echo.
fn clean_expression(raw: &str) -> String {
    let mut text = raw.trim();
    if let Some(rest) = text.strip_prefix('=') {
        text = rest.trim();
    }
    let lower = text.to_lowercase();
    for prefix in ["calculate ", "calc ", "what is ", "what's "] {
        if lower.starts_with(prefix) && text.len() > prefix.len() {
            let trimmed = &text[prefix.len()..];
            if trimmed.trim_end().ends_with('?') {
                text = trimmed.trim().trim_end_matches('?').trim();
            } else {
                text = trimmed.trim();
            }
            break;
        }
    }
    text.trim().to_string()
}

impl ResultProvider for CalculatorProvider {
    fn id(&self) -> &str {
        PROVIDER_ID
    }

    fn name(&self) -> &str {
        "Calculator"
    }

    fn categories(&self) -> &[ResultCategory] {
        &[ResultCategory::Calculation]
    }

    fn query(&self, _ctx: &ProviderContext<'_>, query: &SearchQuery) -> Vec<ResultItem> {
        let raw = query.raw.trim();
        if raw.is_empty() || raw.chars().count() > MAX_INPUT_CHARS {
            return Vec::new();
        }
        let expression = clean_expression(raw);
        if expression.is_empty() {
            return Vec::new();
        }

        if let Some((display, subtitle, base)) = try_base_conversion(&expression) {
            let id = format!("calc:{}", encode_payload(&display));
            let mut item = ResultItem::new(
                id,
                display.clone(),
                ResultCategory::Calculation,
                IconRef::Symbol {
                    name: "calculator".into(),
                },
                0.91,
                PROVIDER_ID,
            )
            .with_subtitle(subtitle.clone())
            .with_action(action_copy(&display, "Copy Result", true))
            .with_action(open_calculator_action())
            .with_metadata("kind", "calculation")
            .with_metadata("base", base)
            .with_metadata("result", display.clone())
            .with_metadata("copy", display.clone());
            item.badge = Some("Calculator".into());
            item.preview = PreviewData::Calculation {
                expression: expression.clone(),
                result: format!("{display} ({subtitle})"),
            };
            return vec![item];
        }

        if !looks_mathematical(&expression) {
            return Vec::new();
        }
        let score = if is_ambiguous_ratio(&expression) {
            0.40
        } else {
            0.92
        };
        match evaluate(&expression) {
            Ok(value) => {
                let display = format_number(value);
                let copy = format_sig(value, 12);
                let outcome = EvalOutcome {
                    value,
                    display,
                    copy,
                    expression: expression.clone(),
                };
                vec![arithmetic_item(&expression, &outcome, score)]
            }
            Err(CalcError::DivideByZero) => {
                vec![error_item(&expression, "Cannot divide by zero", 0.90)]
            }
            Err(CalcError::Domain(_msg)) => vec![error_item(&expression, "Not a number", 0.88)],
            Err(CalcError::Incomplete) | Err(CalcError::Syntax) => {
                let _ = raw;
                Vec::new()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sift_core::config::AppConfig;

    fn search(text: &str) -> Vec<ResultItem> {
        let config = AppConfig::default();
        let ctx = ProviderContext {
            config: &config,
            request_id: 1,
        };
        let lower = text.to_lowercase();
        let terms: Vec<String> = lower
            .split_whitespace()
            .map(|t| t.trim_matches('"').to_string())
            .filter(|t| !t.is_empty())
            .collect();
        let query = SearchQuery {
            raw: text.to_string(),
            text: terms.join(" "),
            terms,
            phrases: Vec::new(),
            filters: Vec::new(),
            limit: 12,
            ..Default::default()
        };
        CalculatorProvider::new().query(&ctx, &query)
    }

    fn value(expr: &str) -> f64 {
        evaluate(expr).unwrap_or_else(|e| panic!("failed to evaluate {expr:?}: {e:?}"))
    }

    #[test]
    fn golden_arithmetic_examples() {
        assert_eq!(format_number(value("956*23.94")), "22886.64");
        assert_eq!(format_number(value("2020/15")), "134.666666667");
        assert_eq!(format_number(value("√144")), "12");
        assert_eq!(format_number(value("15% of 85")), "12.75");
        assert_eq!(format_number(value("120 × 1.08")), "129.6");
        assert_eq!(format_number(value("2(3+4)")), "14");
        assert_eq!(format_number(value("2π")), "6.28318530718");
        assert_eq!(format_number(value("(2+3)*4")), "20");
        assert_eq!(format_number(value("2^3^2")), "512");
        assert_eq!(format_number(value("-2^2")), "-4");
        assert_eq!(format_number(value("2^-3")), "0.125");
        assert_eq!(format_number(value("1,000 + 500")), "1500");
        assert_eq!(format_number(value("2 squared")), "4");
        assert_eq!(format_number(value("square root of 81")), "9");
        assert_eq!(format_number(value("10 divided by 4")), "2.5");
        assert_eq!(format_number(value("7 mod 4")), "3");
        assert_eq!(format_number(value("5!")), "120");
        assert_eq!(format_number(value("factorial(5)")), "120");
    }

    #[test]
    fn percent_semantics() {
        assert_eq!(format_number(value("15% of 200")), "30");
        assert_eq!(format_number(value("200+10%")), "220");
        assert_eq!(format_number(value("200 - 10%")), "180");
        assert_eq!(format_number(value("50%")), "0.5");
        assert_eq!(format_number(value("200 * 10%")), "20");
    }

    #[test]
    fn functions_and_constants() {
        assert!((value("sin(30deg)") - 0.5).abs() < 1e-12);
        assert!((value("cos(60deg)") - 0.5).abs() < 1e-12);
        assert!((value("tan(45deg)") - 1.0).abs() < 1e-12);
        assert!((value("asin(0.5)") - std::f64::consts::FRAC_PI_6).abs() < 1e-12);
        assert!((value("acos(0.5)") - std::f64::consts::FRAC_PI_3).abs() < 1e-12);
        assert!((value("atan(1)") - std::f64::consts::FRAC_PI_4).abs() < 1e-12);
        assert!(value("sinh(0)").abs() < 1e-12);
        assert!((value("cosh(0)") - 1.0).abs() < 1e-12);
        assert!(value("tanh(0)").abs() < 1e-12);
        assert_eq!(format_number(value("log(100)")), "2");
        assert_eq!(format_number(value("ln(e)")), "1");
        assert_eq!(format_number(value("log2(8)")), "3");
        assert_eq!(format_number(value("sqrt(2)")), "1.41421356237");
        assert_eq!(format_number(value("cbrt(27)")), "3");
        assert_eq!(format_number(value("abs(-5)")), "5");
        assert_eq!(format_number(value("floor(2.7)")), "2");
        assert_eq!(format_number(value("ceil(2.1)")), "3");
        assert_eq!(format_number(value("round(2.5)")), "3");
        assert_eq!(format_number(value("floor(exp(0))")), "1");
    }

    #[test]
    fn base_literals_and_conversions() {
        assert_eq!(format_number(value("0xFF + 1")), "256");
        assert_eq!(format_number(value("0b1010")), "10");
        assert_eq!(format_number(value("0o17")), "15");
        let items = search("0xFF in decimal");
        assert_eq!(items[0].title, "255");
        let items = search("255 in hex");
        assert_eq!(items[0].title, "0xFF");
        let items = search("10 in binary");
        assert_eq!(items[0].title, "0b1010");
        let items = search("255 in octal");
        assert_eq!(items[0].title, "0o377");
    }

    #[test]
    fn errors_do_not_panic_and_show_cards() {
        let items = search("10/0");
        assert_eq!(items[0].title, "Cannot divide by zero");
        let items = search("sqrt(-1)");
        assert_eq!(items[0].title, "Not a number");
        assert!(search("2+").is_empty());
        for bad in [
            "",
            " ",
            "(((((",
            "1e999999",
            "1/0/0",
            "sin(",
            "!!!!",
            "0xZZ",
            "9".repeat(2000).as_str(),
            "1+++++",
            "π^π^π",
            "%%%",
            "()",
            "1..2",
            "--",
            "√",
            "log(0)",
            "ln(-5)",
            "1e308*1e308",
            "🎉+1",
            "factorial(3.5)",
            "(-1)!",
        ] {
            let items = search(bad);
            for item in &items {
                assert!(matches!(
                    item.preview,
                    PreviewData::Calculation { .. } | PreviewData::Error { .. }
                ));
            }
            let _ = evaluate(bad);
        }
    }

    #[test]
    fn non_math_queries_do_not_trigger() {
        assert!(search("2024").is_empty());
        assert!(search("26.1.2").is_empty());
        assert!(search("14:30").is_empty());
        assert!(search("+972 54 123 4567").is_empty());
        assert!(search("22/12/2026").is_empty());
        assert!(search("weather tel aviv").is_empty());
        let ambiguous = search("22/12");
        assert_eq!(ambiguous.len(), 1);
        assert!(ambiguous[0].score < 0.5, "date-like ratio should rank low");
        let clear = search("2020/15");
        assert!(clear[0].score > 0.9);
    }

    #[test]
    fn calc_items_carry_actions_and_preview() {
        let items = search("956*23.94");
        let item = &items[0];
        assert_eq!(item.category, ResultCategory::Calculation);
        assert_eq!(item.title, "22886.64");
        assert_eq!(item.provider, "calculator");
        assert_eq!(item.actions.len(), 2);
        assert_eq!(item.actions[0].title, "Copy Result");
        assert!(item.actions[0].is_primary);
        assert_eq!(item.actions[0].shortcut.as_deref(), Some("Enter"));
        match &item.actions[0].kind {
            ActionKind::CopyText { text } => assert_eq!(text, "22886.64"),
            other => panic!("unexpected kind {other:?}"),
        }
        assert_eq!(item.actions[1].id, "sp.calc.open");
        match &item.preview {
            PreviewData::Calculation { expression, result } => {
                assert_eq!(expression, "956*23.94");
                assert_eq!(result, "22886.64");
            }
            other => panic!("unexpected preview {other:?}"),
        }
        assert_eq!(
            item.metadata.get("copy").map(String::as_str),
            Some("22886.64")
        );
    }

    #[test]
    fn natural_language_phrases() {
        assert_eq!(format_number(value("what is 12 plus 8")), "20");
        assert_eq!(format_number(value("12 + 8")), "20");
        let items = search("= 6 * 7");
        assert_eq!(items[0].title, "42");
        let items = search("calculate 6 * 7");
        assert_eq!(items[0].title, "42");
    }
}
