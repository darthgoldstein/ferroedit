//! Runs the checker over the cases of `tests/conformance/ts-check-run.cjs`: one line of standard
//! input per case, `feature\toptions\troots\tlibDirectory`, and one line of output.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufRead, Write};

use ferroedit_ts_syntax::ast::Tree;
use ferroedit_ts_syntax::kind as k;

use ferroedit_ts_checker::checker::inlay_hints::InlayHintOptions;
use ferroedit_ts_checker::checker::references::ReferenceSpan;
use ferroedit_ts_checker::checker::signature_help::Trigger;
use ferroedit_ts_checker::checker::Checker;
use ferroedit_ts_checker::diagnostics::{flatten, Diagnostic};
use ferroedit_ts_checker::options::CompilerOptions;
use ferroedit_ts_checker::program::{Host, Program};

struct FileHost {
    files: HashMap<String, String>,
    lib_directory: String,
    cache: RefCell<HashMap<String, Option<Vec<u16>>>>,
}

impl Host for FileHost {
    fn read(&self, file_name: &str) -> Option<Vec<u16>> {
        if let Some(cached) = self.cache.borrow().get(file_name) {
            return cached.clone();
        }
        let path = match self.files.get(file_name) {
            Some(path) => Some(path.clone()),
            // Monaco's worker also finds a lib file by its short name.
            None if !file_name.contains('/') => {
                let plain = format!("{}/{file_name}", self.lib_directory);
                if std::path::Path::new(&plain).exists() {
                    Some(plain)
                } else {
                    Some(format!("{}/lib.{file_name}.d.ts", self.lib_directory))
                }
            }
            None => None,
        };
        let text = path.and_then(|p| std::fs::read_to_string(p).ok()).map(|s| s.encode_utf16().collect::<Vec<u16>>());
        self.cache.borrow_mut().insert(file_name.to_string(), text.clone());
        text
    }
}

fn options(list: &str) -> CompilerOptions {
    let mut o = CompilerOptions { target: Some(99), allow_non_ts_extensions: true, ..Default::default() };
    for pair in list.split('&').filter(|p| !p.is_empty()) {
        let (name, value) = pair.split_once('=').unwrap_or((pair, "true"));
        // Not options: what `getEmitOutput` is asked for.
        if matches!(name, "askOnlyDts" | "askForceDts") {
            o.written.insert(name.to_string(), value.to_string());
            continue;
        }
        assert!(o.set(name, value), "unknown option {name}");
    }
    o
}

/// Whether requests come before the file's diagnostics, as they do right after a keystroke.
fn fresh() -> bool {
    std::env::var_os("FRESH").is_some()
}

/// Every global symbol as `name:flags:declarations`, by name.
fn globals(checker: &Checker) -> String {
    let mut all: Vec<String> = checker.tables[checker.globals as usize]
        .entries
        .iter()
        .filter_map(|(&name, &symbol)| {
            let name = checker.atom_text(name);
            let reserved = name.starts_with("__") && !matches!(name.as_bytes().get(2), Some(b'_' | b'@' | b'#'));
            let symbol = &checker.symbols[symbol as usize];
            (!reserved).then(|| format!("{name}:{}:{}", symbol.flags, symbol.declarations.len()))
        })
        .collect();
    all.sort();
    all.join(" ")
}

/// `JSON.stringify` of a string.
fn json_string(units: &[u16], out: &mut String) {
    out.push('"');
    let mut chars = char::decode_utf16(units.iter().copied()).peekable();
    while let Some(c) = chars.next() {
        match c {
            Ok('"') => out.push_str("\\\""),
            Ok('\\') => out.push_str("\\\\"),
            Ok('\n') => out.push_str("\\n"),
            Ok('\r') => out.push_str("\\r"),
            Ok('\t') => out.push_str("\\t"),
            Ok('\u{8}') => out.push_str("\\b"),
            Ok('\u{c}') => out.push_str("\\f"),
            Ok(c) if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            Ok(c) => out.push(c),
            Err(e) => out.push_str(&format!("\\u{:04x}", e.unpaired_surrogate())),
        }
    }
    out.push('"');
}

