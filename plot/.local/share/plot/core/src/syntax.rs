//! The formula language: words, syntax tree and parser.
use crate::functions::{self, Group, Run};
use std::{f64::consts::PI, ops::Range};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unary {
    Neg,
    Not,
    Factorial,
    Percent,
    Degrees,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Binary {
    Add,
    Sub,
    Mul,
    Dot,
    Cross,
    Div,
    FloorDiv,
    Mod,
    Pow,
    Solve,
    And,
    Or,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Comparison {
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Equal,
    Unequal,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Number(f64),
    Name(String),
    Unary(Unary, Box<Expr>),
    Binary(Binary, Box<Expr>, Box<Expr>),
    Compare(Box<Expr>, Vec<(Comparison, Expr)>),
    Call(String, Vec<Expr>),
    /// f′ for functions, and the transpose for matrices.
    Prime(Box<Expr>, u32),
    Apply(Box<Expr>, Vec<Expr>),
    Tuple(Vec<Expr>),
    /// Rows. A single row or column is a vector.
    Matrix(Vec<Vec<Expr>>),
    List(Vec<Expr>),
    Bars(Box<Expr>),
    Norm(Box<Expr>),
    Cases(Vec<(Expr, Expr)>, Option<Box<Expr>>),
    Where(Box<Expr>, Box<Expr>),
    Index(Box<Expr>, Vec<Expr>),
    Range(Box<Expr>, Box<Expr>),
}

impl Expr {
    pub fn name(name: &str) -> Self {
        Self::Name(name.into())
    }
    pub fn binary(op: Binary, a: Self, b: Self) -> Self {
        Self::Binary(op, Box::new(a), Box::new(b))
    }
    pub fn negative(self) -> Self {
        Self::Unary(Unary::Neg, Box::new(self))
    }

    /// Whether any part of the formula passes a test.
    pub fn any(&self, test: &mut dyn FnMut(&Expr) -> bool) -> bool {
        if test(self) {
            return true;
        }
        let mut among = |items: &[Expr]| items.iter().any(|i| i.any(test));
        match self {
            Expr::Number(_) | Expr::Name(_) => false,
            Expr::Unary(_, a) | Expr::Prime(a, _) | Expr::Bars(a) | Expr::Norm(a) => a.any(test),
            Expr::Binary(_, a, b) | Expr::Where(a, b) | Expr::Range(a, b) => {
                a.any(test) || b.any(test)
            }
            Expr::Compare(a, chain) => a.any(test) || chain.iter().any(|(_, b)| b.any(test)),
            Expr::Call(_, items) | Expr::Tuple(items) | Expr::List(items) => among(items),
            Expr::Apply(a, items) | Expr::Index(a, items) => among(items) || a.any(test),
            Expr::Matrix(rows) => rows.iter().any(|r| among(r)),
            Expr::Cases(cases, otherwise) => {
                cases.iter().any(|(c, v)| c.any(test) || v.any(test))
                    || otherwise.as_ref().is_some_and(|o| o.any(test))
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Value(Expr),
    Equation(Expr, Expr),
    Note(String),
}

/// One line: an optional name with parameters, and what it stands for.
#[derive(Clone, Debug, PartialEq)]
pub struct Statement {
    pub name: Option<String>,
    pub params: Option<Vec<String>>,
    pub body: Body,
    /// θ appears, so r means the distance from the origin.
    pub polar: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub message: String,
    pub at: Range<usize>,
    /// More typing may still make this a formula.
    pub unfinished: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    Function,
    Value,
}
/// The names that other lines define.
pub trait Names {
    fn sort(&self, name: &str) -> Option<Sort>;
}
impl<F: Fn(&str) -> Option<Sort>> Names for F {
    fn sort(&self, name: &str) -> Option<Sort> {
        self(name)
    }
}

pub const COORDINATES: [&str; 8] = ["x", "y", "z", "t", "u", "v", "θ", "r"];

pub fn constant(name: &str) -> Option<f64> {
    Some(match name {
        "π" => PI,
        "e" => std::f64::consts::E,
        "τ" => std::f64::consts::TAU,
        "∞" | "inf" | "Infinity" => f64::INFINITY,
        "nan" | "NaN" => f64::NAN,
        _ => return None,
    })
}

const GREEK: [(&str, &str); 21] = [
    ("alpha", "α"),
    ("beta", "β"),
    ("delta", "δ"),
    ("epsilon", "ε"),
    ("eta", "η"),
    ("theta", "θ"),
    ("kappa", "κ"),
    ("lambda", "λ"),
    ("mu", "μ"),
    ("nu", "ν"),
    ("xi", "ξ"),
    ("pi", "π"),
    ("rho", "ρ"),
    ("sigma", "σ"),
    ("tau", "τ"),
    ("phi", "φ"),
    ("chi", "χ"),
    ("psi", "ψ"),
    ("omega", "ω"),
    ("Delta", "Δ"),
    ("Omega", "Ω"),
];

/// Whether a word is the beginning of a Greek letter's name.
pub fn is_greek(word: &str) -> bool {
    GREEK.iter().any(|(name, _)| name.starts_with(word))
}

/// Signs that stand for a whole word.
const SIGNS: [(char, &str); 5] = [
    ('∞', "∞"),
    ('∫', "integral"),
    ('∑', "sum"),
    ('∏', "product"),
    ('∇', "grad"),
];

/// A name as it is written, with Greek letters instead of their names.
fn normalized(word: &str) -> String {
    let (head, tail) = word
        .split_once('_')
        .map_or((word, None), |(a, b)| (a, Some(b)));
    let head = GREEK
        .iter()
        .find(|(name, _)| *name == head)
        .map_or(head, |(_, letter)| letter);
    match tail {
        Some(tail) => {
            let tail = tail.trim_start_matches('{').trim_end_matches('}');
            let tail = GREEK
                .iter()
                .find(|(name, _)| *name == tail)
                .map_or(tail, |(_, letter)| letter);
            format!("{head}_{tail}")
        }
        None => head.into(),
    }
}

/// Whether a name can become a slider when nothing defines it: one letter, maybe with an index.
pub fn is_letter(name: &str) -> bool {
    let mut rest = name.chars();
    rest.next().is_some_and(char::is_alphabetic)
        && match rest.next() {
            None => true,
            Some('_') => rest.next().is_some(),
            Some(digit) => digit.is_ascii_digit() && rest.all(|c| c.is_ascii_digit()),
        }
}

#[derive(Clone, Debug, PartialEq)]
enum Lexeme {
    Number(f64),
    Word(String),
    Op(&'static str),
    End,
}
#[derive(Clone, Debug)]
struct Token {
    lexeme: Lexeme,
    at: Range<usize>,
    /// Whether whitespace comes before it, which separates matrix entries.
    spaced: bool,
}

const MOST_BYTES: usize = 16_384;
const MOST_TOKENS: usize = 4_096;
const DEEPEST: usize = 128;

fn problem(message: impl Into<String>, at: Range<usize>) -> Problem {
    Problem {
        message: message.into(),
        at,
        unfinished: false,
    }
}

fn superscript(c: char) -> Option<Lexeme> {
    Some(match c {
        '⁰' => Lexeme::Number(0.0),
        '¹' => Lexeme::Number(1.0),
        '²' => Lexeme::Number(2.0),
        '³' => Lexeme::Number(3.0),
        '⁴'..='⁹' => Lexeme::Number(f64::from(c as u32 - '⁴' as u32 + 4)),
        '⁻' => Lexeme::Op("-"),
        '⁺' => Lexeme::Op("+"),
        'ⁿ' => Lexeme::Word("n".into()),
        'ˣ' => Lexeme::Word("x".into()),
        'ᵀ' => Lexeme::Word("T".into()),
        _ => return None,
    })
}

const OPERATORS: [(&str, &str); 48] = [
    ("**", "^"),
    ("//", "//"),
    ("..", ".."),
    ("<=", "<="),
    (">=", ">="),
    ("==", "=="),
    ("!=", "!="),
    ("&&", "and"),
    ("||", "||"),
    (":=", "="),
    ("≤", "<="),
    ("≥", ">="),
    ("≠", "!="),
    ("∧", "and"),
    ("∨", "or"),
    ("¬", "not"),
    ("·", "·"),
    ("⋅", "·"),
    ("×", "×"),
    ("÷", "/"),
    ("−", "-"),
    ("–", "-"),
    ("°", "°"),
    ("′", "'"),
    ("’", "'"),
    ("‖", "||"),
    ("⟨", "⟨"),
    ("⟩", "⟩"),
    ("&", "and"),
    ("+", "+"),
    ("-", "-"),
    ("*", "*"),
    ("/", "/"),
    ("\\", "\\"),
    ("%", "%"),
    ("^", "^"),
    ("!", "!"),
    ("~", "not"),
    ("'", "'"),
    ("=", "="),
    ("<", "<"),
    (">", ">"),
    ("|", "|"),
    (",", ","),
    (";", ";"),
    (":", ":"),
    (".", "."),
    ("√", "√"),
];
const BRACKETS: [&str; 6] = ["(", ")", "[", "]", "{", "}"];
/// What can end a value.
const CLOSING: [&str; 8] = [")", "]", "}", "⟩", "'", "!", "°", "|"];

fn tokenize(text: &str) -> Result<Vec<Token>, Problem> {
    if text.len() > MOST_BYTES {
        return Err(problem("This formula is too long", 0..0));
    }
    let mut tokens: Vec<Token> = vec![];
    let mut at = 0;
    let mut spaced = false;
    while let Some(c) = text[at..].chars().next() {
        if tokens.len() > MOST_TOKENS {
            return Err(problem("This formula is too long", 0..0));
        }
        let start = at;
        if c.is_whitespace() {
            at += c.len_utf8();
            spaced = true;
            continue;
        }
        let follows = match tokens.last().map(|t| &t.lexeme) {
            Some(Lexeme::Op(op)) => CLOSING.contains(op),
            before => before.is_some(),
        };
        let mut push = |lexeme, at: Range<usize>| {
            tokens.push(Token {
                lexeme,
                at,
                spaced: std::mem::take(&mut spaced),
            });
        };
        if superscript(c).is_some() {
            push(Lexeme::Op("^"), start..start);
            let mut digits: Option<f64> = None;
            while let Some((c, lexeme)) = text[at..]
                .chars()
                .next()
                .and_then(|c| Some((c, superscript(c)?)))
            {
                at += c.len_utf8();
                match lexeme {
                    Lexeme::Number(d) => digits = Some(digits.unwrap_or(0.0) * 10.0 + d),
                    other => push(other, start..at),
                }
            }
            if let Some(value) = digits {
                push(Lexeme::Number(value), start..at);
            }
            continue;
        }
        let digit = |at: usize| text.as_bytes().get(at).is_some_and(u8::is_ascii_digit);
        if c.is_ascii_digit() || c == '.' && digit(at + 1) {
            while digit(at) {
                at += 1;
            }
            if text[at..].starts_with('.') && !text[at..].starts_with("..") {
                at += 1;
                while digit(at) {
                    at += 1;
                }
            }
            if text[at..].starts_with(['e', 'E']) {
                let signed = usize::from(text[at + 1..].starts_with(['+', '-']));
                if digit(at + 1 + signed) {
                    at += 1 + signed;
                    while digit(at) {
                        at += 1;
                    }
                }
            }
            let value = text[start..at]
                .parse()
                .map_err(|_| problem("This is not a number", start..at))?;
            push(Lexeme::Number(value), start..at);
            continue;
        }
        if c.is_alphabetic() {
            while let Some(c) = text[at..].chars().next() {
                if text[at..].starts_with("_{") {
                    at += text[at..].find('}').map_or(text.len() - at, |end| end + 1);
                } else if (c.is_alphanumeric() || c == '_') && superscript(c).is_none() {
                    at += c.len_utf8();
                } else {
                    break;
                }
            }
            let word = &text[start..at];
            if ["np", "numpy", "math"].contains(&word) && text[at..].starts_with('.') {
                at += 1;
                continue;
            }
            let lexeme = match word {
                // Between a value and its condition, unlike the function if(…).
                "if" | "for" | "when" | "where" if follows && !text[at..].starts_with('(') => {
                    Lexeme::Op("if")
                }
                "else" | "otherwise" => Lexeme::Op("else"),
                "and" => Lexeme::Op("and"),
                "or" => Lexeme::Op("or"),
                "not" => Lexeme::Op("not"),
                "mod" if !text[at..].trim_start().starts_with('(') => Lexeme::Op("mod"),
                // Both a function and a letter.
                "gamma" if !text[at..].trim_start().starts_with('(') => Lexeme::Word("γ".into()),
                _ => Lexeme::Word(normalized(word)),
            };
            push(lexeme, start..at);
            continue;
        }
        if let Some((_, word)) = SIGNS.iter().find(|(sign, _)| *sign == c) {
            at += c.len_utf8();
            push(Lexeme::Word((*word).into()), start..at);
            continue;
        }
        if c == '″' {
            at += c.len_utf8();
            push(Lexeme::Op("'"), start..at);
            push(Lexeme::Op("'"), start..at);
            continue;
        }
        let rest = &text[at..];
        let known = OPERATORS
            .iter()
            .copied()
            .chain(BRACKETS.iter().map(|b| (*b, *b)))
            .find(|(written, _)| rest.starts_with(written));
        let Some((written, op)) = known else {
            return Err(problem(
                format!("“{c}” has no meaning here"),
                start..start + c.len_utf8(),
            ));
        };
        at += written.len();
        push(Lexeme::Op(op), start..at);
    }
    tokens.push(Token {
        lexeme: Lexeme::End,
        at: text.len()..text.len(),
        spaced,
    });
    // "u . v" is a product, unlike P.x.
    for i in 1..tokens.len() {
        if tokens[i - 1].lexeme == Lexeme::Op(".") && tokens[i - 1].spaced && tokens[i].spaced {
            tokens[i - 1].lexeme = Lexeme::Op("·");
        }
    }
    Ok(tokens)
}

// How tightly operators hold their neighbors.
const OR: u8 = 1;
const AND: u8 = 3;
const NOT: u8 = 5;
const COMPARE: u8 = 7;
const RANGE: u8 = 9;
const SUM: u8 = 11;
const PRODUCT: u8 = 13;
const SIGN: u8 = 15;
const POWER: u8 = 17;

struct Parser<'a> {
    tokens: Vec<Token>,
    at: usize,
    names: &'a dyn Names,
    /// Missing closing brackets at the end are fine while someone is still typing.
    lenient: bool,
    depth: usize,
    /// How many brackets surround this position, where = compares.
    inside: usize,
    /// Whitespace separates entries.
    spacing: bool,
    bars: usize,
    params: Vec<String>,
}
type Parsed = Result<Expr, Problem>;

impl Parser<'_> {
    fn peek(&self) -> &Token {
        self.ahead(0)
    }
    fn ahead(&self, by: usize) -> &Token {
        &self.tokens[(self.at + by).min(self.tokens.len() - 1)]
    }
    fn next(&mut self) -> Token {
        let token = self.peek().clone();
        self.at = (self.at + 1).min(self.tokens.len() - 1);
        token
    }
    fn sees(&self, op: &str) -> bool {
        matches!(&self.peek().lexeme, Lexeme::Op(o) if *o == op)
    }
    fn eat(&mut self, op: &str) -> bool {
        let found = self.sees(op);
        if found {
            self.next();
        }
        found
    }
    fn close(&mut self, op: &str) -> Result<(), Problem> {
        if self.eat(op) || self.lenient && self.peek().lexeme == Lexeme::End {
            return Ok(());
        }
        Err(self.unexpected(&format!("Add the missing {op}")))
    }
    fn unexpected(&self, advice: &str) -> Problem {
        let token = self.peek();
        Problem {
            message: advice.into(),
            at: token.at.clone(),
            unfinished: token.lexeme == Lexeme::End,
        }
    }

    fn sort(&self, word: &str) -> Option<Sort> {
        if self.params.iter().any(|p| p == word) {
            return Some(Sort::Value);
        }
        self.names.sort(word).or_else(|| {
            if COORDINATES.contains(&word) || constant(word).is_some() {
                Some(Sort::Value)
            } else if functions::find(word).is_some() || word.starts_with("log_") {
                Some(Sort::Function)
            } else {
                None
            }
        })
    }

    fn gives_formula(&self, expr: &Expr) -> bool {
        matches!(expr, Expr::Call(name, args)
            if self.names.sort(name).is_none() && functions::gives_formula(name, args.len()))
    }

    /// Whether a function can stand before its argument without parentheses.
    fn is_plain(&self, word: &str) -> bool {
        let known = word.starts_with("log_")
            || word == "log"
            || functions::find(word).is_some_and(|f| f.is_plain());
        known && self.names.sort(word).is_none()
    }

    /// Cut words like "xy" or "sin2x" into the names they are made of.
    fn cut_words(&mut self) {
        let mut tokens = self.tokens[..self.at].to_vec();
        for (i, token) in self.tokens.iter().enumerate().skip(self.at) {
            let called = matches!(self.tokens.get(i + 1), Some(t) if t.lexeme == Lexeme::Op("(") && !t.spaced);
            let pieces = match &token.lexeme {
                Lexeme::Word(word) if self.sort(word).is_none() && !word.contains('_') => {
                    self.cut(word, called)
                }
                _ => None,
            };
            let Some(pieces) = pieces else {
                tokens.push(token.clone());
                continue;
            };
            for (i, lexeme) in pieces.into_iter().enumerate() {
                tokens.push(Token {
                    lexeme,
                    at: token.at.clone(),
                    spaced: token.spaced && i == 0,
                });
            }
        }
        self.tokens = tokens;
    }

    fn cut(&self, word: &str, called: bool) -> Option<Vec<Lexeme>> {
        let mut pieces = vec![];
        let mut rest = word;
        let (mut known, mut unknown, mut letters, mut functions) = (0, 0, 0, 0);
        let mut after_function = false;
        while !rest.is_empty() {
            let digits = rest
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(rest.len());
            if digits > 0 {
                // "sin2x" reads as sin(2x), but "x2" is a name that nobody defined.
                if !after_function {
                    return None;
                }
                pieces.push(Lexeme::Number(rest[..digits].parse().ok()?));
                rest = &rest[digits..];
                after_function = false;
                continue;
            }
            let ends = rest.char_indices().map(|(i, c)| i + c.len_utf8()).rev();
            let found = ends.into_iter().find_map(|end| {
                let part = &rest[..end];
                let sort = self.sort(part).or_else(|| self.sort(&normalized(part)))?;
                // Only built-in functions apply without parentheses.
                let applied = if end < rest.len() {
                    self.is_plain(part)
                } else {
                    called
                };
                (end < word.len() && (sort == Sort::Value || applied)).then_some((end, sort))
            });
            let end = match found {
                Some((end, sort)) => {
                    known += 1;
                    after_function = sort == Sort::Function;
                    letters += usize::from(!after_function);
                    functions += usize::from(after_function);
                    end
                }
                None => {
                    unknown += 1;
                    letters += 1;
                    after_function = false;
                    rest.chars().next()?.len_utf8()
                }
            };
            pieces.push(Lexeme::Word(normalized(&rest[..end])));
            rest = &rest[end..];
        }
        let likely = match (known, unknown) {
            (_, 0) => letters <= 8,
            // "dx" belongs to an integral or a derivative.
            _ if word.starts_with('d') && letters == 2 && functions == 0 => false,
            // "expand(" is a missing function, while "ksin(" multiplies.
            _ if called && !after_function => false,
            (0, _) => letters == 2,
            // "abx" is a product, while "rate" is more likely a name that is not defined yet.
            _ => letters + functions <= 3,
        };
        likely.then_some(pieces)
    }

    fn starts_operand(&self, token: &Token) -> bool {
        match &token.lexeme {
            Lexeme::Number(_) | Lexeme::Word(_) => true,
            Lexeme::Op(op) => ["(", "[", "⟨", "√"].contains(op),
            Lexeme::End => false,
        }
    }

    /// A whole formula, with its restrictions: x² {x > 0}, x² if x > 0, or x² if x > 0 else −x
    fn expression(&mut self) -> Parsed {
        let mut left = self.binary(0)?;
        loop {
            let condition = if self.eat("{") {
                let condition = self.nested(false, |p| p.conditions())?;
                self.close("}")?;
                condition
            } else if self.eat("if") {
                let condition = self.binary(0)?;
                if self.eat("else") {
                    let mut cases = vec![(condition, left)];
                    let otherwise = match self.expression()? {
                        Expr::Cases(more, otherwise) => {
                            cases.extend(more);
                            otherwise
                        }
                        other => Some(Box::new(other)),
                    };
                    return Ok(Expr::Cases(cases, otherwise));
                }
                condition
            } else {
                return Ok(left);
            };
            left = Expr::Where(Box::new(left), Box::new(condition));
        }
    }

    fn conditions(&mut self) -> Parsed {
        let mut all = self.binary(0)?;
        while self.eat(",") {
            all = Expr::binary(Binary::And, all, self.binary(0)?);
        }
        Ok(all)
    }

    /// Parse between brackets.
    fn nested<T>(
        &mut self,
        spacing: bool,
        parse: impl FnOnce(&mut Self) -> Result<T, Problem>,
    ) -> Result<T, Problem> {
        let outer = (
            std::mem::replace(&mut self.spacing, spacing),
            std::mem::take(&mut self.bars),
        );
        self.inside += 1;
        let result = parse(self);
        self.inside -= 1;
        (self.spacing, self.bars) = outer;
        result
    }

    fn binary(&mut self, least: u8) -> Parsed {
        self.depth += 1;
        if self.depth > DEEPEST {
            return Err(problem(
                "This formula has too many nested parts",
                self.peek().at.clone(),
            ));
        }
        let result = self.climb(least);
        self.depth -= 1;
        result
    }

    fn climb(&mut self, least: u8) -> Parsed {
        let mut left = self.prefix()?;
        left = self.postfix(left)?;
        loop {
            let token = self.peek().clone();
            if self.spacing && token.spaced {
                let sign = matches!(token.lexeme, Lexeme::Op("+" | "-")) && !self.ahead(1).spaced;
                if sign || self.starts_operand(&token) {
                    break;
                }
            }
            let (op, strength) = match &token.lexeme {
                Lexeme::Op("or") => (Binary::Or, OR),
                Lexeme::Op("|" | "||") if self.bars > 0 => break,
                Lexeme::Op("|" | "||") if is_condition(&left) => (Binary::Or, OR),
                Lexeme::Op("and") => (Binary::And, AND),
                Lexeme::Op("+") => (Binary::Add, SUM),
                Lexeme::Op("-") => (Binary::Sub, SUM),
                Lexeme::Op("*") => (Binary::Mul, PRODUCT),
                Lexeme::Op("·") => (Binary::Dot, PRODUCT),
                Lexeme::Op("×") => (Binary::Cross, PRODUCT),
                Lexeme::Op("/") => (Binary::Div, PRODUCT),
                Lexeme::Op("//") => (Binary::FloorDiv, PRODUCT),
                Lexeme::Op("%" | "mod") => (Binary::Mod, PRODUCT),
                Lexeme::Op("\\") => (Binary::Solve, PRODUCT),
                Lexeme::Op("^") => (Binary::Pow, POWER),
                Lexeme::Op("..") if RANGE >= least => {
                    self.next();
                    let right = self.binary(RANGE + 1)?;
                    left = Expr::Range(Box::new(left), Box::new(right));
                    continue;
                }
                _ if self.comparison().is_some() && COMPARE >= least => {
                    let mut chain = vec![];
                    while let Some(comparison) = self.comparison() {
                        self.next();
                        chain.push((comparison, self.binary(COMPARE + 1)?));
                    }
                    left = Expr::Compare(Box::new(left), chain);
                    continue;
                }
                Lexeme::Number(_) if matches!(left, Expr::Number(_)) => {
                    return Err(self.unexpected("Put an operator between these numbers"));
                }
                _ if (self.starts_operand(&token) || token.lexeme == Lexeme::Op("|"))
                    && PRODUCT >= least =>
                {
                    let right = self.binary(PRODUCT + 1)?;
                    left = Expr::binary(Binary::Mul, left, right);
                    continue;
                }
                _ => break,
            };
            if strength < least {
                break;
            }
            self.next();
            // Powers group from the right: 2^3^2 = 2^9
            let right = self.binary(if op == Binary::Pow {
                POWER
            } else {
                strength + 1
            })?;
            left = Expr::binary(op, left, right);
        }
        Ok(left)
    }

    fn comparison(&self) -> Option<Comparison> {
        Some(match self.peek().lexeme {
            Lexeme::Op("<") => Comparison::Less,
            Lexeme::Op("<=") => Comparison::LessEqual,
            Lexeme::Op(">") => Comparison::Greater,
            Lexeme::Op(">=") => Comparison::GreaterEqual,
            Lexeme::Op("==") => Comparison::Equal,
            Lexeme::Op("=") if self.inside > 0 => Comparison::Equal,
            Lexeme::Op("!=") => Comparison::Unequal,
            _ => return None,
        })
    }

    fn prefix(&mut self) -> Parsed {
        let token = self.next();
        let boxed = |op, e| Expr::Unary(op, Box::new(e));
        Ok(match token.lexeme {
            Lexeme::Number(value) => Expr::Number(value),
            Lexeme::Word(word) => return self.word(word, token.at),
            Lexeme::Op("-") => boxed(Unary::Neg, self.binary(SIGN)?),
            Lexeme::Op("+") => self.binary(SIGN)?,
            Lexeme::Op("not" | "!") => boxed(Unary::Not, self.binary(NOT)?),
            Lexeme::Op("√") => Expr::Call("sqrt".into(), vec![self.binary(POWER)?]),
            Lexeme::Op("(") => {
                let mut items = self.arguments(")")?;
                match items.len() {
                    0 => return Err(problem("Write something between the parentheses", token.at)),
                    1 => items.remove(0),
                    _ => Expr::Tuple(items),
                }
            }
            Lexeme::Op("[") => self.matrix(token.at)?,
            Lexeme::Op("{") => self.braces()?,
            Lexeme::Op(open @ ("<" | "⟨")) => {
                let mut items = vec![];
                self.nested(false, |p| {
                    loop {
                        items.push(p.binary(COMPARE + 1)?);
                        if !p.eat(",") {
                            return p.close(if open == "<" { ">" } else { "⟩" });
                        }
                    }
                })?;
                Expr::Matrix(vec![items])
            }
            Lexeme::Op("|") => {
                let inner = self.between_bars("|")?;
                Expr::Bars(Box::new(inner))
            }
            Lexeme::Op("||") => {
                let start = self.at;
                match self.between_bars("||") {
                    Ok(inner) => Expr::Norm(Box::new(inner)),
                    // It may have been two separate bars: ||x| − 1|
                    Err(_) => {
                        self.at = start - 1;
                        let single = Token {
                            lexeme: Lexeme::Op("|"),
                            ..self.tokens[self.at].clone()
                        };
                        self.tokens
                            .splice(self.at..=self.at, [single.clone(), single]);
                        return self.prefix();
                    }
                }
            }
            Lexeme::End => {
                self.at = self.tokens.len() - 1;
                return Err(self.unexpected("This formula is not finished"));
            }
            Lexeme::Op(op) => {
                return Err(problem(
                    format!("A value is missing before “{op}”"),
                    token.at,
                ));
            }
        })
    }

    fn between_bars(&mut self, bar: &str) -> Parsed {
        let spacing = std::mem::take(&mut self.spacing);
        self.bars += 1;
        let inner = self.binary(0);
        self.bars -= 1;
        self.spacing = spacing;
        let inner = inner?;
        self.close(bar)?;
        Ok(inner)
    }

    fn postfix(&mut self, mut left: Expr) -> Parsed {
        loop {
            let token = self.peek().clone();
            left = match token.lexeme {
                Lexeme::Op("'") => {
                    let mut count = 0;
                    while self.eat("'") {
                        count += 1;
                    }
                    Expr::Prime(Box::new(left), count)
                }
                Lexeme::Op("!") => {
                    self.next();
                    Expr::Unary(Unary::Factorial, Box::new(left))
                }
                Lexeme::Op("°") => {
                    self.next();
                    Expr::Unary(Unary::Degrees, Box::new(left))
                }
                Lexeme::Op("%")
                    if !self.starts_operand(self.ahead(1))
                        && !matches!(self.ahead(1).lexeme, Lexeme::Op("-" | "+" | "|" | "||")) =>
                {
                    self.next();
                    Expr::Unary(Unary::Percent, Box::new(left))
                }
                Lexeme::Op("[")
                    if !token.spaced
                        && matches!(left, Expr::Name(_) | Expr::Call(..) | Expr::Index(..)) =>
                {
                    self.next();
                    let items = self.arguments("]")?;
                    Expr::Index(Box::new(left), items)
                }
                Lexeme::Op("(")
                    if matches!(left, Expr::Prime(..))
                        || self.gives_formula(&left) && !(self.spacing && token.spaced) =>
                {
                    self.next();
                    Expr::Apply(Box::new(left), self.arguments(")")?)
                }
                Lexeme::Op(".") => match &self.ahead(1).lexeme {
                    Lexeme::Word(field) if ["x", "y", "z"].contains(&field.as_str()) => {
                        let index = ["x", "y", "z"].iter().position(|f| f == field).unwrap_or(0);
                        self.next();
                        self.next();
                        Expr::Index(Box::new(left), vec![Expr::Number(index as f64 + 1.0)])
                    }
                    _ => return Err(self.unexpected("Write .x, .y or .z for a coordinate")),
                },
                _ => return Ok(left),
            };
        }
    }

    /// Comma-separated formulas up to a closing bracket.
    fn arguments(&mut self, end: &str) -> Result<Vec<Expr>, Problem> {
        self.nested(false, |p| {
            let mut items = vec![];
            if p.eat(end) {
                return Ok(items);
            }
            loop {
                items.push(p.expression()?);
                if !p.eat(",") {
                    p.close(end)?;
                    return Ok(items);
                }
            }
        })
    }

    /// Whether commas separate the entries of the bracket that starts here. Spaces multiply then.
    fn has_commas(&self) -> bool {
        let mut depth = 0;
        for token in &self.tokens[self.at..] {
            match token.lexeme {
                Lexeme::Op("(" | "[" | "{") => depth += 1,
                Lexeme::Op(")" | "]" | "}") if depth == 0 => return false,
                Lexeme::Op(")" | "]" | "}") => depth -= 1,
                Lexeme::Op(",") if depth == 0 => return true,
                _ => {}
            }
        }
        false
    }

    fn matrix(&mut self, start: Range<usize>) -> Parsed {
        let spacing = !self.has_commas();
        let rows = self.nested(spacing, |p| {
            let mut rows = vec![vec![]];
            loop {
                if p.sees("]") || p.sees(";") || p.sees(",") || p.peek().lexeme == Lexeme::End {
                    return Err(p.unexpected("Write a value here"));
                }
                let entry = p.expression()?;
                rows.last_mut().expect("one row").push(entry);
                if p.eat(";") {
                    if p.lenient && p.peek().lexeme == Lexeme::End {
                        return Ok(rows);
                    }
                    rows.push(vec![]);
                } else if !p.eat(",") {
                    let token = p.peek();
                    let another = p.starts_operand(token)
                        || matches!(token.lexeme, Lexeme::Op("+" | "-" | "|" | "{" | "not"));
                    if !(token.spaced && another) {
                        p.close("]")?;
                        return Ok(rows);
                    }
                }
            }
        })?;
        let width = rows[0].len();
        if let Some(row) = rows.iter().position(|row| row.len() != width) {
            let unfinished = self.lenient && row + 1 == rows.len() && rows[row].len() < width;
            let message = format!(
                "Row {} has {} entries and the first has {width}",
                row + 1,
                rows[row].len()
            );
            return Err(Problem {
                message,
                at: start,
                unfinished,
            });
        }
        Ok(Expr::Matrix(rows))
    }

    /// A list {1, 2, 3} or a piecewise function {x < 0: −x, x²}.
    fn braces(&mut self) -> Parsed {
        self.nested(false, |p| {
            let first = p.expression()?;
            if !p.eat(":") {
                let mut items = vec![first];
                while p.eat(",") {
                    items.push(p.expression()?);
                }
                p.close("}")?;
                return Ok(rows(&items).map_or(Expr::List(items), Expr::Matrix));
            }
            let mut cases = vec![(first, p.expression()?)];
            let mut otherwise = None;
            while p.eat(",") {
                let next = p.expression()?;
                if p.eat(":") {
                    cases.push((next, p.expression()?));
                } else {
                    otherwise = Some(Box::new(next));
                    break;
                }
            }
            p.close("}")?;
            Ok(Expr::Cases(cases, otherwise))
        })
    }

    fn word(&mut self, word: String, at: Range<usize>) -> Parsed {
        if let Some(expr) = self.differential(&word)? {
            return Ok(expr);
        }
        match self.sort(&word) {
            Some(Sort::Function) => self.function(word),
            None if self.sees("(") && !(self.spacing && self.peek().spaced) => {
                if is_letter(&word) && !["f", "g", "h"].contains(&word.as_str()) {
                    Ok(Expr::Name(word))
                } else {
                    Err(problem(format!("Unknown function {word}"), at))
                }
            }
            _ => Ok(Expr::Name(word)),
        }
    }

    /// d/dx in front of a formula.
    fn differential(&mut self, word: &str) -> Result<Option<Expr>, Problem> {
        if word != "d" || !self.sees("/") {
            return Ok(None);
        }
        let Lexeme::Word(below) = &self.ahead(1).lexeme else {
            return Ok(None);
        };
        let (var, skip) = match below.strip_prefix('d') {
            // "dx" may have been cut into d and x.
            Some("") => match &self.ahead(2).lexeme {
                Lexeme::Word(var) => (var.clone(), 3),
                _ => return Ok(None),
            },
            Some(var) => (var.to_owned(), 2),
            None => return Ok(None),
        };
        if !COORDINATES.contains(&var.as_str()) {
            return Ok(None);
        }
        self.at += skip;
        let of = self.binary(PRODUCT)?;
        Ok(Some(Expr::Call("diff".into(), vec![of, Expr::Name(var)])))
    }

    fn function(&mut self, word: String) -> Parsed {
        let plain = self.is_plain(&word);
        // sin²(x) and sin⁻¹(x)
        if self.sees("^") {
            let start = self.at;
            self.next();
            let exponent = self.binary(POWER)?;
            let applied = self.sees("(") || plain && self.starts_operand(self.peek());
            if applied {
                let args = if self.eat("(") {
                    self.arguments(")")?
                } else {
                    vec![self.applied()?]
                };
                if exponent == Expr::Number(1.0).negative() {
                    return match functions::inverse(&word) {
                        Some(inverse) => Ok(Expr::Call(inverse.into(), args)),
                        None => Err(problem(
                            format!("The inverse of {word} is not known"),
                            self.tokens[start].at.clone(),
                        )),
                    };
                }
                return Ok(Expr::binary(Binary::Pow, Expr::Call(word, args), exponent));
            }
            return Ok(Expr::binary(Binary::Pow, Expr::Name(word), exponent));
        }
        if self.sees("(") && !(self.spacing && self.peek().spaced) {
            self.next();
            return Ok(Expr::Call(word, self.arguments(")")?));
        }
        let separate = self.spacing && self.peek().spaced;
        if plain
            && !separate
            && (self.starts_operand(self.peek())
                || matches!(self.peek().lexeme, Lexeme::Op("-" | "|")))
        {
            // "f − 1" subtracts, but "sin −x" applies.
            let minus = self.sees("-");
            if !minus || self.peek().spaced && !self.ahead(1).spaced {
                let argument = self.applied()?;
                return Ok(Expr::Call(word, vec![argument]));
            }
        }
        Ok(Expr::Name(word))
    }

    /// The argument of a function without parentheses: sin 2x cos x is sin(2x) · cos(x).
    fn applied(&mut self) -> Parsed {
        let mut argument = self.binary(SIGN)?;
        loop {
            let token = self.peek();
            let function =
                matches!(&token.lexeme, Lexeme::Word(w) if self.sort(w) == Some(Sort::Function));
            if !self.starts_operand(token) || function || self.spacing && token.spaced {
                return Ok(argument);
            }
            let factor = self.binary(POWER)?;
            argument = Expr::binary(Binary::Mul, argument, factor);
        }
    }

    fn finish(&mut self) -> Result<(), Problem> {
        match &self.peek().lexeme {
            Lexeme::End => Ok(()),
            Lexeme::Op(op @ (")" | "]" | "}")) => {
                Err(self.unexpected(&format!("This {op} closes nothing")))
            }
            Lexeme::Op(",") => Err(self.unexpected("Write each formula on its own line")),
            Lexeme::Op("=") => Err(self.unexpected("A formula can have only one =")),
            _ => Err(self.unexpected("An operator is missing here")),
        }
    }

    fn statement(&mut self) -> Result<Statement, Problem> {
        let polar = self
            .tokens
            .iter()
            .any(|t| matches!(&t.lexeme, Lexeme::Word(w) if w.contains('θ')));
        let mut statement = Statement {
            name: None,
            params: None,
            body: Body::Note(String::new()),
            polar,
        };
        if let Some((name, params, length)) = self.head(polar) {
            let at = self.tokens[0].at.clone();
            if constant(&name).is_some() {
                return Err(problem(
                    format!("{name} is a constant, so choose another name"),
                    at,
                ));
            }
            self.params = params.clone().unwrap_or_default();
            statement.name = Some(name);
            statement.params = params;
            self.at = length;
        }
        self.join_rates();
        self.cut_words();
        let left = self.expression()?;
        statement.body = if self.eat("=") {
            let right = self.expression()?;
            Body::Equation(left, right)
        } else {
            Body::Value(left)
        };
        if self.sees(",")
            && let ("'", Body::Equation(left, right)) = (self.word_at(self.at + 2), &statement.body)
        {
            // x′ = y, y′ = −x
            let equal =
                |left, right| Expr::Compare(Box::new(left), vec![(Comparison::Equal, right)]);
            let mut all = vec![equal(left.clone(), right.clone())];
            while self.eat(",") {
                let left = self.expression()?;
                self.close("=")?;
                all.push(equal(left, self.expression()?));
            }
            statement.body = Body::Value(Expr::Tuple(all));
        }
        // GeoGebra's way to write a domain: f(x) = x², 0 < x < 2
        if self.eat(",") {
            let condition = self.nested(false, |p| p.conditions())?;
            if !is_condition(&condition) {
                return Err(self.unexpected("Write each formula on its own line"));
            }
            let restrict = |e| Expr::Where(Box::new(e), Box::new(condition));
            statement.body = match statement.body {
                Body::Value(e) => Body::Value(restrict(e)),
                Body::Equation(l, r) => Body::Equation(l, restrict(r)),
                note => note,
            };
        }
        self.finish()?;
        Ok(statement)
    }

    /// The word or sign at a place, where a line is not read in order.
    fn word_at(&self, at: usize) -> &str {
        match self.tokens.get(at).map(|t| &t.lexeme) {
            Some(Lexeme::Word(word)) => word,
            Some(Lexeme::Op(op)) => op,
            _ => "",
        }
    }
    /// Read dy/dx = f and dx/dt = f as y′ = f and x′ = f, and x′(t) = A x(t) as x′ = A x.
    fn join_rates(&mut self) {
        let begins = |p: &Self, at: usize| at == 0 || ["(", "{", ","].contains(&p.word_at(at - 1));
        // From the end, so that nothing moves that is still to be read.
        for at in (0..self.tokens.len()).rev() {
            let above = self.word_at(at).strip_prefix('d').unwrap_or_default();
            let below = self.word_at(at + 2);
            let known = above == "y" && below == "dx" || below == "dt";
            let ends = at == 0 || self.word_at(at + 3) == "=";
            if begins(self, at) && is_letter(above) && self.word_at(at + 1) == "/" && known && ends
            {
                let above = above.to_owned();
                self.tokens[at].lexeme = Lexeme::Word(above);
                self.tokens[at + 1].lexeme = Lexeme::Op("'");
                self.tokens.remove(at + 2);
            }
        }
        let over_time =
            |p: &Self, at: usize| [0, 1, 2].map(|i| p.word_at(at + i)) == ["(", "t", ")"];
        let moves = |at: usize| {
            begins(self, at)
                && self.word_at(at + 1) == "'"
                && over_time(self, at + 2)
                && self.word_at(at + 5) == "="
        };
        if (0..self.tokens.len()).any(moves) {
            for at in (2..self.tokens.len()).rev() {
                let letter = self.word_at(at - usize::from(self.word_at(at - 1) == "'") - 1);
                if over_time(self, at)
                    && is_letter(letter)
                    && self.sort(letter) != Some(Sort::Function)
                {
                    self.tokens.drain(at..at + 3);
                }
            }
        }
    }

    /// The name that a line defines: "a =", "f(x) =" or "c:", with the tokens it takes.
    #[allow(clippy::type_complexity)]
    fn head(&self, polar: bool) -> Option<(String, Option<Vec<String>>, usize)> {
        let Lexeme::Word(name) = &self.tokens[0].lexeme else {
            return None;
        };
        let op = |at: usize, op: &str| {
            matches!(&self.tokens.get(at)?.lexeme, Lexeme::Op(o) if *o == op).then_some(())
        };
        let coordinate = ["x", "y", "z", "θ"].contains(&name.as_str()) || name == "r" && polar;
        if op(1, ":").is_some() {
            return Some((name.clone(), None, 2));
        }
        if coordinate {
            return None;
        }
        if op(1, "=").is_some() {
            // "xy = 1" is a curve.
            let product = name.len() > 1 && name.chars().all(|c| "xyz".contains(c));
            return (!product).then(|| (name.clone(), None, 2));
        }
        op(1, "(")?;
        let mut params = vec![];
        let mut at = 2;
        loop {
            let Lexeme::Word(param) = &self.tokens.get(at)?.lexeme else {
                return None;
            };
            params.push(param.clone());
            at += 1;
            if op(at, ",").is_none() {
                break;
            }
            at += 1;
        }
        op(at, ")")?;
        op(at + 1, "=")?;
        // "sin(x) = 0.5" and "max(x, y) = 1" are equations about functions that exist, while
        // "relu(x) = max(0, x)" says what the function does.
        let is_used = |token: &Token| match &token.lexeme {
            Lexeme::Word(word) => {
                let product = functions::find(word).is_none();
                params
                    .iter()
                    .any(|p| word == p || product && word.contains(p.as_str()))
            }
            _ => false,
        };
        let is_equation = functions::find(name).is_some_and(|f| {
            let is_basic = matches!(f.run, Run::One(_));
            f.group == Group::Functions && (is_basic || !self.tokens[at + 2..].iter().any(is_used))
        });
        (!is_equation).then_some((name.clone(), Some(params), at + 2))
    }
}

/// GeoGebra writes a matrix as {{1, 2}, {3, 4}}.
fn rows(items: &[Expr]) -> Option<Vec<Vec<Expr>>> {
    let row = |item: &Expr| match item {
        Expr::List(row)
            if !row
                .iter()
                .any(|e| matches!(e, Expr::List(_) | Expr::Range(..))) =>
        {
            Some(row.clone())
        }
        _ => None,
    };
    let rows: Vec<_> = items.iter().map(row).collect::<Option<_>>()?;
    rows.iter()
        .all(|row| row.len() == rows[0].len())
        .then_some(rows)
}

fn is_condition(expr: &Expr) -> bool {
    match expr {
        Expr::Compare(..) | Expr::Unary(Unary::Not, _) => true,
        Expr::Binary(Binary::And | Binary::Or, a, b) => is_condition(a) && is_condition(b),
        _ => false,
    }
}

/// Read one line. `lenient` accepts missing closing brackets at the end.
pub fn parse(text: &str, names: &dyn Names, lenient: bool) -> Result<Statement, Problem> {
    if let Some(note) = text.trim_start().strip_prefix(['#', '"']) {
        let body = Body::Note(note.trim().trim_end_matches('"').into());
        return Ok(Statement {
            name: None,
            params: None,
            body,
            polar: false,
        });
    }
    let tokens = tokenize(text)?;
    let mut parser = Parser {
        tokens,
        at: 0,
        names,
        lenient,
        depth: 0,
        inside: 0,
        spacing: false,
        bars: 0,
        params: vec![],
    };
    parser.statement()
}

/// The same line with another word in place of one.
pub fn rename(text: &str, from: &str, to: &str) -> String {
    let mut renamed = text.to_owned();
    for token in tokenize(text).unwrap_or_default().iter().rev() {
        if matches!(&token.lexeme, Lexeme::Word(word) if word == from) {
            renamed.replace_range(token.at.clone(), to);
        }
    }
    renamed
}

/// What a line defines, judged by its first words only.
pub struct Head {
    pub name: String,
    pub function: bool,
    /// Words on the right-hand side, with whether parentheses follow them.
    pub words: Vec<(String, bool)>,
}

pub fn head(text: &str) -> Option<Head> {
    let tokens = tokenize(text).ok()?;
    let parser = Parser {
        tokens,
        at: 0,
        names: &|_: &str| None,
        lenient: true,
        depth: 0,
        inside: 0,
        spacing: false,
        bars: 0,
        params: vec![],
    };
    let polar = parser
        .tokens
        .iter()
        .any(|t| matches!(&t.lexeme, Lexeme::Word(w) if w.contains('θ')));
    let (name, params, length) = parser.head(polar)?;
    let words = (length..parser.tokens.len())
        .filter_map(|i| match &parser.tokens[i].lexeme {
            Lexeme::Word(word) => Some((
                word.clone(),
                matches!(parser.tokens[i + 1].lexeme, Lexeme::Op("(")),
            )),
            _ => None,
        })
        .collect();
    Some(Head {
        name,
        function: params.is_some(),
        words,
    })
}

/// Separate formulas at commas and line breaks, but not inside brackets.
pub fn split(text: &str) -> Vec<String> {
    let mut formulas: Vec<String> = vec![];
    for line in text.lines() {
        if line.trim_start().starts_with(['#', '"']) {
            formulas.push(line.trim().into());
            continue;
        }
        let Ok(tokens) = tokenize(line) else {
            formulas.push(line.trim().into());
            continue;
        };
        let (mut start, mut depth, mut operand) = (0, 0i32, true);
        let mut angles = vec![];
        let mut pieces = vec![];
        for token in &tokens {
            match &token.lexeme {
                Lexeme::Op("(" | "[" | "{" | "⟨") => depth += 1,
                Lexeme::Op(")" | "]" | "}" | "⟩") => depth -= 1,
                // An angle bracket opens a vector only where a value may begin.
                Lexeme::Op("<") if operand => {
                    depth += 1;
                    angles.push(depth);
                }
                Lexeme::Op(">") if angles.last() == Some(&depth) => {
                    depth -= 1;
                    angles.pop();
                }
                Lexeme::Op(",") if depth == 0 => {
                    pieces.push(line[start..token.at.start].trim());
                    start = token.at.end;
                }
                _ => {}
            }
            operand = match &token.lexeme {
                Lexeme::Op(op) => !CLOSING.contains(op),
                _ => false,
            };
        }
        pieces.push(line[start..].trim());
        for piece in pieces {
            // "x², 0 < x < 2" keeps its domain.
            match formulas.last_mut() {
                Some(previous) if is_domain(piece) => *previous = format!("{previous} {{{piece}}}"),
                _ if piece.is_empty() => {}
                _ => formulas.push(piece.into()),
            }
        }
    }
    formulas
}

/// Two bounds around a single symbol.
fn is_domain(text: &str) -> bool {
    let Ok(statement) = parse(text, &|_: &str| None, false) else {
        return false;
    };
    matches!(statement.body, Body::Value(Expr::Compare(_, chain))
        if chain.len() == 2 && matches!(&chain[0].1, Expr::Name(n) if COORDINATES.contains(&n.as_str())))
}

/// A coordinate in a line's text that dragging can rewrite.
#[derive(Clone, Debug, PartialEq)]
pub enum Slot {
    /// The number at this place in the text.
    Literal(Range<usize>),
    /// The slider that this name refers to.
    Name(String),
    Fixed,
}

/// The entries of a line that is a plain point, vector or matrix, row by row.
pub fn slots(text: &str) -> Option<Vec<Vec<Slot>>> {
    let tokens = tokenize(text).ok()?;
    let mut at = 0;
    if matches!(
        (&tokens[0].lexeme, &tokens.get(1)?.lexeme),
        (Lexeme::Word(_), Lexeme::Op("=" | ":"))
    ) {
        at = 2;
    }
    let Lexeme::Op(open @ ("(" | "[" | "<" | "⟨")) = tokens[at].lexeme else {
        return None;
    };
    let close = match open {
        "(" => ")",
        "[" => "]",
        "<" => ">",
        _ => "⟩",
    };
    let end = tokens.len() - 2;
    if tokens[end].lexeme != Lexeme::Op(close) || end <= at {
        return None;
    }
    let mut rows = vec![vec![]];
    let mut entry: Vec<&Token> = vec![];
    let mut depth = 0;
    for (i, token) in tokens[at + 1..=end].iter().enumerate() {
        let last = at + 1 + i == end;
        let separates = match &token.lexeme {
            _ if last => true,
            Lexeme::Op("," | ";") if depth == 0 => true,
            Lexeme::Op("(" | "[" | "{") => {
                depth += 1;
                false
            }
            Lexeme::Op(")" | "]" | "}") => {
                depth -= 1;
                false
            }
            _ => false,
        };
        let spaced = open == "["
            && depth == 0
            && token.spaced
            && !entry.is_empty()
            && !separates
            && !matches!(entry.last(), Some(t) if matches!(t.lexeme, Lexeme::Op(_)))
            && (!matches!(token.lexeme, Lexeme::Op(_))
                || token.lexeme == Lexeme::Op("-") && !tokens[at + 2 + i].spaced);
        if separates || spaced {
            let slot = match entry[..] {
                [
                    Token {
                        lexeme: Lexeme::Number(_),
                        at,
                        ..
                    },
                ] => Slot::Literal(at.clone()),
                [
                    Token {
                        lexeme: Lexeme::Op("-"),
                        at: sign,
                        ..
                    },
                    Token {
                        lexeme: Lexeme::Number(_),
                        at,
                        ..
                    },
                ] => Slot::Literal(sign.start..at.end),
                [
                    Token {
                        lexeme: Lexeme::Word(name),
                        ..
                    },
                ] => Slot::Name(name.clone()),
                _ => Slot::Fixed,
            };
            rows.last_mut()?.push(slot);
            entry.clear();
        }
        if separates {
            if token.lexeme == Lexeme::Op(";") {
                rows.push(vec![]);
            }
        } else {
            entry.push(token);
        }
    }
    Some(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(text: &str) -> Expr {
        match parse(text, &|_: &str| None, false).unwrap().body {
            Body::Value(e) => e,
            other => panic!("{other:?}"),
        }
    }
    fn same(a: &str, b: &str) {
        assert_eq!(tree(a), tree(b), "{a} and {b}");
    }

    #[test]
    fn operators_group_as_in_mathematics() {
        same("-2^2", "-(2^2)");
        same("2^3^2", "2^(3^2)");
        same("2**-x*3", "(2^(-x))*3");
        same("1/2x", "(1/2)*x");
        same("a+b*c^d", "a+(b*(c^d))");
        same("2x^2", "2*(x^2)");
        same("x² + y³", "x^2 + y^3");
        same("x⁻¹²", "x^-12");
        same("not x>0 and y<1", "(not (x>0)) and (y<1)");
    }

    #[test]
    fn functions_apply_with_and_without_parentheses() {
        same("sin 2x cos x", "sin(2x)*cos(x)");
        same("sin x + 1", "sin(x) + 1");
        same("sin^2(x)", "(sin(x))^2");
        same("sin² x", "(sin(x))^2");
        same("sin^-1(x)", "asin(x)");
        same("√x + 1", "sqrt(x) + 1");
        same("√(x+1)", "sqrt(x+1)");
        same("ln x/2", "ln(x)/2");
        same("d/dx x^2", "diff(x^2, x)");
    }

    #[test]
    fn words_split_into_known_names() {
        same("xy", "x*y");
        same("ax", "a*x");
        same("sinx", "sin(x)");
        same("sin2x", "sin(2x)");
        same("xsin(x)", "x*sin(x)");
        same("2πr", "2*π*r");
        same("pi", "π");
        same("ab", "a*b");
        same("ksin(x)", "k*sin(x)");
        same("∫(x^2)", "integral(x^2)");
        for word in ["foo", "rate", "dx", "abc"] {
            assert_eq!(tree(word), Expr::name(word));
        }
        assert_eq!(tree("v_max"), Expr::name("v_max"));
        assert_eq!(tree("x_{12}"), Expr::name("x_12"));
    }

    #[test]
    fn bars_mean_size_or_alternatives() {
        same("2|x|", "2*|x|");
        assert_eq!(tree("||x|-1|"), Expr::Bars(Box::new(tree("|x|-1"))));
        assert!(matches!(tree("||v||"), Expr::Norm(_)));
        assert!(matches!(tree("(x>0)|(x<-1)"), Expr::Binary(Binary::Or, ..)));
        same("|x+1|/2", "(|x+1|)/2");
    }

    #[test]
    fn matrices_accept_commas_spaces_and_semicolons() {
        same("[1 2; 3 4]", "[1, 2; 3, 4]");
        same("[1 -2; 3 4]", "[1, -2; 3, 4]");
        same("[1 - 2; 3]", "[(1-2); 3]");
        same("<1, 2>", "[1, 2]");
        same("⟨1, 2⟩", "[1, 2]");
        same(
            "[cos(θ) -sin(θ); sin(θ) cos(θ)]",
            "[cos(θ), -sin(θ); sin(θ), cos(θ)]",
        );
        assert!(parse("[1 2; 3]", &|_: &str| None, false).is_err());
    }

    #[test]
    fn definitions_equations_and_domains() {
        let read = |text: &str| parse(text, &|_: &str| None, false).unwrap();
        let f = read("f(x, y) = x + y");
        assert_eq!((f.name.as_deref(), f.params.unwrap().len()), (Some("f"), 2));
        assert_eq!(read("a = 2").name.as_deref(), Some("a"));
        assert!(matches!(read("y = 2x").body, Body::Equation(..)));
        assert!(matches!(read("sin(x) = 0.5").body, Body::Equation(..)));
        for equation in [
            "sin(x) = x/2",
            "max(x, y) = 1",
            "log(x) = 2",
            "sigmoid(x) = 1/2",
        ] {
            assert!(
                matches!(read(equation).body, Body::Equation(..)),
                "{equation}"
            );
        }
        for (text, name) in [
            ("area(r) = π r^2", "area"),
            ("relu(x) = max(0, x)", "relu"),
            ("sigmoid(x) = 1/(1 + e^(-ax))", "sigmoid"),
        ] {
            assert_eq!(read(text).name.as_deref(), Some(name));
        }
        assert!(matches!(read("r = 1 + cos θ").body, Body::Equation(..)));
        assert_eq!(read("r = 2").name.as_deref(), Some("r"));
        assert_eq!(read("c: x^2 + y^2 = 1").name.as_deref(), Some("c"));
        assert_eq!(read("x^2, 0 < x < 2").body, read("x^2 {0 < x < 2}").body);
        assert!(matches!(tree("{x < 0: -x, x^2}"), Expr::Cases(c, Some(_)) if c.len() == 1));
        assert!(matches!(tree("1..10"), Expr::Range(..)));
        assert!(matches!(read("xy = 1").body, Body::Equation(..)));
        assert_eq!(read("dy/dx = x - y").body, read("y' = x - y").body);
        assert_eq!(read("dx/dt = y").body, read("x' = y").body);
        assert_eq!(read("v'(t) = A v(t)").body, read("v' = A v").body);
        assert_eq!(read("x'(t) = y(t) - x(t)").body, read("x' = y - x").body);
        same("x^2 if x > 0", "x^2 {x > 0}");
        same("x^2 for 0 < x < 2", "x^2 {0 < x < 2}");
        same(
            "-x if x < 0 else x if x < 1 else 1",
            "{x < 0: -x, x < 1: x, 1}",
        );
        same("2if(x > 0, 1, 2)", "2*if(x > 0, 1, 2)");
        same("{{1, 2}, {3, 4}}", "[1, 2; 3, 4]");
    }

    #[test]
    fn names_change_wherever_they_are_used() {
        for (text, renamed) in [
            ("f(x) = x^2 + of", "h(x) = x^2 + of"),
            ("intersect(f, g) + f'(2) f", "intersect(h, g) + h'(2) h"),
            ("θ f(θ)", "θ h(θ)"),
        ] {
            assert_eq!(rename(text, "f", "h"), renamed);
        }
    }

    #[test]
    fn bad_input_is_explained_without_panics() {
        for (text, message) in [
            ("bad(x)", "Unknown function bad"),
            ("expends(x)", "Unknown function expends"),
            ("x+", "This formula is not finished"),
            ("(x", "Add the missing )"),
            ("x)", "This ) closes nothing"),
            ("e = 3", "e is a constant, so choose another name"),
            ("x $ 2", "“$” has no meaning here"),
            ("2 3", "Put an operator between these numbers"),
        ] {
            let found = parse(text, &|_: &str| None, false).unwrap_err();
            assert_eq!(found.message, message, "{text}");
        }
        assert!(parse("sin(x", &|_: &str| None, true).is_ok());
        assert!(parse(&"(".repeat(300), &|_: &str| None, false).is_err());
        assert!(parse(&"x+".repeat(10_000), &|_: &str| None, false).is_err());
        assert!(parse("", &|_: &str| None, false).unwrap_err().unfinished);
    }

    #[test]
    fn formulas_split_at_outer_commas_only() {
        assert_eq!(
            split("sin(x), clip(x, -1, 1), where(x>0, x, 0)"),
            ["sin(x)", "clip(x, -1, 1)", "where(x>0, x, 0)"]
        );
        assert_eq!(
            split("v = [1, 2], <3, 4>, (5, 6)"),
            ["v = [1, 2]", "<3, 4>", "(5, 6)"]
        );
        assert_eq!(split("x^2, 0<x<2, x"), ["x^2 {0<x<2}", "x"]);
        assert_eq!(split("x < 2, y > 1"), ["x < 2", "y > 1"]);
        assert_eq!(split("a = 1\nb = 2"), ["a = 1", "b = 2"]);
    }

    #[test]
    fn plain_coordinates_can_be_rewritten() {
        assert_eq!(
            slots("A = (1, -2.5)"),
            Some(vec![vec![Slot::Literal(5..6), Slot::Literal(8..12)]])
        );
        assert_eq!(
            slots("[a, 2b]"),
            Some(vec![vec![Slot::Name("a".into()), Slot::Fixed]])
        );
        let m = slots("M = [1 -2; 3, 4]").unwrap();
        assert_eq!(
            m,
            [
                [Slot::Literal(5..6), Slot::Literal(7..9)],
                [Slot::Literal(11..12), Slot::Literal(14..15)]
            ]
        );
        assert_eq!(slots("sin(x)"), None);
        assert_eq!(slots("(1, 2) + v"), None);
    }
}
