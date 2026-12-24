//! `inzemal-core` — Step 1 frontend for the Inzemal incremental-game DSL.
//!
//! Provides:
//! - [`bignum::BigNum`]: Unboxed 16-byte `(mantissa: f64, exponent: i64)` stack value.
//! - [`lexer::Lexer`]: Zero-allocation streaming lexer over `&'src str`.
//! - [`ast`]: Borrowed AST nodes referencing slices of the original source buffer.
//! - [`parser`]: Recursive-descent + Pratt parser with multi-error recovery.

pub mod ast;
pub mod bignum;
pub mod codegen;
pub mod gui;
pub mod lexer;
pub mod parser;
pub mod web;

pub use ast::Program;
pub use bignum::{BigNum, Notation};
pub use codegen::generate_rust;
pub use gui::{generate_gui_cargo_toml, generate_gui_rust};
pub use lexer::{LexError, Lexer, Span, Token, TokenKind};
pub use parser::{parse, ParseError, ParseOutput, Parser};
pub use web::generate_web_html;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::{BinaryOp, ExprKind, Item, Stmt, TypeName};

    const MINI_GAME: &str = include_str!("../examples/mini_game.inz");

    #[test]
    fn stack_type_sizes_are_pinned() {
        assert_eq!(core::mem::size_of::<BigNum>(), 16);
        assert_eq!(core::mem::size_of::<Span>(), 16);
    }

    #[test]
    fn bignum_parses_beyond_f64_max_without_overflow() {
        let a = BigNum::parse_str("1e500").unwrap();
        assert_eq!(a.mantissa, 1.0);
        assert_eq!(a.exponent, 500);

        let b = BigNum::parse_str("2.5e900000").unwrap();
        assert_eq!(b.mantissa, 2.5);
        assert_eq!(b.exponent, 900_000);

        let c = BigNum::parse_str("0.0005e-10").unwrap();
        assert!((c.mantissa - 5.0).abs() < 1e-12);
        assert_eq!(c.exponent, -14);

        let d = BigNum::parse_str("1_000_000").unwrap();
        assert_eq!(d.mantissa, 1.0);
        assert_eq!(d.exponent, 6);

        let z = BigNum::parse_str("0.000").unwrap();
        assert_eq!(z, BigNum::ZERO);
    }

    #[test]
    fn lexer_handles_nested_comments_and_spans() {
        let src = "/* outer /* inner */ still outer */ currency gold: bignum = 1e500 // tail";
        let tokens: Vec<_> = Lexer::new(src).collect::<Result<_, _>>().unwrap();
        assert_eq!(tokens.len(), 6);
        assert_eq!(tokens[0].kind, TokenKind::KwCurrency);
        assert_eq!(tokens[1].kind, TokenKind::Ident("gold"));
        assert_eq!(tokens[5].span.slice(src), "1e500");
    }

    #[test]
    fn parses_canonical_mini_game_cleanly() {
        assert_eq!(MINI_GAME.lines().count(), 25);
        let out = parse(MINI_GAME);
        assert!(out.errors.is_empty(), "unexpected errors: {:?}", out.errors);
        assert_eq!(out.program.items.len(), 9);

        match &out.program.items[0] {
            Item::Currency(c) => {
                assert_eq!(c.name, "gold");
                assert_eq!(c.ty, Some(TypeName::BigNum));
            }
            other => panic!("expected currency gold, got {other:?}"),
        }

        match &out.program.items[3] {
            Item::Generator(g) => {
                assert_eq!(g.name, "miner");
                assert_eq!(g.currency, Some("gold"));
                // Verify `10 * 1.15 ^ owned` parses as `10 * (1.15 ^ owned)`.
                let cost = g.cost.as_ref().unwrap();
                match &cost.kind {
                    ExprKind::Binary { op, rhs, .. } => {
                        assert_eq!(*op, BinaryOp::Mul);
                        assert!(matches!(
                            rhs.kind,
                            ExprKind::Binary {
                                op: BinaryOp::Pow,
                                ..
                            }
                        ));
                    }
                    other => panic!("expected Mul root in miner.cost, got {other:?}"),
                }
            }
            other => panic!("expected generator miner, got {other:?}"),
        }

        match &out.program.items[7] {
            Item::Tick(t) => {
                assert_eq!(t.dt_name, "dt");
                assert_eq!(t.dt_ty, Some(TypeName::F64));
                assert_eq!(t.body.len(), 1);
                assert!(matches!(t.body[0], Stmt::Assign(_)));
            }
            other => panic!("expected tick declaration, got {other:?}"),
        }

        match &out.program.items[8] {
            Item::Save(s) => {
                assert_eq!(s.path, "slot0.bin");
                assert_eq!(s.items.len(), 6);
            }
            other => panic!("expected save directive, got {other:?}"),
        }
    }

    #[test]
    fn pow_is_right_associative() {
        let out = parse("currency x = 2 ^ 3 ^ 2");
        assert!(out.errors.is_empty());
        let Item::Currency(c) = &out.program.items[0] else {
            panic!("expected currency");
        };
        let ExprKind::Binary {
            op: BinaryOp::Pow,
            rhs,
            ..
        } = &c.init.kind
        else {
            panic!("expected outer Pow");
        };
        assert!(matches!(
            rhs.kind,
            ExprKind::Binary {
                op: BinaryOp::Pow,
                ..
            }
        ));
    }

    #[test]
    fn parser_recovers_and_reports_multiple_errors() {
        let src = r#"
currency bad: bignum =
generator miner {
    cost: 10 *
    currency: gold
}
load "slot0.bin" [gold]
"#;
        let out = parse(src);
        assert!(out.errors.len() >= 2, "expected multiple errors, got {:?}", out.errors);
        assert!(
            out.program.items.iter().any(|i| matches!(i, Item::Load(_))),
            "parser should recover and still parse trailing load directive"
        );
    }

    #[test]
    fn parses_if_else_and_load_inside_tick() {
        let src = r#"
tick(dt: f64) {
    if dt > 0 {
        gold += 1 * dt
    } else {
        load "slot0.bin" [gold]
    }
}
"#;
        let out = parse(src);
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        let Item::Tick(t) = &out.program.items[0] else {
            panic!("expected tick");
        };
        assert!(matches!(t.body[0], Stmt::If(_)));
    }

    #[test]
    fn generates_soa_rust_for_mini_game() {
        let out = parse(MINI_GAME);
        assert!(out.errors.is_empty());
        let rs = generate_rust(&out.program);
        assert!(rs.contains("// Generated by"));
        assert!(!rs.starts_with("//!"));
        assert!(rs.contains("pub struct BigNum"));
        assert!(rs.contains("pub m: f64"));
        assert!(rs.contains("pub e: i64"));
        assert!(rs.contains("pub struct GameState"));
        assert!(rs.contains("pub gen_owned: [u64; N_GENERATORS]"));
        assert!(rs.contains("pub fn prestige_ascend(&mut self)"));
        assert!(rs.contains("pub fn save_snapshot(&self)"));
        assert!(rs.contains("pub fn tick_many(&mut self, steps: u64, dt: f64)"));
        assert!(rs.contains("Mode: analytical O(1) closed-form integration"));
        assert!(rs.contains("POW10_NEG"));
        assert!(rs.contains("to_bits()"));
        assert!(rs.contains("e: 500"));
    }

    #[test]
    fn bignum_ieee754_fast_norm_edge_cases() {
        assert_eq!(BigNum::normalized(0.0, 42).unwrap(), BigNum::ZERO);
        assert_eq!(BigNum::normalized(-0.0, -7).unwrap(), BigNum::ZERO);

        let neg = BigNum::normalized(-42.5, 0).unwrap();
        assert!((neg.mantissa - (-4.25)).abs() < 1e-12);
        assert_eq!(neg.exponent, 1);

        let small = BigNum::normalized(0.5, 0).unwrap();
        assert!((small.mantissa - 5.0).abs() < 1e-12);
        assert_eq!(small.exponent, -1);

        let max_v = BigNum::normalized(f64::MAX, 0).unwrap();
        assert!((max_v.mantissa - 1.7976931348623157).abs() < 1e-12);
        assert_eq!(max_v.exponent, 308);

        let sub = BigNum::normalized(5e-324_f64, 0).unwrap();
        assert!(sub.mantissa >= 1.0 && sub.mantissa < 10.0);
        assert_eq!(sub.exponent, -324);

        let huge = BigNum::normalized(2.5, 500).unwrap();
        assert_eq!(huge.mantissa, 2.5);
        assert_eq!(huge.exponent, 500);
    }

    #[test]
    fn tick_many_falls_back_on_feedback_loop() {
        let feedback = r#"
currency gold: bignum = 1
tick(dt: f64) {
    gold += gold * 0.01 * dt
}
"#;
        let out = parse(feedback);
        assert!(out.errors.is_empty());
        let rs = generate_rust(&out.program);
        assert!(rs.contains("Mode: 4x unrolled batch loop"));
        assert!(!rs.contains("Mode: analytical O(1)"));
    }

    #[test]
    fn tick_many_matches_repeated_tick_10k() {
        let rate = BigNum::normalized(26.0, 0).unwrap();
        let dt = BigNum::normalized(0.016, 0).unwrap();
        let step_gain = BigNum::normalized(rate.mantissa * dt.mantissa, rate.exponent + dt.exponent).unwrap();

        // Repeated 10,000-step accumulation mirroring tick(0.016) loop using POW10_NEG.
        let mut loop_total = BigNum::ZERO;
        for _ in 0..10_000u64 {
            if loop_total.mantissa == 0.0 {
                loop_total = step_gain;
            } else {
                let (hi, lo) = if loop_total.exponent >= step_gain.exponent {
                    (loop_total, step_gain)
                } else {
                    (step_gain, loop_total)
                };
                let diff = (hi.exponent - lo.exponent) as usize;
                if diff <= 16 {
                    loop_total = BigNum::normalized(
                        hi.mantissa + lo.mantissa * crate::bignum::POW10_NEG[diff],
                        hi.exponent,
                    )
                    .unwrap();
                } else {
                    loop_total = hi;
                }
            }
        }

        // Analytical O(1): rate * (steps * dt).
        let total_dt = BigNum::normalized(10_000.0 * 0.016, 0).unwrap();
        let closed = BigNum::normalized(
            rate.mantissa * total_dt.mantissa,
            rate.exponent + total_dt.exponent,
        )
        .unwrap();

        let lhs = loop_total.mantissa * 10_f64.powi(loop_total.exponent as i32);
        let rhs = closed.mantissa * 10_f64.powi(closed.exponent as i32);
        let rel_err = (lhs - rhs).abs() / rhs;
        assert!(rel_err < 1e-9, "lhs={lhs}, rhs={rhs}, rel_err={rel_err}");
    }

    #[test]
    fn incremental_full_parses_and_emits_step4_features() {
        const FULL: &str = include_str!("../examples/incremental_full.inz");
        let out = parse(FULL);
        assert!(out.errors.is_empty(), "errors: {:?}", out.errors);
        let rs = generate_rust(&out.program);
        assert!(rs.contains("#[inline(always)]\npub fn prestige_formula(x: BigNum) -> BigNum"));
        assert!(rs.contains("pub fn buy_max_gen(&mut self, idx: usize) -> u64"));
        assert!(rs.contains("pub fn apply_softcaps(&mut self)"));
        assert!(rs.contains("pub milestones_unlocked: u64"));
        assert!(rs.contains("pub fn check_milestones(&mut self)"));
        assert!(rs.contains("MS_FIRST_BILLION: u64 = 1u64 << 0"));
    }

    #[test]
    fn buy_max_geometric_matches_sequential_buys() {
        let base = 10.0_f64;
        let ratio = 1.15_f64;
        let start_balance = 5_000.0_f64;

        // Sequential single purchases.
        let mut seq_bal = start_balance;
        let mut seq_n = 0u64;
        while {
            let cost = base * ratio.powi(seq_n as i32);
            if seq_bal >= cost {
                seq_bal -= cost;
                seq_n += 1;
                true
            } else {
                false
            }
        } {}

        // Closed-form O(1) geometric formula with ±1 boundary polish.
        let r_m1 = ratio - 1.0;
        let term = start_balance * r_m1 / base;
        let mut o1_n = ((1.0 + term).log10() / ratio.log10()).floor().max(0.0) as u64;
        let sum_for = |k: u64| base * (ratio.powi(k as i32) - 1.0) / r_m1;
        while o1_n > 0 && sum_for(o1_n) > start_balance {
            o1_n -= 1;
        }
        while sum_for(o1_n + 1) <= start_balance {
            o1_n += 1;
        }
        let o1_bal = start_balance - sum_for(o1_n);

        assert_eq!(o1_n, seq_n);
        assert!((o1_bal - seq_bal).abs() < 1e-9);
    }

    #[test]
    fn dynamic_base_rate_stacks_with_persistent_modifier() {
        let out = parse(MINI_GAME);
        assert!(out.errors.is_empty());
        let rs = generate_rust(&out.program);
        assert!(rs.contains("base.mul(self.gen_rate_mult[idx])"));
        assert!(rs.contains("self.gen_rate_mult[0] = self.gen_rate_mult[0].mul(BigNum { m: 2.0_f64, e: 0 });"));
    }

    #[test]
    fn multi_level_upgrade_and_default_currency() {
        let src = r#"
currency gold: bignum = 1000
generator miner {
    cost: 10 * 1.15 ^ owned
    rate: 1.0
    currency: gold
}
upgrade sharp_picks {
    cost: 50 * 2 ^ owned
    max_level: 10
    effect: miner.rate *= 1.5
}
"#;
        let out = parse(src);
        assert!(out.errors.is_empty(), "errors: {:?}", out.errors);
        let rs = generate_rust(&out.program);
        assert!(rs.contains("pub upg_level: [u64; N_UPGRADES]"));
        assert!(rs.contains("0 => 10, // sharp_picks"));
        assert!(rs.contains("self.upg_level[idx] >= self.upg_max_level(idx)"));
        assert!(rs.contains("self.upg_level[0] = self.upg_level[0].saturating_add(1);"));

        // Missing currency diagnostic when omitting currency identifier with no declared currency.
        let bad = parse("upgrade orphan { cost: 500 }");
        assert!(!bad.errors.is_empty(), "expected diagnostic for missing currency");
    }

    #[test]
    fn recalc_all_called_on_new_load_and_prestige() {
        let out = parse(MINI_GAME);
        assert!(out.errors.is_empty());
        let rs = generate_rust(&out.program);
        assert!(rs.contains("pub fn recalc_all(&mut self)"));
        assert_eq!(
            rs.matches("recalc_all();").count(),
            3,
            "recalc_all() must run in new(), load_snapshot(), and prestige_ascend()"
        );
    }

    #[test]
    fn generator_producing_generator_and_cost_currency() {
        let src = r#"
currency gold: bignum = 1000
currency gems: bignum = 10
generator miner {
    cost: 10 * 1.15 ^ owned
    rate: 1.0
    currency: gold
}
generator factory {
    cost: 2 * 2 ^ owned
    cost_currency: gems
    rate: 10.0
    produces: miner
}
tick(dt: f64) {
    gold += miner.output() * dt
}
"#;
        let out = parse(src);
        assert!(out.errors.is_empty(), "errors: {:?}", out.errors);
        let rs = generate_rust(&out.program);
        assert!(rs.contains("pub gen_frac: [f64; N_GENERATORS]"));
        assert!(rs.contains("pub fn add_gen_owned(&mut self, idx: usize, delta: BigNum)"));
        assert!(rs.contains("1 => 1, // factory"));
        assert!(rs.contains("self.add_gen_owned(0, self.gen_output(1).mul(BigNum::from_f64(dt)));"));
        assert!(rs.contains("Mode: 4x unrolled batch loop (generator chain dependency detected)"));
    }

    #[test]
    fn lazy_escape_decoding_in_codegen() {
        let decoded = crate::codegen::decode_inzemal_escapes(r#"saves\\slot0.bin"#);
        assert_eq!(decoded, r#"saves\slot0.bin"#);

        let src = r#"
currency gold: bignum = 0
save "saves\\slot0.bin" [gold]
"#;
        let out = parse(src);
        assert!(out.errors.is_empty(), "errors: {:?}", out.errors);
        let rs = generate_rust(&out.program);
        assert!(
            rs.contains(r#"pub const SAVE_PATH: &str = "saves\\slot0.bin";"#),
            "unexpected SAVE_PATH emission in:\n{rs}"
        );
    }

    #[test]
    fn autobuyer_parses_and_emits_soa_timers() {
        let src = r#"
currency gold: bignum = 100
generator miner {
    cost: 10 * 1.15 ^ owned
    rate: 1.0
    currency: gold
}
milestone m1 {
    requires: gold >= 50
    effect: miner.rate *= 2.0
}
autobuyer auto_miner {
    target: miner
    interval: 0.1
    mode: max
    unlocked_by: m1
}
tick(dt: f64) {
    gold += miner.output() * dt
}
"#;
        let out = parse(src);
        assert!(out.errors.is_empty(), "errors: {:?}", out.errors);
        let rs = generate_rust(&out.program);
        assert!(rs.contains("pub const N_AUTOBUYERS: usize = 1;"));
        assert!(rs.contains("pub autobuyer_enabled: u64,"));
        assert!(rs.contains("pub autobuyer_timers: [f64; N_AUTOBUYERS],"));
        assert!(rs.contains("pub fn tick_autobuyers(&mut self, dt: f64)"));
        assert!(rs.contains("pub fn toggle_autobuyer(&mut self, idx: usize)"));
        assert!(rs.contains("self.tick_autobuyers(dt);"));
        assert!(rs.contains("let _ = self.buy_max_gen(0);"));
        assert!(rs.contains("autobuyer timer dependency detected"));
    }

    #[test]
    fn challenge_parses_and_emits_handicaps_and_rewards() {
        let src = r#"
currency gold: bignum = 1000
generator miner {
    cost: 10 * 1.15 ^ owned
    rate: 4.0
    currency: gold
}
upgrade boost {
    cost: 10 gold
    effect: miner.rate *= 2.0
}
challenge no_upgs {
    goal: gold >= 500
    handicap: disable_upgrades
    reward: miner.rate *= 3.0
}
challenge slow_run {
    goal: gold >= 1000
    handicap: rate_pow: 0.5
    reward: miner.rate *= 5.0
}
"#;
        let out = parse(src);
        assert!(out.errors.is_empty(), "errors: {:?}", out.errors);
        let rs = generate_rust(&out.program);
        assert!(rs.contains("pub const N_CHALLENGES: usize = 2;"));
        assert!(rs.contains("pub active_challenge: i32,"));
        assert!(rs.contains("pub challenges_completed: u64,"));
        assert!(rs.contains("if self.upgrades_disabled() { return false; }"));
        assert!(rs.contains("matches!(self.active_challenge, 0)"));
        assert!(rs.contains("if self.active_challenge == 1 { rate = rate.pow("));
        assert!(rs.contains("pub fn complete_challenge(&mut self, idx: usize) -> bool"));
    }

    #[test]
    fn builtin_math_functions_lower_to_bignum_intrinsics() {
        let src = r#"
currency x: bignum = 100
fn combo(v: bignum) -> bignum {
    return ceil(sqrt(max(min(clamp(lerp(log10(v), ln(v), 0.5), 1, 100), 50), exp10(1))))
}
"#;
        let out = parse(src);
        assert!(out.errors.is_empty(), "errors: {:?}", out.errors);
        let rs = generate_rust(&out.program);
        for snippet in [
            "pub fn ceil(self)",
            "pub fn sqrt(self)",
            "pub fn log10(self)",
            "pub fn ln(self)",
            "pub fn exp10(self)",
            "pub fn min(a: Self, b: Self)",
            "pub fn max(a: Self, b: Self)",
            "pub fn clamp(x: Self, lo: Self, hi: Self)",
            "pub fn lerp(a: Self, b: Self, t: Self)",
            ".ceil()",
            ".sqrt()",
            ".log10()",
            ".ln()",
            ".exp10()",
            "BigNum::min(",
            "BigNum::max(",
            "BigNum::clamp(",
            "BigNum::lerp(",
        ] {
            assert!(rs.contains(snippet), "missing `{snippet}` in generated Rust");
        }
    }

    #[test]
    fn multitier_8_parses_and_emits_chain_autobuyers_and_challenge() {
        const MULTITIER: &str = include_str!("../examples/multitier_8.inz");
        let out = parse(MULTITIER);
        assert!(out.errors.is_empty(), "errors: {:?}", out.errors);
        let rs = generate_rust(&out.program);
        assert!(rs.contains("pub const N_GENERATORS: usize = 8;"));
        assert!(rs.contains("pub gen_frac: [f64; N_GENERATORS]"));
        assert!(rs.contains("pub const N_AUTOBUYERS: usize = 2;"));
        assert!(rs.contains("pub const N_CHALLENGES: usize = 1;"));
        assert!(rs.contains("self.add_gen_owned(0, self.gen_output(1)"));
        assert!(rs.contains("self.add_gen_owned(6, self.gen_output(7)"));
        assert!(rs.contains(".log10()"));
        assert!(rs.contains(".exp10()"));
    }

    #[test]
    fn emits_standalone_egui_gui_and_cargo_toml() {
        const MULTITIER: &str = include_str!("../examples/multitier_8.inz");
        let out = parse(MULTITIER);
        assert!(out.errors.is_empty());
        let main_rs = generate_gui_rust(&out.program, "multitier_8");
        let cargo = generate_gui_cargo_toml("multitier_8");
        assert!(cargo.contains("eframe = \"0.29\""));
        assert!(cargo.contains("name = \"multitier_8\""));
        assert!(main_rs.contains("mod game;"));
        assert!(main_rs.contains("impl eframe::App for InzemalApp"));
        assert!(main_rs.contains("auto_dim1"));
        assert!(main_rs.contains("slow_dimensions"));
        assert!(main_rs.contains("format_stack"));
        assert!(main_rs.contains("buy_max_gen"));
        assert!(main_rs.contains("buy_n_gen"));
        assert!(main_rs.contains("#![allow(dead_code, unused_variables, unused_mut, non_snake_case)]"));
    }

    #[test]
    fn bignum_zero_alloc_stack_notations() {
        let mut buf = [0u8; 32];
        let v = BigNum::parse_str("1.25e500").unwrap();
        assert_eq!(v.format_stack(Notation::Scientific, &mut buf), "1.25e500");
        assert_eq!(v.format_stack(Notation::Engineering, &mut buf), "125.0e498");
        assert_eq!(v.format_stack(Notation::Logarithmic, &mut buf), "e500.10");
        let std_s = v.format_stack(Notation::Standard, &mut buf);
        assert!(std_s.starts_with("125.00") && std_s.len() > 6, "got {std_s}");

        let k = BigNum::parse_str("1.5e3").unwrap();
        assert_eq!(k.format_stack(Notation::Standard, &mut buf), "1.50K");
        let dc = BigNum::parse_str("2.5e33").unwrap();
        assert_eq!(dc.format_stack(Notation::Standard, &mut buf), "2.50Dc");
        let aa = BigNum::parse_str("3.0e36").unwrap();
        assert_eq!(aa.format_stack(Notation::Standard, &mut buf), "3.00AA");
        let huge = BigNum::parse_str("1.25e4000").unwrap();
        assert_eq!(huge.format_stack(Notation::Standard, &mut buf), "1.25e4000");
    }

    #[test]
    fn gui_fixes_interval_and_brace_escaping() {
        const MULTITIER: &str = include_str!("../examples/multitier_8.inz");
        let out = parse(MULTITIER);
        assert!(out.errors.is_empty());
        let rs = generate_rust(&out.program);
        let main_rs = generate_gui_rust(&out.program, "multitier_8");
        assert!(!rs.contains("Some(0.1"), "codegen must unwrap Option<f64> interval");
        assert!(!main_rs.contains(")_f64"), "gui must unwrap Option<f64> interval");
        assert!(main_rs.contains("0.1_f64"), "gui must emit unwrapped f64 interval");
        assert!(rs.contains("#![allow(dead_code, unused_variables, unused_mut, non_snake_case)]"));
        assert!(main_rs.contains("#![allow(dead_code, unused_variables, unused_mut, non_snake_case)]"));
        assert!(main_rs.contains("Welcome Back! Offline Gains:"));
        assert!(main_rs.contains("Milestones & Achievements"));
    }

    #[test]
    fn achievement_and_stats_codegen() {
        let src = r#"
currency gold: bignum = 0
generator miner {
    cost: 10 * 1.15 ^ owned
    rate: 1.0
    currency: gold
}
achievement first_ascend {
    requires: total_prestiges >= 1
    effect: miner.rate *= 2.0
}
prestige ascend {
    requires: gold >= 100
    gain: gold += 1
    reset: [gold]
}
"#;
        let out = parse(src);
        assert!(out.errors.is_empty(), "errors: {:?}", out.errors);
        let rs = generate_rust(&out.program);
        for snippet in [
            "pub const N_ACHIEVEMENTS: usize = 1;",
            "pub const ACH_FIRST_ASCEND: u64 = 1u64 << 0;",
            "pub achievements_unlocked: u64,",
            "pub total_ticks: u64,",
            "pub total_prestiges: u64,",
            "pub last_saved_unix_secs: u64,",
            "pub fn check_achievements(&mut self)",
            "self.total_prestiges = self.total_prestiges.saturating_add(1);",
            "pub fn apply_offline_catchup(&mut self, now_unix_secs: u64)",
        ] {
            assert!(rs.contains(snippet), "missing `{snippet}`");
        }
    }

    #[test]
    fn buy_n_parses_and_emits_closed_form() {
        let src = r#"
currency gold: bignum = 1000
generator miner {
    cost: 10 * 1.15 ^ owned
    rate: 1.0
    currency: gold
}
tick(dt: f64) {
    gold += buy_n(miner, 10) * 0
}
"#;
        let out = parse(src);
        assert!(out.errors.is_empty(), "errors: {:?}", out.errors);
        let rs = generate_rust(&out.program);
        assert!(rs.contains("pub fn buy_n_gen(&mut self, idx: usize, count: u64) -> u64"));
        assert!(rs.contains("self.buy_n_gen(0,"));
    }

    #[test]
    fn emits_standalone_single_file_web_html() {
        const MULTITIER: &str = include_str!("../examples/multitier_8.inz");
        let out = parse(MULTITIER);
        assert!(out.errors.is_empty());
        let html = generate_web_html(&out.program, "multitier_8");
        assert!(html.starts_with("<!doctype html>"));
        assert!(html.contains("Welcome Back! Offline Gains:"));
        assert!(html.contains("Milestones & Achievements"));
        assert!(html.contains("logarithmic"));
        assert!(html.contains("buy_n") || html.contains("buyN("));
        assert!(html.contains("first_boost"));
    }

    #[test]
    fn v02_pure_fn_f64_interop_and_no_recursion() {
        let ok_src = r#"
fn scale_bonus(x: bignum, exp: f64) -> f64 {
    if x >= 10 {
        return x ^ exp
    }
    return 1.0
}
currency gold: bignum = 100
generator miner {
    cost: 10 * 1.15 ^ owned
    rate: scale_bonus(gold, 0.5)
    currency: gold
}
"#;
        let out = parse(ok_src);
        assert!(out.errors.is_empty(), "errors: {:?}", out.errors);
        let rs = generate_rust(&out.program);
        assert!(rs.contains("#[inline(always)]\npub fn scale_bonus(x: BigNum, exp: f64) -> f64"));
        assert!(rs.contains("let exp = BigNum::from_f64(exp);"));
        assert!(rs.contains(".to_f64();"));
        assert!(rs.contains("BigNum::from_f64(scale_bonus("));

        let rec_src = r#"
fn ping(x: bignum) -> bignum {
    return pong(x)
}
fn pong(x: bignum) -> bignum {
    return ping(x)
}
currency gold: bignum = 0
"#;
        let rec_out = parse(rec_src);
        assert!(
            rec_out.errors.iter().any(|e| e.message.to_lowercase().contains("recurs")),
            "expected recursion error, got: {:?}",
            rec_out.errors
        );
    }

    #[test]
    fn v02_softcap_expression_and_bignum_math() {
        let v = BigNum::from_f64(1000.0);
        let st = BigNum::from_f64(100.0);
        let capped = v.softcap(st, BigNum::from_f64(0.5));
        assert!((capped.to_f64() - 316.227766).abs() < 0.01, "got {}", capped.to_f64());

        let under = BigNum::from_f64(50.0).softcap(st, BigNum::from_f64(0.5));
        assert!((under.to_f64() - 50.0).abs() < 1e-6);

        let src = r#"
currency gold: bignum = 0
generator miner {
    cost: 10 * 1.15 ^ owned
    rate: softcap(10 + owned * 2, start: 50, power: 0.5)
    currency: gold
}
"#;
        let out = parse(src);
        assert!(out.errors.is_empty(), "errors: {:?}", out.errors);
        let rs = generate_rust(&out.program);
        assert!(rs.contains(".softcap("));
        let html = generate_web_html(&out.program, "softcap_test");
        assert!(html.contains("\"k\":\"sc\""));
        assert!(html.contains("softcapVal("));
    }

    #[test]
    fn v02_tabs_cost_scale_and_unlock_gating() {
        let src = r#"
currency gold: bignum = 0
currency shards: bignum = 0

generator starter {
    cost: 10 * 1.15 ^ owned
    rate: 1
    currency: gold
}

tab "Automation" {
    generator bot {
        cost: 100 * 1.2 ^ owned
        rate: 5
        currency: gold
        unlock: gold >= 50
    }
    upgrade turbo {
        cost: 200 gold
        cost_scale: 2.5
        max_level: 10
        unlock: bot.owned >= 1
        effect: bot.rate *= 2
    }
}

tab "Prestige" {
    prestige ascend {
        requires: gold >= 1000
        unlock: gold >= 500
        gain: shards += floor((gold / 1000) ^ 0.5)
        reset: [gold, starter, bot]
    }
}
"#;
        let out = parse(src);
        assert!(out.errors.is_empty(), "errors: {:?}", out.errors);
        let rs = generate_rust(&out.program);
        for snippet in [
            "pub const TABS: &[&str] = &[\"Main\", \"Automation\", \"Prestige\"];",
            "pub const GEN_TABS: &[&str] = &[\"Main\", \"Automation\"];",
            "pub const UPG_TABS: &[&str] = &[\"Automation\"];",
            "pub const PRESTIGE_TABS: &[&str] = &[\"Prestige\"];",
            "pub fn is_gen_unlocked(&self, idx: usize) -> bool",
            "pub fn is_upg_unlocked(&self, idx: usize) -> bool",
            "pub fn is_prestige_unlocked_ascend(&self) -> bool",
            "if !self.is_gen_unlocked(idx) { return false; }",
        ] {
            assert!(rs.contains(snippet), "missing `{snippet}`");
        }
        let main_rs = generate_gui_rust(&out.program, "v02_tabs");
        assert!(main_rs.contains("game::TABS"));
        assert!(main_rs.contains("is_gen_unlocked"));
        assert!(main_rs.contains("is_upg_unlocked"));
        let html = generate_web_html(&out.program, "v02_tabs");
        assert!(html.contains("\"Automation\""));
        assert!(html.contains("\"Prestige\""));
        assert!(html.contains("uCost("));
        assert!(html.contains("isUnl("));
    }

    #[test]
    fn v02_versioned_snapshot_header_and_offline() {
        const MINI: &str = include_str!("../examples/mini_game.inz");
        let out = parse(MINI);
        assert!(out.errors.is_empty());
        let rs = generate_rust(&out.program);
        for snippet in [
            "pub const SAVE_MAGIC: [u8; 4] = *b\"INZ2\";",
            "pub const SAVE_VERSION: u32 = 2;",
            "pub const SCHEMA_HASH: u64 =",
            "pub fn load_snapshot(&mut self, buf: &[u8; Self::SNAPSHOT_BYTES]) -> bool",
            "if buf[0..4] != SAVE_MAGIC { return false; }",
            "if u32::from_le_bytes(b4) != SAVE_VERSION { return false; }",
            "if u64::from_le_bytes(b8) != SCHEMA_HASH { return false; }",
            "pub fn load_snapshot_with_offline(&mut self, buf: &[u8; Self::SNAPSHOT_BYTES], now_unix_secs: u64) -> Option<(u64, u64)>",
        ] {
            assert!(rs.contains(snippet), "missing `{snippet}`");
        }
        let main_rs = generate_gui_rust(&out.program, "mini_game");
        assert!(main_rs.contains("load_snapshot_with_offline"));
        let html = generate_web_html(&out.program, "mini_game");
        assert!(html.contains("\"saveVersion\":2"));
        assert!(html.contains("Incompatible save schema"));
    }
}
