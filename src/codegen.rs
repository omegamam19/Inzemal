//! Zero-allocation, Structure-of-Arrays (SoA) Rust code generator for Inzemal.
//!
//! Emits standalone, dependency-free Rust featuring:
//! - Clean `//` headers (embed-safe with `#[path = "..."] mod game;` or `include!(...)`).
//! - Unboxed 16-byte `BigNum { m: f64, e: i64 }` with zero-`log10` IEEE-754 normalization.
//! - Separated dynamic `base_rate_formula` and persistent `gen_rate_mult[idx]` modifiers.
//! - Repeatable multi-level upgrades (`upg_level: [u64; N_UPGRADES]`, `max_level`, `owned`).
//! - Automatic `recalc_all(&mut self)` invoked on `new()`, `load_snapshot()`, and `prestige_*()`.
//! - `cost_currency` and `produces` (supporting generator-producing generators with `gen_frac`).
//! - Lazy escape decoding for `.inz` string literals in emitted Rust code.
//! - `#[inline(always)]` custom `fn`, O(1) geometric `buy_max_gen`, softcaps, `u64` milestones,
//!   and analytical O(1) `tick_many(steps, dt)` with automatic feedback/chain fallback.

use core::fmt::Write as _;

use crate::ast::{
    AchievementDecl, AssignOp, AssignStmt, AutobuyerDecl, AutobuyerMode, BinaryOp, ChallengeDecl,
    ChallengeHandicap, CurrencyDecl, Expr, ExprKind, FnDecl, GeneratorDecl, Item, LValue,
    MilestoneDecl, PrestigeDecl, Program, SoftcapDecl, Stmt, TickDecl, TypeName, UnaryOp,
    UpgradeDecl,
};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum ProdTarget {
    Currency(usize),
    Generator(usize),
}

struct CodegenCtx<'src> {
    currencies: Vec<&'src CurrencyDecl<'src>>,
    fns: Vec<&'src FnDecl<'src>>,
    generators: Vec<&'src GeneratorDecl<'src>>,
    upgrades: Vec<&'src UpgradeDecl<'src>>,
    softcaps: Vec<&'src SoftcapDecl<'src>>,
    milestones: Vec<&'src MilestoneDecl<'src>>,
    achievements: Vec<&'src AchievementDecl<'src>>,
    autobuyers: Vec<&'src AutobuyerDecl<'src>>,
    challenges: Vec<&'src ChallengeDecl<'src>>,
    prestiges: Vec<&'src PrestigeDecl<'src>>,
    tick: Option<&'src TickDecl<'src>>,
    saves: Vec<(&'src str, &'src [&'src str])>,
}

impl<'src> CodegenCtx<'src> {
    fn from_program(program: &'src Program<'src>) -> Self {
        let mut ctx = Self {
            currencies: Vec::new(),
            fns: Vec::new(),
            generators: Vec::new(),
            upgrades: Vec::new(),
            softcaps: Vec::new(),
            milestones: Vec::new(),
            achievements: Vec::new(),
            autobuyers: Vec::new(),
            challenges: Vec::new(),
            prestiges: Vec::new(),
            tick: None,
            saves: Vec::new(),
        };
        for item in &program.items {
            match item {
                Item::Currency(c) => ctx.currencies.push(c),
                Item::Fn(f) => ctx.fns.push(f),
                Item::Generator(g) => ctx.generators.push(g),
                Item::Upgrade(u) => ctx.upgrades.push(u),
                Item::Softcap(s) => ctx.softcaps.push(s),
                Item::Milestone(m) => ctx.milestones.push(m),
                Item::Achievement(a) => ctx.achievements.push(a),
                Item::Autobuyer(a) => ctx.autobuyers.push(a),
                Item::Challenge(ch) => ctx.challenges.push(ch),
                Item::Prestige(p) => ctx.prestiges.push(p),
                Item::Tick(t) => ctx.tick = Some(t),
                Item::Save(s) => ctx.saves.push((s.path, s.items.as_slice())),
                Item::Load(_) => {}
            }
        }
        ctx
    }

    fn cur_idx(&self, name: &str) -> Option<usize> {
        self.currencies.iter().position(|c| c.name == name)
    }

    fn gen_idx(&self, name: &str) -> Option<usize> {
        self.generators.iter().position(|g| g.name == name)
    }

    fn upg_idx(&self, name: &str) -> Option<usize> {
        self.upgrades.iter().position(|u| u.name == name)
    }

    fn ms_idx(&self, name: &str) -> Option<usize> {
        self.milestones.iter().position(|m| m.name == name)
    }

    #[allow(dead_code)]
    fn has_fn(&self, name: &str) -> bool {
        self.fns.iter().any(|f| f.name == name)
    }

    fn gen_cost_cur_idx(&self, g: &GeneratorDecl<'_>) -> usize {
        g.cost_currency
            .or(g.currency)
            .and_then(|name| self.cur_idx(name))
            .unwrap_or(0)
    }

    fn gen_produces_target(&self, g: &GeneratorDecl<'_>) -> ProdTarget {
        if let Some(target) = g.produces.or(g.currency) {
            if let Some(ci) = self.cur_idx(target) {
                return ProdTarget::Currency(ci);
            }
            if let Some(gi) = self.gen_idx(target) {
                return ProdTarget::Generator(gi);
            }
        }
        ProdTarget::Currency(0)
    }

    fn has_gen_chain(&self) -> bool {
        self.generators
            .iter()
            .any(|g| matches!(self.gen_produces_target(g), ProdTarget::Generator(_)))
    }

    fn has_disable_upgrades_challenge(&self) -> bool {
        self.challenges
            .iter()
            .any(|c| matches!(c.handicap, Some(ChallengeHandicap::DisableUpgrades)))
    }

    fn has_rate_pow_challenge(&self) -> bool {
        self.challenges
            .iter()
            .any(|c| matches!(c.handicap, Some(ChallengeHandicap::RatePow(_))))
    }

    fn fn_decl(&self, name: &str) -> Option<&'src FnDecl<'src>> {
        self.fns.iter().copied().find(|f| f.name == name)
    }

    /// Collects ordered unique UI tab labels across generators, upgrades, and prestiges.
    /// Ungrouped top-level items default to `"Main"`.
    fn tabs(&self) -> Vec<&'src str> {
        let mut out = Vec::new();
        let mut push_unique = |label: &'src str| {
            if !out.contains(&label) {
                out.push(label);
            }
        };
        for g in &self.generators {
            push_unique(g.tab.unwrap_or("Main"));
        }
        for u in &self.upgrades {
            push_unique(u.tab.unwrap_or("Main"));
        }
        for p in &self.prestiges {
            push_unique(p.tab.unwrap_or("Main"));
        }
        if out.is_empty() {
            out.push("Main");
        }
        out
    }

    /// Deterministic 64-bit FNV-1a schema hash covering all persisted SoA arrays.
    fn schema_hash(&self) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        let mut mix = |bytes: &[u8]| {
            for &b in bytes {
                h ^= b as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
            h ^= 0xff;
            h = h.wrapping_mul(0x100000001b3);
        };
        mix(b"INZ2");
        for c in &self.currencies {
            mix(b"C");
            mix(c.name.as_bytes());
        }
        for g in &self.generators {
            mix(b"G");
            mix(g.name.as_bytes());
        }
        if self.has_gen_chain() {
            mix(b"CHAIN");
        }
        for u in &self.upgrades {
            mix(b"U");
            mix(u.name.as_bytes());
        }
        for m in &self.milestones {
            mix(b"M");
            mix(m.name.as_bytes());
        }
        for a in &self.achievements {
            mix(b"A");
            mix(a.name.as_bytes());
        }
        for ab in &self.autobuyers {
            mix(b"AB");
            mix(ab.name.as_bytes());
        }
        for ch in &self.challenges {
            mix(b"CH");
            mix(ch.name.as_bytes());
        }
        for p in &self.prestiges {
            mix(b"P");
            mix(p.name.as_bytes());
        }
        h
    }
}

/// Lazily decodes Inzemal string escape sequences (`\n`, `\r`, `\t`, `\\`, `\"`).
/// Lexer keeps zero-copy raw slices; codegen decodes only when emitting literals.
pub fn decode_inzemal_escapes(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn emit_rust_str_literal(raw: &str) -> String {
    let decoded = decode_inzemal_escapes(raw);
    format!("{decoded:?}")
}

fn upper_ident(s: &str) -> String {
    s.chars().map(|c| c.to_ascii_uppercase()).collect()
}

fn rust_type(ty: Option<TypeName>) -> &'static str {
    match ty {
        Some(TypeName::F64) => "f64",
        Some(TypeName::I64) => "i64",
        Some(TypeName::U64) => "u64",
        Some(TypeName::Bool) => "bool",
        Some(TypeName::BigNum) | None => "BigNum",
    }
}

/// Extracts `(base, ratio)` when a generator cost is geometric: `base * ratio ^ owned`.
fn extract_geometric_cost(cost: &Expr<'_>) -> Option<(f64, i64, f64)> {
    let ExprKind::Binary {
        op: BinaryOp::Mul,
        lhs,
        rhs,
    } = &cost.kind
    else {
        return None;
    };

    let try_pair = |base_expr: &Expr<'_>, pow_expr: &Expr<'_>| -> Option<(f64, i64, f64)> {
        let ExprKind::Number(base_num) = base_expr.kind else {
            return None;
        };
        let ExprKind::Binary {
            op: BinaryOp::Pow,
            lhs: r_expr,
            rhs: exp_expr,
        } = &pow_expr.kind
        else {
            return None;
        };
        let ExprKind::Number(r_num) = r_expr.kind else {
            return None;
        };
        if !matches!(exp_expr.kind, ExprKind::Ident("owned")) {
            return None;
        }
        let ratio = if r_num.exponent >= 0 && r_num.exponent <= 16 {
            r_num.mantissa * crate::bignum::pow10_pos_u32(r_num.exponent as u32)
        } else if r_num.exponent < 0 && r_num.exponent >= -16 {
            r_num.mantissa * crate::bignum::POW10_NEG[(-r_num.exponent) as usize]
        } else {
            return None;
        };
        if ratio > 1.0 && ratio.is_finite() {
            Some((base_num.mantissa, base_num.exponent, ratio))
        } else {
            None
        }
    };

    try_pair(lhs, rhs).or_else(|| try_pair(rhs, lhs))
}