/// `[code, category, start, length, message, related, file, unnecessary, deprecated]`, as the
/// runner writes TypeScript's.
fn diagnostic(program: &Program, d: &Diagnostic, out: &mut String) {
    let (start, length) = match d.file {
        Some(_) => (d.start.to_string(), d.length.to_string()),
        None => ("null".into(), "null".into()),
    };
    out.push_str(&format!("[{},{},{start},{length},", d.message.code, d.message.category));
    json_string(&flatten(&d.message), out);
    out.push_str(",[");
    for (i, related) in d.related.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        diagnostic(program, related, out);
    }
    out.push_str("],");
    match d.file.filter(|_| !d.detached) {
        Some(f) => json_string(&program.files[f].file_name.encode_utf16().collect::<Vec<_>>(), out),
        None => out.push_str("null"),
    }
    // The tags the editor fades or strikes a marker through for.
    out.push_str(&format!(",{},{}]", u8::from(d.reports_unnecessary), u8::from(d.reports_deprecated)));
}

/// The semantic or suggestion diagnostics of each root file.
fn diagnostics(program: &Program, roots: &[String], suggestions: bool) -> String {
    let mut out = String::from("[");
    let mut checker = Checker::new(program);
    for (i, root) in roots.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('[');
        if let Some(file) = program.file_index(root) {
            let list = if suggestions {
                checker.suggestion_diagnostics_of(file)
            } else {
                checker.service_diagnostics(file)
            };
            for (j, d) in list.iter().enumerate() {
                if j > 0 {
                    out.push(',');
                }
                diagnostic(program, d, &mut out);
            }
        }
        out.push(']');
    }
    out.push(']');
    out
}

/// The quick fixes of each diagnostic of each root file.
fn code_fixes(program: &Program, roots: &[String]) -> String {
    let mut out = String::from("[");
    let mut checker = Checker::new(program);
    for (i, root) in roots.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('[');
        if let Some(file) = program.file_index(root) {
            let source = &program.files[file];
            let syntactic = ferroedit_ts_services::syntactic::syntactic_diagnostics(&source.tree, &source.text, program.options.experimental_decorators);
            let mut list: Vec<(u32, u32, u32)> = syntactic.iter().map(|d| (d.start, d.length, d.code)).collect();
            // One about no file has no place to show.
            let semantic = checker.service_diagnostics(file);
            let nowhere = semantic.iter().filter(|d| d.file.is_none()).count();
            let from = list.len();
            list.extend(semantic.iter().map(|d| (d.start, d.length, d.message.code)));
            list.extend(checker.suggestion_diagnostics_of(file).iter().map(|d| (d.start, d.length, d.message.code)));
            for (j, &(start, length, code)) in list.iter().enumerate() {
                if j > 0 {
                    out.push(',');
                }
                let place = if (from..from + nowhere).contains(&j) { "undefined:undefined".to_string() } else { format!("{start}:{length}") };
                let mut line = format!("{place}:{code}").encode_utf16().collect::<Vec<u16>>();
                for fix in checker.code_fixes(file, start, start + length, &[code], &Default::default()) {
                    line.extend(format!(" [{}|", fix.fix_name).encode_utf16());
                    line.extend(&fix.description);
                    for f in &fix.changes {
                        line.extend(format!("|{}", f.file_name).encode_utf16());
                        for c in &f.changes {
                            line.extend(format!(";{}+{}=", c.start, c.length).encode_utf16());
                            line.extend(&c.new_text);
                        }
                    }
                    if let Some((file, package)) = &fix.install {
                        line.extend(format!("|install package {file} {package}").encode_utf16());
                    }
                    line.push(u16::from(b']'));
                }
                json_string(&line, &mut out);
            }
        }
        out.push(']');
    }
    out.push(']');
    out
}

fn locations(program: &Program, roots: &[String]) -> String {
    let mut out = String::from("[");
    let mut checker = Checker::new(program);
    for (i, root) in roots.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('[');
        if let Some(file) = program.file_index(root) {
            for (j, line) in checker.describe_locations(file).iter().enumerate() {
                if j > 0 {
                    out.push(',');
                }
                json_string(&line.encode_utf16().collect::<Vec<_>>(), &mut out);
            }
        }
        out.push(']');
    }
    out.push(']');
    out
}

