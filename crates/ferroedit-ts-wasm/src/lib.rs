//! The type checker behind the TypeScript worker's requests. The worker loads this module when a
//! request first needs types.
//!
//! The program is built again when a file or the options change; files whose text is unchanged keep
//! their parse. One checker serves every request between two changes, as the language service keeps
//! one for a program: the order types are first asked for decides how some of them are written.

mod json;

use std::cell::RefCell;
use std::collections::HashMap;

use js_sys::{Function, JsString};
use ferroedit_ts_checker::checker::inlay_hints::InlayHintOptions;
use ferroedit_ts_checker::checker::quick_info::Tag;
use ferroedit_ts_checker::checker::signature_help::Trigger;
use ferroedit_ts_checker::checker::Checker;
use ferroedit_ts_checker::diagnostics::{flatten, Diagnostic};
use ferroedit_ts_checker::options::CompilerOptions;
use ferroedit_ts_checker::program::{Host, ParseCache, Program};
use ferroedit_ts_services::formatting::Settings;
use wasm_bindgen::prelude::*;

/// The files the worker holds, read from JavaScript once each.
struct Files {
    read: Function,
    texts: RefCell<HashMap<String, Option<Vec<u16>>>>,
}

impl Host for Files {
    fn read(&self, file_name: &str) -> Option<Vec<u16>> {
        if let Some(text) = self.texts.borrow().get(file_name) {
            return text.clone();
        }
        let text = self
            .read
            .call1(&JsValue::NULL, &JsValue::from_str(file_name))
            .ok()
            .and_then(|v| v.dyn_into::<JsString>().ok())
            .map(|s| s.iter().collect::<Vec<u16>>());
        self.texts.borrow_mut().insert(file_name.to_string(), text.clone());
        text
    }
}

/// A program and the checker over it.
struct Session {
    // Declared first: it borrows the program, so it is dropped first.
    checker: Checker<'static>,
    _program: Box<Program>,
}

impl Session {
    fn new(program: Program) -> Session {
        let program = Box::new(program);
        // SAFETY: the box's contents neither move nor change while the session holds it, and the
        // checker that borrows them is dropped before it.
        let pointer: *const Program = &*program;
        let borrowed: &'static Program = unsafe { &*pointer };
        Session { checker: Checker::new(borrowed), _program: program }
    }
}

#[wasm_bindgen]
pub struct Service {
    files: Files,
    cache: ParseCache,
    options: CompilerOptions,
    roots: Vec<String>,
    compare: Function,
    session: Option<Session>,
}

fn string(units: &[u16], out: &mut String) {
    json::string(units, out);
}

fn text(value: &str, out: &mut String) {
    json::string(&value.encode_utf16().collect::<Vec<_>>(), out);
}

fn parts(value: &[u16], out: &mut String) {
    if value.is_empty() {
        out.push_str("[]");
        return;
    }
    out.push_str("[{\"text\":");
    string(value, out);
    out.push_str(",\"kind\":\"text\"}]");
}

fn span(start: u32, length: u32, out: &mut String) {
    out.push_str(&format!("{{\"start\":{start},\"length\":{length}}}"));
}

fn tags(tags: &[Tag], out: &mut String) {
    json::array(tags, out, |tag, out| {
        out.push_str("{\"name\":");
        string(&tag.name, out);
        if let Some(text) = &tag.text {
            out.push_str(",\"text\":");
            json::array(text, out, |part, out| {
                out.push_str("{\"text\":");
                string(part, out);
                out.push_str(",\"kind\":\"text\"}");
            });
        }
        out.push('}');
    });
}

fn diagnostic(program: &Program, d: &Diagnostic, out: &mut String) {
    out.push_str(&format!("{{\"code\":{},\"category\":{},\"messageText\":", d.message.code, d.message.category));
    string(&flatten(&d.message), out);
    if let Some(file) = d.file {
        out.push_str(&format!(",\"start\":{},\"length\":{}", d.start, d.length));
        if !d.detached {
            out.push_str(",\"file\":{\"fileName\":");
            text(&program.files[file].file_name, out);
            out.push('}');
        }
    }
    if !d.related.is_empty() {
        out.push_str(",\"relatedInformation\":");
        json::array(&d.related, out, |related, out| diagnostic(program, related, out));
    }
    if d.reports_unnecessary {
        out.push_str(",\"reportsUnnecessary\":true");
    }
    if d.reports_deprecated {
        out.push_str(",\"reportsDeprecated\":true");
    }
    out.push('}');
}

impl Service {
    fn session(&mut self) -> &mut Session {
        match self.session {
            Some(ref mut session) => session,
            None => {
                let program = Program::new_cached(&self.files, &self.roots, self.options.clone(), &mut self.cache);
                self.session.insert(Session::new(program))
            }
        }
    }

