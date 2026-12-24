//! Recursive-descent declaration parser and Pratt expression parser for Inzemal.
//!
//! Collects all lexical and syntax diagnostics in a single pass with
//! panic-free synchronization recovery at `;`, `}`, and top-level keywords.

use core::fmt;

use crate::ast::{
    AchievementDecl, AssignOp, AssignStmt, AutobuyerDecl, AutobuyerMode, BinaryOp, ChallengeDecl,
    ChallengeHandicap, CurrencyDecl, Expr, ExprKind, FnDecl, FnParam, GeneratorDecl, IfStmt,
    Item, LValue, MilestoneDecl, PersistStmt, PrestigeDecl, Program, SoftcapDecl, Stmt, TickDecl,
    TypeName, UnaryOp, UpgradeCost, UpgradeDecl,
};
use crate::lexer::{LexError, Lexer, Span, Token, TokenKind};

/// Compiler diagnostic emitted by either the lexer or parser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub message: String,
    pub span: Span,
}

impl ParseError {
    pub fn new(message: impl Into<String>, span: Span) -> Self {
        Self {
            message: message.into(),
            span,
        }
    }

    pub fn from_lex(err: LexError) -> Self {
        Self {
            message: err.to_string(),
            span: err.span,
        }
    }

    /// Formats a compiler-grade single-line caret diagnostic against `src`.
    pub fn format_with_source(&self, src: &str, filename: &str) -> String {
        let line_idx = self.span.line.saturating_sub(1) as usize;
        let line_text = src.lines().nth(line_idx).unwrap_or("");
        let col = self.span.col.max(1) as usize;
        let width = self
            .span
            .end
            .saturating_sub(self.span.start)
            .max(1) as usize;
        let clamped_width = width.min(line_text.len().saturating_sub(col.saturating_sub(1)).max(1));
        let pad = " ".repeat(col.saturating_sub(1));
        let carets = "^".repeat(clamped_width);
        let gutter = self.span.line.to_string();
        let gutter_pad = " ".repeat(gutter.len());
        format!(
            "error: {}\n  --> {}:{}:{}\n   {gutter_pad} |\n   {gutter} | {line_text}\n   {gutter_pad} | {pad}{carets}",
            self.message, filename, self.span.line, self.span.col
        )
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}: {}",
            self.span.line, self.span.col, self.message
        )
    }
}

/// Output of parsing an Inzemal source buffer.
#[derive(Clone, Debug, PartialEq)]
pub struct ParseOutput<'src> {
    pub program: Program<'src>,
    pub errors: Vec<ParseError>,
}

/// Convenience entry point returning `(Program, errors)`.
pub fn parse<'src>(src: &'src str) -> ParseOutput<'src> {
    Parser::new(src).parse_program()
}

/// Single-pass LL(1) recursive-descent + Pratt parser backed by `Lexer<'src>`.
pub struct Parser<'src> {
    lexer: Lexer<'src>,
    current: Token<'src>,
    errors: Vec<ParseError>,
}

impl<'src> Parser<'src> {
    pub fn new(src: &'src str) -> Self {
        let mut lexer = Lexer::new(src);
        let mut errors = Vec::new();
        let current = Self::read_next_token(&mut lexer, &mut errors);
        Self {
            lexer,
            current,
            errors,
        }
    }

    fn read_next_token(lexer: &mut Lexer<'src>, errors: &mut Vec<ParseError>) -> Token<'src> {
        loop {
            match lexer.next_token() {
                Ok(tok) => return tok,
                Err(err) => {
                    errors.push(ParseError::from_lex(err));
                    if err.kind == crate::lexer::LexErrorKind::SourceTooLarge {
                        return Token {
                            kind: TokenKind::Eof,
                            span: err.span,
                        };
                    }
                }
            }
        }
    }

    #[inline]
    fn advance(&mut self) -> Token<'src> {
        let prev = self.current;
        self.current = Self::read_next_token(&mut self.lexer, &mut self.errors);
        prev
    }

    #[inline]
    fn at_eof(&self) -> bool {
        self.current.kind == TokenKind::Eof
    }

