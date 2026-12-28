use std::iter::Peekable;
use std::str::CharIndices;

#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    Word(String),
    Label(String),
    Text(String),
    Words(Vec<String>),
    Symbol(String),
    Number(u64),
    Sign(&'static str),
    Dynamic,
    Break,
}

#[derive(Debug, Clone, PartialEq)]
pub struct At {
    pub token: Token,
    pub line: usize,
    pub spaced: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cut {
    pub line: usize,
    pub why: &'static str,
}

const SIGNS: [&str; 46] = [
    "<<~", "<=>", "===", "**=", "||=", "&&=", "...", "=>", "==", "=~", "!=", "!~", "&&", "||",
    "::", "<<", ">>", "<=", ">=", "&.", "..", "**", "+=", "-=", "*=", "->", "(", ")", "[", "]",
    "{", "}", ",", ";", ".", "=", "<", ">", "+", "-", "*", "/", "%", "&", "|", "!",
];

const OTHER: [&str; 4] = ["?", ":", "^", "~"];

const BEFORE_A_VALUE: [&str; 16] = [
    "if", "unless", "and", "or", "not", "return", "then", "do", "else", "elsif", "when", "while",
    "until", "in", "case", "begin",
];

const OPEN_QUOTE: &str =
    "a quote is opened here and not closed on the same line, so heimr read nothing from here on";

const OPEN_LIST: &str =
    "a list is opened here and never closed, so heimr read nothing from here on";

const OPEN_TEXT: &str =
    "a text is opened here with << and never closed, so heimr read nothing from here on";

struct Heredoc {
    name: String,
    indented: bool,
    line: usize,
}

impl Heredoc {
    fn ends_with(&self, line: &str) -> bool {
        let line = if self.indented {
            line.trim_start()
        } else {
            line
        };
        line == self.name
    }
}

struct Lexer<'a> {
    text: &'a str,
    left: Peekable<CharIndices<'a>>,
    line: usize,
    out: Vec<At>,
    spaced: bool,
    heredocs: Vec<Heredoc>,
    nested: usize,
}

pub const DEEPEST: usize = 20;

pub fn tokens(text: &str) -> (Vec<At>, Option<Cut>) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lexer = Lexer {
        text,
        left: text.char_indices().peekable(),
        line: 1,
        out: Vec::new(),
        spaced: true,
        heredocs: Vec::new(),
        nested: 0,
    };
    let cut = lexer.run().err();
    lexer.push(Token::Break);
    (lexer.out, cut)
}

fn word_start(c: char) -> bool {
    c == '_' || c == '@' || c == '$' || c.is_alphabetic()
}