/// The positions of the names of a file, as the runner lists them.
fn name_positions(tree: &Tree, text: &[u16], node: u32, out: &mut Vec<usize>) {
    let start = ferroedit_ts_syntax::utilities::token_pos_of_node(tree, text, node);
    match tree.kind(node) {
        k::IDENTIFIER | k::PRIVATE_IDENTIFIER | k::THIS_KEYWORD | k::SUPER_KEYWORD | k::STRING_LITERAL | k::THIS_TYPE => {
            out.push(start)
        }
        k::RETURN_STATEMENT | k::AWAIT_EXPRESSION | k::YIELD_EXPRESSION | k::CASE_CLAUSE | k::DEFAULT_CLAUSE => out.push(start),
        k::CONSTRUCTOR => {
            let word: Vec<u16> = "constructor".encode_utf16().collect();
            out.push(start + text[start..].windows(word.len()).position(|w| w == word.as_slice()).unwrap_or(0));
        }
        _ => {}
    }
    let mut children = Vec::new();
    tree.for_each_child(node, &mut |id| {
        children.push(id);
        false
    });
    for child in children {
        name_positions(tree, text, child, out);
    }
}

fn quick_info(program: &Program, roots: &[String]) -> String {
    let mut out = String::from("[");
    // One checker for all the files, as the worker has: the order types are first needed in
    // decides how unions are written.
    let mut checker = Checker::new(program);
    for (i, root) in roots.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('[');
        if let Some(file) = program.file_index(root) {
            let source = &program.files[file];
            let mut positions = Vec::new();
            name_positions(&source.tree, &source.text, source.tree.root, &mut positions);
            // The editor has asked for diagnostics by the time anyone hovers, unless the run is of
            // the answers before that (`FRESH`).
            if !fresh() { checker.semantic_diagnostics(file); }
            for (j, &position) in positions.iter().enumerate() {
                if j > 0 {
                    out.push(',');
                }
                let mut line: Vec<u16> = format!("{position}:").encode_utf16().collect();
                match checker.quick_info_at(file, position) {
                    None => line.extend("none".encode_utf16()),
                    Some(info) => {
                        let head = format!("{}+{}:{}:{}|", info.start, info.length, info.kind, info.kind_modifiers);
                        line.extend(head.encode_utf16());
                        line.extend(info.display);
                        line.push(u16::from(b'|'));
                        line.extend(info.documentation);
                        line.push(u16::from(b'|'));
                        for (t, tag) in info.tags.into_iter().enumerate() {
                            if t > 0 {
                                line.push(u16::from(b';'));
                            }
                            line.extend(tag.name);
                            if let Some(parts) = tag.text {
                                line.push(u16::from(b'<'));
                                for (p, part) in parts.into_iter().enumerate() {
                                    if p > 0 {
                                        line.extend("¦".encode_utf16());
                                    }
                                    line.extend(part);
                                }
                                line.push(u16::from(b'>'));
                            }
                        }
                    }
                }
                json_string(&line, &mut out);
            }
        }
        out.push(']');
    }
    out.push(']');
    out
}

fn definition(program: &Program, roots: &[String]) -> String {
    let mut out = String::from("[");
    // One checker for all the files, as the worker has: the order types are first needed in
    // decides how unions are written.
    let mut checker = Checker::new(program);
    for (i, root) in roots.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('[');
        if let Some(file) = program.file_index(root) {
            let source = &program.files[file];
            let mut positions = Vec::new();
            name_positions(&source.tree, &source.text, source.tree.root, &mut positions);
            // The editor has asked for diagnostics by the time anyone hovers, unless the run is of
            // the answers before that (`FRESH`).
            if !fresh() { checker.semantic_diagnostics(file); }
            for (j, &position) in positions.iter().enumerate() {
                if j > 0 {
                    out.push(',');
                }
                let found: Vec<String> = checker
                    .definition_at(file, position)
                    .into_iter()
                    .map(|d| {
                        let name = d.file_name.rsplit('/').next().unwrap_or_default();
                        format!("{name}@{}+{}", d.start, d.length)
                    })
                    .collect();
                let line = format!("{position}:{}", found.join(" "));
                json_string(&line.encode_utf16().collect::<Vec<_>>(), &mut out);
            }
        }
        out.push(']');
    }
    out.push(']');
    out
}

/// The positions the runner asks for signature help at, in its order.
fn signature_positions(text: &[u16]) -> Vec<(usize, Option<char>)> {
    let mut positions: Vec<(usize, Option<char>)> = Vec::new();
    let add = |position: usize, typed: Option<char>, positions: &mut Vec<(usize, Option<char>)>| {
        if !positions.contains(&(position, typed)) {
            positions.push((position, typed));
        }
    };
    for (i, &unit) in text.iter().enumerate() {
        if positions.len() >= 400 {
            break;
        }
        let c = char::from_u32(u32::from(unit)).unwrap_or(' ');
        if "(,<`{".contains(c) {
            add(i + 1, None, &mut positions);
        }
        if ")>`}".contains(c) {
            add(i, None, &mut positions);
        }
        if c == '(' || c == ',' {
            add(i + 1, Some(c), &mut positions);
        }
    }
    add(text.len(), None, &mut positions);
    positions
}