    /// The checker of the current program, and the index of `file_name` in it.
    fn at(&mut self, file_name: &str) -> Option<(&mut Checker<'static>, usize)> {
        let session = self.session();
        let file = session.checker.program.file_index(file_name)?;
        Some((&mut session.checker, file))
    }

    fn diagnostics(&mut self, file_name: &str, suggestions: bool) -> String {
        let Some((checker, file)) = self.at(file_name) else { return "[]".into() };
        let list = if suggestions { checker.suggestion_diagnostics_of(file) } else { checker.semantic_diagnostics(file) };
        let program = checker.program;
        let mut out = String::new();
        json::array(&list, &mut out, |d, out| diagnostic(program, d, out));
        out
    }
}

#[wasm_bindgen]
impl Service {
    /// `read` answers a file's text or `undefined`; `compare` is the host's `Intl.Collator`
    /// comparison.
    #[wasm_bindgen(constructor)]
    pub fn new(read: Function, compare: Function) -> Service {
        Service {
            files: Files { read, texts: RefCell::default() },
            cache: ParseCache::default(),
            options: CompilerOptions { allow_non_ts_extensions: true, ..Default::default() },
            roots: Vec::new(),
            compare,
            session: None,
        }
    }

    /// The compiler options, as name and value pairs in turn; lists are joined with commas.
    pub fn configure(&mut self, pairs: Vec<String>) {
        let mut options = CompilerOptions::default();
        for pair in pairs.chunks_exact(2) {
            options.set(&pair[0], &pair[1]);
        }
        self.options = options;
        self.session = None;
    }

    /// The files of the program, and those whose text has changed since the last call.
    pub fn sync(&mut self, roots: Vec<String>, changed: Vec<String>) {
        if !changed.is_empty() {
            let mut texts = self.files.texts.borrow_mut();
            for name in &changed {
                texts.remove(name);
            }
        }
        if !changed.is_empty() || roots != self.roots {
            self.roots = roots;
            self.session = None;
        }
    }

    #[wasm_bindgen(js_name = compilerOptionsDiagnostics)]
    pub fn compiler_options_diagnostics(&mut self) -> String {
        let roots = self.roots.clone();
        let checker = &mut self.session().checker;
        let list = checker.compiler_options_diagnostics(&roots);
        let program = checker.program;
        let mut out = String::new();
        json::array(&list, &mut out, |d, out| diagnostic(program, d, out));
        out
    }

    #[wasm_bindgen(js_name = semanticDiagnostics)]
    pub fn semantic_diagnostics(&mut self, file_name: &str) -> String {
        self.diagnostics(file_name, false)
    }

    #[wasm_bindgen(js_name = suggestionDiagnostics)]
    pub fn suggestion_diagnostics(&mut self, file_name: &str) -> String {
        self.diagnostics(file_name, true)
    }

    #[wasm_bindgen(js_name = quickInfo)]
    pub fn quick_info(&mut self, file_name: &str, position: usize) -> Option<String> {
        let (checker, file) = self.at(file_name)?;
        let info = checker.quick_info_at(file, position)?;
        let mut out = String::from("{\"kind\":");
        text(info.kind, &mut out);
        out.push_str(",\"kindModifiers\":");
        text(&info.kind_modifiers, &mut out);
        out.push_str(",\"textSpan\":");
        span(info.start, info.length, &mut out);
        out.push_str(",\"displayParts\":");
        parts(&info.display, &mut out);
        out.push_str(",\"documentation\":");
        parts(&info.documentation, &mut out);
        out.push_str(",\"tags\":");
        tags(&info.tags, &mut out);
        out.push('}');
        Some(out)
    }

    pub fn completions(&mut self, file_name: &str, position: usize) -> Option<String> {
        let compare = self.compare.clone();
        let collate = move |a: &[u16], b: &[u16]| {
            let a = JsString::from_char_code(a);
            let b = JsString::from_char_code(b);
            let order = compare.call2(&JsValue::NULL, &a, &b).ok().and_then(|v| v.as_f64()).unwrap_or(0.0);
            order.total_cmp(&0.0)
        };
        let (checker, file) = self.at(file_name)?;
        let entries = checker.completions_at(file, position, &collate)?;
        let mut out = String::from("{\"entries\":");
        json::array(&entries, &mut out, |entry, out| {
            out.push_str("{\"name\":");
            string(&entry.name, out);
            out.push_str(",\"kind\":");
            text(entry.kind, out);
            out.push_str(",\"kindModifiers\":");
            text(&entry.kind_modifiers, out);
            out.push_str(",\"sortText\":");
            text(&entry.sort_text, out);
            if let Some((start, length)) = entry.replacement {
                out.push_str(",\"replacementSpan\":");
                span(start, length, out);
            }
            out.push('}');
        });
        out.push('}');
        Some(out)
    }

