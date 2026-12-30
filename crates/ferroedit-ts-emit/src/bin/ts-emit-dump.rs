//! `ts-emit-dump MANIFEST` reads lines of `fileName <tab> path`, where `path` holds the source as
//! UTF-16LE, and prints what the printer writes for each file as a line of JSON.

use std::io::Write;

use ferroedit_ts_emit::{print_file, EmitNodes, PrinterOptions};
use ferroedit_ts_syntax::{parse_source_file, ParseOptions};

fn read(path: &str) -> Vec<u16> {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

/// A JSON string of UTF-16 units, lone surrogates and all.
fn json(text: &[u16]) -> String {
    let mut out = String::from("\"");
    for &c in text {
        match c {
            34 => out.push_str("\\\""),
            92 => out.push_str("\\\\"),
            10 => out.push_str("\\n"),
            13 => out.push_str("\\r"),
            9 => out.push_str("\\t"),
            32..=126 => out.push(c as u8 as char),
            _ => out.push_str(&format!("\\u{c:04x}")),
        }
    }
    out.push('"');
    out
}

fn run(manifest: &str) {
    let manifest = std::fs::read_to_string(manifest).expect("manifest");
    let out = std::io::stdout();
    let mut out = std::io::BufWriter::new(out.lock());
    for (name, path) in manifest.lines().filter_map(|line| line.split_once('\t')) {
        let text = read(path);
        let tree = parse_source_file(name, &text, ParseOptions::default());
        let printed = print_file(&tree, &text, &EmitNodes::default(), PrinterOptions::default());
        writeln!(out, "{}", json(&printed)).unwrap();
        // So the runner knows which case stopped the process.
        out.flush().unwrap();
    }
}

fn main() {
    let manifest = std::env::args().nth(1).expect("usage: ts-emit-dump MANIFEST");
    // The printer recurses as deeply as the source nests.
    let thread = std::thread::Builder::new().stack_size(512 << 20);
    let handle = thread.spawn(move || run(&manifest)).expect("thread");
    if handle.join().is_err() {
        std::process::exit(101);
    }
}