    #[inline]
    fn eat(&mut self, expected: TokenKind<'src>) -> bool {
        if self.current.kind == expected {
            self.advance();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, expected: TokenKind<'src>) -> Result<Token<'src>, ParseError> {
        if self.current.kind == expected {
            Ok(self.advance())
        } else {
            let err = ParseError::new(
                format!(
                    "expected {}, found {}",
                    expected.label(),
                    self.current.kind.label()
                ),
                self.current.span,
            );
            Err(err)
        }
    }

    fn expect_ident(&mut self, context: &str) -> Result<(&'src str, Span), ParseError> {
        match self.current.kind {
            TokenKind::Ident(name) => {
                let span = self.advance().span;
                Ok((name, span))
            }
            _ => Err(ParseError::new(
                format!(
                    "expected {context} identifier, found {}",
                    self.current.kind.label()
                ),
                self.current.span,
            )),
        }
    }

    fn expect_field_name(&mut self, context: &str) -> Result<(&'src str, Span), ParseError> {
        if let Some(name) = self.current.kind.field_name() {
            let span = self.advance().span;
            Ok((name, span))
        } else {
            Err(ParseError::new(
                format!(
                    "expected {context} identifier, found {}",
                    self.current.kind.label()
                ),
                self.current.span,
            ))
        }
    }

    fn expect_string(&mut self, context: &str) -> Result<(&'src str, Span), ParseError> {
        match self.current.kind {
            TokenKind::String(s) => {
                let span = self.advance().span;
                Ok((s, span))
            }
            _ => Err(ParseError::new(
                format!(
                    "expected {context} string literal, found {}",
                    self.current.kind.label()
                ),
                self.current.span,
            )),
        }
    }

    fn parse_type_name(&mut self) -> Result<TypeName, ParseError> {
        let ty = match self.current.kind {
            TokenKind::KwBigNum => TypeName::BigNum,
            TokenKind::KwF64 => TypeName::F64,
            TokenKind::KwI64 => TypeName::I64,
            TokenKind::KwU64 => TypeName::U64,
            TokenKind::KwBool => TypeName::Bool,
            _ => {
                return Err(ParseError::new(
                    format!(
                        "expected type name (bignum, f64, i64, u64, bool), found {}",
                        self.current.kind.label()
                    ),
                    self.current.span,
                ));
            }
        };
        self.advance();
        Ok(ty)
    }

    #[inline]
    fn eat_field_sep(&mut self) {
        if matches!(self.current.kind, TokenKind::Comma | TokenKind::Semicolon) {
            self.advance();
        }
    }

    fn synchronize_top_level(&mut self) {
        while !self.at_eof() {
            if self.current.kind.is_top_level_start() {
                return;
            }
            if matches!(self.current.kind, TokenKind::Semicolon | TokenKind::RBrace) {
                self.advance();
                return;
            }
            self.advance();
        }
    }

    fn synchronize_block_item(&mut self) {
        while !self.at_eof() {
            if self.current.kind == TokenKind::RBrace {
                return;
            }
            if self.current.kind == TokenKind::Semicolon {
                self.advance();
                return;
            }
            self.advance();
        }
    }

    /// Parses the entire input stream into a `Program` plus any collected errors.
    pub fn parse_program(mut self) -> ParseOutput<'src> {
        let mut items = Vec::new();
        while !self.at_eof() {
            if self.current.kind == TokenKind::KwTab {
                if let Err(err) = self.parse_tab(&mut items) {
                    self.errors.push(err);
                    self.synchronize_top_level();
                }
                continue;
            }
            match self.parse_item() {
                Ok(item) => items.push(item),
                Err(err) => {
                    self.errors.push(err);
                    self.synchronize_top_level();
                }
            }
        }
        let has_currency = items.iter().any(|i| matches!(i, Item::Currency(_)));
        if !has_currency {
            for item in &items {
                if let Item::Upgrade(u) = item {
                    if let Some(cost) = &u.cost {
                        if cost.currency.is_none() {
                            self.errors.push(ParseError::new(
                                format!(
                                    "upgrade '{}' omits a cost currency, and no 'currency' is declared",
                                    u.name
                                ),
                                cost.span,
                            ));
                        }
                    }
                }
            }
        }
        // v0.2: Enforce non-recursive pure `fn` declarations via DFS call-graph cycle detection.
        self.check_fn_recursion(&items);
        ParseOutput {
            program: Program { items },
            errors: self.errors,
        }
    }

    fn check_fn_recursion(&mut self, items: &[Item<'src>]) {
        let fns: Vec<&FnDecl<'src>> = items
            .iter()
            .filter_map(|item| match item {
                Item::Fn(f) => Some(f),
                _ => None,
            })
            .collect();
        if fns.is_empty() {
            return;
        }
        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); fns.len()];
        for (i, f) in fns.iter().enumerate() {
            for s in &f.body {
                Self::collect_fn_calls_stmt(s, &fns, &mut adj[i]);
            }
        }
        let mut state = vec![0u8; fns.len()]; // 0=unvisited, 1=visiting, 2=done
        for i in 0..fns.len() {
            if state[i] == 0 && Self::dfs_cycle(i, &adj, &mut state) {
                self.errors.push(ParseError::new(
                    format!(
                        "recursive function call detected in '{}' (Inzemal pure functions must be non-recursive and stack-only)",
                        fns[i].name
                    ),
                    fns[i].span,
                ));
            }
        }
    }

    fn dfs_cycle(u: usize, adj: &[Vec<usize>], state: &mut [u8]) -> bool {
        state[u] = 1;
        for &v in &adj[u] {
            if state[v] == 1 {
                return true;
            }
            if state[v] == 0 && Self::dfs_cycle(v, adj, state) {
                return true;
            }
        }
        state[u] = 2;
        false
    }

