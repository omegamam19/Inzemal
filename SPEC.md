# Inzemal Language Specification (v0.1 — Step 1 Core)

Inzemal (`.inz`) is a statically typed, data-oriented domain-specific language for
incremental/idle games. It compiles ahead-of-time to cache-friendly, zero-GC Rust
(with a planned C++20 backend).

## 1. Core Architectural Guarantees

- **Unboxed 16-byte `bignum`**: Stack tuple `(mantissa: f64, exponent: i64)` with
  invariant `mantissa == 0.0` (with `exponent == 0`) or `1.0 <= |mantissa| < 10.0`.
  Range reaches approximately `10^(+-9.22e18)` with zero heap allocation.
  Literals like `1e500` or `2.5e900000` are parsed directly digit-by-digit into
  normalized `(mantissa, exponent)` form at lex time without overflowing IEEE-754 `f64`.
- **SoA-by-default memory layout**: Declarations of the same kind (`currency`,
  `generator`, `upgrade`) lower to contiguous Structure-of-Arrays buffers so batch
  `tick(dt)` loops auto-vectorize cleanly.
- **Zero-copy binary persistence**: `save` and `load` target fixed-layout `#[repr(C)]`
  SoA slices so state snapshots serialize without JSON parsing or reflection.
- **Zero-copy frontend**: Both `Lexer<'src>` and `Parser<'src>` borrow `&'src str`
  directly. Every identifier and string literal inside the AST is a borrowed slice
  backed by a 16-byte `Copy` `Span { start: u32, end: u32, line: u32, col: u32 }`.

## 2. Canonical 25-Line Example (`examples/mini_game.inz`)

```inz
currency gold: bignum = 0
currency shards: bignum = 0
currency mult: bignum = 1
generator miner {
    cost: 10 * 1.15 ^ owned
    rate: 1.0 * mult
    currency: gold
}
generator drill {
    cost: 1e12 * 1.22 ^ owned
    rate: 2.5e9 * mult
    currency: gold
}
upgrade steel_bits {
    cost: 250 gold
    effect: miner.rate *= 2.0
}
prestige ascend {
    requires: gold >= 1e500
    gain: shards += floor((gold / 1e500) ^ 0.5)
    reset: [gold, miner, drill, steel_bits]
    recalc: mult = 1 + shards * 0.25
}
tick(dt: f64) { gold += (miner.output() + drill.output()) * dt }
save "slot0.bin" [gold, shards, mult, miner, drill, steel_bits]
```

## 3. Lexical Structure

- **Whitespace & comments**: Spaces, tabs, `\r`, `\n` are skipped. `//` starts a
  line comment; `/* ... */` supports nested block comments.
- **Identifiers**: `[A-Za-z_][A-Za-z0-9_]*`.
- **Numbers (`BigNum`)**: `[0-9][0-9_]*(\.[0-9][0-9_]*)?([eE][+-]?[0-9][0-9_]*)?`.
  Parsed directly into normalized 16-byte `(mantissa, exponent)` pairs.
- **Strings**: Double-quoted UTF-8 slices `"..."` with escape sequences `\n`, `\r`,
  `\t`, `\\`, `\"`. Stored as zero-copy raw slices in the lexer/AST and lazily
  decoded during codegen (preventing double-escaped Rust string literals).
- **Keywords**: `currency`, `fn`, `return`, `generator`, `upgrade`, `softcap`,
  `milestone`, `achievement`, `autobuyer`, `challenge`, `buy_max`, `buy_n`,
  `prestige`, `tick`, `save`, `load`, `if`, `else`, `cost`, `cost_currency`,
  `rate`, `produces`, `effect`, `max_level`, `interval`, `mode`, `unlocked_by`,
  `goal`, `handicap`, `reward`, `rate_pow`, `disable_upgrades`, `requires`,
  `gain`, `reset`, `recalc`, `target`, `starts_at`, `power`, `bignum`, `f64`,
  `i64`, `u64`, `bool`, `true`, `false`.
  Built-in read-only game stats `total_ticks` and `total_prestiges` can be
  referenced inside `achievement`, `milestone`, and expression contexts.
  Inside `generator { ... }`, `currency` is contextually accepted as shorthand
  for both cost and output resource. Inside `autobuyer { ... }`, `single` and
  `max` are contextual mode identifiers.