fn signature_help(program: &Program, roots: &[String]) -> String {
    let mut out = String::from("[");
    let mut checker = Checker::new(program);
    for (i, root) in roots.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('[');
        if let Some(file) = program.file_index(root) {
            if !fresh() { checker.semantic_diagnostics(file); }
            for (j, (position, typed)) in signature_positions(&program.files[file].text).into_iter().enumerate() {
                if j > 0 {
                    out.push(',');
                }
                let trigger = if typed.is_some() { Trigger::CharacterTyped } else { Trigger::Invoked };
                let typed = typed.map(String::from).unwrap_or_default();
                let mut line: Vec<u16> = format!("{position}{typed}:").encode_utf16().collect();
                let units = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
                match checker.signature_help_at(file, position, trigger) {
                    None => line.extend(units("none")),
                    Some(help) => {
                        line.extend(units(&format!("{}/{} ", help.selected, help.argument_index)));
                        for (n, item) in help.items.into_iter().enumerate() {
                            if n > 0 {
                                line.extend(units(" ‖ "));
                            }
                            line.extend(item.prefix);
                            line.extend(units("¦"));
                            for (p, parameter) in item.parameters.into_iter().enumerate() {
                                if p > 0 {
                                    line.extend(units("¦"));
                                }
                                line.extend(parameter.label);
                                line.extend(units("⟨"));
                                line.extend(parameter.documentation);
                                line.extend(units("⟩"));
                            }
                            line.extend(units("¦"));
                            line.extend(item.suffix);
                            line.extend(units("⟨"));
                            line.extend(item.documentation);
                            line.extend(units("⟩"));
                        }
                    }
                }
                json_string(&line, &mut out);
            }
        }
        out.push(']');
    }
    out.push(']');
    out
}

fn units_fnv(units: &[u16]) -> u32 {
    units.iter().fold(0x811c_9dc5u32, |hash, &u| (hash ^ u32::from(u)).wrapping_mul(0x0100_0193))
}

/// The positions the runner asks for completions at: given by it, since it takes them from
/// TypeScript's tokens.
fn completions(program: &Program, roots: &[String], positions: &str) -> String {
    let full = std::env::var_os("FULL").is_some();
    let mut groups = positions.split('/');
    let mut out = String::from("[");
    let mut checker = Checker::new(program);
    for (i, root) in roots.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('[');
        let group = groups.next().unwrap_or("");
        if let Some(file) = program.file_index(root) {
            if !fresh() { checker.semantic_diagnostics(file); }
            let mut first = true;
            let mut push = |line: Vec<u16>, out: &mut String| {
                if !first {
                    out.push(',');
                }
                first = false;
                json_string(&line, out);
            };
            let units = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
            for position in group.split(',').filter_map(|p| p.parse::<usize>().ok()) {
                let entries = checker.completions_at(file, position, &|a, b| a.cmp(b)).unwrap_or_default();
                let mut lines: Vec<u16> = Vec::new();
                for (n, e) in entries.iter().enumerate() {
                    if n > 0 {
                        lines.push(if full { 32 } else { 10 });
                    }
                    lines.extend_from_slice(&e.name);
                    let span = e.replacement.map(|(start, length)| format!("{start}+{length}")).unwrap_or_default();
                    lines.extend(units(&format!("|{}|{}|{}|{span}", e.kind, e.kind_modifiers, e.sort_text)));
                }
                let mut line = units(&format!("{position}:{}:", entries.len()));
                if full {
                    line.extend(lines);
                } else {
                    line.extend(units(&format!("{:x}", units_fnv(&lines))));
                }
                push(line, &mut out);
                for index in detail_sample(&entries) {
                    let mut line = units(&format!("{position}?"));
                    match checker.completion_details_at(file, position, &entries[index].name) {
                        None => line.extend(units("none")),
                        Some(d) => {
                            line.extend(d.name);
                            line.extend(units(&format!("|{}|{}|", d.kind, d.kind_modifiers)));
                            line.extend(d.display);
                            line.push(u16::from(b'|'));
                            line.extend(d.documentation);
                            line.push(u16::from(b'|'));
                            for (t, tag) in d.tags.into_iter().enumerate() {
                                if t > 0 {
                                    line.push(u16::from(b';'));
                                }
                                line.extend(tag.name);
                                if let Some(parts) = tag.text {
                                    line.push(u16::from(b'<'));
                                    for (p, part) in parts.into_iter().enumerate() {
                                        if p > 0 {
                                            line.extend(units("¦"));
                                        }
                                        line.extend(part);
                                    }
                                    line.push(u16::from(b'>'));
                                }
                            }
                        }
                    }
                    push(line, &mut out);
                }
            }
        }
        out.push(']');
    }
    out.push(']');
    out
}

