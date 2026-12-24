//! Abstract Syntax Tree (AST) for Inzemal (`.inz`).
//!
//! Every identifier and string literal borrows directly from the source buffer
//! via lifetime `'src` so lexing and parsing perform zero string allocations.

use crate::bignum::BigNum;
use crate::lexer::Span;

/// Root AST node for a single `.inz` compilation unit.
#[derive(Clone, Debug, PartialEq)]
pub struct Program<'src> {
    pub items: Vec<Item<'src>>,
}

/// Top-level declaration or persistence directive.
#[derive(Clone, Debug, PartialEq)]
pub enum Item<'src> {
    Currency(CurrencyDecl<'src>),
    Fn(FnDecl<'src>),
    Generator(GeneratorDecl<'src>),
    Upgrade(UpgradeDecl<'src>),
    Softcap(SoftcapDecl<'src>),
    Milestone(MilestoneDecl<'src>),
    Achievement(AchievementDecl<'src>),
    Autobuyer(AutobuyerDecl<'src>),
    Challenge(ChallengeDecl<'src>),
    Prestige(PrestigeDecl<'src>),
    Tick(TickDecl<'src>),
    Save(PersistStmt<'src>),
    Load(PersistStmt<'src>),
}

impl<'src> Item<'src> {
    pub fn span(&self) -> Span {
        match self {
            Self::Currency(d) => d.span,
            Self::Fn(d) => d.span,
            Self::Generator(d) => d.span,
            Self::Upgrade(d) => d.span,
            Self::Softcap(d) => d.span,
            Self::Milestone(d) => d.span,
            Self::Achievement(d) => d.span,
            Self::Autobuyer(d) => d.span,
            Self::Challenge(d) => d.span,
            Self::Prestige(d) => d.span,
            Self::Tick(d) => d.span,
            Self::Save(d) | Self::Load(d) => d.span,
        }
    }
}

/// Built-in primitive value types in Inzemal.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TypeName {
    BigNum,
    F64,
    I64,
    U64,
    Bool,
}

/// `currency gold: bignum = 0`
#[derive(Clone, Debug, PartialEq)]
pub struct CurrencyDecl<'src> {
    pub name: &'src str,
    pub ty: Option<TypeName>,
    pub init: Expr<'src>,
    pub span: Span,
}

/// `fn prestige_formula(x: bignum) -> bignum { return floor((x / 1e500) ^ 0.5) }`
#[derive(Clone, Debug, PartialEq)]
pub struct FnDecl<'src> {
    pub name: &'src str,
    pub params: Vec<FnParam<'src>>,
    pub ret_ty: Option<TypeName>,
    pub body: Vec<Stmt<'src>>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FnParam<'src> {
    pub name: &'src str,
    pub ty: Option<TypeName>,
    pub span: Span,
}

/// `generator miner { cost: ..., rate: ..., currency: gold, cost_currency: gold, produces: gold, unlock: ... }`
#[derive(Clone, Debug, PartialEq)]
pub struct GeneratorDecl<'src> {
    pub name: &'src str,
    pub cost: Option<Expr<'src>>,
    pub rate: Option<Expr<'src>>,
    pub currency: Option<&'src str>,
    pub cost_currency: Option<&'src str>,
    pub produces: Option<&'src str>,
    pub unlock: Option<Expr<'src>>,
    pub tab: Option<&'src str>,
    pub span: Span,
}

/// `upgrade steel_bits { cost: 250 gold, max_level: 10, cost_scale: 2.0, unlock: ..., effect: miner.rate *= 2.0 }`
#[derive(Clone, Debug, PartialEq)]
pub struct UpgradeDecl<'src> {
    pub name: &'src str,
    pub cost: Option<UpgradeCost<'src>>,
    pub max_level: Option<u64>,
    pub cost_scale: Option<Expr<'src>>,
    pub unlock: Option<Expr<'src>>,
    pub effect: Option<AssignStmt<'src>>,
    pub tab: Option<&'src str>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UpgradeCost<'src> {
    pub amount: Expr<'src>,
    pub currency: Option<&'src str>,
    pub span: Span,
}

/// `softcap gold_cap { target: gold, starts_at: 1e100, power: 0.5 }`
#[derive(Clone, Debug, PartialEq)]
pub struct SoftcapDecl<'src> {
    pub name: &'src str,
    pub target: Option<&'src str>,
    pub starts_at: Option<Expr<'src>>,
    pub power: Option<Expr<'src>>,
    pub span: Span,
}

/// `milestone first_billion { requires: gold >= 1e9, effect: miner.rate *= 3.0 }`
#[derive(Clone, Debug, PartialEq)]
pub struct MilestoneDecl<'src> {
    pub name: &'src str,
    pub requires: Option<Expr<'src>>,
    pub effect: Option<AssignStmt<'src>>,
    pub span: Span,
}

/// `achievement first_prestige { requires: total_prestiges >= 1, effect: miner.rate *= 1.5 }`
#[derive(Clone, Debug, PartialEq)]
pub struct AchievementDecl<'src> {
    pub name: &'src str,
    pub requires: Option<Expr<'src>>,
    pub effect: Option<AssignStmt<'src>>,
    pub span: Span,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AutobuyerMode {
    Single,
    Max,
}

/// `autobuyer auto_miner { target: miner, interval: 0.1, mode: max, unlocked_by: first_billion }`
#[derive(Clone, Debug, PartialEq)]
pub struct AutobuyerDecl<'src> {
    pub name: &'src str,
    pub target: Option<&'src str>,
    pub interval: Option<f64>,
    pub mode: AutobuyerMode,
    pub unlocked_by: Option<&'src str>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ChallengeHandicap<'src> {
    DisableUpgrades,
    RatePow(Expr<'src>),
}

/// `challenge slow_dims { goal: antimatter >= 1e18, handicap: rate_pow: 0.5, reward: dim1.rate *= 10.0 }`
#[derive(Clone, Debug, PartialEq)]
pub struct ChallengeDecl<'src> {
    pub name: &'src str,
    pub goal: Option<Expr<'src>>,
    pub handicap: Option<ChallengeHandicap<'src>>,
    pub reward: Option<AssignStmt<'src>>,
    pub span: Span,
}

/// `prestige ascend { requires: ..., unlock: ..., gain: ..., reset: [...], recalc: ... }`
#[derive(Clone, Debug, PartialEq)]
pub struct PrestigeDecl<'src> {
    pub name: &'src str,
    pub requires: Option<Expr<'src>>,
    pub unlock: Option<Expr<'src>>,
    pub gain: Option<AssignStmt<'src>>,
    pub reset: Vec<&'src str>,
    pub recalc: Option<AssignStmt<'src>>,
    pub tab: Option<&'src str>,
    pub span: Span,
}

/// `tick(dt: f64) { ... }`
#[derive(Clone, Debug, PartialEq)]
pub struct TickDecl<'src> {
    pub dt_name: &'src str,
    pub dt_ty: Option<TypeName>,
    pub body: Vec<Stmt<'src>>,
    pub span: Span,
}

/// `save "slot0.bin" [gold, shards]` or `load "slot0.bin" [gold, shards]`
#[derive(Clone, Debug, PartialEq)]
pub struct PersistStmt<'src> {
    pub path: &'src str,
    pub items: Vec<&'src str>,
    pub span: Span,
}

/// Statement inside a `tick` block, `fn` body, or conditional branch.
#[derive(Clone, Debug, PartialEq)]
pub enum Stmt<'src> {
    Assign(AssignStmt<'src>),
    If(IfStmt<'src>),
    Return(Expr<'src>),
    Save(PersistStmt<'src>),
    Load(PersistStmt<'src>),
    Expr(Expr<'src>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct IfStmt<'src> {
    pub condition: Expr<'src>,
    pub then_branch: Vec<Stmt<'src>>,
    pub else_branch: Option<Vec<Stmt<'src>>>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AssignStmt<'src> {
    pub target: LValue<'src>,
    pub op: AssignOp,
    pub value: Expr<'src>,
    pub span: Span,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AssignOp {
    Assign,
    AddAssign,
    SubAssign,
    MulAssign,
    DivAssign,
}

/// Assignable path such as `gold` or `miner.rate`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LValue<'src> {
    pub root: &'src str,
    pub fields: Vec<&'src str>,
    pub span: Span,
}

/// Expression node with exact source span.
#[derive(Clone, Debug, PartialEq)]
pub struct Expr<'src> {
    pub kind: ExprKind<'src>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ExprKind<'src> {
    Number(BigNum),
    Bool(bool),
    Ident(&'src str),
    BuyMax(&'src str),
    BuyN {
        generator: &'src str,
        count: Box<Expr<'src>>,
    },
    Softcap {
        value: Box<Expr<'src>>,
        start: Box<Expr<'src>>,
        power: Box<Expr<'src>>,
    },
    Member {
        object: Box<Expr<'src>>,
        field: &'src str,
    },
    Call {
        callee: Box<Expr<'src>>,
        args: Vec<Expr<'src>>,
    },
    Unary {
        op: UnaryOp,
        operand: Box<Expr<'src>>,
    },
    Binary {
        op: BinaryOp,
        lhs: Box<Expr<'src>>,
        rhs: Box<Expr<'src>>,
    },
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Not,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BinaryOp {
    Or,
    And,
    Eq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    Add,
    Sub,
    Mul,
    Div,
    Pow,
}