- **Operators & punctuation**: `=`, `+=`, `-=`, `*=`, `/=`, `->`, `+`, `-`, `*`,
  `/`, `^`, `==`, `!=`, `<`, `<=`, `>`, `>=`, `&&`, `||`, `!`, `:`, `;`, `,`,
  `.`, `(`, `)`, `{`, `}`, `[`, `]`.

## 4. Formal Grammar (EBNF)

```ebnf
program        := item* EOF

item           := currency_decl
                | fn_decl
                | generator_decl
                | upgrade_decl
                | softcap_decl
                | milestone_decl
                | achievement_decl
                | autobuyer_decl
                | challenge_decl
                | prestige_decl
                | tick_decl
                | persist_decl

currency_decl  := "currency" IDENT (":" type_name)? "=" expr ";"?
type_name      := "bignum" | "f64" | "i64" | "u64" | "bool"

fn_decl        := "fn" IDENT "(" param_list? ")" ("->" type_name)? block
param_list     := IDENT (":" type_name)? ("," IDENT (":" type_name)?)* ","?

generator_decl := "generator" IDENT "{" gen_field* "}"
gen_field      := ("cost" | "rate") ":" expr ("," | ";")?
                | ("currency" | "cost_currency" | "produces") ":" IDENT ("," | ";")?

upgrade_decl   := "upgrade" IDENT "{" upg_field* "}"
upg_field      := "cost" ":" expr IDENT? ("," | ";")?
                | "effect" ":" assign_stmt ("," | ";")?
                | "max_level" ":" INT ("," | ";")?

softcap_decl   := "softcap" IDENT "{" softcap_field* "}"
softcap_field  := "target" ":" IDENT ("," | ";")?
                | ("starts_at" | "power") ":" expr ("," | ";")?

milestone_decl   := "milestone" IDENT "{" ms_field* "}"
achievement_decl := "achievement" IDENT "{" ms_field* "}"
ms_field         := "requires" ":" expr ("," | ";")?
                  | "effect" ":" assign_stmt ("," | ";")?

autobuyer_decl := "autobuyer" IDENT "{" auto_field* "}"
auto_field     := ("target" | "unlocked_by") ":" IDENT ("," | ";")?
                | "interval" ":" NUMBER ("," | ";")?
                | "mode" ":" ("single" | "max") ("," | ";")?

challenge_decl := "challenge" IDENT "{" ch_field* "}"
ch_field       := "goal" ":" expr ("," | ";")?
                | "handicap" ":" ("disable_upgrades" | "rate_pow" ":" expr) ("," | ";")?
                | "reward" ":" assign_stmt ("," | ";")?

prestige_decl  := "prestige" IDENT "{" pre_field* "}"
pre_field      := "requires" ":" expr ("," | ";")?
                | "gain" ":" assign_stmt ("," | ";")?
                | "reset" ":" "[" ident_list? "]" ("," | ";")?
                | "recalc" ":" assign_stmt ("," | ";")?

tick_decl      := "tick" "(" IDENT (":" type_name)? ")" block
persist_decl   := ("save" | "load") STRING ("[" ident_list? "]")? ";"?

block          := "{" stmt* "}"
stmt           := if_stmt | return_stmt | persist_decl | assign_stmt ";"? | expr ";"?
return_stmt    := "return" expr ";"?
if_stmt        := "if" expr block ("else" (if_stmt | block))?
assign_stmt    := lvalue ("=" | "+=" | "-=" | "*=" | "/=") expr
lvalue         := IDENT ("." IDENT)*

ident_list     := IDENT ("," IDENT)* ","?
expr           := pratt_expr
```

## 5. Expression Precedence (Low to High)

| Level | Operators | Associativity | Description |
|-------|-----------|---------------|-------------|
| 1 | `\|\|` | Left | Logical OR |
| 2 | `&&` | Left | Logical AND |
| 3 | `==` `!=` `<` `<=` `>` `>=` | Left | Comparison |
| 4 | `+` `-` | Left | Addition / Subtraction |
| 5 | `*` `/` | Left | Multiplication / Division |
| 6 | `^` | **Right** | Exponentiation (`10 * 1.15 ^ owned` = `10 * (1.15 ^ owned)`) |
| 7 | `-` `!` | Prefix | Unary negation / logical NOT |
| 8 | `.field` `(args)` | Left | Member access & call |

