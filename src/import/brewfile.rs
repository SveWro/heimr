use super::ruby::{self, At, Cut, Token, DEEPEST};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq)]
pub enum Literal {
    Text(String),
    Symbol(String),
    Number(u64),
    Yes,
    No,
    List(Vec<Literal>),
    Table(Vec<(String, Literal)>),
}

impl Literal {
    pub fn text(&self) -> Option<&str> {
        match self {
            Literal::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn is_on(&self) -> bool {
        *self != Literal::No
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub line: usize,
    pub text: String,
    pub word: String,
    pub given: Vec<Literal>,
    pub options: Vec<(String, Literal)>,
}

impl Call {
    pub fn option(&self, name: &str) -> Option<&Literal> {
        let mut named = self.options.iter().filter(|(key, _)| key == name);
        named.next_back().map(|(_, value)| value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Left {
    pub line: usize,
    pub text: String,
    pub why: String,
    pub taps: Vec<String>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Brewfile {
    pub calls: Vec<Call>,
    pub left: Vec<Left>,
}

pub const TYPES: [&str; 9] = [
    "tap", "brew", "cask", "mas", "vscode", "go", "cargo", "uv", "npm",
];
pub const CASK_ARGS: &str = "cask_args";
pub const NOT_MANAGED: [&str; 4] = ["flatpak", "winget", "krew", "whalebrew"];

const CONDITION: &str = "it only counts under a condition, and heimr runs no Ruby to find out";
const VARIABLE: &str = "it holds a variable or an expression, and heimr runs no Ruby";
const UNKNOWN: &str = "it is not a line heimr knows";
const CODE: &str = "it is Ruby code, and heimr runs none";
const OPEN_BRACKET: &str =
    "a bracket is opened here and never closed, so heimr read nothing from here on";

const OPENERS: [&str; 10] = [
    "case", "begin", "def", "class", "module", "for", "while", "until", "if", "unless",
];
const LOOPS: [&str; 3] = ["for", "while", "until"];
const GO_ON: [&str; 22] = [
    ",", "&&", "||", "=", "=>", "+", "-", "*", "<<", ".", "&.", "?", ":", "::", "==", "!=", "=~",
    "!", "<", ">", "||=", "+=",
];

fn known(word: &str) -> bool {
    TYPES.contains(&word) || NOT_MANAGED.contains(&word) || word == CASK_ARGS
}

#[derive(Default)]
struct Statement {
    tokens: Vec<At>,
    starts: BTreeSet<usize>,
}

impl Statement {
    fn line(&self) -> usize {
        self.tokens.first().map_or(1, |t| t.line)
    }

    fn token(&self, at: usize) -> Option<&Token> {
        self.tokens.get(at).map(|t| &t.token)
    }

    fn before(&self, at: usize) -> Option<&Token> {
        at.checked_sub(1).and_then(|at| self.token(at))
    }

    fn is_entry(&self, at: usize) -> bool {
        let Some(Token::Word(word)) = self.token(at) else {
            return false;
        };
        let method = matches!(self.before(at), Some(Token::Sign("." | "&." | "::")));
        let used = match self.token(at + 1) {
            None => false,
            Some(Token::Sign(sign)) => ["(", "*"].contains(sign),
            Some(_) => true,
        };
        known(word) && !method && used
    }

    fn names_an_entry(&self) -> Option<usize> {
        (0..self.tokens.len()).find(|at| self.is_entry(*at))
    }

    fn addressed_tap(&self, at: usize) -> Option<String> {
        let bracket = self.token(at + 1) == Some(&Token::Sign("("));
        let name = at + 1 + usize::from(bracket);
        match (self.token(at)?, self.token(name)?, self.token(name + 1)?) {
            (Token::Word(word), Token::Text(name), Token::Sign(",")) if word == "tap" => {
                Some(name.clone())
            }
            _ => None,
        }
    }

    fn addressed_taps(&self) -> Vec<String> {
        let entries = (0..self.tokens.len()).filter(|at| self.is_entry(*at));
        entries.filter_map(|at| self.addressed_tap(at)).collect()
    }

    fn after_brackets(&self, from: usize) -> usize {
        let mut depth = 0usize;
        for at in from..self.tokens.len() {
            match self.token(at) {
                Some(Token::Sign("(")) => depth += 1,
                Some(Token::Sign(")")) => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                return at + 1;
            }
        }
        self.tokens.len()
    }

    fn is_short_method(&self, at: usize) -> bool {
        let is =
            |at: usize, sign: &str| matches!(self.token(at), Some(Token::Sign(s)) if *s == sign);
        let of_an_object = is(at + 2, ".");
        let after = at + if of_an_object { 4 } else { 2 };
        match is(after, "(") {
            true => is(self.after_brackets(after), "="),
            false => {
                let setter = is(after + 1, "(") && !self.tokens[after].spaced;
                is(after, "=") && !setter
            }
        }
    }

    fn opens(&self, at: usize, word: &str) -> bool {
        let modifies = ["if", "unless", "while", "until"].contains(&word);
        let starts = match self.before(at) {
            None => true,
            _ if self.starts.contains(&at) => true,
            Some(Token::Sign(sign)) => ![")", "]", "}"].contains(sign),
            Some(Token::Word(w)) => {
                ["then", "do", "else", "and", "or", "not"].contains(&w.as_str())
            }
            Some(_) => false,
        };
        let short = word == "def" && self.is_short_method(at);
        (!modifies || starts) && !short
    }

    fn blocks(&self) -> (usize, usize) {
        let (mut opened, mut closed) = (0, 0);
        let mut loops = 0;
        for at in 0..self.tokens.len() {
            if self.starts.contains(&at) || self.before(at) == Some(&Token::Sign(";")) {
                loops = 0;
            }
            let Some(Token::Word(word)) = self.token(at) else {
                continue;
            };
            if matches!(self.before(at), Some(Token::Sign("." | "&."))) {
                continue;
            }
            match word.as_str() {
                "end" => closed += 1,
                "do" if loops > 0 => loops -= 1,
                "do" => opened += 1,
                w if OPENERS.contains(&w) && self.opens(at, w) => {
                    opened += 1;
                    loops += usize::from(LOOPS.contains(&w));
                }
                _ => {}
            }
        }
        (opened, closed)
    }

    fn has_condition(&self) -> bool {
        self.tokens.iter().any(|t| {
            matches!(&t.token, Token::Word(w) if ["if", "unless", "while", "until", "and", "or"].contains(&w.as_str()))
                || matches!(t.token, Token::Sign("&&" | "||" | "?"))
        })
    }
}

fn goes_on(last: Option<&At>) -> bool {
    match last.map(|t| &t.token) {
        None | Some(Token::Label(_)) => true,
        Some(Token::Sign(sign)) => GO_ON.contains(sign),
        Some(Token::Word(word)) => ["and", "or", "not"].contains(&word.as_str()),
        _ => false,
    }
}

fn statements(tokens: Vec<At>) -> (Vec<Statement>, Option<Cut>) {
    let mut out = Vec::new();
    let mut now = Statement::default();
    let mut depth = 0usize;
    let mut left = tokens.into_iter().peekable();
    while let Some(at) = left.next() {
        match at.token {
            Token::Break => {
                while left.next_if(|t| t.token == Token::Break).is_some() {}
                let chained = left
                    .peek()
                    .is_some_and(|t| matches!(t.token, Token::Sign("." | "&.")));
                let last = now.tokens.last();
                if !chained && !goes_on(last) {
                    if depth == 0 {
                        out.push(std::mem::take(&mut now));
                    } else {
                        now.starts.insert(now.tokens.len());
                    }
                }
            }
            Token::Sign(";") if depth == 0 => out.push(std::mem::take(&mut now)),
            _ => {
                match at.token {
                    Token::Sign("(" | "[" | "{") => depth += 1,
                    Token::Sign(")" | "]" | "}") => depth = depth.saturating_sub(1),
                    _ => {}
                }
                now.tokens.push(at);
            }
        }
    }
    let cut = (depth > 0 && !now.tokens.is_empty()).then(|| Cut {
        line: now.line(),
        why: OPEN_BRACKET,
    });
    if cut.is_none() {
        out.push(now);
    }
    out.retain(|s| !s.tokens.is_empty());
    (out, cut)
}

struct Args<'a> {
    left: &'a [At],
    nested: usize,
}

type Why = &'static str;

impl Args<'_> {
    fn peek(&self) -> Option<&Token> {
        self.left.first().map(|t| &t.token)
    }

    fn next(&mut self) -> Option<&Token> {
        let (first, rest) = self.left.split_first()?;
        self.left = rest;
        Some(&first.token)
    }

    fn takes(&mut self, sign: &str) -> bool {
        let found = matches!(self.peek(), Some(Token::Sign(s)) if *s == sign);
        if found {
            self.next();
        }
        found
    }

    fn key(&mut self) -> Option<String> {
        let arrow = matches!(self.left.get(1).map(|t| &t.token), Some(Token::Sign("=>")));
        let key = match self.peek()? {
            Token::Label(key) => key.clone(),
            Token::Text(key) | Token::Symbol(key) if arrow => key.clone(),
            _ => return None,
        };
        self.next();
        self.takes("=>");
        Some(key)
    }

    fn literal(&mut self) -> Result<Literal, Why> {
        let value = match self.next().ok_or(UNKNOWN)? {
            Token::Text(text) => Literal::Text(text.clone()),
            Token::Symbol(name) => Literal::Symbol(name.clone()),
            Token::Number(n) => Literal::Number(*n),
            Token::Words(words) => {
                Literal::List(words.iter().map(|w| Literal::Text(w.clone())).collect())
            }
            Token::Word(w) if w == "true" => Literal::Yes,
            Token::Word(w) if w == "false" || w == "nil" => Literal::No,
            Token::Word(_) | Token::Dynamic => return Err(VARIABLE),
            Token::Sign("[") => return self.inside(Self::list),
            Token::Sign("{") => return self.inside(Self::table),
            _ => return Err(UNKNOWN),
        };
        match self.peek() {
            Some(Token::Sign("+" | "." | "&." | "%" | "[" | "*" | "?" | "::")) => Err(VARIABLE),
            _ => Ok(value),
        }
    }

    fn inside(&mut self, read: fn(&mut Self) -> Result<Literal, Why>) -> Result<Literal, Why> {
        if self.nested == DEEPEST {
            return Err(UNKNOWN);
        }
        self.nested += 1;
        let value = read(self);
        self.nested -= 1;
        value
    }

    fn list(&mut self) -> Result<Literal, Why> {
        let mut items = Vec::new();
        while !self.takes("]") {
            items.push(self.literal()?);
            if !self.takes(",") && !matches!(self.peek(), Some(Token::Sign("]"))) {
                return Err(UNKNOWN);
            }
        }
        Ok(Literal::List(items))
    }

    fn table(&mut self) -> Result<Literal, Why> {
        let mut fields = Vec::new();
        while !self.takes("}") {
            let key = self.key().ok_or(UNKNOWN)?;
            fields.push((key, self.literal()?));
            if !self.takes(",") && !matches!(self.peek(), Some(Token::Sign("}"))) {
                return Err(UNKNOWN);
            }
        }
        Ok(Literal::Table(fields))
    }

    fn all(&mut self, call: &mut Call) -> Result<(), Why> {
        loop {
            match self.key() {
                Some(key) => {
                    let value = self.literal()?;
                    call.options.push((key, value));
                }
                None => match self.literal()? {
                    Literal::Table(fields) => call.options.extend(fields),
                    value if call.options.is_empty() => call.given.push(value),
                    _ => return Err(UNKNOWN),
                },
            }
            if !self.takes(",") || matches!(self.peek(), Some(Token::Sign(")"))) {
                return Ok(());
            }
        }
    }
}

fn call_of(statement: &Statement) -> Result<Call, Why> {
    let word = match statement.token(0) {
        Some(Token::Word(word)) if known(word) => word.clone(),
        Some(Token::Word(_)) if matches!(statement.token(1), None | Some(Token::Text(_))) => {
            return Err(UNKNOWN)
        }
        _ => return Err(CODE),
    };
    let mut call = Call {
        line: statement.line(),
        text: String::new(),
        word,
        given: Vec::new(),
        options: Vec::new(),
    };
    let mut args = Args {
        left: &statement.tokens[1..],
        nested: 0,
    };
    if args.left.is_empty() {
        return Err(UNKNOWN);
    }
    let bracket = args.takes("(");
    args.all(&mut call)?;
    if bracket && !args.takes(")") {
        return Err(UNKNOWN);
    }
    match args.left {
        [] => Ok(call),
        _ => Err(CODE),
    }
}

struct Block {
    line: usize,
    told: bool,
}

struct Reader<'a> {
    lines: Vec<&'a str>,
    blocks: Vec<Block>,
    file: Brewfile,
}

impl Reader<'_> {
    fn text(&self, line: usize) -> String {
        let text = self.lines.get(line.saturating_sub(1)).copied();
        text.unwrap_or_default().trim().to_string()
    }

    fn left(&mut self, line: usize, why: impl Into<String>) {
        self.left_with(line, why, Vec::new());
    }

    fn left_with(&mut self, line: usize, why: impl Into<String>, taps: Vec<String>) {
        let text = self.text(line);
        let why = why.into();
        let last = self.file.left.last();
        let told = last.is_some_and(|l| l.line == line && l.why == why);
        if !told {
            self.file.left.push(Left {
                line,
                text,
                why,
                taps,
            });
        }
    }

    fn inside(&mut self, statement: &Statement) {
        let Some(at) = statement.names_an_entry() else {
            return;
        };
        let from = self.blocks.first().map_or(1, |b| b.line);
        let line = statement.tokens[at].line;
        for block in &mut self.blocks {
            block.told = true;
        }
        self.left_with(
            line,
            format!("it stands in a condition or block that starts in line {from}, and heimr runs no Ruby"),
            statement.addressed_taps(),
        );
    }

    fn close(&mut self, count: usize) {
        for _ in 0..count {
            let Some(block) = self.blocks.pop() else {
                return;
            };
            if !block.told && self.blocks.is_empty() {
                self.left(block.line, CODE);
            }
        }
    }

    fn take(&mut self, statement: &Statement) {
        let (opened, closed) = statement.blocks();
        if !self.blocks.is_empty() {
            self.inside(statement);
        } else if opened > 0 {
            let line = statement.line();
            let taps = statement.addressed_taps();
            match (opened > closed, statement.names_an_entry()) {
                (false, Some(_)) if statement.has_condition() => {
                    self.left_with(line, CONDITION, taps)
                }
                (false, _) => self.left_with(line, CODE, taps),
                (true, Some(_)) => {
                    self.blocks.push(Block { line, told: true });
                    self.inside(statement);
                    self.blocks.pop();
                }
                (true, None) => {}
            }
        } else if closed > 0 {
            self.left(statement.line(), CODE);
        } else {
            match call_of(statement) {
                Ok(call) => self.file.calls.push(Call {
                    text: self.text(call.line),
                    ..call
                }),
                Err(why) => {
                    let named = statement.names_an_entry().is_some();
                    let conditional = named && statement.has_condition();
                    let why = if conditional { CONDITION } else { why };
                    self.left_with(statement.line(), why, statement.addressed_taps());
                }
            }
        }
        let told = statement.names_an_entry().is_some();
        let line = statement.line();
        for _ in closed..opened {
            self.blocks.push(Block { line, told });
        }
        self.close(closed.saturating_sub(opened));
    }
}

pub fn read(text: &str) -> Brewfile {
    let (tokens, cut) = ruby::tokens(text);
    let (statements, open) = statements(tokens);
    let mut reader = Reader {
        lines: text.lines().collect(),
        blocks: Vec::new(),
        file: Brewfile::default(),
    };
    for statement in &statements {
        let broken = cut
            .as_ref()
            .is_some_and(|c| c.line <= statement.tokens.last().map_or(0, |t| t.line));
        if !broken {
            reader.take(statement);
        }
    }
    reader.close(reader.blocks.len());
    let first = match (cut, open) {
        (Some(a), Some(b)) if b.line < a.line => Some(b),
        (a, b) => a.or(b),
    };
    if let Some(cut) = first {
        reader.left(cut.line, cut.why);
    }
    let mut file = reader.file;
    file.left.sort_by_key(|l| l.line);
    file
}
