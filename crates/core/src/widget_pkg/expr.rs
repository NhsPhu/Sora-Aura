//! Sandboxed, bounded recursive-descent expression parser and evaluator for declarative
//! widget bindings (`bindings.json`).
//!
//! Enforces strict AST depth (`MAX_EXPR_DEPTH`), node count (`MAX_EXPR_NODES`), and string
//! length (`MAX_STRING_LEN`) bounds. Zero side effects, zero loops, zero arbitrary code execution.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::{WidgetPkgError, WidgetPkgResult};

/// Maximum recursive nesting depth allowed while parsing an expression.
pub const MAX_EXPR_DEPTH: usize = 16;

/// Maximum number of AST nodes allowed in a single compiled expression.
pub const MAX_EXPR_NODES: usize = 64;

/// Maximum length in bytes of any string literal or evaluated text value.
pub const MAX_STRING_LEN: usize = 512;

/// Runtime value produced by or supplied to an expression.
#[derive(Debug, Clone, PartialEq)]
pub enum ExprValue {
    Number(f64),
    Text(String),
    Bool(bool),
}

impl ExprValue {
    pub fn as_number(&self) -> f64 {
        match self {
            Self::Number(n) => sanitize_f64(*n),
            Self::Bool(b) => {
                if *b {
                    1.0
                } else {
                    0.0
                }
            }
            Self::Text(s) => s.trim().parse::<f64>().map(sanitize_f64).unwrap_or(0.0),
        }
    }

    pub fn as_bool(&self) -> bool {
        match self {
            Self::Bool(b) => *b,
            Self::Number(n) => n.is_finite() && *n != 0.0,
            Self::Text(s) => !s.is_empty() && s != "false" && s != "0",
        }
    }

    pub fn as_text(&self) -> String {
        let raw = match self {
            Self::Text(s) => s.clone(),
            Self::Bool(b) => b.to_string(),
            Self::Number(n) => {
                let n = sanitize_f64(*n);
                if n.fract() == 0.0 && n.abs() < 1e15 {
                    format!("{}", n as i64)
                } else {
                    format!("{n}")
                }
            }
        };
        truncate_utf8(raw, MAX_STRING_LEN)
    }
}

/// Read-only data environment passed into [`CompiledExpr::eval`].
pub trait ExprEnv {
    fn get(&self, path: &str) -> Option<ExprValue>;
}

impl ExprEnv for HashMap<String, ExprValue> {
    fn get(&self, path: &str) -> Option<ExprValue> {
        HashMap::get(self, path).cloned()
    }
}

impl ExprEnv for BTreeMap<String, ExprValue> {
    fn get(&self, path: &str) -> Option<ExprValue> {
        BTreeMap::get(self, path).cloned()
    }
}

/// A compiled, validated, bounded expression AST.
#[derive(Debug, Clone, PartialEq)]
pub struct CompiledExpr {
    root: ExprNode,
}

impl CompiledExpr {
    /// Parses and validates an expression string under strict depth and node-count limits.
    pub fn parse(input: &str) -> WidgetPkgResult<Self> {
        let tokens = tokenize(input)?;
        if tokens.is_empty() {
            return Err(WidgetPkgError::Expr("expression cannot be empty".into()));
        }
        let mut parser = Parser {
            tokens,
            pos: 0,
            nodes: 0,
            depth: 0,
        };
        let root = parser.parse_ternary()?;
        if parser.pos < parser.tokens.len() {
            return Err(WidgetPkgError::Expr(format!(
                "unexpected trailing token `{:?}`",
                parser.tokens[parser.pos]
            )));
        }
        Ok(Self { root })
    }

    /// Evaluates the expression against `env`, returning a bounded [`ExprValue`].
    pub fn eval<E: ExprEnv + ?Sized>(&self, env: &E) -> ExprValue {
        eval_node_opt(&self.root, env).unwrap_or(ExprValue::Number(0.0))
    }

