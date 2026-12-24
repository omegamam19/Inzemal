//! Zero-allocation streaming lexer for Inzemal (`.inz`).
//!
//! Every identifier and string literal borrows directly from the input `&'src str`.
//! Tokens carry a padding-free 16-byte `Copy` `Span` for exact diagnostic carets.

use core::fmt;

use crate::bignum::{BigNum, BigNumParseError};

/// Source location slice backed by byte offsets into the input buffer.
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub struct Span {
    pub start: u32,
    pub end: u32,
    pub line: u32,
    pub col: u32,
}

const _: [(); 16] = [(); core::mem::size_of::<Span>()];

impl Span {
    #[inline]
    pub const fn new(start: u32, end: u32, line: u32, col: u32) -> Self {
        Self {
            start,
            end,
            line,
            col,
        }
    }

    #[inline]
    pub const fn merge(self, other: Self) -> Self {
        Self {
            start: self.start,
            end: other.end,
            line: self.line,
            col: self.col,
        }
    }

    #[inline]
    pub fn slice(self, src: &str) -> &str {
        &src[self.start as usize..self.end as usize]
    }
}

/// Token payload without heap allocation.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum TokenKind<'src> {
    // Literals & identifiers
    Ident(&'src str),
    Number(BigNum),
    String(&'src str),

    // Domain keywords
    KwCurrency,
    KwGenerator,
    KwUpgrade,
    KwPrestige,
    KwTick,
    KwSave,
    KwLoad,
    KwFn,
    KwReturn,
    KwSoftcap,
    KwMilestone,
    KwAchievement,
    KwAutobuyer,
    KwChallenge,
    KwTab,
    KwBuyMax,
    KwBuyN,

    // Control flow keywords
    KwIf,
    KwElse,

    // Schema field keywords
    KwCost,
    KwCostCurrency,
    KwCostScale,
    KwRate,
    KwProduces,
    KwEffect,
    KwMaxLevel,
    KwUnlock,
    KwRequires,
    KwGain,
    KwReset,
    KwRecalc,
    KwTarget,
    KwStartsAt,
    KwPower,
    KwInterval,
    KwMode,
    KwUnlockedBy,
    KwGoal,
    KwHandicap,
    KwReward,
    KwRatePow,
    KwDisableUpgrades,

    // Built-in type keywords
    KwBigNum,
    KwF64,
    KwI64,
    KwU64,
    KwBool,

    // Boolean literals
    KwTrue,
    KwFalse,

    // Assignment operators
    Eq,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    Arrow,

    // Arithmetic operators
    Plus,
    Minus,
    Star,
    Slash,
    Caret,

    // Comparison & logical operators
    EqEq,
    BangEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    AndAnd,
    OrOr,
    Bang,

    // Delimiters & punctuation
    Colon,
    Semicolon,
    Comma,
    Dot,
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,

    Eof,
}

impl<'src> TokenKind<'src> {
    /// Human-readable description for parser diagnostics.
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Ident(_) => "identifier",
            Self::Number(_) => "number",
            Self::String(_) => "string literal",
            Self::KwCurrency => "'currency'",
            Self::KwGenerator => "'generator'",
            Self::KwUpgrade => "'upgrade'",
            Self::KwPrestige => "'prestige'",
            Self::KwTick => "'tick'",
            Self::KwSave => "'save'",
            Self::KwLoad => "'load'",
            Self::KwFn => "'fn'",
            Self::KwReturn => "'return'",
            Self::KwSoftcap => "'softcap'",
            Self::KwMilestone => "'milestone'",
            Self::KwAchievement => "'achievement'",
            Self::KwAutobuyer => "'autobuyer'",
            Self::KwChallenge => "'challenge'",
            Self::KwTab => "'tab'",
            Self::KwBuyMax => "'buy_max'",
            Self::KwBuyN => "'buy_n'",
            Self::KwIf => "'if'",
            Self::KwElse => "'else'",
            Self::KwCost => "'cost'",
            Self::KwCostCurrency => "'cost_currency'",
            Self::KwCostScale => "'cost_scale'",
            Self::KwRate => "'rate'",
            Self::KwProduces => "'produces'",
            Self::KwEffect => "'effect'",
            Self::KwMaxLevel => "'max_level'",
            Self::KwUnlock => "'unlock'",
            Self::KwRequires => "'requires'",
            Self::KwGain => "'gain'",
            Self::KwReset => "'reset'",
            Self::KwRecalc => "'recalc'",
            Self::KwTarget => "'target'",
            Self::KwStartsAt => "'starts_at'",
            Self::KwPower => "'power'",
            Self::KwInterval => "'interval'",
            Self::KwMode => "'mode'",
            Self::KwUnlockedBy => "'unlocked_by'",
            Self::KwGoal => "'goal'",
            Self::KwHandicap => "'handicap'",
            Self::KwReward => "'reward'",
            Self::KwRatePow => "'rate_pow'",
            Self::KwDisableUpgrades => "'disable_upgrades'",
            Self::KwBigNum => "'bignum'",
            Self::KwF64 => "'f64'",
            Self::KwI64 => "'i64'",
            Self::KwU64 => "'u64'",
            Self::KwBool => "'bool'",
            Self::KwTrue => "'true'",
            Self::KwFalse => "'false'",
            Self::Eq => "'='",
            Self::PlusEq => "'+='",
            Self::MinusEq => "'-='",
            Self::StarEq => "'*='",
            Self::SlashEq => "'/='",
            Self::Arrow => "'->'",
            Self::Plus => "'+'",
            Self::Minus => "'-'",
            Self::Star => "'*'",
            Self::Slash => "'/'",
            Self::Caret => "'^'",
            Self::EqEq => "'=='",
            Self::BangEq => "'!='",
            Self::Lt => "'<'",
            Self::LtEq => "'<='",
            Self::Gt => "'>'",
            Self::GtEq => "'>='",
            Self::AndAnd => "'&&'",
            Self::OrOr => "'||'",
            Self::Bang => "'!'",
            Self::Colon => "':'",
            Self::Semicolon => "';'",
            Self::Comma => "','",
            Self::Dot => "'.'",
            Self::LParen => "'('",
            Self::RParen => "')'",
            Self::LBrace => "'{'",
            Self::RBrace => "'}'",
            Self::LBracket => "'['",
            Self::RBracket => "']'",
            Self::Eof => "end of file",
        }
    }

    #[inline]
    pub const fn is_top_level_start(&self) -> bool {
        matches!(
            self,
            Self::KwCurrency
                | Self::KwGenerator
                | Self::KwUpgrade
                | Self::KwPrestige
                | Self::KwTick
                | Self::KwSave
                | Self::KwLoad
                | Self::KwFn
                | Self::KwSoftcap
                | Self::KwMilestone
                | Self::KwAchievement
                | Self::KwAutobuyer
                | Self::KwChallenge
                | Self::KwTab
        )
    }

    /// Returns the name of an identifier or contextual schema field after `.`
    /// (so expressions such as `miner.rate *= 2.0` or `miner.cost` parse cleanly).
    #[inline]
    pub const fn field_name(&self) -> Option<&'src str> {
        match self {
            Self::Ident(name) => Some(name),
            Self::KwCost => Some("cost"),
            Self::KwCostCurrency => Some("cost_currency"),
            Self::KwCostScale => Some("cost_scale"),
            Self::KwRate => Some("rate"),
            Self::KwCurrency => Some("currency"),
            Self::KwProduces => Some("produces"),
            Self::KwEffect => Some("effect"),
            Self::KwMaxLevel => Some("max_level"),
            Self::KwUnlock => Some("unlock"),
            Self::KwRequires => Some("requires"),
            Self::KwGain => Some("gain"),
            Self::KwReset => Some("reset"),
            Self::KwRecalc => Some("recalc"),
            Self::KwTarget => Some("target"),
            Self::KwStartsAt => Some("starts_at"),
            Self::KwPower => Some("power"),
            Self::KwInterval => Some("interval"),
            Self::KwMode => Some("mode"),
            Self::KwUnlockedBy => Some("unlocked_by"),
            Self::KwGoal => Some("goal"),
            Self::KwHandicap => Some("handicap"),
            Self::KwReward => Some("reward"),
            Self::KwRatePow => Some("rate_pow"),
            Self::KwDisableUpgrades => Some("disable_upgrades"),
            _ => None,
        }
    }
}

