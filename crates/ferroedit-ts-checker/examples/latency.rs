//! Times building a program and checking one small file against the default libs.
use std::collections::HashMap;
use std::time::Instant;

use ferroedit_ts_checker::checker::Checker;
use ferroedit_ts_checker::options::CompilerOptions;
use ferroedit_ts_checker::program::{Host, ParseCache, Program};

struct Libs(HashMap<String, Vec<u16>>, String);

impl Host for Libs {
    fn read(&self, name: &str) -> Option<Vec<u16>> {
        if let Some(text) = self.0.get(name) {
            return Some(text.clone());
        }
        thread_local!(static READ: std::cell::RefCell<HashMap<String, Option<Vec<u16>>>> = Default::default());
        if let Some(text) = READ.with(|r| r.borrow().get(name).cloned()) {
            return text;
        }
        let plain = format!("{}/{name}", self.1);
        let path = if std::path::Path::new(&plain).exists() { plain } else { format!("{}/lib.{name}.d.ts", self.1) };
        let text: Option<Vec<u16>> = std::fs::read_to_string(path).ok().map(|s| s.encode_utf16().collect());
        READ.with(|r| r.borrow_mut().insert(name.to_string(), text.clone()));
        text
    }
}

fn main() {
    let lib = std::env::args().nth(1).expect("lib directory");
    let source = "const items: Array<{ id: number; name: string }> = [];\nconst found = items.find((i) => i.id === 1);\ndocument.querySelector('div')?.addEventListener('click', (e) => e.preventDefault());\nfound.name.toUpperCase();\n";
    let host = Libs(HashMap::from([("main.ts".to_string(), source.encode_utf16().collect())]), lib);
    let mut cache = ParseCache::default();
    for _ in 0..std::env::var("N").ok().and_then(|n| n.parse().ok()).unwrap_or(3) {
        let start = Instant::now();
        let options = CompilerOptions { target: Some(99), allow_non_ts_extensions: true, strict: Some(true), ..Default::default() };
        let program = Program::new_cached(&host, &["main.ts".to_string()], options, &mut cache);
        let built = start.elapsed();
        let mut checker = Checker::new(&program);
        let created = start.elapsed();
        let count = checker.semantic_diagnostics(program.file_index("main.ts").unwrap()).len();
        println!("program {:?}, checker {:?}, check {:?}, {count} diagnostics, {} files", built, created - built, start.elapsed() - created, program.files.len());
    }
}