fn stmts_assign_gen(stmts: &[Stmt<'_>], target_name: &str) -> bool {
    for stmt in stmts {
        match stmt {
            Stmt::Assign(a) if a.target.fields.is_empty() && a.target.root == target_name => {
                return true;
            }
            Stmt::If(i) => {
                if stmts_assign_gen(&i.then_branch, target_name) {
                    return true;
                }
                if let Some(el) = &i.else_branch {
                    if stmts_assign_gen(el, target_name) {
                        return true;
                    }
                }
            }
            _ => {}
        }
    }
    false
}

fn expr_reads_currencies(expr: &Expr<'_>, ctx: &CodegenCtx<'_>, out: &mut Vec<usize>) {
    match &expr.kind {
        ExprKind::Ident(name) => {
            if let Some(ci) = ctx.cur_idx(name) {
                if !out.contains(&ci) {
                    out.push(ci);
                }
            }
        }
        ExprKind::Member { object, field } => {
            if let ExprKind::Ident(obj_name) = object.kind {
                if let Some(gi) = ctx.gen_idx(obj_name) {
                    if *field == "rate" {
                        if let Some(rate) = &ctx.generators[gi].rate {
                            expr_reads_currencies(rate, ctx, out);
                        }
                    }
                    return;
                }
            }
            expr_reads_currencies(object, ctx, out);
        }
        ExprKind::Call { callee, args } => {
            if let ExprKind::Member { object, field } = &callee.kind {
                if let ExprKind::Ident(obj_name) = object.kind {
                    if let Some(gi) = ctx.gen_idx(obj_name) {
                        if *field == "output" {
                            if let Some(rate) = &ctx.generators[gi].rate {
                                expr_reads_currencies(rate, ctx, out);
                            }
                            return;
                        }
                    }
                }
            }
            expr_reads_currencies(callee, ctx, out);
            for a in args {
                expr_reads_currencies(a, ctx, out);
            }
        }
        ExprKind::Unary { operand, .. } => expr_reads_currencies(operand, ctx, out),
        ExprKind::Binary { lhs, rhs, .. } => {
            expr_reads_currencies(lhs, ctx, out);
            expr_reads_currencies(rhs, ctx, out);
        }
        ExprKind::Softcap { value, start, power } => {
            expr_reads_currencies(value, ctx, out);
            expr_reads_currencies(start, ctx, out);
            expr_reads_currencies(power, ctx, out);
        }
        ExprKind::Number(_) | ExprKind::Bool(_) | ExprKind::BuyMax(_) | ExprKind::BuyN { .. } => {}
    }
}

fn is_dt_positive_guard(cond: &Expr<'_>, dt_name: &str) -> bool {
    matches!(
        &cond.kind,
        ExprKind::Binary { op: BinaryOp::Gt, lhs, rhs }
            if matches!(lhs.kind, ExprKind::Ident(n) if n == dt_name)
                && matches!(rhs.kind, ExprKind::Number(num) if num.mantissa == 0.0)
    )
}

fn analyze_linear_tick<'a>(
    stmts: &'a [Stmt<'a>],
    ctx: &CodegenCtx<'_>,
    dt_name: &str,
) -> Option<(Vec<&'a AssignStmt<'a>>, bool)> {
    // Generator-producing generators and autobuyer timers prevent constant-rate O(1) integration.
    if ctx.has_gen_chain() || !ctx.autobuyers.is_empty() {
        return None;
    }

    let mut assigns = Vec::new();
    let mut mutated_cur = Vec::new();
    let mut guarded_dt_pos = false;

    for stmt in stmts {
        match stmt {
            Stmt::Assign(a) => {
                if a.op != AssignOp::AddAssign || !a.target.fields.is_empty() {
                    return None;
                }
                let ci = ctx.cur_idx(a.target.root)?;
                if !mutated_cur.contains(&ci) {
                    mutated_cur.push(ci);
                }
                assigns.push(a);
            }
            Stmt::If(if_stmt) if is_dt_positive_guard(&if_stmt.condition, dt_name) => {
                guarded_dt_pos = true;
                let (inner, _) = analyze_linear_tick(&if_stmt.then_branch, ctx, dt_name)?;
                for a in inner {
                    let ci = ctx.cur_idx(a.target.root)?;
                    if !mutated_cur.contains(&ci) {
                        mutated_cur.push(ci);
                    }
                    assigns.push(a);
                }
                if let Some(else_branch) = &if_stmt.else_branch {
                    for es in else_branch {
                        if matches!(es, Stmt::Assign(_) | Stmt::If(_)) {
                            return None;
                        }
                    }
                }
            }
            Stmt::Save(_) | Stmt::Load(_) => {}
            _ => return None,
        }
    }

    if assigns.is_empty() {
        return None;
    }

    let mut reads = Vec::new();
    for a in &assigns {
        expr_reads_currencies(&a.value, ctx, &mut reads);
    }
    if mutated_cur.iter().any(|c| reads.contains(c)) {
        return None;
    }

    Some((assigns, guarded_dt_pos))
}

fn emit_scaled_rhs(expr: &Expr<'_>, ctx: &CodegenCtx<'_>, dt_name: &str) -> String {
    if let ExprKind::Binary {
        op: BinaryOp::Mul,
        lhs,
        rhs,
    } = &expr.kind
    {
        if matches!(rhs.kind, ExprKind::Ident(n) if n == dt_name) {
            return format!(
                "{}.mul(total_dt)",
                emit_expr(lhs, ctx, None, Some(dt_name), &[])
            );
        }
        if matches!(lhs.kind, ExprKind::Ident(n) if n == dt_name) {
            return format!(
                "total_dt.mul({})",
                emit_expr(rhs, ctx, None, Some(dt_name), &[])
            );
        }
    }
    let raw = emit_expr(expr, ctx, None, Some(dt_name), &[]);
    format!("{raw}.mul(steps_bn)")
}