fn detail_sample(entries: &[ferroedit_ts_checker::checker::completions::Entry]) -> Vec<usize> {
    let near: Vec<usize> = (0..entries.len()).filter(|&i| entries[i].sort_text != "15").collect();
    let step = (near.len() / 4).max(1);
    let mut chosen: Vec<usize> = near.iter().copied().step_by(step).take(4).collect();
    if !entries.is_empty() {
        chosen.push(if (entries.len() * 7) % entries.len() == 0 { entries.len() / 2 } else { 0 });
    }
    chosen
}

/// One line for every position the runner lists, of every file, asked of one checker as the
/// language service does.
fn at_positions(feature: &str, program: &Program, roots: &[String], positions: &str) -> String {
    let mut groups = positions.split('/');
    let mut checker = Checker::new(program);
    let mut out = String::from("[");
    for (i, root) in roots.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('[');
        let group = groups.next().unwrap_or("");
        if let Some(file) = program.file_index(root) {
            if !fresh() { checker.semantic_diagnostics(file); }
            for (j, position) in group.split(',').filter_map(|p| p.parse::<usize>().ok()).enumerate() {
                if j > 0 {
                    out.push(',');
                }
                let line = match feature {
                    "references" => spans(&checker.references_at(file, position).unwrap_or_default()).encode_utf16().collect(),
                    "rename" => {
                        let info = checker.rename_info(file, position);
                        if info.can_rename {
                            let mut line: Vec<u16> =
                                format!("{}+{}:{}:{}|", info.trigger_start, info.trigger_length, info.kind, info.kind_modifiers)
                                    .encode_utf16()
                                    .collect();
                            line.extend(info.display_name);
                            line.push(u16::from(b'|'));
                            line.extend(info.full_display_name);
                            line.push(u16::from(b'|'));
                            // Rename locations don't say whether they write.
                            let mut locations = checker.rename_locations(file, position).unwrap_or_default();
                            locations.iter_mut().for_each(|l| l.write = false);
                            line.extend(spans(&locations).encode_utf16());
                            line
                        } else {
                            info.error.encode_utf16().collect::<Vec<u16>>()
                        }
                    }
                    _ => checker
                        .highlights_at(file, position)
                        .into_iter()
                        .map(|h| {
                            let mark = match h.kind {
                                "reference" => "",
                                "writtenReference" => "w",
                                _ => "n",
                            };
                            format!("{}+{}{mark}", h.start, h.length)
                        })
                        .collect::<Vec<_>>()
                        .join(" ")
                        .encode_utf16()
                        .collect(),
                };
                let mut full: Vec<u16> = format!("{position}:").encode_utf16().collect();
                full.extend::<Vec<u16>>(line);
                json_string(&full, &mut out);
            }
        }
        out.push(']');
    }
    out.push(']');
    out
}

