# Inzemal

A compiled domain-specific programming language for high-throughput incremental games.

Inzemal (`.inz`) transpiles ahead-of-time into zero-allocation, Structure-of-Arrays (SoA) Rust code backed by a 16-byte stack `BigNum` type (`m: f64, e: i64`), closed-form `O(1)` offline tick integration, and one-command native desktop (`.exe`) and single-file HTML (`--web`) builds.

## Benchmarks

Measured on Windows x86_64 (`rustc -O -C target-cpu=native`):

| Workload | Execution Time | Throughput |
| :--- | :--- | :--- |
| Full tick loop (`10,000,000` ticks, softcaps + milestones) | `330.28 ms` (`33.03 ns/tick`) | **30.28M TPS** |
| Analytical offline catch-up (`10,000,000,000` ticks, `O(1)`) | `8.50 µs` | **~1.17 × 10¹⁵ TPS** |
| Closed-form geometric `buy_max` (`16,445` levels) | `28.20 µs` | `O(1)` constant time |

## Quickstart

```bash
# Run the compiler & runtime test suite (28 tests)
cargo test

# Install the `inzemal` CLI
cargo install --path .

# Compile an `.inz` file into a standalone native executable
inzemal build examples/counter.inz

# Compile an `.inz` file into a single-file HTML bundle
inzemal build --web examples/counter.inz

# Emit standalone zero-allocation SoA Rust source
inzemal --emit-rust examples/counter.inz > generated_game.rs
```

## Example (`examples/counter.inz`)

```inz
currency x: bignum = 0
currency p: bignum = 0
currency mult: bignum = 1

generator g1 {
    cost: 10 * 1.15 ^ owned
    rate: 1 * mult
    currency: x
}

generator g2 {
    cost: 1e6 * 1.25 ^ owned
    rate: 1e4 * mult
    produces: g1
}

prestige p1 {
    requires: x >= 1e50
    gain: p += floor((x / 1e50) ^ 0.5)
    reset: [x, g1, g2]
    recalc: mult = 1 + p * 0.25
}

tick(dt: f64) {
    x += g1.output() * dt
}
```

## Overview

- **16-Byte Stack `BigNum`:** Unboxed `(mantissa: f64, exponent: i64)` representation up to `10^(9.22 × 10^18)` with IEEE-754 bit-level normalization and stack-allocated formatters (`Standard`, `Scientific`, `Engineering`, `Logarithmic`).
- **Incremental Primitives:** `currency`, multi-tier `generator` chains (`produces:`), repeatable `upgrade` levels (`max_level:`), `autobuyer` timers, `challenge` handicaps/rewards, `softcap` rules, `milestone` & `achievement` bitmasks, and inlined custom `fn` helpers.
- **Zero-Copy Binary Snapshots:** Fixed-size little-endian state serialization with automatic `O(1)` offline progress catch-up on load.

See [`SPEC.md`](SPEC.md) for the v0.1 language specification.
'@ | Out-File -FilePath README.md -Encoding utf8

# 3. Initialize Git, commit, and push to GitHub
git init
git add .
git commit -m "Initial release: Inzemal v0.1.0"
git branch -M main
git remote add origin https://github.com
git push -u origin main