    /// Returns the set of top-level data roots referenced by dotted paths in this expression
    /// (e.g. `audio.rms` -> `"audio"`, `time.hour` -> `"time"`).
    pub fn referenced_roots(&self) -> HashSet<String> {
        let mut roots = HashSet::new();
        collect_roots(&self.root, &mut roots);
        roots
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnaryOp {
    Neg,
    Not,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BuiltinFn {
    Clamp,
    Min,
    Max,
    Round,
    Floor,
    Ceil,
    Abs,
    Sin,
    Cos,
    Lerp,
    Pad2,
    Fmt0,
    Fmt1,
    Upper,
    Lower,
    Substr,
    Coalesce,
}

impl BuiltinFn {
    fn from_name(name: &str) -> Option<Self> {
        match name {
            "clamp" => Some(Self::Clamp),
            "min" => Some(Self::Min),
            "max" => Some(Self::Max),
            "round" => Some(Self::Round),
            "floor" => Some(Self::Floor),
            "ceil" => Some(Self::Ceil),
            "abs" => Some(Self::Abs),
            "sin" => Some(Self::Sin),
            "cos" => Some(Self::Cos),
            "lerp" => Some(Self::Lerp),
            "pad2" => Some(Self::Pad2),
            "fmt0" => Some(Self::Fmt0),
            "fmt1" => Some(Self::Fmt1),
            "upper" => Some(Self::Upper),
            "lower" => Some(Self::Lower),
            "substr" => Some(Self::Substr),
            "coalesce" => Some(Self::Coalesce),
            _ => None,
        }
    }

    fn check_arity(self, argc: usize) -> Result<(), String> {
        let ok = match self {
            Self::Round
            | Self::Floor
            | Self::Ceil
            | Self::Abs
            | Self::Sin
            | Self::Cos
            | Self::Pad2
            | Self::Fmt0
            | Self::Fmt1
            | Self::Upper
            | Self::Lower => argc == 1,
            Self::Min | Self::Max | Self::Coalesce => argc >= 2,
            Self::Clamp | Self::Lerp | Self::Substr => argc == 3,
        };
        if ok {
            Ok(())
        } else {
            Err(format!("invalid argument count {argc} for `{self:?}`"))
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum ExprNode {
    Literal(ExprValue),
    Path(String),
    Unary {
        op: UnaryOp,
        expr: Box<ExprNode>,
    },
    Binary {
        op: BinOp,
        lhs: Box<ExprNode>,
        rhs: Box<ExprNode>,
    },
    Ternary {
        cond: Box<ExprNode>,
        when_true: Box<ExprNode>,
        when_false: Box<ExprNode>,
    },
    Call {
        func: BuiltinFn,
        args: Vec<ExprNode>,
    },
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    Text(String),
    Bool(bool),
    Ident(String),
    Dot,
    Comma,
    LParen,
    RParen,
    Question,
    Colon,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Bang,
    EqEq,
    BangEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    AndAnd,
    OrOr,
}

fn tokenize(input: &str) -> WidgetPkgResult<Vec<Token>> {
    let bytes = input.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }

        // String literal ("..." or '...')
        if b == b'"' || b == b'\'' {
            let quote = b as char;
            i += 1;
            let mut s = String::new();
            let mut closed = false;
            let rest = &input[i..];
            let mut chars = rest.char_indices();
            while let Some((off, ch)) = chars.next() {
                if ch == quote {
                    i += off + 1;
                    closed = true;
                    break;
                }
                if ch == '\\' {
                    let Some((_, esc)) = chars.next() else {
                        return Err(WidgetPkgError::Expr(
                            "unterminated escape in string literal".into(),
                        ));
                    };
                    match esc {
                        '"' => s.push('"'),
                        '\'' => s.push('\''),
                        '\\' => s.push('\\'),
                        'n' => s.push('\n'),
                        't' => s.push('\t'),
                        other => {
                            return Err(WidgetPkgError::Expr(format!(
                                "unsupported string escape `\\{other}`"
                            )));
                        }
                    }
                } else {
                    s.push(ch);
                }
                if s.len() > MAX_STRING_LEN {
                    return Err(WidgetPkgError::Expr(format!(
                        "string literal exceeds maximum length of {MAX_STRING_LEN} bytes"
                    )));
                }
            }
            if !closed {
                return Err(WidgetPkgError::Expr("unclosed string literal".into()));
            }
            tokens.push(Token::Text(s));
            continue;
        }

        // Number literal
        if b.is_ascii_digit() || (b == b'.' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit())
        {
            let start = i;
            let mut saw_dot = false;
            while i < bytes.len() {
                let c = bytes[i];
                if c.is_ascii_digit() {
                    i += 1;
                } else if c == b'.' && !saw_dot {
                    saw_dot = true;
                    i += 1;
                } else {
                    break;
                }
            }
            let num_str = &input[start..i];
            let num = num_str
                .parse::<f64>()
                .map_err(|_| WidgetPkgError::Expr(format!("invalid number literal `{num_str}`")))?;
            if !num.is_finite() {
                return Err(WidgetPkgError::Expr(format!(
                    "non-finite number literal `{num_str}`"
                )));
            }
            tokens.push(Token::Number(num));
            continue;
        }

        // Identifier or bool
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'-')
            {
                // Avoid consuming '-' as part of identifier unless preceded by nothing; actually
                // '-' is subtraction operator, so disallow '-' in identifiers!
                if bytes[i] == b'-' {
                    break;
                }
                i += 1;
            }
            let ident = &input[start..i];
            match ident {
                "true" => tokens.push(Token::Bool(true)),
                "false" => tokens.push(Token::Bool(false)),
                _ => tokens.push(Token::Ident(ident.to_string())),
            }
            continue;
        }

        // Two-char operators
        if i + 1 < bytes.len() {
            let two = &bytes[i..i + 2];
            let tok = match two {
                b"==" => Some(Token::EqEq),
                b"!=" => Some(Token::BangEq),
                b"<=" => Some(Token::LtEq),
                b">=" => Some(Token::GtEq),
                b"&&" => Some(Token::AndAnd),
                b"||" => Some(Token::OrOr),
                _ => None,
            };
            if let Some(t) = tok {
                tokens.push(t);
                i += 2;
                continue;
            }
        }

        // Single-char operators
        let tok = match b {
            b'.' => Token::Dot,
            b',' => Token::Comma,
            b'(' => Token::LParen,
            b')' => Token::RParen,
            b'?' => Token::Question,
            b':' => Token::Colon,
            b'+' => Token::Plus,
            b'-' => Token::Minus,
            b'*' => Token::Star,
            b'/' => Token::Slash,
            b'%' => Token::Percent,
            b'!' => Token::Bang,
            b'<' => Token::Lt,
            b'>' => Token::Gt,
            other => {
                return Err(WidgetPkgError::Expr(format!(
                    "unexpected character `{}` in expression",
                    other as char
                )));
            }
        };
        tokens.push(tok);
        i += 1;
    }

    Ok(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    nodes: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn bump(&mut self) -> Option<Token> {
        if self.pos < self.tokens.len() {
            let tok = self.tokens[self.pos].clone();
            self.pos += 1;
            Some(tok)
        } else {
            None
        }
    }

    fn alloc_node(&mut self, node: ExprNode) -> WidgetPkgResult<ExprNode> {
        self.nodes += 1;
        if self.nodes > MAX_EXPR_NODES {
            return Err(WidgetPkgError::Expr(format!(
                "expression exceeds maximum node limit ({MAX_EXPR_NODES})"
            )));
        }
        Ok(node)
    }

    fn enter(&mut self) -> WidgetPkgResult<()> {
        self.depth += 1;
        if self.depth > MAX_EXPR_DEPTH {
            return Err(WidgetPkgError::Expr(format!(
                "expression exceeds maximum nesting depth ({MAX_EXPR_DEPTH})"
            )));
        }
        Ok(())
    }

    fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn parse_ternary(&mut self) -> WidgetPkgResult<ExprNode> {
        self.enter()?;
        let res = (|| {
            let cond = self.parse_or()?;
            if matches!(self.peek(), Some(Token::Question)) {
                self.bump();
                let when_true = self.parse_ternary()?;
                if !matches!(self.bump(), Some(Token::Colon)) {
                    return Err(WidgetPkgError::Expr(
                        "expected `:` in ternary expression".into(),
                    ));
                }
                let when_false = self.parse_ternary()?;
                self.alloc_node(ExprNode::Ternary {
                    cond: Box::new(cond),
                    when_true: Box::new(when_true),
                    when_false: Box::new(when_false),
                })
            } else {
                Ok(cond)
            }
        })();
        self.leave();
        res
    }

    fn parse_or(&mut self) -> WidgetPkgResult<ExprNode> {
        let mut lhs = self.parse_and()?;
        while matches!(self.peek(), Some(Token::OrOr)) {
            self.bump();
            let rhs = self.parse_and()?;
            lhs = self.alloc_node(ExprNode::Binary {
                op: BinOp::Or,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            })?;
        }
        Ok(lhs)
    }

    fn parse_and(&mut self) -> WidgetPkgResult<ExprNode> {
        let mut lhs = self.parse_eq()?;
        while matches!(self.peek(), Some(Token::AndAnd)) {
            self.bump();
            let rhs = self.parse_eq()?;
            lhs = self.alloc_node(ExprNode::Binary {
                op: BinOp::And,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            })?;
        }
        Ok(lhs)
    }

    fn parse_eq(&mut self) -> WidgetPkgResult<ExprNode> {
        let mut lhs = self.parse_cmp()?;
        loop {
            let op = match self.peek() {
                Some(Token::EqEq) => BinOp::Eq,
                Some(Token::BangEq) => BinOp::Ne,
                _ => break,
            };
            self.bump();
            let rhs = self.parse_cmp()?;
            lhs = self.alloc_node(ExprNode::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            })?;
        }
        Ok(lhs)
    }

    fn parse_cmp(&mut self) -> WidgetPkgResult<ExprNode> {
        let mut lhs = self.parse_add()?;
        loop {
            let op = match self.peek() {
                Some(Token::Lt) => BinOp::Lt,
                Some(Token::LtEq) => BinOp::Le,
                Some(Token::Gt) => BinOp::Gt,
                Some(Token::GtEq) => BinOp::Ge,
                _ => break,
            };
            self.bump();
            let rhs = self.parse_add()?;
            lhs = self.alloc_node(ExprNode::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            })?;
        }
        Ok(lhs)
    }

    fn parse_add(&mut self) -> WidgetPkgResult<ExprNode> {
        let mut lhs = self.parse_mul()?;
        loop {
            let op = match self.peek() {
                Some(Token::Plus) => BinOp::Add,
                Some(Token::Minus) => BinOp::Sub,
                _ => break,
            };
            self.bump();
            let rhs = self.parse_mul()?;
            lhs = self.alloc_node(ExprNode::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            })?;
        }
        Ok(lhs)
    }