/// A lexed token paired with its byte-offset source span.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Token<'src> {
    pub kind: TokenKind<'src>,
    pub span: Span,
}

/// Lexical error produced without panicking or allocating.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LexErrorKind {
    UnexpectedByte(u8),
    UnterminatedBlockComment,
    UnterminatedString,
    InvalidEscape(u8),
    InvalidNumber(BigNumParseError),
    SourceTooLarge,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct LexError {
    pub kind: LexErrorKind,
    pub span: Span,
}

impl fmt::Display for LexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            LexErrorKind::UnexpectedByte(b) => {
                if b.is_ascii_graphic() {
                    write!(f, "unexpected character '{}'", b as char)
                } else {
                    write!(f, "unexpected byte 0x{b:02X}")
                }
            }
            LexErrorKind::UnterminatedBlockComment => f.write_str("unterminated block comment"),
            LexErrorKind::UnterminatedString => f.write_str("unterminated string literal"),
            LexErrorKind::InvalidEscape(b) => write!(f, "invalid escape sequence '\\{}'", b as char),
            LexErrorKind::InvalidNumber(err) => write!(f, "invalid number: {err}"),
            LexErrorKind::SourceTooLarge => f.write_str("source file exceeds u32 byte offset limit"),
        }
    }
}

/// Zero-allocation byte-oriented lexer over an Inzemal source buffer.
#[derive(Clone)]
pub struct Lexer<'src> {
    src: &'src str,
    bytes: &'src [u8],
    pos: usize,
    line: u32,
    col: u32,
}