fn spans(found: &[ReferenceSpan]) -> String {
    found
        .iter()
        .map(|r| {
            let name = r.file_name.rsplit('/').next().unwrap_or_default();
            format!("{name}@{}+{}{}", r.start, r.length, if r.write { "w" } else { "" })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The preference mixes of the runner, in its order.
fn inlay_preferences() -> [InlayHintOptions; 4] {
    let all = InlayHintOptions {
        parameter_names_of_all: true,
        parameter_names_when_argument_matches: true,
        function_parameter_types: true,
        variable_types: true,
        property_declaration_types: true,
        function_return_types: true,
        enum_member_values: true,
        ..Default::default()
    };
    let literals = InlayHintOptions {
        parameter_names_of_all: false,
        parameter_names_of_literals: true,
        parameter_names_when_argument_matches: false,
        hide_variable_types_matching_name: true,
        ..all
    };
    [all, literals, InlayHintOptions { interactive: true, ..all }, InlayHintOptions::default()]
}

fn inlay_hints(program: &Program, roots: &[String]) -> String {
    let mut out = String::from("[");
    let mut checker = Checker::new(program);
    for (i, root) in roots.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('[');
        if let Some(file) = program.file_index(root) {
            if !fresh() { checker.semantic_diagnostics(file); }
            let length = program.files[file].text.len();
            let mut first = true;
            for (p, preferences) in inlay_preferences().into_iter().enumerate() {
                for (n, (start, span)) in [(0, length), (length >> 2, length >> 1)].into_iter().enumerate() {
                    if !first {
                        out.push(',');
                    }
                    first = false;
                    let mut line: Vec<u16> = format!("{p}.{n}:").encode_utf16().collect();
                    for (h, hint) in checker.inlay_hints(file, start, span, preferences).into_iter().enumerate() {
                        if h > 0 {
                            line.extend("¦".encode_utf16());
                        }
                        line.extend(format!("{}{}", hint.position, &hint.kind[..1]).encode_utf16());
                        line.extend(hint.text);
                    }
                    json_string(&line, &mut out);
                }
            }
        }
        out.push(']');
    }
    out.push(']');
    out
}

fn emit_output(program: &Program, roots: &[String]) -> String {
    let mut out = String::from("[");
    let mut checker = Checker::new(program);
    for (i, root) in roots.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let Some(file) = program.file_index(root) else {
            out.push_str("[1,[],[]]");
            continue;
        };
        let asked = |name: &str| program.options.written.get(name).is_some_and(|v| v == "true");
        let written = checker.emit_output(file, asked("askOnlyDts"), asked("askForceDts"));
        out.push_str(if written.skipped { "[1,[" } else { "[0,[" });
        for (j, (name, text)) in written.files.iter().enumerate() {
            if j > 0 {
                out.push(',');
            }
            out.push('[');
            json_string(&name.encode_utf16().collect::<Vec<_>>(), &mut out);
            out.push(',');
            json_string(text, &mut out);
            out.push_str(if written.byte_order_mark && !name.ends_with(".map") { ",1]" } else { ",0]" });
        }
        out.push_str("],[");
        for (j, d) in written.diagnostics.iter().enumerate() {
            if j > 0 {
                out.push(',');
            }
            diagnostic(program, d, &mut out);
        }
        out.push_str("]]");
    }
    out.push(']');
    out
}

fn main() {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line.expect("a manifest line");
        let parts: Vec<&str> = line.split('\t').collect();
        let [feature, option_list, roots, lib_directory, ref rest @ ..] = parts[..] else { panic!("bad manifest line {line}") };
        let positions = rest.first().copied().unwrap_or("");
        let mut files = HashMap::new();
        let mut root_names = Vec::new();
        for root in roots.split('&').filter(|r| !r.is_empty()) {
            let (name, path) = root.split_once('=').expect("name=path");
            files.insert(name.to_string(), path.to_string());
            root_names.push(name.to_string());
        }
        let host = FileHost { files, lib_directory: lib_directory.to_string(), cache: RefCell::default() };
        let program = Program::new(&host, &root_names, options(option_list));
        let result = match feature {
            "files" => program.files.iter().map(|f| f.file_name.as_str()).collect::<Vec<_>>().join(" "),
            "globals" => globals(&Checker::new(&program)),
            "diagnostics" => diagnostics(&program, &root_names, false),
            "suggestions" => diagnostics(&program, &root_names, true),
            "options" => {
                let mut out = String::from("[");
                for (j, d) in Checker::new(&program).compiler_options_diagnostics(&root_names).iter().enumerate() {
                    if j > 0 {
                        out.push(',');
                    }
                    diagnostic(&program, d, &mut out);
                }
                out.push(']');
                out
            }
            "codefixes" => code_fixes(&program, &root_names),
            "emit" => emit_output(&program, &root_names),
            "locations" => locations(&program, &root_names),
            "quickinfo" => quick_info(&program, &root_names),
            "definition" => definition(&program, &root_names),
            "signaturehelp" => signature_help(&program, &root_names),
            "completions" => completions(&program, &root_names, positions),
            "inlayhints" => inlay_hints(&program, &root_names),
            "references" | "rename" | "highlights" => at_positions(feature, &program, &root_names, positions),
            other => panic!("unknown feature {other}"),
        };
        writeln!(out, "{result}").expect("write");
        out.flush().expect("flush");
    }
}