/// Transpiles a parsed Inzemal [`Program`] into standalone SoA Rust source code.
pub fn generate_rust(program: &Program<'_>) -> String {
    let ctx = CodegenCtx::from_program(program);
    let has_chain = ctx.has_gen_chain();
    let has_auto = !ctx.autobuyers.is_empty();
    let has_ch = !ctx.challenges.is_empty();
    let has_ach = !ctx.achievements.is_empty();
    let mut out = String::with_capacity(16384);

    out.push_str(
        "#![allow(dead_code, unused_variables, unused_mut, non_snake_case)]\n\
         // Generated by `inzemal-core::codegen` (SoA, 16-byte BigNum, stack notations, offline catch-up, achievements).\n\
         // Safe to embed via either `#[path = \"generated_game.rs\"] mod game;` or `include!(\"generated_game.rs\")`.\n\n\
         use core::fmt::Write as _;\n\n\
         const POW10_NEG: [f64; 17] = [\n\
         \x20   1e0, 1e-1, 1e-2, 1e-3, 1e-4, 1e-5, 1e-6, 1e-7, 1e-8, 1e-9,\n\
         \x20   1e-10, 1e-11, 1e-12, 1e-13, 1e-14, 1e-15, 1e-16,\n\
         ];\n\n\
         const POW10_SQ: [f64; 9] = [1e1, 1e2, 1e4, 1e8, 1e16, 1e32, 1e64, 1e128, 1e256];\n\n\
         #[inline(always)]\n\
         fn pow10_pos_u32(mut exp: u32) -> f64 {\n\
         \x20   let mut acc = 1.0;\n\
         \x20   let mut idx = 0usize;\n\
         \x20   while exp != 0 && idx < POW10_SQ.len() {\n\
         \x20       if (exp & 1) != 0 { acc *= POW10_SQ[idx]; }\n\
         \x20       exp >>= 1;\n\
         \x20       idx += 1;\n\
         \x20   }\n\
         \x20   acc\n\
         }\n\n\
         /// Unboxed 16-byte stack floating-point tuple `(mantissa, exponent)`.\n\
         #[repr(C)]\n\
         #[derive(Copy, Clone, Debug, Default, PartialEq)]\n\
         pub struct BigNum {\n\
         \x20   pub m: f64,\n\
         \x20   pub e: i64,\n\
         }\n\n\
         const _: [(); 16] = [(); core::mem::size_of::<BigNum>()];\n\n\
         impl BigNum {\n\
         \x20   pub const ZERO: Self = Self { m: 0.0, e: 0 };\n\
         \x20   pub const ONE: Self = Self { m: 1.0, e: 0 };\n\n\
         \x20   #[inline(always)]\n\
         \x20   pub fn new(mut m: f64, mut e: i64) -> Self {\n\
         \x20       if m == 0.0 || !m.is_finite() { return Self::ZERO; }\n\
         \x20       let abs = m.abs();\n\
         \x20       if abs >= 1.0 && abs < 10.0 { return Self { m, e }; }\n\
         \x20       if abs >= 10.0 && abs < 100.0 {\n\
         \x20           m *= 0.1; e = e.saturating_add(1);\n\
         \x20           if m.abs() >= 10.0 { m *= 0.1; e = e.saturating_add(1); }\n\
         \x20           return Self { m, e };\n\
         \x20       }\n\
         \x20       if abs >= 0.1 && abs < 1.0 {\n\
         \x20           m *= 10.0; e = e.saturating_sub(1);\n\
         \x20           if m.abs() < 1.0 { m *= 10.0; e = e.saturating_sub(1); }\n\
         \x20           return Self { m, e };\n\
         \x20       }\n\
         \x20       if abs < f64::MIN_POSITIVE { m *= 1e100; e = e.saturating_sub(100); }\n\
         \x20       let biased = ((m.abs().to_bits() >> 52) & 0x7ff) as i32;\n\
         \x20       let est = (((biased - 1023) as i64) * 1_262_611) >> 22;\n\
         \x20       if est > 0 {\n\
         \x20           let mut rem = est as u32;\n\
         \x20           if rem > 308 { m /= pow10_pos_u32(154); rem -= 154; }\n\
         \x20           m /= pow10_pos_u32(rem);\n\
         \x20       } else if est < 0 {\n\
         \x20           let mut rem = (-est) as u32;\n\
         \x20           if rem > 308 { m *= pow10_pos_u32(154); rem -= 154; }\n\
         \x20           m *= pow10_pos_u32(rem);\n\
         \x20       }\n\
         \x20       e = e.saturating_add(est);\n\
         \x20       while m.abs() >= 10.0 { m *= 0.1; e = e.saturating_add(1); }\n\
         \x20       while m.abs() < 1.0 { m *= 10.0; e = e.saturating_sub(1); }\n\
         \x20       Self { m, e }\n\
         \x20   }\n\n\
         \x20   #[inline(always)] pub fn from_f64(v: f64) -> Self { Self::new(v, 0) }\n\
         \x20   #[inline(always)] pub fn to_f64(self) -> f64 {\n\
         \x20       if self.m == 0.0 || self.e < -308 { 0.0 }\n\
         \x20       else if self.e > 308 { f64::INFINITY.copysign(self.m) }\n\
         \x20       else if self.e >= 0 { self.m * pow10_pos_u32(self.e as u32) }\n\
         \x20       else if self.e >= -16 { self.m * POW10_NEG[(-self.e) as usize] }\n\
         \x20       else { self.m / pow10_pos_u32((-self.e) as u32) }\n\
         \x20   }\n\
         \x20   #[inline(always)] pub fn add(self, rhs: Self) -> Self {\n\
         \x20       if self.m == 0.0 { return rhs; }\n\
         \x20       if rhs.m == 0.0 { return self; }\n\
         \x20       let (hi, lo) = if self.e >= rhs.e { (self, rhs) } else { (rhs, self) };\n\
         \x20       let diff = hi.e.saturating_sub(lo.e);\n\
         \x20       if diff > 16 { return hi; }\n\
         \x20       Self::new(hi.m + lo.m * POW10_NEG[diff as usize], hi.e)\n\
         \x20   }\n\
         \x20   #[inline(always)] pub fn sub(self, rhs: Self) -> Self { self.add(Self { m: -rhs.m, e: rhs.e }) }\n\
         \x20   #[inline(always)] pub fn mul(self, rhs: Self) -> Self {\n\
         \x20       if self.m == 0.0 || rhs.m == 0.0 { return Self::ZERO; }\n\
         \x20       Self::new(self.m * rhs.m, self.e.saturating_add(rhs.e))\n\
         \x20   }\n\
         \x20   #[inline(always)] pub fn div(self, rhs: Self) -> Self {\n\
         \x20       if self.m == 0.0 || rhs.m == 0.0 { return Self::ZERO; }\n\
         \x20       Self::new(self.m / rhs.m, self.e.saturating_sub(rhs.e))\n\
         \x20   }\n\
         \x20   #[inline(always)] pub fn pow(self, exp: Self) -> Self {\n\
         \x20       let p = exp.to_f64();\n\
         \x20       if p == 0.0 { return Self::ONE; }\n\
         \x20       if self.m <= 0.0 { return Self::ZERO; }\n\
         \x20       let log_val = (self.m.log10() + self.e as f64) * p;\n\
         \x20       let ne = log_val.floor() as i64;\n\
         \x20       Self::new(10_f64.powf(log_val - ne as f64), ne)\n\
         \x20   }\n\
         \x20   #[inline(always)] pub fn pow_f64(self, p: f64) -> Self {\n\
         \x20       if p == 0.0 { return Self::ONE; }\n\
         \x20       if self.m <= 0.0 { return Self::ZERO; }\n\
         \x20       let log_val = (self.m.log10() + self.e as f64) * p;\n\
         \x20       let ne = log_val.floor() as i64;\n\
         \x20       Self::new(10_f64.powf(log_val - ne as f64), ne)\n\
         \x20   }\n\
         \x20   #[inline(always)] pub fn log10_f64(self) -> f64 {\n\
         \x20       self.m.log10() + self.e as f64\n\
         \x20   }\n\
         \x20   #[inline(always)] pub fn floor(self) -> Self {\n\
         \x20       if self.m == 0.0 || self.e >= 16 { return self; }\n\
         \x20       if self.e < 0 { return Self::ZERO; }\n\
         \x20       Self::from_f64(self.to_f64().floor())\n\
         \x20   }\n\
         \x20   #[inline(always)] pub fn ceil(self) -> Self {\n\
         \x20       if self.m == 0.0 || self.e >= 16 { return self; }\n\
         \x20       if self.e < 0 { return if self.m > 0.0 { Self::ONE } else { Self::ZERO }; }\n\
         \x20       Self::from_f64(self.to_f64().ceil())\n\
         \x20   }\n\
         \x20   #[inline(always)] pub fn sqrt(self) -> Self {\n\
         \x20       if self.m <= 0.0 { return Self::ZERO; }\n\
         \x20       self.pow_f64(0.5)\n\
         \x20   }\n\
         \x20   #[inline(always)] pub fn log10(self) -> Self {\n\
         \x20       if self.m <= 0.0 { return Self::ZERO; }\n\
         \x20       Self::from_f64(self.m.log10() + self.e as f64)\n\
         \x20   }\n\
         \x20   #[inline(always)] pub fn ln(self) -> Self {\n\
         \x20       if self.m <= 0.0 { return Self::ZERO; }\n\
         \x20       Self::from_f64((self.m.log10() + self.e as f64) * core::f64::consts::LN_10)\n\
         \x20   }\n\
         \x20   #[inline(always)] pub fn exp10(self) -> Self {\n\
         \x20       let x = self.to_f64();\n\
         \x20       if !x.is_finite() { return Self::ZERO; }\n\
         \x20       let ne = x.floor() as i64;\n\
         \x20       Self::new(10_f64.powf(x - ne as f64), ne)\n\
         \x20   }\n\
         \x20   #[inline(always)] pub fn min(a: Self, b: Self) -> Self { if a.le(b) { a } else { b } }\n\
         \x20   #[inline(always)] pub fn max(a: Self, b: Self) -> Self { if a.ge(b) { a } else { b } }\n\
         \x20   #[inline(always)] pub fn clamp(x: Self, lo: Self, hi: Self) -> Self { Self::min(Self::max(x, lo), hi) }\n\
         \x20   #[inline(always)] pub fn lerp(a: Self, b: Self, t: Self) -> Self { a.add(b.sub(a).mul(t)) }\n\
         \x20   /// Applies diminishing-returns power softcap when `self > start`: `start * (self / start) ^ power`.\n\
         \x20   #[inline(always)] pub fn softcap(self, start: Self, power: Self) -> Self {\n\
         \x20       if !self.gt(start) || start.m <= 0.0 || self.m <= 0.0 { return self; }\n\
         \x20       start.mul(self.div(start).pow(power))\n\
         \x20   }\n\
         \x20   #[inline(always)] pub fn ge(self, rhs: Self) -> bool {\n\
         \x20       if self.m == 0.0 && rhs.m == 0.0 { return true; }\n\
         \x20       if self.m >= 0.0 && rhs.m < 0.0 { return true; }\n\
         \x20       if self.m < 0.0 && rhs.m >= 0.0 { return false; }\n\
         \x20       if self.m >= 0.0 { (self.e, self.m) >= (rhs.e, rhs.m) }\n\
         \x20       else { (self.e, self.m) <= (rhs.e, rhs.m) }\n\
         \x20   }\n\
         \x20   #[inline(always)] pub fn gt(self, rhs: Self) -> bool { !rhs.ge(self) }\n\
         \x20   #[inline(always)] pub fn le(self, rhs: Self) -> bool { rhs.ge(self) }\n\
         \x20   #[inline(always)] pub fn lt(self, rhs: Self) -> bool { !self.ge(rhs) }\n\
         \x20   #[inline(always)] pub fn eq_val(self, rhs: Self) -> bool { self.e == rhs.e && self.m == rhs.m }\n\n\
         \x20   /// Zero-allocation stack formatter supporting Standard, Scientific, Engineering, and Logarithmic notations.\n\
         \x20   pub fn format_stack<'a>(&self, mode: Notation, buf: &'a mut [u8; 32]) -> &'a str {\n\
         \x20       let mut w = StackBuf { buf, len: 0 };\n\
         \x20       if self.m == 0.0 || !self.m.is_finite() {\n\
         \x20           let _ = w.write_str(\"0\");\n\
         \x20           let n = w.len;\n\
         \x20           return core::str::from_utf8(&buf[..n]).unwrap_or(\"0\");\n\
         \x20       }\n\
         \x20       let neg = self.m < 0.0;\n\
         \x20       let abs_m = self.m.abs();\n\
         \x20       let e = self.e;\n\
         \x20       if neg { let _ = w.write_str(\"-\"); }\n\
         \x20       if mode != Notation::Logarithmic && e >= -2 && e < 3 {\n\
         \x20           let val = if e >= 0 { abs_m * pow10_pos_u32(e as u32) } else { abs_m * POW10_NEG[(-e) as usize] };\n\
         \x20           if val >= 100.0 { let _ = write!(w, \"{val:.0}\"); }\n\
         \x20           else if (val - val.round()).abs() < 1e-6 { let _ = write!(w, \"{:.0}\", val.round()); }\n\
         \x20           else { let _ = write!(w, \"{val:.2}\"); }\n\
         \x20           let n = w.len;\n\
         \x20           return core::str::from_utf8(&buf[..n]).unwrap_or(\"0\");\n\
         \x20       }\n\
         \x20       match mode {\n\
         \x20           Notation::Scientific => { let _ = write!(w, \"{abs_m:.2}e{e}\"); }\n\
         \x20           Notation::Engineering => {\n\
         \x20               let rem = e.rem_euclid(3);\n\
         \x20               let eng_e = e - rem;\n\
         \x20               let eng_m = abs_m * pow10_pos_u32(rem as u32);\n\
         \x20               if eng_m >= 100.0 { let _ = write!(w, \"{eng_m:.1}e{eng_e}\"); }\n\
         \x20               else { let _ = write!(w, \"{eng_m:.2}e{eng_e}\"); }\n\
         \x20           }\n\
         \x20           Notation::Logarithmic => {\n\
         \x20               let log10_v = abs_m.log10() + e as f64;\n\
         \x20               if log10_v < 0.0 && e > -3 {\n\
         \x20                   let val = abs_m * POW10_NEG[(-e) as usize];\n\
         \x20                   let _ = write!(w, \"{val:.2}\");\n\
         \x20               } else {\n\
         \x20                   let _ = write!(w, \"e{log10_v:.2}\");\n\
         \x20               }\n\
         \x20           }\n\
         \x20           Notation::Standard => {\n\
         \x20               if e < 3 {\n\
         \x20                   let val = if e >= 0 { abs_m * pow10_pos_u32(e as u32) } else { abs_m * POW10_NEG[(-e) as usize] };\n\
         \x20                   let _ = write!(w, \"{val:.2}\");\n\
         \x20               } else if e < 3003 {\n\
         \x20                   let rem = e.rem_euclid(3);\n\
         \x20                   let group = (e / 3) as usize;\n\
         \x20                   let scaled = abs_m * pow10_pos_u32(rem as u32);\n\
         \x20                   let _ = write!(w, \"{scaled:.2}\");\n\
         \x20                   const NAMED: [&str; 10] = [\"K\", \"M\", \"B\", \"T\", \"Qa\", \"Qi\", \"Sx\", \"Sp\", \"Oc\", \"No\"];\n\
         \x20                   if group >= 1 && group <= NAMED.len() {\n\
         \x20                       let _ = w.write_str(NAMED[group - 1]);\n\
         \x20                   } else if group == 11 {\n\
         \x20                       let _ = w.write_str(\"Dc\");\n\
         \x20                   } else {\n\
         \x20                       let idx = group.saturating_sub(12);\n\
         \x20                       if idx < 26 * 26 {\n\
         \x20                           let pair = [b'A' + (idx / 26) as u8, b'A' + (idx % 26) as u8];\n\
         \x20                           let _ = w.write_str(core::str::from_utf8(&pair).unwrap_or(\"??\"));\n\
         \x20                       } else {\n\
         \x20                           let idx3 = idx - 26 * 26;\n\
         \x20                           if idx3 < 26 * 26 * 26 {\n\
         \x20                               let triple = [b'A' + (idx3 / (26 * 26)) as u8, b'A' + ((idx3 / 26) % 26) as u8, b'A' + (idx3 % 26) as u8];\n\
         \x20                               let _ = w.write_str(core::str::from_utf8(&triple).unwrap_or(\"???\"));\n\
         \x20                           } else {\n\
         \x20                               w.len = 0;\n\
         \x20                               if neg { let _ = w.write_str(\"-\"); }\n\
         \x20                               let _ = write!(w, \"{abs_m:.2}e{e}\");\n\
         \x20                           }\n\
         \x20                       }\n\
         \x20                   }\n\
         \x20               } else {\n\
         \x20                   let _ = write!(w, \"{abs_m:.2}e{e}\");\n\
         \x20               }\n\
         \x20           }\n\
         \x20       }\n\
         \x20       let n = w.len;\n\
         \x20       core::str::from_utf8(&buf[..n]).unwrap_or(\"0\")\n\
         \x20   }\n\
         }\n\n\
         #[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]\n\
         pub enum Notation {\n\
         \x20   #[default]\n\
         \x20   Standard,\n\
         \x20   Scientific,\n\
         \x20   Engineering,\n\
         \x20   Logarithmic,\n\
         }\n\n\
         struct StackBuf<'a> { buf: &'a mut [u8; 32], len: usize }\n\
         impl<'a> core::fmt::Write for StackBuf<'a> {\n\
         \x20   fn write_str(&mut self, s: &str) -> core::fmt::Result {\n\
         \x20       let bytes = s.as_bytes();\n\
         \x20       let avail = self.buf.len().saturating_sub(self.len);\n\
         \x20       let n = bytes.len().min(avail);\n\
         \x20       self.buf[self.len..self.len + n].copy_from_slice(&bytes[..n]);\n\
         \x20       self.len += n;\n\
         \x20       Ok(())\n\
         \x20   }\n\
         }\n\n",
    );

    // Emit inlined custom developer `fn` definitions (0 ns call overhead).
    for f in &ctx.fns {
        let params: Vec<String> = f
            .params
            .iter()
            .map(|p| format!("{}: {}", p.name, rust_type(p.ty)))
            .collect();
        let param_names: Vec<&str> = f.params.iter().map(|p| p.name).collect();
        let ret = rust_type(f.ret_ty);
        let ret_is_f64 = f.ret_ty == Some(TypeName::F64);
        let _ = writeln!(
            out,
            "#[inline(always)]\npub fn {}({}) -> {ret} {{",
            f.name,
            params.join(", ")
        );
        // Convert scalar `f64` parameters into stack `BigNum` locals when used inside `BigNum` expressions.
        for p in &f.params {
            if p.ty == Some(TypeName::F64) {
                let _ = writeln!(out, "    let {} = BigNum::from_f64({});", p.name, p.name);
            }
        }
        for (i, stmt) in f.body.iter().enumerate() {
            let is_last = i + 1 == f.body.len();
            if is_last {
                if let Stmt::Expr(e) = stmt {
                    let expr_s = emit_expr(e, &ctx, None, None, &param_names);
                    if ret_is_f64 {
                        let _ = writeln!(out, "    ({expr_s}).to_f64()");
                    } else {
                        let _ = writeln!(out, "    {expr_s}");
                    }
                    continue;
                }
            }
            if ret_is_f64 {
                if let Stmt::Return(e) = stmt {
                    let expr_s = emit_expr(e, &ctx, None, None, &param_names);
                    let _ = writeln!(out, "    return ({expr_s}).to_f64();");
                    continue;
                }
            }
            emit_stmt(&mut out, stmt, &ctx, None, &param_names, 1, ret_is_f64);
        }
        out.push_str("}\n\n");
    }

    if let Some((path, _)) = ctx.saves.first() {
        let _ = writeln!(out, "pub const SAVE_PATH: &str = {};", emit_rust_str_literal(path));
    }

    let tabs = ctx.tabs();
    let schema_hash = ctx.schema_hash();
    out.push_str("pub const SAVE_MAGIC: [u8; 4] = *b\"INZ2\";\n");
    out.push_str("pub const SAVE_VERSION: u32 = 2;\n");
    let _ = writeln!(out, "pub const SCHEMA_HASH: u64 = 0x{schema_hash:016x}_u64;");
    let _ = writeln!(
        out,
        "pub const TABS: &[&str] = &[{}];",
        tabs.iter().map(|t| emit_rust_str_literal(t)).collect::<Vec<_>>().join(", ")
    );
    let _ = writeln!(
        out,
        "pub const GEN_TABS: &[&str] = &[{}];",
        ctx.generators
            .iter()
            .map(|g| emit_rust_str_literal(g.tab.unwrap_or("Main")))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let _ = writeln!(
        out,
        "pub const UPG_TABS: &[&str] = &[{}];",
        ctx.upgrades
            .iter()
            .map(|u| emit_rust_str_literal(u.tab.unwrap_or("Main")))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let _ = writeln!(
        out,
        "pub const PRESTIGE_TABS: &[&str] = &[{}];",
        ctx.prestiges
            .iter()
            .map(|p| emit_rust_str_literal(p.tab.unwrap_or("Main")))
            .collect::<Vec<_>>()
            .join(", ")
    );

    let n_cur = ctx.currencies.len().max(1);
    let n_gen = ctx.generators.len().max(1);
    let n_upg = ctx.upgrades.len().max(1);

    let _ = writeln!(out, "pub const N_CURRENCIES: usize = {n_cur};");
    for (i, c) in ctx.currencies.iter().enumerate() {
        let _ = writeln!(out, "pub const CUR_{}: usize = {i};", upper_ident(c.name));
    }
    let _ = writeln!(out, "pub const N_GENERATORS: usize = {n_gen};");
    for (i, g) in ctx.generators.iter().enumerate() {
        let _ = writeln!(out, "pub const GEN_{}: usize = {i};", upper_ident(g.name));
    }
    let _ = writeln!(out, "pub const N_UPGRADES: usize = {n_upg};");
    for (i, u) in ctx.upgrades.iter().enumerate() {
        let _ = writeln!(out, "pub const UPG_{}: usize = {i};", upper_ident(u.name));
    }
    for (i, m) in ctx.milestones.iter().enumerate() {
        let _ = writeln!(out, "pub const MS_{}: u64 = 1u64 << {i};", upper_ident(m.name));
    }
    if has_ach {
        let _ = writeln!(out, "pub const N_ACHIEVEMENTS: usize = {};", ctx.achievements.len());
        for (i, a) in ctx.achievements.iter().enumerate() {
            let _ = writeln!(out, "pub const ACH_{}: u64 = 1u64 << {i};", upper_ident(a.name));
        }
    }
    if has_auto {
        let n_auto = ctx.autobuyers.len();
        let _ = writeln!(out, "pub const N_AUTOBUYERS: usize = {n_auto};");
        for (i, a) in ctx.autobuyers.iter().enumerate() {
            let _ = writeln!(out, "pub const AUTO_{}: usize = {i};", upper_ident(a.name));
        }
    }
    if has_ch {
        let n_ch = ctx.challenges.len();
        let _ = writeln!(out, "pub const N_CHALLENGES: usize = {n_ch};");
        for (i, ch) in ctx.challenges.iter().enumerate() {
            let _ = writeln!(out, "pub const CH_{}: usize = {i};", upper_ident(ch.name));
        }
    }

    // SoA state struct: `upg_level: [u64; N_UPGRADES]` + stats + optional chain/ach/autobuyer/challenge fields.
    out.push_str(
        "\n/// Structure-of-Arrays (SoA) simulation state.\n\
         #[repr(C)]\n\
         #[derive(Clone, Debug)]\n\
         pub struct GameState {\n\
         \x20   pub currencies: [BigNum; N_CURRENCIES],\n\
         \x20   pub gen_owned: [u64; N_GENERATORS],\n\
         \x20   pub gen_rate_mult: [BigNum; N_GENERATORS],\n",
    );
    if has_chain {
        out.push_str("    pub gen_frac: [f64; N_GENERATORS],\n");
    }
    out.push_str(
        "    pub upg_level: [u64; N_UPGRADES],\n\
         \x20   pub milestones_unlocked: u64,\n",
    );
    if has_ach {
        out.push_str("    pub achievements_unlocked: u64,\n");
    }
    out.push_str(
        "    pub total_ticks: u64,\n\
         \x20   pub total_prestiges: u64,\n\
         \x20   pub last_saved_unix_secs: u64,\n",
    );
    if has_auto {
        out.push_str(
            "    pub autobuyer_enabled: u64,\n\
             \x20   pub autobuyer_timers: [f64; N_AUTOBUYERS],\n",
        );
    }
    if has_ch {
        out.push_str(
            "    pub active_challenge: i32,\n\
             \x20   pub challenges_completed: u64,\n",
        );
    }
    out.push_str(
        "}\n\n\
         impl Default for GameState {\n\
         \x20   fn default() -> Self { Self::new() }\n\
         }\n\n\
         pub fn unix_secs_now() -> u64 {\n\
         \x20   std::time::SystemTime::now()\n\
         \x20       .duration_since(std::time::UNIX_EPOCH)\n\
         \x20       .map(|d| d.as_secs())\n\
         \x20       .unwrap_or(0)\n\
         }\n\n\
         impl GameState {\n\
         \x20   pub fn new() -> Self {\n\
         \x20       let mut s = Self {\n\
         \x20           currencies: [BigNum::ZERO; N_CURRENCIES],\n\
         \x20           gen_owned: [0; N_GENERATORS],\n\
         \x20           gen_rate_mult: [BigNum::ONE; N_GENERATORS],\n",
    );
    if has_chain {
        out.push_str("            gen_frac: [0.0; N_GENERATORS],\n");
    }
    out.push_str(
        "            upg_level: [0; N_UPGRADES],\n\
         \x20           milestones_unlocked: 0,\n",
    );
    if has_ach {
        out.push_str("            achievements_unlocked: 0,\n");
    }
    out.push_str(
        "            total_ticks: 0,\n\
         \x20           total_prestiges: 0,\n\
         \x20           last_saved_unix_secs: unix_secs_now(),\n",
    );
    if has_auto {
        out.push_str(
            "            autobuyer_enabled: 0,\n\
             \x20           autobuyer_timers: [0.0; N_AUTOBUYERS],\n",
        );
    }
    if has_ch {
        out.push_str(
            "            active_challenge: -1,\n\
             \x20           challenges_completed: 0,\n",
        );
    }
    out.push_str("        };\n");

    for (i, c) in ctx.currencies.iter().enumerate() {
        let init = emit_expr(&c.init, &ctx, None, None, &[]);
        let _ = writeln!(out, "        s.currencies[{i}] = {init}; // {}", c.name);
    }
    out.push_str("        s.recalc_all();\n        s\n    }\n\n");

    // Recomputes all prestige `recalc` formulas so initial, loaded, and prestiged states stay in sync.
    out.push_str(
        "    /// Recomputes all derived prestige `recalc` formulas.\n\
         \x20   #[inline(always)]\n\
         \x20   pub fn recalc_all(&mut self) {\n",
    );
    for p in &ctx.prestiges {
        if let Some(recalc) = &p.recalc {
            let _ = writeln!(
                out,
                "        {} // {}",
                emit_assign(recalc, &ctx, None, None, &[]),
                p.name
            );
        }
    }
    out.push_str("    }\n\n");

    if has_chain {
        out.push_str(
            "    /// Accumulates fractional generator-produced generator output into `gen_owned`.\n\
             \x20   #[inline(always)]\n\
             \x20   pub fn add_gen_owned(&mut self, idx: usize, delta: BigNum) {\n\
             \x20       let d = delta.to_f64().max(0.0);\n\
             \x20       let total = self.gen_frac[idx] + d;\n\
             \x20       let whole = total.floor();\n\
             \x20       self.gen_owned[idx] = self.gen_owned[idx].saturating_add(whole as u64);\n\
             \x20       self.gen_frac[idx] = total - whole;\n\
             \x20   }\n\n",
        );
    }

    // Generator cost, separated base rate * persistent modifier, output, buy, buy_max_gen.
    out.push_str("    #[inline(always)]\n    pub fn gen_cost(&self, idx: usize) -> BigNum {\n        match idx {\n");
    for (i, g) in ctx.generators.iter().enumerate() {
        let expr = match &g.cost {
            Some(c) => emit_expr(c, &ctx, Some("self.gen_owned[idx]"), None, &[]),
            None => "BigNum::ZERO".to_string(),
        };
        let _ = writeln!(out, "            {i} => {expr}, // {}", g.name);
    }
    out.push_str("            _ => BigNum::ZERO,\n        }\n    }\n\n");

    out.push_str(
        "    /// Evaluates the dynamic base rate formula and multiplies by persistent `gen_rate_mult[idx]`.\n\
         \x20   #[inline(always)]\n\
         \x20   pub fn gen_rate(&self, idx: usize) -> BigNum {\n\
         \x20       let base = match idx {\n",
    );
    for (i, g) in ctx.generators.iter().enumerate() {
        let expr = match &g.rate {
            Some(r) => emit_expr(r, &ctx, Some("self.gen_owned[idx]"), None, &[]),
            None => "BigNum::ZERO".to_string(),
        };
        let _ = writeln!(out, "            {i} => {expr}, // {}", g.name);
    }
    out.push_str("            _ => BigNum::ZERO,\n        };\n");
    if has_ch && ctx.has_rate_pow_challenge() {
        out.push_str("        let mut rate = base.mul(self.gen_rate_mult[idx]);\n");
        for (i, ch) in ctx.challenges.iter().enumerate() {
            if let Some(ChallengeHandicap::RatePow(pow_expr)) = &ch.handicap {
                let p_s = emit_expr(pow_expr, &ctx, None, None, &[]);
                let _ = writeln!(
                    out,
                    "        if self.active_challenge == {i} {{ rate = rate.pow({p_s}); }} // {}",
                    ch.name
                );
            }
        }
        out.push_str("        rate\n    }\n\n");
    } else {
        out.push_str("        base.mul(self.gen_rate_mult[idx])\n    }\n\n");
    }

    out.push_str(
        "    #[inline(always)]\n\
         \x20   pub fn gen_output(&self, idx: usize) -> BigNum {\n\
         \x20       self.gen_rate(idx).mul(BigNum::from_f64(self.gen_owned[idx] as f64))\n\
         \x20   }\n\n",
    );

    // v0.2 unlock predicates for generators, upgrades, and prestige tiers.
    out.push_str("    #[inline(always)]\n    pub fn is_gen_unlocked(&self, idx: usize) -> bool {\n        match idx {\n");
    for (i, g) in ctx.generators.iter().enumerate() {
        let cond = match &g.unlock {
            Some(e) => emit_expr(e, &ctx, Some("self.gen_owned[idx]"), None, &[]),
            None => "true".to_string(),
        };
        let _ = writeln!(out, "            {i} => {cond}, // {}", g.name);
    }
    out.push_str("            _ => false,\n        }\n    }\n\n");

    out.push_str("    pub fn buy_gen(&mut self, idx: usize) -> bool {\n        if !self.is_gen_unlocked(idx) { return false; }\n        let cur_idx = match idx {\n");
    for (i, g) in ctx.generators.iter().enumerate() {
        let ci = ctx.gen_cost_cur_idx(g);
        let _ = writeln!(out, "            {i} => {ci}, // {}", g.name);
    }
    out.push_str(
        "            _ => return false,\n\
         \x20       };\n\
         \x20       let cost = self.gen_cost(idx);\n\
         \x20       if !self.currencies[cur_idx].ge(cost) { return false; }\n\
         \x20       self.currencies[cur_idx] = self.currencies[cur_idx].sub(cost);\n\
         \x20       self.gen_owned[idx] = self.gen_owned[idx].saturating_add(1);\n\
         \x20       true\n\
         \x20   }\n\n",
    );

    // Closed-form O(1) geometric buy_max_gen.
    out.push_str(
        "    /// Analytical O(1) geometric bulk purchase: `n = floor(log_r(1 + B*(r-1)/c0))`.\n\
         \x20   #[inline(always)]\n\
         \x20   pub fn buy_max_gen(&mut self, idx: usize) -> u64 {\n\
         \x20       if !self.is_gen_unlocked(idx) { return 0; }\n\
         \x20       match idx {\n",
    );
    for (i, g) in ctx.generators.iter().enumerate() {
        let ci = ctx.gen_cost_cur_idx(g);
        if let Some((_, _, ratio)) = g.cost.as_ref().and_then(extract_geometric_cost) {
            let r_minus_1 = ratio - 1.0;
            let _ = writeln!(out, "            {i} => {{ // {} (geometric O(1))", g.name);
            let _ = writeln!(out, "                let bal = self.currencies[{ci}];");
            let _ = writeln!(out, "                let c0 = self.gen_cost({i});");
            let _ = writeln!(out, "                if !bal.ge(c0) || c0.m <= 0.0 {{ return 0; }}");
            let _ = writeln!(out, "                let ratio = {ratio:?}_f64;");
            let _ = writeln!(out, "                let r_m1 = BigNum::from_f64({r_minus_1:?}_f64);");
            let _ = writeln!(out, "                let ratio_bn = BigNum::from_f64(ratio);");
            out.push_str(
                "                let term = bal.mul(r_m1).div(c0);\n\
                 \x20               let log10_arg = if term.e < 16 { (1.0 + term.to_f64()).log10() } else { term.log10_f64() };\n\
                 \x20               let mut n = (log10_arg / ratio.log10()).floor().max(0.0) as u64;\n\
                 \x20               let sum_for = |k: u64| -> BigNum {\n\
                 \x20                   if k == 0 { return BigNum::ZERO; }\n\
                 \x20                   c0.mul(ratio_bn.pow_f64(k as f64).sub(BigNum::ONE)).div(r_m1)\n\
                 \x20               };\n\
                 \x20               while n > 0 && sum_for(n).gt(bal) { n -= 1; }\n\
                 \x20               while n < u64::MAX && sum_for(n + 1).le(bal) { n += 1; }\n\
                 \x20               let total = sum_for(n);\n",
            );
            let _ = writeln!(
                out,
                "                self.currencies[{ci}] = bal.sub(total);"
            );
            let _ = writeln!(
                out,
                "                self.gen_owned[{i}] = self.gen_owned[{i}].saturating_add(n);"
            );
            out.push_str("                n\n            }\n");
        } else {
            let _ = writeln!(out, "            {i} => {{ // {} (non-geometric fallback)", g.name);
            out.push_str(
                "                let mut bought = 0u64;\n\
                 \x20               while bought < 1_000_000 && self.buy_gen(idx) { bought += 1; }\n\
                 \x20               bought\n            }\n",
            );
        }
    }
    out.push_str("            _ => 0,\n        }\n    }\n\n");

    // Closed-form O(1) geometric buy_n_gen(idx, count) for 1x / 10x / 100x bulk buying.
    out.push_str(
        "    /// Analytical O(1) geometric purchase capped at `count` levels (1x / 10x / 100x).\n\
         \x20   #[inline(always)]\n\
         \x20   pub fn buy_n_gen(&mut self, idx: usize, count: u64) -> u64 {\n\
         \x20       if count == 0 || !self.is_gen_unlocked(idx) { return 0; }\n\
         \x20       if count == 1 { return if self.buy_gen(idx) { 1 } else { 0 }; }\n\
         \x20       match idx {\n",
    );
    for (i, g) in ctx.generators.iter().enumerate() {
        let ci = ctx.gen_cost_cur_idx(g);
        if let Some((_, _, ratio)) = g.cost.as_ref().and_then(extract_geometric_cost) {
            let r_minus_1 = ratio - 1.0;
            let _ = writeln!(out, "            {i} => {{ // {} (geometric O(1) buy_n)", g.name);
            let _ = writeln!(out, "                let bal = self.currencies[{ci}];");
            let _ = writeln!(out, "                let c0 = self.gen_cost({i});");
            let _ = writeln!(out, "                if !bal.ge(c0) || c0.m <= 0.0 {{ return 0; }}");
            let _ = writeln!(out, "                let ratio = {ratio:?}_f64;");
            let _ = writeln!(out, "                let r_m1 = BigNum::from_f64({r_minus_1:?}_f64);");
            let _ = writeln!(out, "                let ratio_bn = BigNum::from_f64(ratio);");
            out.push_str(
                "                let term = bal.mul(r_m1).div(c0);\n\
                 \x20               let log10_arg = if term.e < 16 { (1.0 + term.to_f64()).log10() } else { term.log10_f64() };\n\
                 \x20               let mut n = ((log10_arg / ratio.log10()).floor().max(0.0) as u64).min(count);\n\
                 \x20               let sum_for = |k: u64| -> BigNum {\n\
                 \x20                   if k == 0 { return BigNum::ZERO; }\n\
                 \x20                   c0.mul(ratio_bn.pow_f64(k as f64).sub(BigNum::ONE)).div(r_m1)\n\
                 \x20               };\n\
                 \x20               while n > 0 && sum_for(n).gt(bal) { n -= 1; }\n\
                 \x20               while n < count && sum_for(n + 1).le(bal) { n += 1; }\n\
                 \x20               if n == 0 { return 0; }\n\
                 \x20               let total = sum_for(n);\n",
            );
            let _ = writeln!(out, "                self.currencies[{ci}] = bal.sub(total);");
            let _ = writeln!(
                out,
                "                self.gen_owned[{i}] = self.gen_owned[{i}].saturating_add(n);"
            );
            out.push_str("                n\n            }\n");
        } else {
            let _ = writeln!(out, "            {i} => {{ // {} (non-geometric fallback)", g.name);
            out.push_str(
                "                let mut bought = 0u64;\n\
                 \x20               while bought < count && self.buy_gen(idx) { bought += 1; }\n\
                 \x20               bought\n            }\n",
            );
        }
    }
    out.push_str("            _ => 0,\n        }\n    }\n\n");

    // Multi-level repeatable upgrades (`upg_level: [u64; N_UPGRADES]`, `max_level`, `owned`).
    out.push_str("    #[inline(always)]\n    pub fn upg_max_level(&self, idx: usize) -> u64 {\n        match idx {\n");
    for (i, u) in ctx.upgrades.iter().enumerate() {
        let max_lv = u.max_level.unwrap_or(1);
        let _ = writeln!(out, "            {i} => {max_lv}, // {}", u.name);
    }
    out.push_str("            _ => 0,\n        }\n    }\n\n");

    out.push_str("    #[inline(always)]\n    pub fn is_upg_unlocked(&self, idx: usize) -> bool {\n        match idx {\n");
    for (i, u) in ctx.upgrades.iter().enumerate() {
        let cond = match &u.unlock {
            Some(e) => emit_expr(e, &ctx, Some("self.upg_level[idx]"), None, &[]),
            None => "true".to_string(),
        };
        let _ = writeln!(out, "            {i} => {cond}, // {}", u.name);
    }
    out.push_str("            _ => false,\n        }\n    }\n\n");

    out.push_str("    #[inline(always)]\n    pub fn upg_cost(&self, idx: usize) -> BigNum {\n        match idx {\n");
    for (i, u) in ctx.upgrades.iter().enumerate() {
        let base_expr = match &u.cost {
            Some(c) => emit_expr(&c.amount, &ctx, Some("self.upg_level[idx]"), None, &[]),
            None => "BigNum::ZERO".to_string(),
        };
        let expr = match &u.cost_scale {
            Some(scale) => {
                let s = emit_expr(scale, &ctx, Some("self.upg_level[idx]"), None, &[]);
                format!("({base_expr}).mul(({s}).pow_f64(self.upg_level[idx] as f64))")
            }
            None => base_expr,
        };
        let _ = writeln!(out, "            {i} => {expr}, // {}", u.name);
    }
    out.push_str("            _ => BigNum::ZERO,\n        }\n    }\n\n");

    out.push_str("    pub fn buy_upgrade(&mut self, idx: usize) -> bool {\n");
    if has_ch && ctx.has_disable_upgrades_challenge() {
        out.push_str("        if self.upgrades_disabled() { return false; }\n");
    }
    out.push_str(
        "        if idx >= N_UPGRADES || !self.is_upg_unlocked(idx) || self.upg_level[idx] >= self.upg_max_level(idx) { return false; }\n\
         \x20       match idx {\n",
    );
    for (i, u) in ctx.upgrades.iter().enumerate() {
        let _ = writeln!(out, "            {i} => {{ // {}", u.name);
        if u.cost.is_some() {
            let cur_i = u
                .cost
                .as_ref()
                .and_then(|c| c.currency)
                .and_then(|name| ctx.cur_idx(name))
                .unwrap_or(0);
            out.push_str("                let cost = self.upg_cost(idx);\n");
            let _ = writeln!(
                out,
                "                if !self.currencies[{cur_i}].ge(cost) {{ return false; }}"
            );
            let _ = writeln!(
                out,
                "                self.currencies[{cur_i}] = self.currencies[{cur_i}].sub(cost);"
            );
        }
        if let Some(eff) = &u.effect {
            let _ = writeln!(
                out,
                "                {}",
                emit_assign(eff, &ctx, Some("self.upg_level[idx]"), None, &[])
            );
        }
        let _ = writeln!(
            out,
            "                self.upg_level[{i}] = self.upg_level[{i}].saturating_add(1);"
        );
        out.push_str("                true\n            }\n");
    }
    out.push_str("            _ => false,\n        }\n    }\n\n");

    // Declarative softcaps (branchless-friendly inlined scaling pass).
    out.push_str("    /// Applies all declared power softcaps inline.\n    #[inline(always)]\n    pub fn apply_softcaps(&mut self) {\n");
    for sc in &ctx.softcaps {
        if let (Some(target), Some(starts), Some(power)) = (&sc.target, &sc.starts_at, &sc.power) {
            if let Some(ci) = ctx.cur_idx(target) {
                let s_expr = emit_expr(starts, &ctx, None, None, &[]);
                let p_expr = emit_expr(power, &ctx, None, None, &[]);
                let _ = writeln!(out, "        {{ // softcap {}", sc.name);
                let _ = writeln!(out, "            let start = {s_expr};");
                let _ = writeln!(out, "            if self.currencies[{ci}].gt(start) {{");
                let _ = writeln!(
                    out,
                    "                self.currencies[{ci}] = start.mul(self.currencies[{ci}].div(start).pow({p_expr}));"
                );
                out.push_str("            }\n        }\n");
            }
        }
    }
    out.push_str("    }\n\n");

    // One-time milestones (single u64 bitmask check).
    out.push_str("    /// Checks one-time milestone unlocks packed into a single `u64` bitmask.\n    #[inline(always)]\n    pub fn check_milestones(&mut self) {\n");
    for (i, ms) in ctx.milestones.iter().enumerate() {
        let req = ms
            .requires
            .as_ref()
            .map(|r| emit_expr(r, &ctx, None, None, &[]))
            .unwrap_or_else(|| "true".to_string());
        let _ = writeln!(
            out,
            "        if (self.milestones_unlocked & (1u64 << {i})) == 0 && ({req}) {{"
        );
        let _ = writeln!(out, "            self.milestones_unlocked |= 1u64 << {i}; // {}", ms.name);
        if let Some(eff) = &ms.effect {
            let _ = writeln!(out, "            {}", emit_assign(eff, &ctx, None, None, &[]));
        }
        out.push_str("        }\n");
    }
    out.push_str("    }\n\n");

    // One-time achievements packed into a single `u64` bitmask.
    if has_ach {
        out.push_str("    /// Checks one-time achievement unlocks packed into a single `u64` bitmask.\n    #[inline(always)]\n    pub fn check_achievements(&mut self) {\n");
        for (i, a) in ctx.achievements.iter().enumerate() {
            let req = a
                .requires
                .as_ref()
                .map(|r| emit_expr(r, &ctx, None, None, &[]))
                .unwrap_or_else(|| "true".to_string());
            let _ = writeln!(
                out,
                "        if (self.achievements_unlocked & (1u64 << {i})) == 0 && ({req}) {{"
            );
            let _ = writeln!(out, "            self.achievements_unlocked |= 1u64 << {i}; // {}", a.name);
            if let Some(eff) = &a.effect {
                let _ = writeln!(out, "            {}", emit_assign(eff, &ctx, None, None, &[]));
            }
            out.push_str("        }\n");
        }
        out.push_str("    }\n\n");
    }

    // Autobuyers (SoA cooldown timers + u64 enable bitmask).
    if has_auto {
        out.push_str("    #[inline(always)]\n    pub fn is_autobuyer_unlocked(&self, idx: usize) -> bool {\n        match idx {\n");
        for (i, a) in ctx.autobuyers.iter().enumerate() {
            if let Some(ms_name) = a.unlocked_by {
                if let Some(mi) = ctx.ms_idx(ms_name) {
                    let _ = writeln!(
                        out,
                        "            {i} => (self.milestones_unlocked & (1u64 << {mi})) != 0, // {}",
                        a.name
                    );
                } else {
                    let _ = writeln!(out, "            {i} => false, // unknown milestone {ms_name}");
                }
            } else {
                let _ = writeln!(out, "            {i} => true, // {}", a.name);
            }
        }
        out.push_str("            _ => false,\n        }\n    }\n\n");

        out.push_str(
            "    #[inline(always)]\n\
             \x20   pub fn toggle_autobuyer(&mut self, idx: usize) {\n\
             \x20       if idx < N_AUTOBUYERS { self.autobuyer_enabled ^= 1u64 << idx; }\n\
             \x20   }\n\n\
             \x20   #[inline(always)]\n\
             \x20   pub fn tick_autobuyers(&mut self, dt: f64) {\n\
             \x20       if dt <= 0.0 { return; }\n",
        );
        for (i, a) in ctx.autobuyers.iter().enumerate() {
            let target_gi = a.target.and_then(|t| ctx.gen_idx(t));
            let interval = a.interval.unwrap_or(0.1).max(1e-6);
            let _ = writeln!(
                out,
                "        if (self.autobuyer_enabled & (1u64 << {i})) != 0 && self.is_autobuyer_unlocked({i}) {{ // {}",
                a.name
            );
            let _ = writeln!(out, "            self.autobuyer_timers[{i}] += dt;");
            let _ = writeln!(out, "            if self.autobuyer_timers[{i}] >= {interval:?}_f64 {{");
            let _ = writeln!(out, "                self.autobuyer_timers[{i}] -= {interval:?}_f64;");
            let _ = writeln!(out, "                if self.autobuyer_timers[{i}] > {interval:?}_f64 {{ self.autobuyer_timers[{i}] = 0.0; }}");
            if let Some(gi) = target_gi {
                match a.mode {
                    AutobuyerMode::Single => {
                        let _ = writeln!(out, "                let _ = self.buy_gen({gi});");
                    }
                    AutobuyerMode::Max => {
                        let _ = writeln!(out, "                let _ = self.buy_max_gen({gi});");
                    }
                }
            }
            out.push_str("            }\n        }\n");
        }
        out.push_str("    }\n\n");
    }

    // Challenges (active index + bit-packed completion flags + handicaps + one-time rewards).
    if has_ch {
        let disabled_indices: Vec<String> = ctx
            .challenges
            .iter()
            .enumerate()
            .filter(|&(_i, ch)| matches!(ch.handicap, Some(ChallengeHandicap::DisableUpgrades))).map(|(i, _ch)| i.to_string())
            .collect();
        if disabled_indices.is_empty() {
            out.push_str(
                "    #[inline(always)]\n\
                 \x20   pub fn upgrades_disabled(&self) -> bool { false }\n\n",
            );
        } else {
            let _ = writeln!(
                out,
                "    #[inline(always)]\n\
                 \x20   pub fn upgrades_disabled(&self) -> bool {{\n\
                 \x20       matches!(self.active_challenge, {})\n\
                 \x20   }}\n",
                disabled_indices.join(" | ")
            );
        }

        out.push_str(
            "    #[inline(always)]\n\
             \x20   pub fn is_challenge_active(&self, idx: usize) -> bool {\n\
             \x20       self.active_challenge == idx as i32\n\
             \x20   }\n\n\
             \x20   #[inline(always)]\n\
             \x20   pub fn is_challenge_completed(&self, idx: usize) -> bool {\n\
             \x20       idx < N_CHALLENGES && (self.challenges_completed & (1u64 << idx)) != 0\n\
             \x20   }\n\n\
             \x20   #[inline(always)]\n\
             \x20   pub fn can_complete_challenge(&self, idx: usize) -> bool {\n\
             \x20       if self.active_challenge != idx as i32 { return false; }\n\
             \x20       match idx {\n",
        );
        for (i, ch) in ctx.challenges.iter().enumerate() {
            let goal = ch
                .goal
                .as_ref()
                .map(|g| emit_expr(g, &ctx, None, None, &[]))
                .unwrap_or_else(|| "true".to_string());
            let _ = writeln!(out, "            {i} => {goal}, // {}", ch.name);
        }
        out.push_str(
            "            _ => false,\n\
             \x20       }\n\
             \x20   }\n\n\
             \x20   pub fn enter_challenge(&mut self, idx: usize) -> bool {\n\
             \x20       if idx >= N_CHALLENGES { return false; }\n\
             \x20       self.active_challenge = idx as i32;\n\
             \x20       self.recalc_all();\n\
             \x20       true\n\
             \x20   }\n\n\
             \x20   pub fn exit_challenge(&mut self) {\n\
             \x20       self.active_challenge = -1;\n\
             \x20       self.recalc_all();\n\
             \x20   }\n\n\
             \x20   pub fn complete_challenge(&mut self, idx: usize) -> bool {\n\
             \x20       if !self.can_complete_challenge(idx) { return false; }\n\
             \x20       let first_time = (self.challenges_completed & (1u64 << idx)) == 0;\n\
             \x20       self.challenges_completed |= 1u64 << idx;\n\
             \x20       if first_time {\n\
             \x20           match idx {\n",
        );
        for (i, ch) in ctx.challenges.iter().enumerate() {
            if let Some(reward) = &ch.reward {
                let _ = writeln!(
                    out,
                    "                {i} => {{ {} }} // {}",
                    emit_assign(reward, &ctx, None, None, &[]),
                    ch.name
                );
            } else {
                let _ = writeln!(out, "                {i} => {{}} // {}", ch.name);
            }
        }
        out.push_str(
            "                _ => {}\n\
             \x20           }\n\
             \x20       }\n\
             \x20       self.active_challenge = -1;\n\
             \x20       self.recalc_all();\n\
             \x20       true\n\
             \x20   }\n\n",
        );
    }

    // Prestige tiers (always finish with `self.recalc_all()`).
    for p in &ctx.prestiges {
        let unlock = match &p.unlock {
            Some(u) => emit_expr(u, &ctx, None, None, &[]),
            None => "true".to_string(),
        };
        let req = match &p.requires {
            Some(r) => emit_expr(r, &ctx, None, None, &[]),
            None => "true".to_string(),
        };
        let _ = writeln!(
            out,
            "    #[inline(always)]\n    pub fn is_prestige_unlocked_{}(&self) -> bool {{\n        {unlock}\n    }}\n",
            p.name
        );
        let can_expr = if p.unlock.is_some() {
            format!("self.is_prestige_unlocked_{}() && ({req})", p.name)
        } else {
            req
        };
        let _ = writeln!(
            out,
            "    #[inline(always)]\n    pub fn can_prestige_{}(&self) -> bool {{\n        {can_expr}\n    }}\n",
            p.name
        );
        let _ = writeln!(out, "    pub fn prestige_{}(&mut self) -> bool {{", p.name);
        let _ = writeln!(
            out,
            "        if !self.can_prestige_{}() {{ return false; }}",
            p.name
        );
        if let Some(gain) = &p.gain {
            let _ = writeln!(out, "        {}", emit_assign(gain, &ctx, None, None, &[]));
        }
        for name in &p.reset {
            if let Some(ci) = ctx.cur_idx(name) {
                let init = emit_expr(&ctx.currencies[ci].init, &ctx, None, None, &[]);
                let _ = writeln!(out, "        self.currencies[{ci}] = {init}; // reset {name}");
            } else if let Some(gi) = ctx.gen_idx(name) {
                let _ = writeln!(out, "        self.gen_owned[{gi}] = 0; // reset {name}");
                let _ = writeln!(out, "        self.gen_rate_mult[{gi}] = BigNum::ONE;");
                if has_chain {
                    let _ = writeln!(out, "        self.gen_frac[{gi}] = 0.0;");
                }
            } else if let Some(ui) = ctx.upg_idx(name) {
                let _ = writeln!(out, "        self.upg_level[{ui}] = 0; // reset {name}");
            } else if let Some(mi) = ctx.ms_idx(name) {
                let _ = writeln!(out, "        self.milestones_unlocked &= !(1u64 << {mi}); // reset {name}");
            }
        }
        out.push_str("        self.total_prestiges = self.total_prestiges.saturating_add(1);\n");
        if has_ach {
            out.push_str("        self.check_achievements();\n");
        }
        out.push_str("        self.recalc_all();\n        true\n    }\n\n");
    }

    // Single tick function (auto-steps generator-producing generators not explicitly assigned).
    let dt_name = ctx.tick.map(|t| t.dt_name).unwrap_or("dt");
    let _ = writeln!(out, "    #[inline(always)]\n    pub fn tick(&mut self, {dt_name}: f64) {{");
    if let Some(tick) = ctx.tick {
        for stmt in &tick.body {
            emit_stmt(&mut out, stmt, &ctx, Some(dt_name), &[], 2, false);
        }
        // Auto-tick any generator producing another generator unless `tick` assigns it explicitly.
        for (i, g) in ctx.generators.iter().enumerate() {
            if let ProdTarget::Generator(target_gi) = ctx.gen_produces_target(g) {
                let target_name = ctx.generators[target_gi].name;
                if !stmts_assign_gen(&tick.body, target_name) {
                    let _ = writeln!(
                        out,
                        "        self.add_gen_owned({target_gi}, self.gen_output({i}).mul(BigNum::from_f64({dt_name}))); // {} -> {target_name}",
                        g.name
                    );
                }
            }
        }
    } else {
        for (i, g) in ctx.generators.iter().enumerate() {
            match ctx.gen_produces_target(g) {
                ProdTarget::Currency(ci) => {
                    let _ = writeln!(
                        out,
                        "        self.currencies[{ci}] = self.currencies[{ci}].add(self.gen_output({i}).mul(BigNum::from_f64({dt_name})));"
                    );
                }
                ProdTarget::Generator(target_gi) => {
                    let _ = writeln!(
                        out,
                        "        self.add_gen_owned({target_gi}, self.gen_output({i}).mul(BigNum::from_f64({dt_name}))); // {} -> {}",
                        g.name, ctx.generators[target_gi].name
                    );
                }
            }
        }
    }
    if !ctx.softcaps.is_empty() {
        out.push_str("        self.apply_softcaps();\n");
    }
    if !ctx.milestones.is_empty() {
        out.push_str("        self.check_milestones();\n");
    }
    if has_ach {
        out.push_str("        self.check_achievements();\n");
    }
    if has_auto {
        let _ = writeln!(out, "        self.tick_autobuyers({dt_name});");
    }
    out.push_str("        self.total_ticks = self.total_ticks.saturating_add(1);\n    }\n\n");

    // Analytical O(1) tick_many (or 4x unrolled fallback when feedback or generator chain exists).
    let linear_plan = ctx
        .tick
        .and_then(|t| analyze_linear_tick(&t.body, &ctx, t.dt_name));

    if let Some((assigns, guarded_dt_pos)) = linear_plan {
        out.push_str(
            "    /// Advances `steps` ticks in O(1) time via closed-form constant-rate integration.\n\
             \x20   // Mode: analytical O(1) closed-form integration (constant-rate tick detected)\n\
             \x20   #[inline(always)]\n",
        );
        let _ = writeln!(out, "    pub fn tick_many(&mut self, steps: u64, {dt_name}: f64) {{");
        let _ = writeln!(
            out,
            "        if steps == 0 || {} {{ return; }}",
            if guarded_dt_pos {
                format!("{dt_name} <= 0.0")
            } else {
                format!("{dt_name} == 0.0")
            }
        );
        out.push_str("        let steps_bn = BigNum::from_f64(steps as f64);\n");
        let _ = writeln!(out, "        let total_dt = steps_bn.mul(BigNum::from_f64({dt_name}));");
        out.push_str("        let _ = steps_bn;\n");
        for a in assigns {
            let target = emit_lvalue(&a.target, &ctx);
            let scaled = emit_scaled_rhs(&a.value, &ctx, dt_name);
            let _ = writeln!(out, "        {target} = {target}.add({scaled});");
        }
        if !ctx.softcaps.is_empty() {
            out.push_str("        self.apply_softcaps();\n");
        }
        if !ctx.milestones.is_empty() {
            out.push_str("        self.check_milestones();\n");
        }
        if has_ach {
            out.push_str("        self.check_achievements();\n");
        }
        out.push_str("        self.total_ticks = self.total_ticks.saturating_add(steps);\n    }\n\n");
    } else if ctx.tick.is_none() && !ctx.generators.is_empty() && !has_chain && !has_auto {
        out.push_str(
            "    /// Advances `steps` ticks in O(1) time via closed-form constant-rate integration.\n\
             \x20   // Mode: analytical O(1) closed-form integration (constant-rate tick detected)\n\
             \x20   #[inline(always)]\n",
        );
        let _ = writeln!(out, "    pub fn tick_many(&mut self, steps: u64, {dt_name}: f64) {{");
        let _ = writeln!(out, "        if steps == 0 || {dt_name} == 0.0 {{ return; }}");
        let _ = writeln!(
            out,
            "        let total_dt = BigNum::from_f64(steps as f64).mul(BigNum::from_f64({dt_name}));"
        );
        for (i, g) in ctx.generators.iter().enumerate() {
            if let ProdTarget::Currency(ci) = ctx.gen_produces_target(g) {
                let _ = writeln!(
                    out,
                    "        self.currencies[{ci}] = self.currencies[{ci}].add(self.gen_output({i}).mul(total_dt));"
                );
            }
        }
        if !ctx.softcaps.is_empty() {
            out.push_str("        self.apply_softcaps();\n");
        }
        if !ctx.milestones.is_empty() {
            out.push_str("        self.check_milestones();\n");
        }
        if has_ach {
            out.push_str("        self.check_achievements();\n");
        }
        out.push_str("        self.total_ticks = self.total_ticks.saturating_add(steps);\n    }\n\n");
    } else {
        let reason = if has_auto {
            "autobuyer timer dependency detected"
        } else if has_chain {
            "generator chain dependency detected"
        } else {
            "feedback dependency detected"
        };
        let _ = writeln!(
            out,
            "    /// Advances `steps` ticks via a 4x unrolled batch loop.\n\
             \x20   // Mode: 4x unrolled batch loop ({reason})\n\
             \x20   pub fn tick_many(&mut self, steps: u64, dt: f64) {{\n\
             \x20       let mut i = 0u64;\n\
             \x20       let chunks = steps / 4;\n\
             \x20       for _ in 0..chunks {{\n\
             \x20           self.tick(dt); self.tick(dt); self.tick(dt); self.tick(dt);\n\
             \x20           i += 4;\n\
             \x20       }}\n\
             \x20       while i < steps {{ self.tick(dt); i += 1; }}\n\
             \x20   }}\n"
        );
    }

    out.push_str(
        "    #[inline(always)]\n\
         \x20   pub fn run_ticks(&mut self, steps: usize, dt: f64) {\n\
         \x20       self.tick_many(steps as u64, dt);\n\
         \x20   }\n\n",
    );

    // Versioned zero-allocation snapshot: 16-byte header [magic:4][version:u32][schema_hash:u64] + SoA payload.
    let n_auto = ctx.autobuyers.len();
    let snap_bytes = 16 // magic + version + schema_hash
        + n_cur * 16
        + n_gen * 24
        + if has_chain { n_gen * 8 } else { 0 }
        + n_upg * 8
        + 8 // milestones_unlocked
        + if has_ach { 8 } else { 0 }
        + 24 // total_ticks + total_prestiges + last_saved_unix_secs
        + if has_auto { 8 + n_auto * 8 } else { 0 }
        + if has_ch { 12 } else { 0 };
    let _ = writeln!(out, "    pub const SNAPSHOT_HEADER_BYTES: usize = 16;");
    let _ = writeln!(out, "    pub const SNAPSHOT_BYTES: usize = {snap_bytes};");
    out.push_str(
        "    pub fn save_snapshot(&self) -> [u8; Self::SNAPSHOT_BYTES] {\n\
         \x20       self.save_snapshot_at(unix_secs_now())\n\
         \x20   }\n\n\
         \x20   pub fn save_snapshot_at(&self, unix_secs: u64) -> [u8; Self::SNAPSHOT_BYTES] {\n\
         \x20       let mut buf = [0u8; Self::SNAPSHOT_BYTES];\n\
         \x20       let mut o = 0usize;\n\
         \x20       buf[o..o + 4].copy_from_slice(&SAVE_MAGIC); o += 4;\n\
         \x20       buf[o..o + 4].copy_from_slice(&SAVE_VERSION.to_le_bytes()); o += 4;\n\
         \x20       buf[o..o + 8].copy_from_slice(&SCHEMA_HASH.to_le_bytes()); o += 8;\n\
         \x20       for c in &self.currencies {\n\
         \x20           buf[o..o + 8].copy_from_slice(&c.m.to_le_bytes()); o += 8;\n\
         \x20           buf[o..o + 8].copy_from_slice(&c.e.to_le_bytes()); o += 8;\n\
         \x20       }\n\
         \x20       for &n in &self.gen_owned {\n\
         \x20           buf[o..o + 8].copy_from_slice(&n.to_le_bytes()); o += 8;\n\
         \x20       }\n\
         \x20       for r in &self.gen_rate_mult {\n\
         \x20           buf[o..o + 8].copy_from_slice(&r.m.to_le_bytes()); o += 8;\n\
         \x20           buf[o..o + 8].copy_from_slice(&r.e.to_le_bytes()); o += 8;\n\
         \x20       }\n",
    );
    if has_chain {
        out.push_str(
            "        for &f in &self.gen_frac {\n\
             \x20           buf[o..o + 8].copy_from_slice(&f.to_le_bytes()); o += 8;\n\
             \x20       }\n",
        );
    }
    out.push_str(
        "        for &lv in &self.upg_level {\n\
         \x20           buf[o..o + 8].copy_from_slice(&lv.to_le_bytes()); o += 8;\n\
         \x20       }\n\
         \x20       buf[o..o + 8].copy_from_slice(&self.milestones_unlocked.to_le_bytes()); o += 8;\n",
    );
    if has_ach {
        out.push_str("        buf[o..o + 8].copy_from_slice(&self.achievements_unlocked.to_le_bytes()); o += 8;\n");
    }
    out.push_str(
        "        buf[o..o + 8].copy_from_slice(&self.total_ticks.to_le_bytes()); o += 8;\n\
         \x20       buf[o..o + 8].copy_from_slice(&self.total_prestiges.to_le_bytes()); o += 8;\n\
         \x20       buf[o..o + 8].copy_from_slice(&unix_secs.to_le_bytes()); o += 8;\n",
    );
    if has_auto {
        out.push_str(
            "        buf[o..o + 8].copy_from_slice(&self.autobuyer_enabled.to_le_bytes()); o += 8;\n\
             \x20       for &t in &self.autobuyer_timers {\n\
             \x20           buf[o..o + 8].copy_from_slice(&t.to_le_bytes()); o += 8;\n\
             \x20       }\n",
        );
    }
    if has_ch {
        out.push_str(
            "        buf[o..o + 4].copy_from_slice(&self.active_challenge.to_le_bytes()); o += 4;\n\
             \x20       buf[o..o + 8].copy_from_slice(&self.challenges_completed.to_le_bytes());\n",
        );
    }
    out.push_str(
        "        buf\n\
         \x20   }\n\n\
         \x20   /// Validates magic bytes, save format version, and schema hash before restoring state.\n\
         \x20   pub fn load_snapshot(&mut self, buf: &[u8; Self::SNAPSHOT_BYTES]) -> bool {\n\
         \x20       let mut b4 = [0u8; 4];\n\
         \x20       let mut b8 = [0u8; 8];\n\
         \x20       if buf[0..4] != SAVE_MAGIC { return false; }\n\
         \x20       b4.copy_from_slice(&buf[4..8]);\n\
         \x20       if u32::from_le_bytes(b4) != SAVE_VERSION { return false; }\n\
         \x20       b8.copy_from_slice(&buf[8..16]);\n\
         \x20       if u64::from_le_bytes(b8) != SCHEMA_HASH { return false; }\n\
         \x20       let mut o = 16usize;\n\
         \x20       for c in &mut self.currencies {\n\
         \x20           b8.copy_from_slice(&buf[o..o + 8]); c.m = f64::from_le_bytes(b8); o += 8;\n\
         \x20           b8.copy_from_slice(&buf[o..o + 8]); c.e = i64::from_le_bytes(b8); o += 8;\n\
         \x20       }\n\
         \x20       for n in &mut self.gen_owned {\n\
         \x20           b8.copy_from_slice(&buf[o..o + 8]); *n = u64::from_le_bytes(b8); o += 8;\n\
         \x20       }\n\
         \x20       for r in &mut self.gen_rate_mult {\n\
         \x20           b8.copy_from_slice(&buf[o..o + 8]); r.m = f64::from_le_bytes(b8); o += 8;\n\
         \x20           b8.copy_from_slice(&buf[o..o + 8]); r.e = i64::from_le_bytes(b8); o += 8;\n\
         \x20       }\n",
    );
    if has_chain {
        out.push_str(
            "        for f in &mut self.gen_frac {\n\
             \x20           b8.copy_from_slice(&buf[o..o + 8]); *f = f64::from_le_bytes(b8); o += 8;\n\
             \x20       }\n",
        );
    }
    out.push_str(
        "        for lv in &mut self.upg_level {\n\
         \x20           b8.copy_from_slice(&buf[o..o + 8]); *lv = u64::from_le_bytes(b8); o += 8;\n\
         \x20       }\n\
         \x20       b8.copy_from_slice(&buf[o..o + 8]); self.milestones_unlocked = u64::from_le_bytes(b8); o += 8;\n",
    );
    if has_ach {
        out.push_str("        b8.copy_from_slice(&buf[o..o + 8]); self.achievements_unlocked = u64::from_le_bytes(b8); o += 8;\n");
    }
    out.push_str(
        "        b8.copy_from_slice(&buf[o..o + 8]); self.total_ticks = u64::from_le_bytes(b8); o += 8;\n\
         \x20       b8.copy_from_slice(&buf[o..o + 8]); self.total_prestiges = u64::from_le_bytes(b8); o += 8;\n\
         \x20       b8.copy_from_slice(&buf[o..o + 8]); self.last_saved_unix_secs = u64::from_le_bytes(b8); o += 8;\n",
    );
    if has_auto {
        out.push_str(
            "        b8.copy_from_slice(&buf[o..o + 8]); self.autobuyer_enabled = u64::from_le_bytes(b8); o += 8;\n\
             \x20       for t in &mut self.autobuyer_timers {\n\
             \x20           b8.copy_from_slice(&buf[o..o + 8]); *t = f64::from_le_bytes(b8); o += 8;\n\
             \x20       }\n",
        );
    }
    if has_ch {
        out.push_str(
            "        b4.copy_from_slice(&buf[o..o + 4]); self.active_challenge = i32::from_le_bytes(b4); o += 4;\n\
             \x20       b8.copy_from_slice(&buf[o..o + 8]); self.challenges_completed = u64::from_le_bytes(b8);\n",
        );
    }
    out.push_str(
        "        self.recalc_all();\n\
         \x20       true\n\
         \x20   }\n\n\
         \x20   /// Validates schema compatibility, loads the snapshot, and applies `tick_many` for elapsed offline seconds.\n\
         \x20   pub fn load_snapshot_with_offline(&mut self, buf: &[u8; Self::SNAPSHOT_BYTES], now_unix_secs: u64) -> Option<(u64, u64)> {\n\
         \x20       if !self.load_snapshot(buf) { return None; }\n\
         \x20       Some(self.apply_offline_catchup(now_unix_secs))\n\
         \x20   }\n\n\
         \x20   /// Applies O(1) offline catch-up from `self.last_saved_unix_secs` to `now_unix_secs`.\n\
         \x20   pub fn apply_offline_catchup(&mut self, now_unix_secs: u64) -> (u64, u64) {\n\
         \x20       let elapsed_secs = now_unix_secs.saturating_sub(self.last_saved_unix_secs);\n\
         \x20       let steps = (elapsed_secs as f64 / 0.016) as u64;\n\
         \x20       if steps > 0 {\n\
         \x20           self.tick_many(steps, 0.016);\n\
         \x20       }\n\
         \x20       self.last_saved_unix_secs = now_unix_secs;\n\
         \x20       (elapsed_secs, steps)\n\
         \x20   }\n\
         }\n",
    );

    if let Some((path, _)) = ctx.saves.first() {
        let _ = writeln!(out, "\n// Declared snapshot target: {}", emit_rust_str_literal(path));
    }

    out
}

fn emit_stmt(
    out: &mut String,
    stmt: &Stmt<'_>,
    ctx: &CodegenCtx<'_>,
    dt_name: Option<&str>,
    locals: &[&str],
    indent: usize,
    ret_is_f64: bool,
) {
    let pad = "    ".repeat(indent);
    match stmt {
        Stmt::Assign(a) => {
            let _ = writeln!(out, "{pad}{}", emit_assign(a, ctx, None, dt_name, locals));
        }
        Stmt::Return(e) => {
            let expr_s = emit_expr(e, ctx, None, dt_name, locals);
            if ret_is_f64 {
                let _ = writeln!(out, "{pad}return ({expr_s}).to_f64();");
            } else {
                let _ = writeln!(out, "{pad}return {expr_s};");
            }
        }
        Stmt::If(i) => {
            let cond = emit_expr(&i.condition, ctx, None, dt_name, locals);
            let _ = writeln!(out, "{pad}if {cond} {{");
            for s in &i.then_branch {
                emit_stmt(out, s, ctx, dt_name, locals, indent + 1, ret_is_f64);
            }
            if let Some(el) = &i.else_branch {
                let _ = writeln!(out, "{pad}}} else {{");
                for s in el {
                    emit_stmt(out, s, ctx, dt_name, locals, indent + 1, ret_is_f64);
                }
            }
            let _ = writeln!(out, "{pad}}}");
        }
        Stmt::Save(s) => {
            let _ = writeln!(
                out,
                "{pad}let _snap = self.save_snapshot(); // {}",
                emit_rust_str_literal(s.path)
            );
        }
        Stmt::Load(s) => {
            let _ = writeln!(
                out,
                "{pad}// load snapshot from {}",
                emit_rust_str_literal(s.path)
            );
        }
        Stmt::Expr(e) => {
            let _ = writeln!(
                out,
                "{pad}let _ = {};",
                emit_expr(e, ctx, None, dt_name, locals)
            );
        }
    }
}

fn emit_lvalue(lv: &LValue<'_>, ctx: &CodegenCtx<'_>) -> String {
    if lv.fields.len() == 1 && lv.fields[0] == "rate" {
        if let Some(gi) = ctx.gen_idx(lv.root) {
            return format!("self.gen_rate_mult[{gi}]");
        }
    }
    if let Some(ci) = ctx.cur_idx(lv.root) {
        return format!("self.currencies[{ci}]");
    }
    if lv.fields.is_empty() {
        lv.root.to_string()
    } else {
        format!("{}.{}", lv.root, lv.fields.join("."))
    }
}

fn emit_assign(
    a: &AssignStmt<'_>,
    ctx: &CodegenCtx<'_>,
    owned_expr: Option<&str>,
    dt_name: Option<&str>,
    locals: &[&str],
) -> String {
    let rhs = emit_expr(&a.value, ctx, owned_expr, dt_name, locals);
    if a.target.fields.is_empty() {
        if let Some(gi) = ctx.gen_idx(a.target.root) {
            if a.op == AssignOp::AddAssign {
                return format!("self.add_gen_owned({gi}, {rhs});");
            }
        }
    }
    let target = emit_lvalue(&a.target, ctx);
    match a.op {
        AssignOp::Assign => format!("{target} = {rhs};"),
        AssignOp::AddAssign => format!("{target} = {target}.add({rhs});"),
        AssignOp::SubAssign => format!("{target} = {target}.sub({rhs});"),
        AssignOp::MulAssign => format!("{target} = {target}.mul({rhs});"),
        AssignOp::DivAssign => format!("{target} = {target}.div({rhs});"),
    }
}

fn emit_expr(
    expr: &Expr<'_>,
    ctx: &CodegenCtx<'_>,
    owned_expr: Option<&str>,
    dt_name: Option<&str>,
    locals: &[&str],
) -> String {
    match &expr.kind {
        ExprKind::Number(n) => {
            format!("BigNum {{ m: {:?}_f64, e: {} }}", n.mantissa, n.exponent)
        }
        ExprKind::Bool(b) => {
            if *b {
                "true".to_string()
            } else {
                "false".to_string()
            }
        }
        ExprKind::Ident(name) => {
            if locals.contains(name) {
                return (*name).to_string();
            }
            if *name == "owned" {
                if let Some(oe) = owned_expr {
                    return format!("BigNum::from_f64({oe} as f64)");
                }
            }
            if dt_name == Some(*name) {
                return format!("BigNum::from_f64({name})");
            }
            if *name == "total_ticks" {
                return "BigNum::from_f64(self.total_ticks as f64)".to_string();
            }
            if *name == "total_prestiges" {
                return "BigNum::from_f64(self.total_prestiges as f64)".to_string();
            }
            if let Some(ci) = ctx.cur_idx(name) {
                return format!("self.currencies[{ci}]");
            }
            (*name).to_string()
        }
        ExprKind::BuyMax(gen_name) => {
            let gi = ctx.gen_idx(gen_name).unwrap_or(0);
            format!("BigNum::from_f64(self.buy_max_gen({gi}) as f64)")
        }
        ExprKind::BuyN { generator, count } => {
            let gi = ctx.gen_idx(generator).unwrap_or(0);
            let cnt = emit_expr(count, ctx, owned_expr, dt_name, locals);
            format!("BigNum::from_f64(self.buy_n_gen({gi}, ({cnt}).to_f64().max(0.0) as u64) as f64)")
        }
        ExprKind::Softcap { value, start, power } => {
            let v = emit_expr(value, ctx, owned_expr, dt_name, locals);
            let s = emit_expr(start, ctx, owned_expr, dt_name, locals);
            let p = emit_expr(power, ctx, owned_expr, dt_name, locals);
            format!("({v}).softcap({s}, {p})")
        }
        ExprKind::Member { object, field } => {
            if let ExprKind::Ident(obj_name) = object.kind {
                if let Some(gi) = ctx.gen_idx(obj_name) {
                    if *field == "rate" {
                        return format!("self.gen_rate({gi})");
                    }
                    if *field == "cost" {
                        return format!("self.gen_cost({gi})");
                    }
                    if *field == "owned" {
                        return format!("BigNum::from_f64(self.gen_owned[{gi}] as f64)");
                    }
                }
            }
            format!(
                "{}.{field}",
                emit_expr(object, ctx, owned_expr, dt_name, locals)
            )
        }
        ExprKind::Call { callee, args } => {
            if let ExprKind::Ident(fn_name) = callee.kind {
                match fn_name {
                    "floor" | "ceil" | "sqrt" | "log10" | "ln" | "exp10" => {
                        if let Some(arg) = args.first() {
                            return format!(
                                "{}.{fn_name}()",
                                emit_expr(arg, ctx, owned_expr, dt_name, locals)
                            );
                        }
                    }
                    "min" | "max" if args.len() >= 2 => {
                        let a = emit_expr(&args[0], ctx, owned_expr, dt_name, locals);
                        let b = emit_expr(&args[1], ctx, owned_expr, dt_name, locals);
                        return format!("BigNum::{fn_name}({a}, {b})");
                    }
                    "clamp" | "lerp" if args.len() >= 3 => {
                        let a = emit_expr(&args[0], ctx, owned_expr, dt_name, locals);
                        let b = emit_expr(&args[1], ctx, owned_expr, dt_name, locals);
                        let c = emit_expr(&args[2], ctx, owned_expr, dt_name, locals);
                        return format!("BigNum::{fn_name}({a}, {b}, {c})");
                    }
                    _ => {}
                }
                if let Some(fdecl) = ctx.fn_decl(fn_name) {
                    let args_s: Vec<_> = args
                        .iter()
                        .enumerate()
                        .map(|(idx, a)| {
                            let raw = emit_expr(a, ctx, owned_expr, dt_name, locals);
                            if fdecl.params.get(idx).and_then(|p| p.ty) == Some(TypeName::F64) {
                                format!("({raw}).to_f64()")
                            } else {
                                raw
                            }
                        })
                        .collect();
                    let call = format!("{fn_name}({})", args_s.join(", "));
                    if fdecl.ret_ty == Some(TypeName::F64) {
                        return format!("BigNum::from_f64({call})");
                    }
                    return call;
                }
            }
            if let ExprKind::Member { object, field } = &callee.kind {
                if let ExprKind::Ident(obj_name) = object.kind {
                    if let Some(gi) = ctx.gen_idx(obj_name) {
                        if *field == "output" {
                            return format!("self.gen_output({gi})");
                        }
                    }
                }
            }
            let callee_s = emit_expr(callee, ctx, owned_expr, dt_name, locals);
            let args_s: Vec<_> = args
                .iter()
                .map(|a| emit_expr(a, ctx, owned_expr, dt_name, locals))
                .collect();
            format!("{callee_s}({})", args_s.join(", "))
        }
        ExprKind::Unary { op, operand } => {
            let inner = emit_expr(operand, ctx, owned_expr, dt_name, locals);
            match op {
                UnaryOp::Neg => format!("BigNum::ZERO.sub({inner})"),
                UnaryOp::Not => format!("(!{inner})"),
            }
        }
        ExprKind::Binary { op, lhs, rhs } => {
            let l = emit_expr(lhs, ctx, owned_expr, dt_name, locals);
            let r = emit_expr(rhs, ctx, owned_expr, dt_name, locals);
            match op {
                BinaryOp::Add => format!("{l}.add({r})"),
                BinaryOp::Sub => format!("{l}.sub({r})"),
                BinaryOp::Mul => format!("{l}.mul({r})"),
                BinaryOp::Div => format!("{l}.div({r})"),
                BinaryOp::Pow => format!("{l}.pow({r})"),
                BinaryOp::Gt => {
                    if matches!(lhs.kind, ExprKind::Ident(n) if dt_name == Some(n)) {
                        format!(
                            "({} > {})",
                            dt_name.unwrap_or("dt"),
                            scalar_or_f64(rhs, dt_name)
                        )
                    } else {
                        format!("{l}.gt({r})")
                    }
                }
                BinaryOp::GtEq => format!("{l}.ge({r})"),
                BinaryOp::Lt => format!("{l}.lt({r})"),
                BinaryOp::LtEq => format!("{l}.le({r})"),
                BinaryOp::Eq => format!("{l}.eq_val({r})"),
                BinaryOp::NotEq => format!("(!{l}.eq_val({r}))"),
                BinaryOp::And => format!("({l} && {r})"),
                BinaryOp::Or => format!("({l} || {r})"),
            }
        }
    }
}

fn scalar_or_f64(rhs: &Expr<'_>, dt_name: Option<&str>) -> String {
    match &rhs.kind {
        ExprKind::Number(n) => {
            let v = if n.exponent >= 0 && n.exponent <= 308 {
                n.mantissa * crate::bignum::pow10_pos_u32(n.exponent as u32)
            } else if n.exponent < 0 && n.exponent >= -16 {
                n.mantissa * crate::bignum::POW10_NEG[(-n.exponent) as usize]
            } else {
                0.0
            };
            format!("{v}_f64")
        }
        ExprKind::Ident(n) if dt_name == Some(*n) => (*n).to_string(),
        _ => "0.0".to_string(),
    }
}