impl<'src> Lexer<'src> {
    /// Constructs a new lexer borrowing `src`.
    pub fn new(src: &'src str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            line: 1,
            col: 1,
        }
    }

    #[inline]
    pub fn source(&self) -> &'src str {
        self.src
    }

    #[inline]
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    #[inline]
    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    #[inline]
    fn bump(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        if b == b'\n' {
            self.line = self.line.saturating_add(1);
            self.col = 1;
        } else if (b & 0b1100_0000) != 0b1000_0000 {
            // Only advance visual column on UTF-8 leading bytes / ASCII.
            self.col = self.col.saturating_add(1);
        }
        Some(b)
    }

    #[inline]
    fn span_from(&self, start: usize, line: u32, col: u32) -> Result<Span, LexError> {
        let start_u32 = u32::try_from(start).map_err(|_| LexError {
            kind: LexErrorKind::SourceTooLarge,
            span: Span::new(u32::MAX, u32::MAX, line, col),
        })?;
        let end_u32 = u32::try_from(self.pos).map_err(|_| LexError {
            kind: LexErrorKind::SourceTooLarge,
            span: Span::new(start_u32, u32::MAX, line, col),
        })?;
        Ok(Span::new(start_u32, end_u32, line, col))
    }

    fn skip_trivia(&mut self) -> Result<(), LexError> {
        loop {
            match self.peek() {
                Some(b' ' | b'\t' | b'\r' | b'\n') => {
                    self.bump();
                }
                Some(b'/') if self.peek_at(1) == Some(b'/') => {
                    self.bump();
                    self.bump();
                    while let Some(b) = self.peek() {
                        if b == b'\n' {
                            break;
                        }
                        self.bump();
                    }
                }
                Some(b'/') if self.peek_at(1) == Some(b'*') => {
                    let start = self.pos;
                    let line = self.line;
                    let col = self.col;
                    self.bump();
                    self.bump();
                    let mut depth = 1usize;
                    while depth > 0 {
                        match (self.peek(), self.peek_at(1)) {
                            (Some(b'/'), Some(b'*')) => {
                                self.bump();
                                self.bump();
                                depth += 1;
                            }
                            (Some(b'*'), Some(b'/')) => {
                                self.bump();
                                self.bump();
                                depth -= 1;
                            }
                            (Some(_), _) => {
                                self.bump();
                            }
                            (None, _) => {
                                let span = self.span_from(start, line, col)?;
                                return Err(LexError {
                                    kind: LexErrorKind::UnterminatedBlockComment,
                                    span,
                                });
                            }
                        }
                    }
                }
                _ => return Ok(()),
            }
        }
    }

    /// Scans the next token from the source buffer.
    pub fn next_token(&mut self) -> Result<Token<'src>, LexError> {
        self.skip_trivia()?;

        let start = self.pos;
        let line = self.line;
        let col = self.col;

        let Some(b) = self.bump() else {
            let span = self.span_from(start, line, col)?;
            return Ok(Token {
                kind: TokenKind::Eof,
                span,
            });
        };

        let kind = match b {
            b'(' => TokenKind::LParen,
            b')' => TokenKind::RParen,
            b'{' => TokenKind::LBrace,
            b'}' => TokenKind::RBrace,
            b'[' => TokenKind::LBracket,
            b']' => TokenKind::RBracket,
            b':' => TokenKind::Colon,
            b';' => TokenKind::Semicolon,
            b',' => TokenKind::Comma,
            b'.' => TokenKind::Dot,
            b'^' => TokenKind::Caret,

            b'+' => self.match_eq(TokenKind::Plus, TokenKind::PlusEq),
            b'-' => {
                if self.peek() == Some(b'>') {
                    self.bump();
                    TokenKind::Arrow
                } else {
                    self.match_eq(TokenKind::Minus, TokenKind::MinusEq)
                }
            }
            b'*' => self.match_eq(TokenKind::Star, TokenKind::StarEq),
            b'/' => self.match_eq(TokenKind::Slash, TokenKind::SlashEq),
            b'=' => self.match_eq(TokenKind::Eq, TokenKind::EqEq),
            b'!' => self.match_eq(TokenKind::Bang, TokenKind::BangEq),
            b'<' => self.match_eq(TokenKind::Lt, TokenKind::LtEq),
            b'>' => self.match_eq(TokenKind::Gt, TokenKind::GtEq),

            b'&' if self.peek() == Some(b'&') => {
                self.bump();
                TokenKind::AndAnd
            }
            b'|' if self.peek() == Some(b'|') => {
                self.bump();
                TokenKind::OrOr
            }

            b'"' => return self.lex_string(start, line, col),
            b'0'..=b'9' => return self.lex_number(start, line, col),
            b'A'..=b'Z' | b'a'..=b'z' | b'_' => return self.lex_ident_or_keyword(start, line, col),

            other => {
                let span = self.span_from(start, line, col)?;
                return Err(LexError {
                    kind: LexErrorKind::UnexpectedByte(other),
                    span,
                });
            }
        };

        let span = self.span_from(start, line, col)?;
        Ok(Token { kind, span })
    }

    #[inline]
    fn match_eq(&mut self, single: TokenKind<'src>, compound: TokenKind<'src>) -> TokenKind<'src> {
        if self.peek() == Some(b'=') {
            self.bump();
            compound
        } else {
            single
        }
    }

    fn lex_string(&mut self, start: usize, line: u32, col: u32) -> Result<Token<'src>, LexError> {
        let content_start = self.pos;
        while let Some(b) = self.peek() {
            match b {
                b'"' => {
                    let content_end = self.pos;
                    self.bump();
                    let span = self.span_from(start, line, col)?;
                    return Ok(Token {
                        kind: TokenKind::String(&self.src[content_start..content_end]),
                        span,
                    });
                }
                b'\\' => {
                    let esc_start = self.pos;
                    let esc_line = self.line;
                    let esc_col = self.col;
                    self.bump();
                    match self.bump() {
                        Some(b'n' | b'r' | b't' | b'\\' | b'"') => {}
                        Some(bad) => {
                            let span = self.span_from(esc_start, esc_line, esc_col)?;
                            return Err(LexError {
                                kind: LexErrorKind::InvalidEscape(bad),
                                span,
                            });
                        }
                        None => {
                            let span = self.span_from(start, line, col)?;
                            return Err(LexError {
                                kind: LexErrorKind::UnterminatedString,
                                span,
                            });
                        }
                    }
                }
                b'\n' => {
                    let span = self.span_from(start, line, col)?;
                    return Err(LexError {
                        kind: LexErrorKind::UnterminatedString,
                        span,
                    });
                }
                _ => {
                    self.bump();
                }
            }
        }
        let span = self.span_from(start, line, col)?;
        Err(LexError {
            kind: LexErrorKind::UnterminatedString,
            span,
        })
    }

    fn lex_number(&mut self, start: usize, line: u32, col: u32) -> Result<Token<'src>, LexError> {
        while matches!(self.peek(), Some(b'0'..=b'9' | b'_')) {
            self.bump();
        }

        // Only consume '.' when followed by an ASCII digit so `10.abs()` stays separable.
        if self.peek() == Some(b'.') && matches!(self.peek_at(1), Some(b'0'..=b'9')) {
            self.bump();
            while matches!(self.peek(), Some(b'0'..=b'9' | b'_')) {
                self.bump();
            }
        }

        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.bump();
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.bump();
            }
            while matches!(self.peek(), Some(b'0'..=b'9' | b'_')) {
                self.bump();
            }
        }

        let span = self.span_from(start, line, col)?;
        let raw = &self.bytes[start..self.pos];
        let value = BigNum::parse_bytes(raw).map_err(|err| LexError {
            kind: LexErrorKind::InvalidNumber(err),
            span,
        })?;

        Ok(Token {
            kind: TokenKind::Number(value),
            span,
        })
    }

    fn lex_ident_or_keyword(
        &mut self,
        start: usize,
        line: u32,
        col: u32,
    ) -> Result<Token<'src>, LexError> {
        while matches!(self.peek(), Some(b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_')) {
            self.bump();
        }
        let span = self.span_from(start, line, col)?;
        let text = &self.src[start..self.pos];
        let kind = match text {
            "currency" => TokenKind::KwCurrency,
            "generator" => TokenKind::KwGenerator,
            "upgrade" => TokenKind::KwUpgrade,
            "prestige" => TokenKind::KwPrestige,
            "tick" => TokenKind::KwTick,
            "save" => TokenKind::KwSave,
            "load" => TokenKind::KwLoad,
            "fn" => TokenKind::KwFn,
            "return" => TokenKind::KwReturn,
            "softcap" => TokenKind::KwSoftcap,
            "milestone" => TokenKind::KwMilestone,
            "achievement" => TokenKind::KwAchievement,
            "autobuyer" => TokenKind::KwAutobuyer,
            "challenge" => TokenKind::KwChallenge,
            "tab" => TokenKind::KwTab,
            "buy_max" => TokenKind::KwBuyMax,
            "buy_n" => TokenKind::KwBuyN,
            "if" => TokenKind::KwIf,
            "else" => TokenKind::KwElse,
            "cost" => TokenKind::KwCost,
            "cost_currency" => TokenKind::KwCostCurrency,
            "cost_scale" => TokenKind::KwCostScale,
            "rate" => TokenKind::KwRate,
            "produces" => TokenKind::KwProduces,
            "effect" => TokenKind::KwEffect,
            "max_level" => TokenKind::KwMaxLevel,
            "unlock" => TokenKind::KwUnlock,
            "requires" => TokenKind::KwRequires,
            "gain" => TokenKind::KwGain,
            "reset" => TokenKind::KwReset,
            "recalc" => TokenKind::KwRecalc,
            "target" => TokenKind::KwTarget,
            "starts_at" => TokenKind::KwStartsAt,
            "power" => TokenKind::KwPower,
            "interval" => TokenKind::KwInterval,
            "mode" => TokenKind::KwMode,
            "unlocked_by" => TokenKind::KwUnlockedBy,
            "goal" => TokenKind::KwGoal,
            "handicap" => TokenKind::KwHandicap,
            "reward" => TokenKind::KwReward,
            "rate_pow" => TokenKind::KwRatePow,
            "disable_upgrades" => TokenKind::KwDisableUpgrades,
            "bignum" => TokenKind::KwBigNum,
            "f64" => TokenKind::KwF64,
            "i64" => TokenKind::KwI64,
            "u64" => TokenKind::KwU64,
            "bool" => TokenKind::KwBool,
            "true" => TokenKind::KwTrue,
            "false" => TokenKind::KwFalse,
            _ => TokenKind::Ident(text),
        };
        Ok(Token { kind, span })
    }
}

impl<'src> Iterator for Lexer<'src> {
    type Item = Result<Token<'src>, LexError>;

    fn next(&mut self) -> Option<Self::Item> {
        match self.next_token() {
            Ok(tok) if tok.kind == TokenKind::Eof => None,
            other => Some(other),
        }
    }
}