    #[wasm_bindgen(js_name = completionDetails)]
    pub fn completion_details(&mut self, file_name: &str, position: usize, name: &JsString) -> Option<String> {
        let name: Vec<u16> = name.iter().collect();
        let (checker, file) = self.at(file_name)?;
        let details = checker.completion_details_at(file, position, &name)?;
        let mut out = String::from("{\"name\":");
        string(&details.name, &mut out);
        out.push_str(",\"kind\":");
        text(details.kind, &mut out);
        out.push_str(",\"kindModifiers\":");
        text(&details.kind_modifiers, &mut out);
        out.push_str(",\"displayParts\":");
        parts(&details.display, &mut out);
        out.push_str(",\"documentation\":");
        parts(&details.documentation, &mut out);
        out.push_str(",\"tags\":");
        tags(&details.tags, &mut out);
        out.push('}');
        Some(out)
    }

    /// `trigger` is 1 for a typed character, 2 for a retrigger, and anything else when invoked.
    #[wasm_bindgen(js_name = signatureHelp)]
    pub fn signature_help(&mut self, file_name: &str, position: usize, trigger: u8) -> Option<String> {
        let trigger = match trigger {
            1 => Trigger::CharacterTyped,
            2 => Trigger::Retrigger,
            _ => Trigger::Invoked,
        };
        let (checker, file) = self.at(file_name)?;
        let help = checker.signature_help_at(file, position, trigger)?;
        let mut out = format!("{{\"selectedItemIndex\":{},\"argumentIndex\":{},\"items\":", help.selected, help.argument_index);
        json::array(&help.items, &mut out, |item, out| {
            out.push_str("{\"prefixDisplayParts\":");
            parts(&item.prefix, out);
            out.push_str(",\"suffixDisplayParts\":");
            parts(&item.suffix, out);
            out.push_str(",\"separatorDisplayParts\":[{\"text\":\", \",\"kind\":\"punctuation\"}],\"parameters\":");
            json::array(&item.parameters, out, |parameter, out| {
                out.push_str("{\"displayParts\":");
                parts(&parameter.label, out);
                out.push_str(",\"documentation\":");
                parts(&parameter.documentation, out);
                out.push('}');
            });
            out.push_str(",\"documentation\":");
            parts(&item.documentation, out);
            out.push('}');
        });
        out.push('}');
        Some(out)
    }

    pub fn definition(&mut self, file_name: &str, position: usize) -> Option<String> {
        let (checker, file) = self.at(file_name)?;
        let found = checker.definition_at(file, position);
        let mut out = String::new();
        json::array(&found, &mut out, |d, out| {
            out.push_str("{\"fileName\":");
            text(&d.file_name, out);
            out.push_str(",\"textSpan\":");
            span(d.start, d.length, out);
            out.push('}');
        });
        Some(out)
    }

    /// The references, or with `rename` the places a rename writes.
    pub fn references(&mut self, file_name: &str, position: usize, rename: bool) -> Option<String> {
        let (checker, file) = self.at(file_name)?;
        let found = if rename { checker.rename_locations(file, position) } else { checker.references_at(file, position) }?;
        let mut out = String::new();
        json::array(&found, &mut out, |r, out| {
            out.push_str("{\"fileName\":");
            text(&r.file_name, out);
            out.push_str(",\"textSpan\":");
            span(r.start, r.length, out);
            if !rename {
                out.push_str(if r.write { ",\"isWriteAccess\":true" } else { ",\"isWriteAccess\":false" });
            }
            out.push('}');
        });
        Some(out)
    }

    #[wasm_bindgen(js_name = renameInfo)]
    pub fn rename_info(&mut self, file_name: &str, position: usize) -> Option<String> {
        let (checker, file) = self.at(file_name)?;
        let info = checker.rename_info(file, position);
        let mut out = String::from("{");
        if info.can_rename {
            out.push_str("\"canRename\":true,\"kind\":");
            text(info.kind, &mut out);
            out.push_str(",\"displayName\":");
            string(&info.display_name, &mut out);
            out.push_str(",\"fullDisplayName\":");
            string(&info.full_display_name, &mut out);
            out.push_str(",\"kindModifiers\":");
            text(&info.kind_modifiers, &mut out);
            out.push_str(",\"triggerSpan\":");
            span(info.trigger_start, info.trigger_length, &mut out);
        } else {
            out.push_str("\"canRename\":false,\"localizedErrorMessage\":");
            text(info.error, &mut out);
        }
        out.push('}');
        Some(out)
    }