    fn parse_mul(&mut self) -> WidgetPkgResult<ExprNode> {
        let mut lhs = self.parse_unary()?;
        loop {
            let op = match self.peek() {
                Some(Token::Star) => BinOp::Mul,
                Some(Token::Slash) => BinOp::Div,
                Some(Token::Percent) => BinOp::Rem,
                _ => break,
            };
            self.bump();
            let rhs = self.parse_unary()?;
            lhs = self.alloc_node(ExprNode::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            })?;
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> WidgetPkgResult<ExprNode> {
        match self.peek() {
            Some(Token::Minus) => {
                self.enter()?;
                self.bump();
                let res = self.parse_unary().and_then(|expr| {
                    self.alloc_node(ExprNode::Unary {
                        op: UnaryOp::Neg,
                        expr: Box::new(expr),
                    })
                });
                self.leave();
                res
            }
            Some(Token::Bang) => {
                self.enter()?;
                self.bump();
                let res = self.parse_unary().and_then(|expr| {
                    self.alloc_node(ExprNode::Unary {
                        op: UnaryOp::Not,
                        expr: Box::new(expr),
                    })
                });
                self.leave();
                res
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> WidgetPkgResult<ExprNode> {
        let Some(tok) = self.bump() else {
            return Err(WidgetPkgError::Expr(
                "unexpected end of expression".into(),
            ));
        };

        match tok {
            Token::Number(n) => self.alloc_node(ExprNode::Literal(ExprValue::Number(n))),
            Token::Text(s) => self.alloc_node(ExprNode::Literal(ExprValue::Text(s))),
            Token::Bool(b) => self.alloc_node(ExprNode::Literal(ExprValue::Bool(b))),
            Token::LParen => {
                let inner = self.parse_ternary()?;
                if !matches!(self.bump(), Some(Token::RParen)) {
                    return Err(WidgetPkgError::Expr("expected closing `)`".into()));
                }
                Ok(inner)
            }
            Token::Ident(name) => {
                if matches!(self.peek(), Some(Token::LParen)) {
                    let func = BuiltinFn::from_name(&name).ok_or_else(|| {
                        WidgetPkgError::Expr(format!("unknown or disallowed function `{name}`"))
                    })?;
                    self.bump(); // consume '('
                    let mut args = Vec::new();
                    if !matches!(self.peek(), Some(Token::RParen)) {
                        loop {
                            args.push(self.parse_ternary()?);
                            if matches!(self.peek(), Some(Token::Comma)) {
                                self.bump();
                            } else {
                                break;
                            }
                        }
                    }
                    if !matches!(self.bump(), Some(Token::RParen)) {
                        return Err(WidgetPkgError::Expr(format!(
                            "expected `)` after arguments to `{name}`"
                        )));
                    }
                    func.check_arity(args.len()).map_err(WidgetPkgError::Expr)?;
                    self.alloc_node(ExprNode::Call { func, args })
                } else {
                    let mut path = name;
                    while matches!(self.peek(), Some(Token::Dot)) {
                        self.bump();
                        let Some(Token::Ident(seg)) = self.bump() else {
                            return Err(WidgetPkgError::Expr(
                                "expected identifier after `.` in path".into(),
                            ));
                        };
                        path.push('.');
                        path.push_str(&seg);
                    }
                    self.alloc_node(ExprNode::Path(path))
                }
            }
            other => Err(WidgetPkgError::Expr(format!(
                "unexpected token `{other:?}`"
            ))),
        }
    }
}

fn collect_roots(node: &ExprNode, roots: &mut HashSet<String>) {
    match node {
        ExprNode::Literal(_) => {}
        ExprNode::Path(path) => {
            let root = path.split('.').next().unwrap_or(path);
            roots.insert(root.to_string());
        }
        ExprNode::Unary { expr, .. } => collect_roots(expr, roots),
        ExprNode::Binary { lhs, rhs, .. } => {
            collect_roots(lhs, roots);
            collect_roots(rhs, roots);
        }
        ExprNode::Ternary {
            cond,
            when_true,
            when_false,
        } => {
            collect_roots(cond, roots);
            collect_roots(when_true, roots);
            collect_roots(when_false, roots);
        }
        ExprNode::Call { args, .. } => {
            for arg in args {
                collect_roots(arg, roots);
            }
        }
    }
}

fn eval_node_opt<E: ExprEnv + ?Sized>(node: &ExprNode, env: &E) -> Option<ExprValue> {
    match node {
        ExprNode::Literal(v) => Some(v.clone()),
        ExprNode::Path(path) => env.get(path),
        ExprNode::Unary { op, expr } => {
            let v = eval_node_opt(expr, env).unwrap_or(ExprValue::Number(0.0));
            Some(match op {
                UnaryOp::Neg => ExprValue::Number(sanitize_f64(-v.as_number())),
                UnaryOp::Not => ExprValue::Bool(!v.as_bool()),
            })
        }
        ExprNode::Binary { op, lhs, rhs } => {
            match op {
                BinOp::And => {
                    let l = eval_node_opt(lhs, env)
                        .map(|v| v.as_bool())
                        .unwrap_or(false);
                    if !l {
                        return Some(ExprValue::Bool(false));
                    }
                    let r = eval_node_opt(rhs, env)
                        .map(|v| v.as_bool())
                        .unwrap_or(false);
                    return Some(ExprValue::Bool(r));
                }
                BinOp::Or => {
                    let l = eval_node_opt(lhs, env)
                        .map(|v| v.as_bool())
                        .unwrap_or(false);
                    if l {
                        return Some(ExprValue::Bool(true));
                    }
                    let r = eval_node_opt(rhs, env)
                        .map(|v| v.as_bool())
                        .unwrap_or(false);
                    return Some(ExprValue::Bool(r));
                }
                _ => {}
            }

            let lv = eval_node_opt(lhs, env).unwrap_or(ExprValue::Number(0.0));
            let rv = eval_node_opt(rhs, env).unwrap_or(ExprValue::Number(0.0));
            let val = match op {
                BinOp::Add => {
                    if matches!(lv, ExprValue::Text(_)) || matches!(rv, ExprValue::Text(_)) {
                        let mut combined = lv.as_text();
                        combined.push_str(&rv.as_text());
                        ExprValue::Text(truncate_utf8(combined, MAX_STRING_LEN))
                    } else {
                        ExprValue::Number(sanitize_f64(lv.as_number() + rv.as_number()))
                    }
                }
                BinOp::Sub => ExprValue::Number(sanitize_f64(lv.as_number() - rv.as_number())),
                BinOp::Mul => ExprValue::Number(sanitize_f64(lv.as_number() * rv.as_number())),
                BinOp::Div => {
                    let denom = rv.as_number();
                    if denom == 0.0 {
                        ExprValue::Number(0.0)
                    } else {
                        ExprValue::Number(sanitize_f64(lv.as_number() / denom))
                    }
                }
                BinOp::Rem => {
                    let denom = rv.as_number();
                    if denom == 0.0 {
                        ExprValue::Number(0.0)
                    } else {
                        ExprValue::Number(sanitize_f64(lv.as_number() % denom))
                    }
                }
                BinOp::Eq => ExprValue::Bool(values_equal(&lv, &rv)),
                BinOp::Ne => ExprValue::Bool(!values_equal(&lv, &rv)),
                BinOp::Lt => ExprValue::Bool(lv.as_number() < rv.as_number()),
                BinOp::Le => ExprValue::Bool(lv.as_number() <= rv.as_number()),
                BinOp::Gt => ExprValue::Bool(lv.as_number() > rv.as_number()),
                BinOp::Ge => ExprValue::Bool(lv.as_number() >= rv.as_number()),
                BinOp::And | BinOp::Or => unreachable!(),
            };
            Some(val)
        }
        ExprNode::Ternary {
            cond,
            when_true,
            when_false,
        } => {
            let c = eval_node_opt(cond, env)
                .map(|v| v.as_bool())
                .unwrap_or(false);
            if c {
                eval_node_opt(when_true, env)
            } else {
                eval_node_opt(when_false, env)
            }
        }
        ExprNode::Call { func, args } => Some(eval_builtin(*func, args, env)),
    }
}

fn eval_builtin<E: ExprEnv + ?Sized>(func: BuiltinFn, args: &[ExprNode], env: &E) -> ExprValue {
    let eval_num = |idx: usize| -> f64 {
        eval_node_opt(&args[idx], env)
            .map(|v| v.as_number())
            .unwrap_or(0.0)
    };
    let eval_text = |idx: usize| -> String {
        eval_node_opt(&args[idx], env)
            .map(|v| v.as_text())
            .unwrap_or_default()
    };

    match func {
        BuiltinFn::Clamp => {
            let x = eval_num(0);
            let lo = eval_num(1);
            let hi = eval_num(2);
            let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
            ExprValue::Number(sanitize_f64(x.clamp(lo, hi)))
        }
        BuiltinFn::Min => {
            let mut m = eval_num(0);
            for idx in 1..args.len() {
                m = m.min(eval_num(idx));
            }
            ExprValue::Number(sanitize_f64(m))
        }
        BuiltinFn::Max => {
            let mut m = eval_num(0);
            for idx in 1..args.len() {
                m = m.max(eval_num(idx));
            }
            ExprValue::Number(sanitize_f64(m))
        }
        BuiltinFn::Round => ExprValue::Number(sanitize_f64(eval_num(0).round())),
        BuiltinFn::Floor => ExprValue::Number(sanitize_f64(eval_num(0).floor())),
        BuiltinFn::Ceil => ExprValue::Number(sanitize_f64(eval_num(0).ceil())),
        BuiltinFn::Abs => ExprValue::Number(sanitize_f64(eval_num(0).abs())),
        BuiltinFn::Sin => ExprValue::Number(sanitize_f64(eval_num(0).sin())),
        BuiltinFn::Cos => ExprValue::Number(sanitize_f64(eval_num(0).cos())),
        BuiltinFn::Lerp => {
            let a = eval_num(0);
            let b = eval_num(1);
            let t = eval_num(2);
            ExprValue::Number(sanitize_f64(a + (b - a) * t))
        }
        BuiltinFn::Pad2 => {
            let n = eval_num(0).round() as i64;
            if n < 0 {
                ExprValue::Text(format!("-{:02}", n.saturating_abs()))
            } else {
                ExprValue::Text(format!("{n:02}"))
            }
        }
        BuiltinFn::Fmt0 => ExprValue::Text(format!("{:.0}", eval_num(0))),
        BuiltinFn::Fmt1 => ExprValue::Text(format!("{:.1}", eval_num(0))),
        BuiltinFn::Upper => {
            ExprValue::Text(truncate_utf8(eval_text(0).to_uppercase(), MAX_STRING_LEN))
        }
        BuiltinFn::Lower => {
            ExprValue::Text(truncate_utf8(eval_text(0).to_lowercase(), MAX_STRING_LEN))
        }
        BuiltinFn::Substr => {
            let s = eval_text(0);
            let start = eval_num(1).max(0.0) as usize;
            let len = eval_num(2).max(0.0) as usize;
            let sliced: String = s.chars().skip(start).take(len).collect();
            ExprValue::Text(truncate_utf8(sliced, MAX_STRING_LEN))
        }
        BuiltinFn::Coalesce => {
            for arg in args {
                if let Some(val) = eval_node_opt(arg, env) {
                    let is_empty_text = matches!(&val, ExprValue::Text(s) if s.is_empty());
                    if !is_empty_text {
                        return val;
                    }
                }
            }
            ExprValue::Text(String::new())
        }
    }
}

fn values_equal(a: &ExprValue, b: &ExprValue) -> bool {
    match (a, b) {
        (ExprValue::Text(sa), ExprValue::Text(sb)) => sa == sb,
        (ExprValue::Bool(ba), ExprValue::Bool(bb)) => ba == bb,
        (ExprValue::Number(na), ExprValue::Number(nb)) => (na - nb).abs() <= 1e-9,
        _ => a.as_text() == b.as_text(),
    }
}

fn sanitize_f64(v: f64) -> f64 {
    if v.is_finite() { v } else { 0.0 }
}

fn truncate_utf8(mut s: String, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s.truncate(end);
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_arithmetic_logic_ternary_and_builtins() {
        let mut env = HashMap::new();
        env.insert("time.hour".to_string(), ExprValue::Number(7.0));
        env.insert("time.minute".to_string(), ExprValue::Number(5.0));
        env.insert("system.cpu_pct".to_string(), ExprValue::Number(83.46));
        env.insert("media.title".to_string(), ExprValue::Text("".to_string()));
        env.insert(
            "prop.fallback".to_string(),
            ExprValue::Text("Sora Aura".to_string()),
        );

        let clock = CompiledExpr::parse("pad2(time.hour) + ':' + pad2(time.minute)").unwrap();
        assert_eq!(clock.eval(&env), ExprValue::Text("07:05".to_string()));
        assert_eq!(clock.referenced_roots(), HashSet::from(["time".to_string()]));

        let cpu = CompiledExpr::parse("clamp(system.cpu_pct / 100, 0, 1)").unwrap();
        assert!((cpu.eval(&env).as_number() - 0.8346).abs() < 1e-6);

        let fmt = CompiledExpr::parse("fmt1(system.cpu_pct) + '%'").unwrap();
        assert_eq!(fmt.eval(&env), ExprValue::Text("83.5%".to_string()));

        let coal =
            CompiledExpr::parse("upper(substr(coalesce(media.title, prop.fallback), 0, 4))")
                .unwrap();
        assert_eq!(coal.eval(&env), ExprValue::Text("SORA".to_string()));
        assert_eq!(
            coal.referenced_roots(),
            HashSet::from(["media".to_string(), "prop".to_string()])
        );

        let tern = CompiledExpr::parse("system.cpu_pct > 80 && !false ? 'HOT' : 'OK'").unwrap();
        assert_eq!(tern.eval(&env), ExprValue::Text("HOT".to_string()));

        // Division by zero is safe (returns 0.0)
        let div0 = CompiledExpr::parse("10 / 0").unwrap();
        assert_eq!(div0.eval(&env), ExprValue::Number(0.0));
    }

    #[test]
    fn enforces_depth_node_string_and_function_allowlist_bounds() {
        // Depth > MAX_EXPR_DEPTH (16)
        let deep = "(".repeat(20) + "1" + &")".repeat(20);
        assert!(CompiledExpr::parse(&deep).is_err());

        // Nodes > MAX_EXPR_NODES (64)
        let wide = std::iter::repeat_n("1", 40).collect::<Vec<_>>().join(" + ");
        assert!(CompiledExpr::parse(&wide).is_err());

        // String literal > MAX_STRING_LEN (512)
        let long_str = format!("\"{}\"", "a".repeat(MAX_STRING_LEN + 1));
        assert!(CompiledExpr::parse(&long_str).is_err());

        // Disallowed function call
        assert!(CompiledExpr::parse("exec('calc.exe')").is_err());
    }
}
