#![forbid(unsafe_code)]
//! SigmaOS-query — package database CLI.
//!
//! Commands (state at --file PATH or $XDG_DATA_HOME/sigmaos/packages.json):
//!   add <name> <version> [--desc D] [--dep D]...
//!   remove <name> | get <name> | list
//!   search <pattern>          name/description substring
//!   rdeps <dep>               packages depending on <dep>
//!   import <file>             bulk-add "name|version|desc|dep1,dep2" lines
//!   export                    dump DB as import lines
//!   clear | count

use sigmaos_query::{PackageRecord, QueryEngine};
use std::path::PathBuf;
use std::process::ExitCode;

fn state_path() -> PathBuf {
    std::env::var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/share")
        })
        .join("sigmaos/packages.json")
}

fn load(path: &PathBuf) -> QueryEngine {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|_| QueryEngine::load_from(path).ok())
        .unwrap_or_default()
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut path = state_path();
    let mut rest = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--file" && i + 1 < args.len() {
            path = PathBuf::from(&args[i + 1]);
            i += 2;
        } else {
            rest.push(args[i].clone());
            i += 1;
        }
    }
    if rest.is_empty() {
        eprintln!("usage: query [--file PATH] add|remove|get|list|search|rdeps|import|export|clear|count ...");
        return ExitCode::from(2);
    }
    let fail = |e: String| {
        eprintln!("error: {e}");
        ExitCode::FAILURE
    };
    let mut eng = load(&path);
    let persist = |e: &QueryEngine| -> Result<(), String> {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        e.save_to(&path).map_err(|e| e.to_string())
    };
    let cmd = rest[0].as_str();
    let code = match cmd {
        "add" => {
            let (Some(name), Some(ver)) = (rest.get(1), rest.get(2)) else {
                return ExitCode::from(2);
            };
            let mut rec = PackageRecord::new(name, ver, "");
            let mut j = 3;
            while j < rest.len() {
                match rest[j].as_str() {
                    "--desc" => {
                        if let Some(d) = rest.get(j + 1) {
                            rec.description = d.clone();
                        }
                        j += 2;
                    }
                    "--dep" => {
                        if let Some(d) = rest.get(j + 1) {
                            rec.add_dependency(d);
                        }
                        j += 2;
                    }
                    _ => j += 1,
                }
            }
            eng.add_package(rec);
            match persist(&eng) {
                Ok(()) => {
                    println!("added {name} {ver}");
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
        "remove" => {
            let Some(name) = rest.get(1) else {
                return ExitCode::from(2);
            };
            // no remove API on engine; rebuild without it
            let mut new_eng = QueryEngine::new();
            let mut found = false;
            for p in eng.list_all() {
                if p.name == *name {
                    found = true;
                    continue;
                }
                new_eng.add_package(p.clone());
            }
            if !found {
                return fail(format!("package '{name}' not found"));
            }
            eng = new_eng;
            match persist(&eng) {
                Ok(()) => {
                    println!("removed {name}");
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
        "get" => {
            let Some(name) = rest.get(1) else {
                return ExitCode::from(2);
            };
            match eng.get_package(name) {
                Ok(p) => {
                    println!("{} {} — {}", p.name, p.version, p.description);
                    for d in &p.dependencies {
                        println!("  dep: {d}");
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e.to_string()),
            }
        }
        "list" => {
            let mut pkgs = eng.list_all();
            pkgs.sort_by(|a, b| a.name.cmp(&b.name));
            for p in pkgs {
                println!("{:<24} {:<14} {}", p.name, p.version, p.description);
            }
            println!("-- {} package(s)", eng.count());
            ExitCode::SUCCESS
        }
        "search" => {
            let Some(q) = rest.get(1) else {
                return ExitCode::from(2);
            };
            let mut hits = eng.search_by_name(q);
            hits.sort_by(|a, b| a.name.cmp(&b.name));
            for p in hits {
                println!("{:<24} {:<14} {}", p.name, p.version, p.description);
            }
            ExitCode::SUCCESS
        }
        "rdeps" => {
            let Some(dep) = rest.get(1) else {
                return ExitCode::from(2);
            };
            let mut hits = eng.search_by_dependency(dep);
            hits.sort_by(|a, b| a.name.cmp(&b.name));
            let empty = hits.is_empty();
            for p in hits {
                println!("{:<24} {:<14} {}", p.name, p.version, p.description);
            }
            if empty {
                println!("(none)");
            }
            ExitCode::SUCCESS
        }
        "import" => {
            let Some(f) = rest.get(1) else {
                return ExitCode::from(2);
            };
            let text = match std::fs::read_to_string(f) {
                Ok(t) => t,
                Err(e) => return fail(format!("{f}: {e}")),
            };
            let mut n = 0;
            for line in text.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let parts: Vec<&str> = line.split('|').collect();
                if parts.len() < 3 {
                    continue;
                }
                let mut rec = PackageRecord::new(parts[0].trim(), parts[1].trim(), parts[2].trim());
                if let Some(deps) = parts.get(3) {
                    for d in deps.split(',') {
                        let d = d.trim();
                        if !d.is_empty() {
                            rec.add_dependency(d);
                        }
                    }
                }
                eng.add_package(rec);
                n += 1;
            }
            match persist(&eng) {
                Ok(()) => {
                    println!("imported {n} package(s)");
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
        "export" => {
            let mut pkgs = eng.list_all();
            pkgs.sort_by(|a, b| a.name.cmp(&b.name));
            for p in pkgs {
                println!(
                    "{}|{}|{}|{}",
                    p.name,
                    p.version,
                    p.description,
                    p.dependencies.join(",")
                );
            }
            ExitCode::SUCCESS
        }
        "count" => {
            println!("{}", eng.count());
            ExitCode::SUCCESS
        }
        "clear" => {
            eng = QueryEngine::new();
            match persist(&eng) {
                Ok(()) => {
                    println!("cleared");
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
        _ => {
            eprintln!("unknown command: {cmd}");
            ExitCode::from(2)
        }
    };
    code
}
