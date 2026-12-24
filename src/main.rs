//! CLI runner for `inzemal-core` (Lexer/Parser, SoA Rust Codegen, Native GUI Builder).
//!
//! Usage:
//!   inzemal                            # parses built-in examples/mini_game.inz
//!   inzemal path/file.inz              # parses the specified Inzemal source file
//!   inzemal --emit-rust [file.inz]     # prints generated SoA Rust code
//!   inzemal --emit-gui [file.inz]      # prints standalone eframe/egui GUI main.rs
//!   inzemal --emit-web [file.inz]      # prints single-file playable HTML5 export
//!   inzemal build <file.inz>           # compiles a standalone playable native GUI binary
//!   inzemal build --web <file.inz>     # writes a single-file playable <file>.html

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use inzemal_core::{
    generate_gui_cargo_toml, generate_gui_rust, generate_rust, generate_web_html, parse, BigNum,
    Lexer, Span,
};

const DEFAULT_SCRIPT: &str = include_str!("../examples/mini_game.inz");

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("build") {
        if args.get(1).map(String::as_str) == Some("--web") {
            let Some(path) = args.get(2) else {
                eprintln!("usage: inzemal build --web <file.inz>");
                return ExitCode::FAILURE;
            };
            return run_build_web_command(path);
        }
        let Some(path) = args.get(1) else {
            eprintln!("usage: inzemal build [--web] <file.inz>");
            return ExitCode::FAILURE;
        };
        return run_build_command(path);
    }

    let emit_rust = args.iter().any(|a| a == "--emit-rust");
    let emit_gui = args.iter().any(|a| a == "--emit-gui");
    let emit_web = args.iter().any(|a| a == "--emit-web");
    let path_arg = args.iter().find(|a| !a.starts_with("--"));

    let (filename, source): (String, String) = match path_arg {
        Some(path) => match fs::read_to_string(path) {
            Ok(text) => (path.clone(), text),
            Err(err) => {
                eprintln!("error: failed to read '{path}': {err}");
                return ExitCode::FAILURE;
            }
        },
        None => ("examples/mini_game.inz".to_string(), DEFAULT_SCRIPT.to_string()),
    };

    let output = parse(&source);
    if !output.errors.is_empty() {
        for err in &output.errors {
            eprintln!("{}", err.format_with_source(&source, &filename));
        }
        eprintln!(
            "failed: {} diagnostic(s) in {filename}",
            output.errors.len()
        );
        return ExitCode::FAILURE;
    }

    if emit_rust {
        print!("{}", generate_rust(&output.program));
        return ExitCode::SUCCESS;
    }

    if emit_gui {
        let title = Path::new(&filename)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Inzemal Game");
        print!("{}", generate_gui_rust(&output.program, title));
        return ExitCode::SUCCESS;
    }

    if emit_web {
        let title = Path::new(&filename)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Inzemal Game");
        print!("{}", generate_web_html(&output.program, title));
        return ExitCode::SUCCESS;
    }

    let mut token_count = 0usize;
    for res in Lexer::new(&source) {
        if res.is_ok() {
            token_count += 1;
        }
    }

    println!(
        "inzemal-core: parsed {filename} ({} lines, {} bytes, {} tokens, {} top-level items)",
        source.lines().count(),
        source.len(),
        token_count,
        output.program.items.len()
    );
    println!(
        "layout: BigNum = {} bytes, Span = {} bytes",
        core::mem::size_of::<BigNum>(),
        core::mem::size_of::<Span>()
    );
    println!("{:#?}", output.program);
    ExitCode::SUCCESS
}

fn run_build_command(path: &str) -> ExitCode {
    let source = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) => {
            eprintln!("error: failed to read '{path}': {err}");
            return ExitCode::FAILURE;
        }
    };

    let output = parse(&source);
    if !output.errors.is_empty() {
        for err in &output.errors {
            eprintln!("{}", err.format_with_source(&source, path));
        }
        eprintln!("failed: {} diagnostic(s) in {path}", output.errors.len());
        return ExitCode::FAILURE;
    }

    let stem = Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("inzemal_game");
    let pkg_name: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();

    let project_dir = PathBuf::from("target").join("inzemal-build").join(&pkg_name);
    let src_dir = project_dir.join("src");
    if let Err(err) = fs::create_dir_all(&src_dir) {
        eprintln!("error: failed to create {}: {err}", src_dir.display());
        return ExitCode::FAILURE;
    }

    let cargo_toml = generate_gui_cargo_toml(&pkg_name);
    let game_rs = generate_rust(&output.program);
    let main_rs = generate_gui_rust(&output.program, stem);

    if let Err(err) = fs::write(project_dir.join("Cargo.toml"), cargo_toml)
        .and_then(|_| fs::write(src_dir.join("game.rs"), game_rs))
        .and_then(|_| fs::write(src_dir.join("main.rs"), main_rs))
    {
        eprintln!("error: failed to write scaffold files in {}: {err}", project_dir.display());
        return ExitCode::FAILURE;
    }

    println!("inzemal build: scaffolded {}", project_dir.display());
    println!("inzemal build: running `cargo build --release`...");

    let status = match Command::new("cargo")
        .arg("build")
        .arg("--release")
        .current_dir(&project_dir)
        .status()
    {
        Ok(s) => s,
        Err(err) => {
            eprintln!("error: failed to invoke cargo: {err}");
            return ExitCode::FAILURE;
        }
    };

    if !status.success() {
        eprintln!("error: cargo build failed with status {status}");
        return ExitCode::FAILURE;
    }

    let bin_name = if cfg!(windows) {
        format!("{pkg_name}.exe")
    } else {
        pkg_name.clone()
    };
    let built_bin = project_dir.join("target").join("release").join(&bin_name);
    let dest_bin = PathBuf::from(&bin_name);

    match fs::copy(&built_bin, &dest_bin) {
        Ok(bytes) => {
            println!("inzemal build: wrote {} ({bytes} bytes)", dest_bin.display());
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!(
                "error: built {} but failed to copy to {}: {err}",
                built_bin.display(),
                dest_bin.display()
            );
            ExitCode::FAILURE
        }
    }
}

fn run_build_web_command(path: &str) -> ExitCode {
    let source = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) => {
            eprintln!("error: failed to read '{path}': {err}");
            return ExitCode::FAILURE;
        }
    };
    let output = parse(&source);
    if !output.errors.is_empty() {
        for err in &output.errors {
            eprintln!("{}", err.format_with_source(&source, path));
        }
        eprintln!("failed: {} diagnostic(s) in {path}", output.errors.len());
        return ExitCode::FAILURE;
    }
    let stem = Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("inzemal_game");
    let html = generate_web_html(&output.program, stem);
    let dest = PathBuf::from(format!("{stem}.html"));
    match fs::write(&dest, html.as_bytes()) {
        Ok(()) => {
            println!("inzemal build --web: wrote {} ({} bytes)", dest.display(), html.len());
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("error: failed to write {}: {err}", dest.display());
            ExitCode::FAILURE
        }
    }
}