    fn collect_fn_calls_stmt(stmt: &Stmt<'src>, fns: &[&FnDecl<'src>], out: &mut Vec<usize>) {
        match stmt {
            Stmt::Return(e) | Stmt::Expr(e) => Self::collect_fn_calls_expr(e, fns, out),
            Stmt::Assign(a) => Self::collect_fn_calls_expr(&a.value, fns, out),
            Stmt::If(i) => {
                Self::collect_fn_calls_expr(&i.condition, fns, out);
                for s in &i.then_branch {
                    Self::collect_fn_calls_stmt(s, fns, out);
                }
                if let Some(el) = &i.else_branch {
                    for s in el {
                        Self::collect_fn_calls_stmt(s, fns, out);
                    }
                }
            }
            Stmt::Save(_) | Stmt::Load(_) => {}
        }
    }

    fn collect_fn_calls_expr(expr: &Expr<'src>, fns: &[&FnDecl<'src>], out: &mut Vec<usize>) {
        match &expr.kind {
            ExprKind::Call { callee, args } => {
                if let ExprKind::Ident(name) = callee.kind {
                    if let Some(idx) = fns.iter().position(|f| f.name == name) {
                        if !out.contains(&idx) {
                            out.push(idx);
                        }
                    }
                }
                Self::collect_fn_calls_expr(callee, fns, out);
                for a in args {
                    Self::collect_fn_calls_expr(a, fns, out);
                }
            }
            ExprKind::BuyN { count, .. } => Self::collect_fn_calls_expr(count, fns, out),
            ExprKind::Softcap { value, start, power } => {
                Self::collect_fn_calls_expr(value, fns, out);
                Self::collect_fn_calls_expr(start, fns, out);
                Self::collect_fn_calls_expr(power, fns, out);
            }
            ExprKind::Member { object, .. } => Self::collect_fn_calls_expr(object, fns, out),
            ExprKind::Unary { operand, .. } => Self::collect_fn_calls_expr(operand, fns, out),
            ExprKind::Binary { lhs, rhs, .. } => {
                Self::collect_fn_calls_expr(lhs, fns, out);
                Self::collect_fn_calls_expr(rhs, fns, out);
            }
            ExprKind::Number(_) | ExprKind::Bool(_) | ExprKind::Ident(_) | ExprKind::BuyMax(_) => {}
        }
    }

    fn parse_tab(&mut self, items: &mut Vec<Item<'src>>) -> Result<(), ParseError> {
        self.advance(); // 'tab'
        let (label, _) = self.expect_string("tab label")?;
        self.expect(TokenKind::LBrace)?;
        while !self.at_eof() && self.current.kind != TokenKind::RBrace {
            match self.current.kind {
                TokenKind::KwGenerator => match self.parse_generator() {
                    Ok(mut g) => {
                        g.tab = Some(label);
                        items.push(Item::Generator(g));
                    }
                    Err(err) => {
                        self.errors.push(err);
                        self.synchronize_block_item();
                    }
                },
                TokenKind::KwUpgrade => match self.parse_upgrade() {
                    Ok(mut u) => {
                        u.tab = Some(label);
                        items.push(Item::Upgrade(u));
                    }
                    Err(err) => {
                        self.errors.push(err);
                        self.synchronize_block_item();
                    }
                },
                TokenKind::KwPrestige => match self.parse_prestige() {
                    Ok(mut p) => {
                        p.tab = Some(label);
                        items.push(Item::Prestige(p));
                    }
                    Err(err) => {
                        self.errors.push(err);
                        self.synchronize_block_item();
                    }
                },
                _ => {
                    let bad = self.current;
                    self.errors.push(ParseError::new(
                        format!(
                            "unexpected {} inside tab \"{label}\" (expected generator, upgrade, or prestige)",
                            bad.kind.label()
                        ),
                        bad.span,
                    ));
                    self.synchronize_block_item();
                }
            }
        }
        self.expect(TokenKind::RBrace)?;
        Ok(())
    }

    fn parse_item(&mut self) -> Result<Item<'src>, ParseError> {
        match self.current.kind {
            TokenKind::KwCurrency => self.parse_currency().map(Item::Currency),
            TokenKind::KwFn => self.parse_fn().map(Item::Fn),
            TokenKind::KwGenerator => self.parse_generator().map(Item::Generator),
            TokenKind::KwUpgrade => self.parse_upgrade().map(Item::Upgrade),
            TokenKind::KwSoftcap => self.parse_softcap().map(Item::Softcap),
            TokenKind::KwMilestone => self.parse_milestone().map(Item::Milestone),
            TokenKind::KwAchievement => self.parse_achievement().map(Item::Achievement),
            TokenKind::KwAutobuyer => self.parse_autobuyer().map(Item::Autobuyer),
            TokenKind::KwChallenge => self.parse_challenge().map(Item::Challenge),
            TokenKind::KwPrestige => self.parse_prestige().map(Item::Prestige),
            TokenKind::KwTick => self.parse_tick().map(Item::Tick),
            TokenKind::KwSave => self.parse_persist().map(Item::Save),
            TokenKind::KwLoad => self.parse_persist().map(Item::Load),
            _ => Err(ParseError::new(
                format!(
                    "expected top-level declaration (currency, fn, tab, generator, upgrade, softcap, milestone, achievement, autobuyer, challenge, prestige, tick, save, load), found {}",
                    self.current.kind.label()
                ),
                self.current.span,
            )),
        }
    }

    fn parse_fn(&mut self) -> Result<FnDecl<'src>, ParseError> {
        let start = self.advance().span;
        let (name, _) = self.expect_ident("function name")?;
        self.expect(TokenKind::LParen)?;
        let mut params = Vec::new();
        while !self.at_eof() && self.current.kind != TokenKind::RParen {
            let (p_name, p_start) = self.expect_ident("parameter")?;
            let ty = if self.eat(TokenKind::Colon) {
                Some(self.parse_type_name()?)
            } else {
                None
            };
            params.push(FnParam {
                name: p_name,
                ty,
                span: p_start,
            });
            if !self.eat(TokenKind::Comma) {
                break;
            }
        }
        self.expect(TokenKind::RParen)?;
        let ret_ty = if self.eat(TokenKind::Arrow) {
            Some(self.parse_type_name()?)
        } else {
            None
        };
        let (body, end) = self.parse_block()?;
        Ok(FnDecl {
            name,
            params,
            ret_ty,
            body,
            span: start.merge(end),
        })
    }

    fn parse_softcap(&mut self) -> Result<SoftcapDecl<'src>, ParseError> {
        let start = self.advance().span;
        let (name, _) = self.expect_ident("softcap name")?;
        self.expect(TokenKind::LBrace)?;
        let mut target = None;
        let mut starts_at = None;
        let mut power = None;

        while !self.at_eof() && self.current.kind != TokenKind::RBrace {
            let field_tok = self.current;
            match field_tok.kind {
                TokenKind::KwTarget => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    let (t_name, _) = self.expect_ident("target currency")?;
                    target = Some(t_name);
                }
                TokenKind::KwStartsAt => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    starts_at = Some(self.parse_expr(0)?);
                }
                TokenKind::KwPower => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    power = Some(self.parse_expr(0)?);
                }
                _ => {
                    self.errors.push(ParseError::new(
                        format!(
                            "unexpected field {} in softcap '{name}' (expected target, starts_at, or power)",
                            field_tok.kind.label()
                        ),
                        field_tok.span,
                    ));
                    self.synchronize_block_item();
                }
            }
            self.eat_field_sep();
        }
        let end = self.expect(TokenKind::RBrace)?.span;
        Ok(SoftcapDecl {
            name,
            target,
            starts_at,
            power,
            span: start.merge(end),
        })
    }

    fn parse_milestone(&mut self) -> Result<MilestoneDecl<'src>, ParseError> {
        let start = self.advance().span;
        let (name, _) = self.expect_ident("milestone name")?;
        self.expect(TokenKind::LBrace)?;
        let mut requires = None;
        let mut effect = None;

        while !self.at_eof() && self.current.kind != TokenKind::RBrace {
            let field_tok = self.current;
            match field_tok.kind {
                TokenKind::KwRequires => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    requires = Some(self.parse_expr(0)?);
                }
                TokenKind::KwEffect => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    effect = Some(self.parse_assign_stmt()?);
                }
                _ => {
                    self.errors.push(ParseError::new(
                        format!(
                            "unexpected field {} in milestone '{name}' (expected requires or effect)",
                            field_tok.kind.label()
                        ),
                        field_tok.span,
                    ));
                    self.synchronize_block_item();
                }
            }
            self.eat_field_sep();
        }
        let end = self.expect(TokenKind::RBrace)?.span;
        Ok(MilestoneDecl {
            name,
            requires,
            effect,
            span: start.merge(end),
        })
    }

    fn parse_achievement(&mut self) -> Result<AchievementDecl<'src>, ParseError> {
        let start = self.advance().span;
        let (name, _) = self.expect_ident("achievement name")?;
        self.expect(TokenKind::LBrace)?;
        let mut requires = None;
        let mut effect = None;

        while !self.at_eof() && self.current.kind != TokenKind::RBrace {
            let field_tok = self.current;
            match field_tok.kind {
                TokenKind::KwRequires => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    requires = Some(self.parse_expr(0)?);
                }
                TokenKind::KwEffect => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    effect = Some(self.parse_assign_stmt()?);
                }
                _ => {
                    self.errors.push(ParseError::new(
                        format!(
                            "unexpected field {} in achievement '{name}' (expected requires or effect)",
                            field_tok.kind.label()
                        ),
                        field_tok.span,
                    ));
                    self.synchronize_block_item();
                }
            }
            self.eat_field_sep();
        }
        let end = self.expect(TokenKind::RBrace)?.span;
        Ok(AchievementDecl {
            name,
            requires,
            effect,
            span: start.merge(end),
        })
    }

    fn parse_autobuyer(&mut self) -> Result<AutobuyerDecl<'src>, ParseError> {
        let start = self.advance().span;
        let (name, _) = self.expect_ident("autobuyer name")?;
        self.expect(TokenKind::LBrace)?;
        let mut target = None;
        let mut interval = None;
        let mut mode = AutobuyerMode::Single;
        let mut unlocked_by = None;

        while !self.at_eof() && self.current.kind != TokenKind::RBrace {
            let field_tok = self.current;
            match field_tok.kind {
                TokenKind::KwTarget => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    let (t_name, _) = self.expect_ident("target generator")?;
                    target = Some(t_name);
                }
                TokenKind::KwInterval => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    let num_tok = self.current;
                    match num_tok.kind {
                        TokenKind::Number(n) => {
                            self.advance();
                            let v = if n.exponent >= 0 && n.exponent <= 16 {
                                n.mantissa * crate::bignum::pow10_pos_u32(n.exponent as u32)
                            } else if n.exponent < 0 && n.exponent >= -16 {
                                n.mantissa * crate::bignum::POW10_NEG[(-n.exponent) as usize]
                            } else {
                                0.0
                            };
                            if v > 0.0 && v.is_finite() {
                                interval = Some(v);
                            } else {
                                self.errors.push(ParseError::new(
                                    "autobuyer interval must be a positive number (seconds)",
                                    num_tok.span,
                                ));
                            }
                        }
                        _ => {
                            self.advance();
                            self.errors.push(ParseError::new(
                                format!(
                                    "expected numeric interval in autobuyer '{name}', found {}",
                                    num_tok.kind.label()
                                ),
                                num_tok.span,
                            ));
                        }
                    }
                }
                TokenKind::KwMode => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    let (m_name, m_span) = self.expect_ident("autobuyer mode (single or max)")?;
                    match m_name {
                        "single" => mode = AutobuyerMode::Single,
                        "max" => mode = AutobuyerMode::Max,
                        other => {
                            self.errors.push(ParseError::new(
                                format!("invalid autobuyer mode '{other}' (expected 'single' or 'max')"),
                                m_span,
                            ));
                        }
                    }
                }
                TokenKind::KwUnlockedBy => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    let (u_name, _) = self.expect_ident("unlock milestone")?;
                    unlocked_by = Some(u_name);
                }
                _ => {
                    self.errors.push(ParseError::new(
                        format!(
                            "unexpected field {} in autobuyer '{name}' (expected target, interval, mode, or unlocked_by)",
                            field_tok.kind.label()
                        ),
                        field_tok.span,
                    ));
                    self.synchronize_block_item();
                }
            }
            self.eat_field_sep();
        }
        let end = self.expect(TokenKind::RBrace)?.span;
        Ok(AutobuyerDecl {
            name,
            target,
            interval,
            mode,
            unlocked_by,
            span: start.merge(end),
        })
    }

    fn parse_challenge(&mut self) -> Result<ChallengeDecl<'src>, ParseError> {
        let start = self.advance().span;
        let (name, _) = self.expect_ident("challenge name")?;
        self.expect(TokenKind::LBrace)?;
        let mut goal = None;
        let mut handicap = None;
        let mut reward = None;

        while !self.at_eof() && self.current.kind != TokenKind::RBrace {
            let field_tok = self.current;
            match field_tok.kind {
                TokenKind::KwGoal => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    goal = Some(self.parse_expr(0)?);
                }
                TokenKind::KwHandicap => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    match self.current.kind {
                        TokenKind::KwDisableUpgrades => {
                            self.advance();
                            handicap = Some(ChallengeHandicap::DisableUpgrades);
                        }
                        TokenKind::KwRatePow => {
                            self.advance();
                            self.expect(TokenKind::Colon)?;
                            let p = self.parse_expr(0)?;
                            handicap = Some(ChallengeHandicap::RatePow(p));
                        }
                        _ => {
                            let bad = self.current;
                            self.advance();
                            self.errors.push(ParseError::new(
                                format!(
                                    "expected handicap 'disable_upgrades' or 'rate_pow: <expr>', found {}",
                                    bad.kind.label()
                                ),
                                bad.span,
                            ));
                        }
                    }
                }
                TokenKind::KwReward => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    reward = Some(self.parse_assign_stmt()?);
                }
                _ => {
                    self.errors.push(ParseError::new(
                        format!(
                            "unexpected field {} in challenge '{name}' (expected goal, handicap, or reward)",
                            field_tok.kind.label()
                        ),
                        field_tok.span,
                    ));
                    self.synchronize_block_item();
                }
            }
            self.eat_field_sep();
        }
        let end = self.expect(TokenKind::RBrace)?.span;
        Ok(ChallengeDecl {
            name,
            goal,
            handicap,
            reward,
            span: start.merge(end),
        })
    }

    fn parse_currency(&mut self) -> Result<CurrencyDecl<'src>, ParseError> {
        let start = self.advance().span;
        let (name, _) = self.expect_ident("currency name")?;
        let ty = if self.eat(TokenKind::Colon) {
            Some(self.parse_type_name()?)
        } else {
            None
        };
        self.expect(TokenKind::Eq)?;
        let init = self.parse_expr(0)?;
        let end = init.span;
        self.eat(TokenKind::Semicolon);
        Ok(CurrencyDecl {
            name,
            ty,
            init,
            span: start.merge(end),
        })
    }

    fn parse_generator(&mut self) -> Result<GeneratorDecl<'src>, ParseError> {
        let start = self.advance().span;
        let (name, _) = self.expect_ident("generator name")?;
        self.expect(TokenKind::LBrace)?;

        let mut cost = None;
        let mut rate = None;
        let mut currency = None;
        let mut cost_currency = None;
        let mut produces = None;
        let mut unlock = None;

        while !self.at_eof() && self.current.kind != TokenKind::RBrace {
            let field_tok = self.current;
            match field_tok.kind {
                TokenKind::KwCost => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    cost = Some(self.parse_expr(0)?);
                }
                TokenKind::KwRate => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    rate = Some(self.parse_expr(0)?);
                }
                // `currency` is shorthand for both cost and output resource.
                TokenKind::KwCurrency => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    let (cur_name, _) = self.expect_ident("currency")?;
                    currency = Some(cur_name);
                }
                TokenKind::KwCostCurrency => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    let (cur_name, _) = self.expect_ident("cost currency")?;
                    cost_currency = Some(cur_name);
                }
                TokenKind::KwProduces => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    let (target, _) = self.expect_ident("produced currency or generator")?;
                    produces = Some(target);
                }
                TokenKind::KwUnlock => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    unlock = Some(self.parse_expr(0)?);
                }
                _ => {
                    self.errors.push(ParseError::new(
                        format!(
                            "unexpected field {} in generator '{name}' (expected cost, rate, currency, cost_currency, produces, or unlock)",
                            field_tok.kind.label()
                        ),
                        field_tok.span,
                    ));
                    self.synchronize_block_item();
                }
            }
            self.eat_field_sep();
        }

        let end = self.expect(TokenKind::RBrace)?.span;
        Ok(GeneratorDecl {
            name,
            cost,
            rate,
            currency,
            cost_currency,
            produces,
            unlock,
            tab: None,
            span: start.merge(end),
        })
    }

    fn parse_upgrade(&mut self) -> Result<UpgradeDecl<'src>, ParseError> {
        let start = self.advance().span;
        let (name, _) = self.expect_ident("upgrade name")?;
        self.expect(TokenKind::LBrace)?;

        let mut cost = None;
        let mut max_level = None;
        let mut cost_scale = None;
        let mut unlock = None;
        let mut effect = None;

        while !self.at_eof() && self.current.kind != TokenKind::RBrace {
            let field_tok = self.current;
            match field_tok.kind {
                TokenKind::KwCost => {
                    let f_start = self.advance().span;
                    self.expect(TokenKind::Colon)?;
                    let amount = self.parse_expr(0)?;
                    let (currency, f_end) = match self.current.kind {
                        TokenKind::Ident(cur) => {
                            let sp = self.advance().span;
                            (Some(cur), sp)
                        }
                        _ => (None, amount.span),
                    };
                    cost = Some(UpgradeCost {
                        amount,
                        currency,
                        span: f_start.merge(f_end),
                    });
                }
                TokenKind::KwMaxLevel => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    let tok = self.current;
                    match tok.kind {
                        TokenKind::Number(n) if n.mantissa > 0.0 && n.exponent >= 0 && n.exponent <= 18 => {
                            self.advance();
                            let val = (n.mantissa * crate::bignum::pow10_pos_u32(n.exponent as u32)).round();
                            if val >= 1.0 && val.is_finite() {
                                max_level = Some(val as u64);
                            } else {
                                self.errors.push(ParseError::new(
                                    "max_level must be a positive integer",
                                    tok.span,
                                ));
                            }
                        }
                        _ => {
                            self.advance();
                            self.errors.push(ParseError::new(
                                format!(
                                    "expected positive integer for max_level, found {}",
                                    tok.kind.label()
                                ),
                                tok.span,
                            ));
                        }
                    }
                }
                TokenKind::KwCostScale => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    cost_scale = Some(self.parse_expr(0)?);
                }
                TokenKind::KwUnlock => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    unlock = Some(self.parse_expr(0)?);
                }
                TokenKind::KwEffect => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    effect = Some(self.parse_assign_stmt()?);
                }
                _ => {
                    self.errors.push(ParseError::new(
                        format!(
                            "unexpected field {} in upgrade '{name}' (expected cost, max_level, cost_scale, unlock, or effect)",
                            field_tok.kind.label()
                        ),
                        field_tok.span,
                    ));
                    self.synchronize_block_item();
                }
            }
            self.eat_field_sep();
        }

        let end = self.expect(TokenKind::RBrace)?.span;
        Ok(UpgradeDecl {
            name,
            cost,
            max_level,
            cost_scale,
            unlock,
            effect,
            tab: None,
            span: start.merge(end),
        })
    }

    fn parse_prestige(&mut self) -> Result<PrestigeDecl<'src>, ParseError> {
        let start = self.advance().span;
        let (name, _) = self.expect_ident("prestige tier name")?;
        self.expect(TokenKind::LBrace)?;

        let mut requires = None;
        let mut unlock = None;
        let mut gain = None;
        let mut reset = Vec::new();
        let mut recalc = None;

        while !self.at_eof() && self.current.kind != TokenKind::RBrace {
            let field_tok = self.current;
            match field_tok.kind {
                TokenKind::KwRequires => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    requires = Some(self.parse_expr(0)?);
                }
                TokenKind::KwUnlock => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    unlock = Some(self.parse_expr(0)?);
                }
                TokenKind::KwGain => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    gain = Some(self.parse_assign_stmt()?);
                }
                TokenKind::KwReset => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    reset = self.parse_ident_list()?;
                }
                TokenKind::KwRecalc => {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                    recalc = Some(self.parse_assign_stmt()?);
                }
                _ => {
                    self.errors.push(ParseError::new(
                        format!(
                            "unexpected field {} in prestige '{name}' (expected requires, unlock, gain, reset, or recalc)",
                            field_tok.kind.label()
                        ),
                        field_tok.span,
                    ));
                    self.synchronize_block_item();
                }
            }
            self.eat_field_sep();
        }

        let end = self.expect(TokenKind::RBrace)?.span;
        Ok(PrestigeDecl {
            name,
            requires,
            unlock,
            gain,
            reset,
            recalc,
            tab: None,
            span: start.merge(end),
        })
    }

    fn parse_tick(&mut self) -> Result<TickDecl<'src>, ParseError> {
        let start = self.advance().span;
        self.expect(TokenKind::LParen)?;
        let (dt_name, _) = self.expect_ident("tick delta parameter")?;
        let dt_ty = if self.eat(TokenKind::Colon) {
            Some(self.parse_type_name()?)
        } else {
            None
        };
        self.expect(TokenKind::RParen)?;
        let (body, end) = self.parse_block()?;
        Ok(TickDecl {
            dt_name,
            dt_ty,
            body,
            span: start.merge(end),
        })
    }

    fn parse_persist(&mut self) -> Result<PersistStmt<'src>, ParseError> {
        let start = self.advance().span;
        let (path, path_span) = self.expect_string("file path")?;
        let (items, end) = if self.current.kind == TokenKind::LBracket {
            let list = self.parse_ident_list_with_span()?;
            (list.0, list.1)
        } else {
            (Vec::new(), path_span)
        };
        self.eat(TokenKind::Semicolon);
        Ok(PersistStmt {
            path,
            items,
            span: start.merge(end),
        })
    }

    fn parse_ident_list(&mut self) -> Result<Vec<&'src str>, ParseError> {
        self.parse_ident_list_with_span().map(|(list, _)| list)
    }

    fn parse_ident_list_with_span(&mut self) -> Result<(Vec<&'src str>, Span), ParseError> {
        self.expect(TokenKind::LBracket)?;
        let mut items = Vec::new();
        while !self.at_eof() && self.current.kind != TokenKind::RBracket {
            let (ident, _) = self.expect_ident("list entry")?;
            items.push(ident);
            if !self.eat(TokenKind::Comma) {
                break;
            }
        }
        let end = self.expect(TokenKind::RBracket)?.span;
        Ok((items, end))
    }

    fn parse_block(&mut self) -> Result<(Vec<Stmt<'src>>, Span), ParseError> {
        self.expect(TokenKind::LBrace)?;
        let mut stmts = Vec::new();
        while !self.at_eof() && self.current.kind != TokenKind::RBrace {
            match self.parse_stmt() {
                Ok(stmt) => stmts.push(stmt),
                Err(err) => {
                    self.errors.push(err);
                    self.synchronize_block_item();
                }
            }
        }
        let end = self.expect(TokenKind::RBrace)?.span;
        Ok((stmts, end))
    }

    fn parse_stmt(&mut self) -> Result<Stmt<'src>, ParseError> {
        match self.current.kind {
            TokenKind::KwIf => self.parse_if_stmt().map(Stmt::If),
            TokenKind::KwReturn => {
                self.advance();
                let expr = self.parse_expr(0)?;
                self.eat(TokenKind::Semicolon);
                Ok(Stmt::Return(expr))
            }
            TokenKind::KwSave => self.parse_persist().map(Stmt::Save),
            TokenKind::KwLoad => self.parse_persist().map(Stmt::Load),
            _ => {
                let expr = self.parse_expr(0)?;
                if let Some(op) = self.peek_assign_op() {
                    let op_tok = self.advance();
                    let target = Self::expr_to_lvalue(expr).ok_or_else(|| {
                        ParseError::new("left-hand side of assignment must be an identifier or field path", op_tok.span)
                    })?;
                    let value = self.parse_expr(0)?;
                    let span = target.span.merge(value.span);
                    self.eat(TokenKind::Semicolon);
                    Ok(Stmt::Assign(AssignStmt {
                        target,
                        op,
                        value,
                        span,
                    }))
                } else {
                    self.eat(TokenKind::Semicolon);
                    Ok(Stmt::Expr(expr))
                }
            }
        }
    }

    fn parse_if_stmt(&mut self) -> Result<IfStmt<'src>, ParseError> {
        let start = self.advance().span;
        let condition = self.parse_expr(0)?;
        let (then_branch, mut end) = self.parse_block()?;
        let else_branch = if self.eat(TokenKind::KwElse) {
            if self.current.kind == TokenKind::KwIf {
                let nested = self.parse_if_stmt()?;
                end = nested.span;
                Some(vec![Stmt::If(nested)])
            } else {
                let (else_stmts, else_end) = self.parse_block()?;
                end = else_end;
                Some(else_stmts)
            }
        } else {
            None
        };
        Ok(IfStmt {
            condition,
            then_branch,
            else_branch,
            span: start.merge(end),
        })
    }

    fn parse_assign_stmt(&mut self) -> Result<AssignStmt<'src>, ParseError> {
        let (root, root_span) = self.expect_ident("target")?;
        let mut fields = Vec::new();
        let mut end = root_span;
        while self.eat(TokenKind::Dot) {
            let (field, f_span) = self.expect_field_name("field")?;
            fields.push(field);
            end = f_span;
        }
        let op = self.peek_assign_op().ok_or_else(|| {
            ParseError::new(
                format!(
                    "expected assignment operator (=, +=, -=, *=, /=), found {}",
                    self.current.kind.label()
                ),
                self.current.span,
            )
        })?;
        self.advance();
        let value = self.parse_expr(0)?;
        let span = root_span.merge(value.span);
        Ok(AssignStmt {
            target: LValue {
                root,
                fields,
                span: root_span.merge(end),
            },
            op,
            value,
            span,
        })
    }

    fn expr_to_lvalue(expr: Expr<'src>) -> Option<LValue<'src>> {
        let span = expr.span;
        let mut fields = Vec::new();
        let mut cursor = expr.kind;
        loop {
            match cursor {
                ExprKind::Ident(root) => {
                    fields.reverse();
                    return Some(LValue { root, fields, span });
                }
                ExprKind::Member { object, field } => {
                    fields.push(field);
                    cursor = object.kind;
                }
                _ => return None,
            }
        }
    }

    #[inline]
    fn peek_assign_op(&self) -> Option<AssignOp> {
        match self.current.kind {
            TokenKind::Eq => Some(AssignOp::Assign),
            TokenKind::PlusEq => Some(AssignOp::AddAssign),
            TokenKind::MinusEq => Some(AssignOp::SubAssign),
            TokenKind::StarEq => Some(AssignOp::MulAssign),
            TokenKind::SlashEq => Some(AssignOp::DivAssign),
            _ => None,
        }
    }

    /// Pratt precedence-climbing expression parser.
    /// Exponentiation (`^`) binds tighter than `*`/`/` and is right-associative.
    fn parse_expr(&mut self, min_bp: u8) -> Result<Expr<'src>, ParseError> {
        let mut lhs = self.parse_prefix()?;

        loop {
            // Postfix member access & calls bind tightest (bp 100).
            match self.current.kind {
                TokenKind::Dot => {
                    self.advance();
                    let (field, f_span) = self.expect_field_name("field or method")?;
                    let span = lhs.span.merge(f_span);
                    lhs = Expr {
                        kind: ExprKind::Member {
                            object: Box::new(lhs),
                            field,
                        },
                        span,
                    };
                    continue;
                }
                TokenKind::LParen => {
                    self.advance();
                    let mut args = Vec::new();
                    while !self.at_eof() && self.current.kind != TokenKind::RParen {
                        args.push(self.parse_expr(0)?);
                        if !self.eat(TokenKind::Comma) {
                            break;
                        }
                    }
                    let end = self.expect(TokenKind::RParen)?.span;
                    let span = lhs.span.merge(end);
                    lhs = Expr {
                        kind: ExprKind::Call {
                            callee: Box::new(lhs),
                            args,
                        },
                        span,
                    };
                    continue;
                }
                _ => {}
            }

            let Some((op, l_bp, r_bp)) = self.infix_binding_power() else {
                break;
            };
            if l_bp < min_bp {
                break;
            }
            self.advance();
            let rhs = self.parse_expr(r_bp)?;
            let span = lhs.span.merge(rhs.span);
            lhs = Expr {
                kind: ExprKind::Binary {
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }

        Ok(lhs)
    }

    fn parse_prefix(&mut self) -> Result<Expr<'src>, ParseError> {
        let tok = self.current;
        match tok.kind {
            TokenKind::Number(n) => {
                self.advance();
                Ok(Expr {
                    kind: ExprKind::Number(n),
                    span: tok.span,
                })
            }
            TokenKind::KwTrue => {
                self.advance();
                Ok(Expr {
                    kind: ExprKind::Bool(true),
                    span: tok.span,
                })
            }
            TokenKind::KwFalse => {
                self.advance();
                Ok(Expr {
                    kind: ExprKind::Bool(false),
                    span: tok.span,
                })
            }
            TokenKind::Ident(name) => {
                self.advance();
                Ok(Expr {
                    kind: ExprKind::Ident(name),
                    span: tok.span,
                })
            }
            TokenKind::KwBuyMax => {
                let start = self.advance().span;
                self.expect(TokenKind::LParen)?;
                let (gen_name, _) = self.expect_ident("generator")?;
                let end = self.expect(TokenKind::RParen)?.span;
                Ok(Expr {
                    kind: ExprKind::BuyMax(gen_name),
                    span: start.merge(end),
                })
            }
            TokenKind::KwBuyN => {
                let start = self.advance().span;
                self.expect(TokenKind::LParen)?;
                let (gen_name, _) = self.expect_ident("generator")?;
                self.expect(TokenKind::Comma)?;
                let count = self.parse_expr(0)?;
                let end = self.expect(TokenKind::RParen)?.span;
                Ok(Expr {
                    kind: ExprKind::BuyN {
                        generator: gen_name,
                        count: Box::new(count),
                    },
                    span: start.merge(end),
                })
            }
            TokenKind::KwSoftcap => {
                let start_span = self.advance().span;
                self.expect(TokenKind::LParen)?;
                let value = self.parse_expr(0)?;
                self.expect(TokenKind::Comma)?;
                if matches!(self.current.kind, TokenKind::Ident("start") | TokenKind::KwStartsAt) {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                }
                let start = self.parse_expr(0)?;
                self.expect(TokenKind::Comma)?;
                if matches!(self.current.kind, TokenKind::KwPower) {
                    self.advance();
                    self.expect(TokenKind::Colon)?;
                }
                let power = self.parse_expr(0)?;
                let end = self.expect(TokenKind::RParen)?.span;
                Ok(Expr {
                    kind: ExprKind::Softcap {
                        value: Box::new(value),
                        start: Box::new(start),
                        power: Box::new(power),
                    },
                    span: start_span.merge(end),
                })
            }
            TokenKind::Minus => {
                self.advance();
                let operand = self.parse_expr(13)?;
                let span = tok.span.merge(operand.span);
                Ok(Expr {
                    kind: ExprKind::Unary {
                        op: UnaryOp::Neg,
                        operand: Box::new(operand),
                    },
                    span,
                })
            }
            TokenKind::Bang => {
                self.advance();
                let operand = self.parse_expr(13)?;
                let span = tok.span.merge(operand.span);
                Ok(Expr {
                    kind: ExprKind::Unary {
                        op: UnaryOp::Not,
                        operand: Box::new(operand),
                    },
                    span,
                })
            }
            TokenKind::LParen => {
                let start = self.advance().span;
                let inner = self.parse_expr(0)?;
                let end = self.expect(TokenKind::RParen)?.span;
                Ok(Expr {
                    kind: inner.kind,
                    span: start.merge(end),
                })
            }
            _ => Err(ParseError::new(
                format!("expected expression, found {}", tok.kind.label()),
                tok.span,
            )),
        }
    }

    #[inline]
    fn infix_binding_power(&self) -> Option<(BinaryOp, u8, u8)> {
        let pair = match self.current.kind {
            TokenKind::OrOr => (BinaryOp::Or, 1, 2),
            TokenKind::AndAnd => (BinaryOp::And, 3, 4),
            TokenKind::EqEq => (BinaryOp::Eq, 5, 6),
            TokenKind::BangEq => (BinaryOp::NotEq, 5, 6),
            TokenKind::Lt => (BinaryOp::Lt, 5, 6),
            TokenKind::LtEq => (BinaryOp::LtEq, 5, 6),
            TokenKind::Gt => (BinaryOp::Gt, 5, 6),
            TokenKind::GtEq => (BinaryOp::GtEq, 5, 6),
            TokenKind::Plus => (BinaryOp::Add, 7, 8),
            TokenKind::Minus => (BinaryOp::Sub, 7, 8),
            TokenKind::Star => (BinaryOp::Mul, 9, 10),
            TokenKind::Slash => (BinaryOp::Div, 9, 10),
            // Right-associative exponentiation: `2 ^ 3 ^ 2` parses as `2 ^ (3 ^ 2)`.
            TokenKind::Caret => (BinaryOp::Pow, 12, 11),
            _ => return None,
        };
        Some(pair)
    }
}