    /// The highlights in the file itself.
    pub fn highlights(&mut self, file_name: &str, position: usize) -> Option<String> {
        let (checker, file) = self.at(file_name)?;
        let found = checker.highlights_at(file, position);
        if found.is_empty() {
            return None;
        }
        let mut out = String::from("[{\"fileName\":");
        text(file_name, &mut out);
        out.push_str(",\"highlightSpans\":");
        json::array(&found, &mut out, |h, out| {
            out.push_str("{\"textSpan\":");
            span(h.start, h.length, out);
            out.push_str(",\"kind\":");
            text(h.kind, out);
            out.push('}');
        });
        out.push_str("}]");
        Some(out)
    }

    /// The JavaScript of a file: `getEmitOutput`.
    #[wasm_bindgen(js_name = emitOutput)]
    pub fn emit_output(&mut self, file_name: &str, only_dts: bool, force_dts: bool) -> Option<String> {
        let (checker, file) = self.at(file_name)?;
        let written = checker.emit_output(file, only_dts, force_dts);
        let mut out = String::from("{\"outputFiles\":");
        json::array(&written.files, &mut out, |(name, content), out| {
            out.push_str("{\"name\":");
            json::string(&name.encode_utf16().collect::<Vec<_>>(), out);
            let mark = written.byte_order_mark && !name.ends_with(".map");
            out.push_str(if mark { ",\"writeByteOrderMark\":true,\"text\":" } else { ",\"writeByteOrderMark\":false,\"text\":" });
            json::string(content, out);
            out.push('}');
        });
        out.push_str(if written.skipped { ",\"emitSkipped\":true" } else { ",\"emitSkipped\":false" });
        out.push_str(",\"diagnostics\":");
        let program = checker.program;
        json::array(&written.diagnostics, &mut out, |d, out| diagnostic(program, d, out));
        out.push('}');
        Some(out)
    }

    /// The quick fixes of the diagnostics with `codes` from `start` to `end`.
    #[wasm_bindgen(js_name = codeFixes)]
    pub fn code_fixes(&mut self, file_name: &str, start: u32, end: u32, codes: Vec<u32>, settings: Vec<String>) -> Option<String> {
        let (checker, file) = self.at(file_name)?;
        let mut options = Settings::default();
        for pair in settings.chunks_exact(2) {
            options.set(&pair[0], &pair[1]);
        }
        let found = checker.code_fixes(file, start, end, &codes, &options);
        let mut out = String::new();
        json::array(&found, &mut out, |fix, out| {
            out.push_str("{\"fixName\":");
            text(fix.fix_name, out);
            out.push_str(",\"description\":");
            json::string(&fix.description, out);
            out.push_str(",\"changes\":");
            json::array(&fix.changes, out, |file, out| {
                out.push_str("{\"fileName\":");
                text(&file.file_name, out);
                out.push_str(",\"textChanges\":");
                json::array(&file.changes, out, |change, out| {
                    out.push_str("{\"span\":");
                    span(change.start, change.length, out);
                    out.push_str(",\"newText\":");
                    json::string(&change.new_text, out);
                    out.push('}');
                });
                out.push('}');
            });
            if let Some((file, package)) = &fix.install {
                out.push_str(",\"commands\":[{\"type\":\"install package\",\"file\":");
                text(file, out);
                out.push_str(",\"packageName\":");
                text(package, out);
                out.push_str("}]");
            }
            out.push('}');
        });
        Some(out)
    }

    /// `flags` holds the preferences: 1 literal parameter names, 2 all parameter names, 4 names
    /// that match the argument, 8 parameter types, 16 variable types, 32 hide types matching the
    /// name, 64 property types, 128 return types, 256 enum values, 512 interactive.
    #[wasm_bindgen(js_name = inlayHints)]
    pub fn inlay_hints(&mut self, file_name: &str, start: usize, length: usize, flags: u32) -> Option<String> {
        let on = |bit: u32| flags & bit != 0;
        let options = InlayHintOptions {
            parameter_names_of_literals: on(1),
            parameter_names_of_all: on(2),
            parameter_names_when_argument_matches: on(4),
            function_parameter_types: on(8),
            variable_types: on(16),
            hide_variable_types_matching_name: on(32),
            property_declaration_types: on(64),
            function_return_types: on(128),
            enum_member_values: on(256),
            interactive: on(512),
        };
        let (checker, file) = self.at(file_name)?;
        let hints = checker.inlay_hints(file, start, length, options);
        let mut out = String::new();
        json::array(&hints, &mut out, |hint, out| {
            out.push_str("{\"text\":");
            string(&hint.text, out);
            out.push_str(&format!(",\"position\":{},\"kind\":", hint.position));
            text(hint.kind, out);
            out.push('}');
        });
        Some(out)
    }
}