fn word_char(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

#[derive(Clone, Copy, PartialEq)]
enum Inside {
    Code,
    Text,
    Plain,
}

fn closing(open: char) -> char {
    match open {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '<' => '>',
        other => other,
    }
}

impl<'a> Lexer<'a> {
    fn push(&mut self, token: Token) {
        let (line, spaced) = (self.line, self.spaced);
        self.out.push(At {
            token,
            line,
            spaced,
        });
    }

    fn at(&mut self) -> usize {
        self.left.peek().map_or(self.text.len(), |(at, _)| *at)
    }

    fn rest(&mut self) -> &'a str {
        let at = self.at();
        &self.text[at..]
    }

    fn peek(&mut self) -> Option<char> {
        self.left.peek().map(|(_, c)| *c)
    }

    fn next(&mut self) -> Option<char> {
        let c = self.left.next()?.1;
        if c == '\n' {
            self.line += 1;
        }
        Some(c)
    }

    fn skip(&mut self, chars: usize) {
        for _ in 0..chars {
            self.next();
        }
    }

    fn cut(&self, why: &'static str) -> Cut {
        Cut {
            line: self.line,
            why,
        }
    }

    fn run(&mut self) -> Result<(), Cut> {
        let mut fresh = true;
        while let Some(c) = self.peek() {
            if fresh && self.skips_lines()? {
                continue;
            }
            fresh = c == '\n';
            match c {
                '\n' => self.line_end()?,
                '\\' if self.rest().starts_with("\\\n") => self.skip(2),
                '\\' if self.rest().starts_with("\\\r\n") => self.skip(3),
                c if c.is_whitespace() => self.skip(1),
                '#' => self.comment(),
                _ => {
                    self.one(c)?;
                    self.spaced = false;
                    continue;
                }
            }
            self.spaced = true;
        }
        Ok(())
    }

    fn line_end(&mut self) -> Result<(), Cut> {
        self.push(Token::Break);
        self.skip(1);
        for text in std::mem::take(&mut self.heredocs) {
            let mut ended = false;
            while !ended {
                if self.rest().is_empty() {
                    return Err(Cut {
                        line: text.line,
                        why: OPEN_TEXT,
                    });
                }
                ended = text.ends_with(self.rest().lines().next().unwrap_or_default());
                self.whole_line();
            }
        }
        Ok(())
    }

    fn whole_line(&mut self) {
        while self.next().is_some_and(|c| c != '\n') {}
    }

    fn comment(&mut self) {
        while self.peek().is_some_and(|c| c != '\n') {
            self.skip(1);
        }
    }

    fn skips_lines(&mut self) -> Result<bool, Cut> {
        let line = self.rest().lines().next().unwrap_or_default();
        if line.trim_end() == "__END__" {
            while self.next().is_some() {}
            return Ok(true);
        }
        if line.split_whitespace().next() != Some("=begin") || !line.starts_with("=begin") {
            return Ok(false);
        }
        let open = self.cut("a comment block starts here with =begin and never ends with =end, so heimr read nothing from here on");
        loop {
            if self.rest().is_empty() {
                return Err(open);
            }
            let line = self.rest().lines().next().unwrap_or_default();
            let ends = line.starts_with("=end");
            self.whole_line();
            if ends {
                return Ok(true);
            }
        }
    }

    fn one(&mut self, c: char) -> Result<(), Cut> {
        match c {
            '"' | '\'' | '`' => self.quoted(c),
            c if c.is_ascii_digit() => {
                self.number();
                Ok(())
            }
            c if word_start(c) => {
                self.word();
                Ok(())
            }
            ':' => self.symbol(),
            '%' if self.wants_value() => self.percent(),
            '/' if self.wants_value() => {
                self.skip(1);
                self.until_close('/', Inside::Text)?;
                self.push(Token::Dynamic);
                Ok(())
            }
            '<' if self.heredoc() => Ok(()),
            _ => {
                self.sign();
                Ok(())
            }
        }
    }

    fn wants_value(&mut self) -> bool {
        let glued = self
            .rest()
            .chars()
            .nth(1)
            .is_some_and(|c| !c.is_whitespace() && c != '=');
        match self.out.last().map(|a| &a.token) {
            None | Some(Token::Break | Token::Label(_)) => true,
            Some(Token::Sign(s)) => ![")", "]", "}"].contains(s),
            Some(Token::Word(w)) => BEFORE_A_VALUE.contains(&w.as_str()) || (self.spaced && glued),
            _ => false,
        }
    }

    fn quoted(&mut self, quote: char) -> Result<(), Cut> {
        self.skip(1);
        let (text, dynamic) = self.string(quote, quote != '\'')?;
        let rest = self.rest();
        let label = rest.starts_with(':') && !rest.starts_with("::") && quote != '`';
        self.push(match (dynamic || quote == '`', label) {
            (true, _) => Token::Dynamic,
            (false, true) => Token::Label(text),
            (false, false) => Token::Text(text),
        });
        if label && !dynamic {
            self.skip(1);
        }
        Ok(())
    }

    fn string(&mut self, quote: char, double: bool) -> Result<(String, bool), Cut> {
        let open = self.cut(OPEN_QUOTE);
        let mut text = String::new();
        let mut dynamic = false;
        loop {
            match self.next() {
                None | Some('\n') => return Err(open),
                Some(c) if c == quote => return Ok((text, dynamic)),
                Some('\\') if double => dynamic |= !self.escape(&mut text),
                Some('\\') => match self.peek() {
                    Some(c) if c == quote || c == '\\' => {
                        text.push(c);
                        self.skip(1);
                    }
                    _ => text.push('\\'),
                },
                Some('#') if double && self.peek() == Some('{') => {
                    if self.nested == DEEPEST {
                        return Err(open);
                    }
                    self.skip(1);
                    self.nested += 1;
                    self.until_close('{', Inside::Code)?;
                    self.nested -= 1;
                    dynamic = true;
                }
                Some('#') if double && matches!(self.peek(), Some('$' | '@')) => dynamic = true,
                Some(c) => text.push(c),
            }
        }
    }

    fn escape(&mut self, text: &mut String) -> bool {
        let Some(c) = self.peek().filter(|c| *c != '\n') else {
            return false;
        };
        self.skip(1);
        let plain = match c {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            's' => ' ',
            'e' => '\u{1b}',
            'a' => '\u{7}',
            'b' => '\u{8}',
            'f' => '\u{c}',
            'v' => '\u{b}',
            'u' => return self.unicode(text),
            'x' | 'c' | 'C' | 'M' => return false,
            c if c.is_ascii_digit() => return false,
            c => c,
        };
        text.push(plain);
        true
    }

    fn unicode(&mut self, text: &mut String) -> bool {
        let mut code = |digits: &str| {
            let c = u32::from_str_radix(digits, 16)
                .ok()
                .and_then(char::from_u32);
            text.extend(c);
            c.is_some()
        };
        let rest = self.rest();
        if let Some(inside) = rest.strip_prefix('{') {
            let Some((digits, _)) = inside.split_once('}') else {
                return false;
            };
            let read = !digits.contains(['\n', '"']) && digits.split_whitespace().all(&mut code);
            if read {
                self.skip(digits.chars().count() + 2);
            }
            return read;
        }
        let digits: String = rest.chars().take(4).collect();
        let read = digits.len() == 4 && code(&digits);
        if read {
            self.skip(4);
        }
        read
    }

    fn until_close(&mut self, open: char, what: Inside) -> Result<String, Cut> {
        let close = closing(open);
        let start = self.cut(OPEN_QUOTE);
        let mut depth = 0;
        let mut inside = String::new();
        loop {
            match self.next() {
                None | Some('\n') => return Err(start),
                Some('\\') => {
                    inside.extend(self.next());
                    continue;
                }
                Some(c) if c == close && depth == 0 => return Ok(inside),
                Some(c) if c == close => depth -= 1,
                Some(c) if c == open => depth += 1,
                Some(c @ ('"' | '\'')) if what == Inside::Code => {
                    self.string(c, c == '"')?;
                    continue;
                }
                Some('#') if what == Inside::Text && self.peek() == Some('{') => {
                    self.skip(1);
                    self.until_close('{', Inside::Code)?;
                    inside.push('#');
                    continue;
                }
                Some(c) => {
                    inside.push(c);
                    continue;
                }
            }
            inside.push(' ');
        }
    }

    fn percent(&mut self) -> Result<(), Cut> {
        let rest = self.rest();
        let mut after = rest.chars().skip(1);
        let kind = after.next().unwrap_or(' ');
        let (kind, open, skip) = if kind.is_ascii_alphabetic() {
            (kind, after.next().unwrap_or(' '), 3)
        } else {
            ('Q', kind, 2)
        };
        if !"wWiIqQrsx".contains(kind) || open.is_alphanumeric() || open.is_whitespace() {
            self.sign();
            return Ok(());
        }
        self.skip(skip);
        let first = self.line;
        let list = "wWiI".contains(kind);
        let inside = match list {
            true => self.word_list(open)?,
            false if "qs".contains(kind) => self.until_close(open, Inside::Plain)?,
            false => self.until_close(open, Inside::Text)?,
        };
        let plain = !inside.contains(['#', '\\']);
        let token = match kind {
            'w' | 'W' if plain => {
                Token::Words(inside.split_whitespace().map(str::to_string).collect())
            }
            'q' if plain => Token::Text(inside),
            _ => Token::Dynamic,
        };
        self.out.push(At {
            token,
            line: first,
            spaced: self.spaced,
        });
        Ok(())
    }

    fn word_list(&mut self, open: char) -> Result<String, Cut> {
        let start = self.cut(OPEN_LIST);
        let close = closing(open);
        let mut inside = String::new();
        loop {
            match self.next() {
                None => return Err(start),
                Some(c) if c == close => return Ok(inside),
                Some(c) => inside.push(c),
            }
        }
    }

    fn heredoc(&mut self) -> bool {
        let rest = self.rest();
        let Some(tail) = rest.strip_prefix("<<") else {
            return false;
        };
        let bare = tail.strip_prefix(['~', '-']).unwrap_or(tail);
        let indented = bare.len() < tail.len();
        let quote = bare.chars().next().filter(|c| "\"'`".contains(*c));
        let name: String = match quote {
            Some(quote) => {
                let line = bare[1..].lines().next().unwrap_or_default();
                line.split_once(quote).map_or("", |(name, _)| name).into()
            }
            None => bare.chars().take_while(|c| word_char(*c)).collect(),
        };
        let Some(first) = name.chars().next() else {
            return false;
        };
        if quote.is_none() && !word_start(first) {
            return false;
        }
        let certain = indented && (quote.is_some() || first.is_uppercase());
        if !certain && !rest.lines().skip(1).any(|line| line.trim() == name) {
            return false;
        }
        let quotes = 2 * usize::from(quote.is_some());
        self.skip(2 + usize::from(indented) + name.chars().count() + quotes);
        self.push(Token::Dynamic);
        self.heredocs.push(Heredoc {
            name,
            indented,
            line: self.line,
        });
        true
    }

    fn number(&mut self) {
        let rest = self.rest();
        let digits: String = rest
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        self.skip(digits.chars().count());
        let rest = self.rest();
        let mut tail = rest.chars();
        let float = tail.next() == Some('.') && tail.next().is_some_and(|c| c.is_ascii_digit());
        let whole = digits.replace('_', "").parse::<u64>().ok();
        self.push(match whole.filter(|_| !float) {
            Some(n) => Token::Number(n),
            None => Token::Dynamic,
        });
    }

    fn name(&mut self) -> String {
        let mut name = String::new();
        while let Some(c) = self.peek().filter(|c| "@$".contains(*c)) {
            name.push(c);
            self.skip(1);
        }
        while let Some(c) = self.peek().filter(|c| word_char(*c)) {
            name.push(c);
            self.skip(1);
        }
        let rest = self.rest();
        if rest.starts_with(['?', '!']) && !rest.starts_with("!=") {
            name.push_str(&rest[..1]);
            self.skip(1);
        }
        name
    }

    fn word(&mut self) {
        let name = self.name();
        let rest = self.rest();
        if rest.starts_with(':') && !rest.starts_with("::") {
            self.skip(1);
            self.push(Token::Label(name));
        } else {
            self.push(Token::Word(name));
        }
    }

    fn symbol(&mut self) -> Result<(), Cut> {
        let mut after = self.rest().chars().skip(1);
        match after.next() {
            Some(c) if word_start(c) => {
                self.skip(1);
                let name = self.name();
                self.push(Token::Symbol(name));
            }
            Some(quote @ ('"' | '\'')) => {
                self.skip(2);
                let (text, dynamic) = self.string(quote, quote == '"')?;
                self.push(match dynamic {
                    true => Token::Dynamic,
                    false => Token::Symbol(text),
                });
            }
            _ => self.sign(),
        }
        Ok(())
    }

    fn sign(&mut self) {
        let rest = self.rest();
        let known = SIGNS.iter().chain(&OTHER).find(|s| rest.starts_with(**s));
        self.skip(known.map_or(1, |s| s.len()));
        self.push(known.map_or(Token::Dynamic, |s| Token::Sign(s)));
    }
}