## 6. Error Handling & Recovery

- Lex errors return typed `LexError` values with exact byte spans and line/col.
- Parse errors are accumulated without panicking. When a declaration or statement
  fails, the parser synchronizes at the next `;`, `}`, or top-level keyword so all
  independent errors in the file are reported in a single pass.

## 7. Built-In Math & Utility Functions

All math built-ins lower directly to `#[inline(always)]` methods on the 16-byte
stack `BigNum` type:

- `floor(x)`, `ceil(x)`, `sqrt(x)`
- `log10(x)`, `ln(x)`, `exp10(x)`
- `min(a, b)`, `max(a, b)`, `clamp(x, lo, hi)`, `lerp(a, b, t)`

## 8. Standalone CLI, Native GUI & Web Export (`inzemal build`)

- `inzemal --emit-rust [file.inz]`: Prints standalone SoA Rust code (with
  `#![allow(...)]`, zero-allocation `Notation::format_stack`, `buy_n_gen`,
  `achievements_unlocked`, built-in stats, and `last_saved_unix_secs`).
- `inzemal --emit-gui [file.inz]`: Prints a dark-themed, tabbed
  `eframe`/`egui` 0.29 native GUI runner (`src/main.rs`) with a Notation
  dropdown, `1x / 10x / 100x / Max` buy selector, and automatic O(1) offline
  catch-up on save load.
- `inzemal --emit-web [file.inz]`: Prints a single-file, zero-dependency HTML5
  playable browser game.
- `inzemal build <file.inz>`: Scaffolds `target/inzemal-build/<stem>/`, writes
  `Cargo.toml`, `src/game.rs`, and `src/main.rs`, compiles with
  `cargo build --release`, and copies `<stem>.exe` (or `<stem>` on Unix) to the
  current directory.
- `inzemal build --web <file.inz>`: Writes a self-contained playable
  `<stem>.html` directly to the current directory.
- See `examples/multitier_8.inz` for a complete 8-tier generator chain with
  repeatable upgrades, softcaps, milestones, achievements, autobuyers, a
  challenge, and built-in math formulas.

## Inzemal v0.2 Additions

- **Pure Functions (`fn`)**: `fn <name>(<param>: bignum | f64, ...) -> bignum | f64 { ... }`. Stack-only (`BigNum`/`f64`), zero heap allocations, static DFS cycle detection forbidding recursion, compiled to `#[inline(always)]` Rust functions.
- **Inline `softcap` Expressions**: `softcap(<expr>, start: <expr>, power: <expr>)` (also accepts `starts_at:` or positional arguments). When `val > start`, evaluates `start * (val / start) ^ power` via `BigNum::softcap`. Top-level `softcap <name> { ... }` blocks remain supported.
- **Multi-Tab Grouping (`tab`)**: `tab "<Label>" { ... }` wraps `generator`, `upgrade`, and `prestige` blocks. Ungrouped items default to `"Main"`. Children are flattened into SoA arrays with `tab` metadata (`TABS`, `GEN_TABS`, `UPG_TABS`, `PRESTIGE_TABS`) so zero-overhead iteration is preserved.
- **Upgrade & Prestige Enhancements**: Multi-level upgrades accept `max_level: <int>` and `cost_scale: <expr>` (`base * cost_scale ^ level`). Generators, upgrades, and prestige layers accept `unlock: <expr>` gating visibility and purchase/ascend eligibility.
- **Versioned Snapshots & Offline Catch-Up**: Binary snapshots prepend a 16-byte header `[magic: "INZ2" (4B)][version: u32 LE = 2 (4B)][schema_hash: u64 LE FNV-1a (8B)]`. `load_snapshot(&mut self, buf) -> bool` validates magic, version, and hash before mutating state. `load_snapshot_with_offline(&mut self, buf, now_unix_secs) -> Option<(u64, u64)>` invokes `tick_many` on valid loads.
