//! The files of a compilation: which ones there are, in what order, parsed and bound. A port of
//! the parts of `createProgram` a language service in the browser reaches.

use crate::resolution::{Mapping, Kind, Resolved, Resolver};
use ferroedit_ts_syntax::hash::HashMap;
use std::rc::Rc;

use ferroedit_ts_binder::{bind_source_file, BindOptions, Bound};
use ferroedit_ts_syntax::ast::{flags, Atom, Atoms, NodeId, Tree};
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::parser::{ModuleDetection, ParseOptions};
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;
use ferroedit_ts_syntax::diagnostic::Message;
use ferroedit_ts_syntax::diagnostics as d;
use ferroedit_ts_syntax::spelling::spelling_suggestion;

use crate::diagnostics::{Diagnostic, MessageChain};
use ferroedit_ts_syntax::parse_source_file;

use crate::options::{CompilerOptions, JSX_REACT_JSX, JSX_REACT_JSXDEV, TARGET_ESNEXT};

/// What the program asks its host for.
pub trait Host {
    /// The text of a file, or `None` when the host has no such file.
    fn read(&self, file_name: &str) -> Option<Vec<u16>>;
}

impl Host for HashMap<String, Vec<u16>> {
    fn read(&self, file_name: &str) -> Option<Vec<u16>> {
        self.get(file_name).cloned()
    }
}

/// What parsing and binding a file gives, which nothing changes afterwards.
#[derive(Clone)]
struct Parsed {
    text: Rc<Vec<u16>>,
    tree: Rc<Tree>,
    bound: Rc<Bound>,
    imports: Vec<NodeId>,
    module_augmentations: Vec<NodeId>,
    ambient_module_names: Vec<Vec<u16>>,
    synthetic_references: HashMap<(NodeId, NodeId), NodeId>,
    atom_map: Rc<Vec<Atom>>,
}

/// Parsed files kept between programs, so that an edit reparses only what it changed.
#[derive(Default)]
pub struct ParseCache {
    /// The options the entries were parsed with.
    options: String,
    files: HashMap<String, Parsed>,
    /// The atoms of every program so far.
    atoms: Atoms,
}

pub struct SourceFile {
    pub file_name: String,
    pub text: Rc<Vec<u16>>,
    pub tree: Rc<Tree>,
    pub bound: Rc<Bound>,
    /// The program's atom for each of the tree's atoms.
    pub atom_map: Rc<Vec<Atom>>,
    pub is_default_lib: bool,
    /// Whether the file was found in a package's directory, and nothing named it.
    pub external_library: bool,
    /// The module specifiers (string literals) and the module augmentation names.
    pub imports: Vec<NodeId>,
    pub module_augmentations: Vec<NodeId>,
    pub ambient_module_names: Vec<Vec<u16>>,
    /// The file each specifier in `imports` resolves to.
    pub resolved_imports: HashMap<String, usize>,
    /// Where each specifier was found, whether or not the file is part of the program.
    pub resolutions: HashMap<String, Resolved>,
    /// Module names that an `import` of this file would resolve to another file than a
    /// `require` does, where the file is read with `require`.
    pub require_only: Vec<String>,
    /// 99 for an ECMAScript module by Node's rules, 1 for CommonJS, 0 where they say nothing.
    pub implied_format: u32,
    /// The directory of the nearest `package.json`, and whether it says a `type`.
    pub package_scope: Option<(String, bool)>,
    pub checker_reference_files: Vec<String>,
    /// The errors of the program's steps at this file's reference directives.
    pub reference_errors: Vec<Diagnostic>,
    /// The `this.name` references the checker asks flow analysis about, by the property
    /// declaration and the constructor or static block where it looks.
    pub synthetic_references: HashMap<(NodeId, NodeId), NodeId>,
}

pub struct Program {
    pub options: CompilerOptions,
    pub files: Vec<SourceFile>,
    /// The errors of the program's steps that are in no file.
    pub global_errors: Vec<Diagnostic>,
    pub atoms: Atoms,
    by_name: HashMap<String, usize>,
}

const LIBS: &[(&str, &str)] = &include!("libs.in");

/// The file of a `--lib` value; a name listed twice stands for its last file, as in `libMap`.
pub fn lib_file_of(name: &str) -> Option<&'static str> {
    LIBS.iter().rev().find(|&&(n, _)| n == name).map(|&(_, f)| f)
}

fn lib_priority(file_name: &str) -> usize {
    let base = file_name.rsplit('/').next().unwrap_or(file_name);
    if base == "lib.d.ts" || base == "lib.es6.d.ts" {
        return 0;
    }
    let name = base.strip_prefix("lib.").unwrap_or(base);
    let name = name.strip_suffix(".d.ts").unwrap_or(name);
    match LIBS.iter().position(|&(n, _)| n == name) {
        Some(index) => index + 1,
        None => LIBS.len() + 2,
    }
}

/// An entry point that is not there, with why it was asked for.
fn not_included(message: ferroedit_ts_syntax::diagnostic::Message, name: &str, reason: ferroedit_ts_syntax::diagnostic::Message) -> Diagnostic {
    let name: Vec<u16> = name.encode_utf16().collect();
    let mut chain = MessageChain::new(message, &[&name]);
    let mut because = MessageChain::new(d::The_file_is_in_the_program_because_Colon, &[]);
    because.next = vec![MessageChain::new(reason, &[&name])];
    chain.next = vec![because];
    Diagnostic::new(None, 0, 0, chain)
}

/// `getDefaultLibFileName` of Monaco's TypeScript worker.
pub fn default_lib_file_name(options: &CompilerOptions, has_lib: &dyn Fn(&str) -> bool) -> String {
    let target = options.target;
    match target {
        Some(99) | Some(2..=7) | None => {}
        Some(0) | Some(1) => return "lib.d.ts".into(),
        Some(_) => {}
    }
    if target == Some(TARGET_ESNEXT) {
        let esnext = "lib.esnext.full.d.ts";
        if has_lib(esnext) {
            return esnext.into();
        }
    }
    let year = 2013 + target.filter(|&t| t != 0).unwrap_or(99);
    let eslib = format!("lib.es{year}.full.d.ts");
    if has_lib(&eslib) {
        eslib
    } else {
        "lib.es6.d.ts".into()
    }
}

/// The length of the root of a path or URI: `file:///`, `/`, `c:/`, or 0.
pub(crate) fn root_length(path: &str) -> usize {
    if path.starts_with('/') {
        return 1;
    }
    if let Some(scheme) = path.find("://") {
        let authority = scheme + 3;
        return match path[authority..].find('/') {
            Some(slash) => authority + slash + 1,
            None => path.len(),
        };
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return if bytes.get(2) == Some(&b'/') { 3 } else { 2 };
    }
    0
}

/// `getImpliedNodeFormatForEmit`: under Node's module kinds every file has a format; otherwise
/// only its extension or `package.json` gives one.
fn implied_format(file_name: &str, node_kinds: bool, read: &dyn Fn(&str) -> Option<String>) -> u32 {
    if file_name.ends_with(".mts") || file_name.ends_with(".mjs") {
        return 99;
    }
    if file_name.ends_with(".cts") || file_name.ends_with(".cjs") {
        return 1;
    }
    // Any other file, such as `.json`, has no format of its own.
    if ![".ts", ".tsx", ".js", ".jsx"].iter().any(|e| file_name.ends_with(e)) {
        return 0;
    }
    let other = if node_kinds { 1 } else { 0 };
    let mut current = directory_path(file_name).to_string();
    loop {
        if let Some(text) = read(&combine_paths(&current, "package.json")) {
            let package = serde_json::from_str::<serde_json::Value>(&text).ok();
            return match package.as_ref().and_then(|p| p.get("type")).and_then(|t| t.as_str()) {
                Some("module") => 99,
                Some("commonjs") => 1,
                _ => other,
            };
        }
        let parent = directory_path(&current).to_string();
        if parent == current || parent.is_empty() {
            return other;
        }
        current = parent;
    }
}

fn package_scope(file_name: &str, read: &dyn Fn(&str) -> Option<String>) -> Option<(String, bool)> {
    let mut current = directory_path(file_name).to_string();
    loop {
        if let Some(text) = read(&combine_paths(&current, "package.json")) {
            let package = serde_json::from_str::<serde_json::Value>(&text).ok();
            let typed = package.as_ref().and_then(|p| p.get("type")).and_then(|t| t.as_str()).is_some_and(|t| !t.is_empty());
            return Some((current, typed));
        }
        let parent = directory_path(&current).to_string();
        if parent == current || parent.is_empty() {
            return None;
        }
        current = parent;
    }
}

/// Whether Node would read a file as an ECMAScript module.
fn is_esm_file(file_name: &str, read: &dyn Fn(&str) -> Option<String>) -> bool {
    implied_format(file_name, true, read) == 99
}

pub fn normalize_path(path: &str) -> String {
    let path = path.replace('\\', "/");
    let root = root_length(&path);
    let mut parts: Vec<&str> = Vec::new();
    for part in path[root..].split('/') {
        match part {
            "" | "." => {}
            ".." => match parts.last() {
                Some(&last) if last != ".." => {
                    parts.pop();
                }
                _ if root == 0 => parts.push(".."),
                _ => {}
            },
            other => parts.push(other),
        }
    }
    let mut out = String::from(&path[..root]);
    out.push_str(&parts.join("/"));
    if path.ends_with('/') && !out.ends_with('/') && !parts.is_empty() {
        out.push('/');
    }
    out
}

pub fn directory_path(path: &str) -> &str {
    let root = root_length(path);
    if path.len() == root {
        return path;
    }
    let trimmed = path.strip_suffix('/').unwrap_or(path);
    let slash = trimmed.rfind('/').unwrap_or(0);
    &path[..slash.max(root)]
}

pub fn combine_paths(directory: &str, path: &str) -> String {
    if root_length(path) != 0 || directory.is_empty() {
        return path.to_string();
    }
    if directory.ends_with('/') {
        format!("{directory}{path}")
    } else {
        format!("{directory}/{path}")
    }
}

pub fn is_external_module_name_relative(name: &[u16]) -> bool {
    let name = String::from_utf16_lossy(name);
    name == "." || name == ".." || name.starts_with("./") || name.starts_with("../") || root_length(&name) != 0
}

const TS_EXTENSIONS: &[&str] = &[".ts", ".tsx", ".d.ts"];
const JS_EXTENSIONS: &[&str] = &[".js", ".jsx"];

struct Builder<'a> {
    host: &'a dyn Host,
    options: &'a CompilerOptions,
    default_lib_path: String,
    files: Vec<Option<SourceFile>>,
    by_name: HashMap<String, Option<usize>>,
    default_libs: Vec<usize>,
    others: Vec<usize>,
    skip_default_lib: bool,
    cache: &'a mut ParseCache,
}

impl Builder<'_> {
    fn has_file(&self, file_name: &str) -> bool {
        self.by_name.get(&normalize_path(file_name)).is_some_and(Option::is_some)
    }

    fn process_root(&mut self, file_name: &str, is_default_lib: bool, ignore_no_default_lib: bool) {
        let name = normalize_path(file_name);
        self.source_file_from_reference(&name, is_default_lib, ignore_no_default_lib);
    }

    fn source_file_from_reference(&mut self, name: &str, is_default_lib: bool, ignore: bool) -> Option<usize> {
        let base = name.rsplit('/').next().unwrap_or(name);
        if base.contains('.') {
            let lower = name.to_string();
            let supported = TS_EXTENSIONS.iter().chain([".cts", ".mts", ".d.cts", ".d.mts"].iter()).any(|e| lower.ends_with(e))
                || (self.options.allow_js()
                    && JS_EXTENSIONS.iter().chain([".mjs", ".cjs"].iter()).any(|e| lower.ends_with(e)));
            if !self.options.allow_non_ts_extensions && !supported {
                return None;
            }
            return self.find_source_file(name, is_default_lib, ignore);
        }
        if self.options.allow_non_ts_extensions {
            if let Some(file) = self.find_source_file(name, is_default_lib, ignore) {
                return Some(file);
            }
        }
        for extension in TS_EXTENSIONS {
            if let Some(file) = self.find_source_file(&format!("{name}{extension}"), is_default_lib, ignore) {
                return Some(file);
            }
        }
        if self.options.allow_js() {
            for extension in JS_EXTENSIONS {
                if let Some(file) = self.find_source_file(&format!("{name}{extension}"), is_default_lib, ignore) {
                    return Some(file);
                }
            }
        }
        None
    }

    fn is_supported_extension(&self, name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        TS_EXTENSIONS.iter().chain([".cts", ".mts", ".d.cts", ".d.mts"].iter()).any(|e| lower.ends_with(e))
            || (self.options.allow_js() && JS_EXTENSIONS.iter().chain([".mjs", ".cjs"].iter()).any(|e| lower.ends_with(e)))
    }

    /// The supported extensions as the errors list them.
    fn supported_extensions(&self) -> String {
        let mut all = vec![".ts", ".tsx", ".d.ts"];
        if self.options.allow_js() {
            all.extend([".js", ".jsx"]);
        }
        all.extend([".cts", ".d.cts"]);
        if self.options.allow_js() {
            all.push(".cjs");
        }
        all.extend([".mts", ".d.mts"]);
        if self.options.allow_js() {
            all.push(".mjs");
        }
        format!("'{}'", all.join("', '"))
    }

    /// A `/// <reference types>` name, found as Node resolution finds a package's declarations.
    fn resolve_type_reference(&self, name: &str, containing_file: &str) -> Option<String> {
        let exists = |candidate: &str| {
            self.by_name.get(candidate).map_or_else(|| self.host.read(candidate).is_some(), |f| f.is_some())
        };
        let mangled = match name.strip_prefix('@') {
            Some(scoped) => scoped.replacen('/', "__", 1),
            None => name.to_string(),
        };
        let mut current = directory_path(containing_file).to_string();
        loop {
            for package in [format!("node_modules/{name}"), format!("node_modules/@types/{mangled}")] {
                let base = normalize_path(&combine_paths(&current, &package));
                let found = [format!("{base}.d.ts"), format!("{base}/index.d.ts")].into_iter().find(|c| exists(c));
                if found.is_some() {
                    return found;
                }
            }
            let parent = directory_path(&current).to_string();
            if parent == current || parent.is_empty() {
                return None;
            }
            current = parent;
        }
    }

    fn find_source_file(&mut self, file_name: &str, is_default_lib: bool, ignore_no_default_lib: bool) -> Option<usize> {
        if let Some(&known) = self.by_name.get(file_name) {
            return known;
        }
        let Some(text) = self.host.read(file_name) else {
            self.by_name.insert(file_name.to_string(), None);
            return None;
        };
        let file = self.load(file_name, text);
        let index = self.files.len();
        self.files.push(None);
        self.by_name.insert(file_name.to_string(), Some(index));
        self.skip_default_lib |= file.tree.has_no_default_lib && !ignore_no_default_lib;

        let referenced: Vec<String> =
            file.tree.referenced_files.iter().map(|r| String::from_utf16_lossy(&r.file_name)).collect();
        let libs: Vec<String> =
            file.tree.lib_reference_directives.iter().map(|r| String::from_utf16_lossy(&r.file_name)).collect();
        let imports = file.imports.clone();
        let module_names: Vec<Vec<u16>> = imports.iter().map(|&n| file.tree.text(n).to_vec()).collect();
        let is_js = file.tree.flags(file.tree.root) & flags::JAVASCRIPT_FILE != 0;
        let mut in_jsdoc: Vec<bool> = imports.iter().map(|&n| file.tree.flags(n) & flags::JSDOC != 0).collect();
        // The helper library and the JSX runtime are imported without being written.
        let mut module_names = module_names;
        if is_js || !file.tree.is_declaration_file && (self.options.isolated_modules() || file.tree.external_module_indicator != 0) {
            let mut synthesized = Vec::new();
            if self.options.import_helpers {
                synthesized.push("tslib".to_string());
            }
            synthesized.extend(jsx_runtime_import(&file.tree, self.options));
            for name in synthesized.into_iter().rev() {
                module_names.insert(0, name.encode_utf16().collect());
                in_jsdoc.insert(0, false);
            }
        }

        let mut checker_refs = Vec::new();
        let mut reference_errors = Vec::new();
        let error = |span: (u32, u32), message: Message, args: &[&str]| {
            let args: Vec<Vec<u16>> = args.iter().map(|a| a.encode_utf16().collect()).collect();
            let args: Vec<&[u16]> = args.iter().map(Vec::as_slice).collect();
            Diagnostic::new(Some(index), span.0, span.1 - span.0, MessageChain::new(message, &args))
        };
        let reference_spans: Vec<(u32, u32)> = file.tree.referenced_files.iter().map(|r| (r.pos, r.end)).collect();
        let type_references: Vec<((u32, u32), String)> = file
            .tree
            .type_reference_directives
            .iter()
            .map(|r| ((r.pos, r.end), String::from_utf16_lossy(&r.file_name)))
            .collect();
        let lib_spans: Vec<(u32, u32)> = file.tree.lib_reference_directives.iter().map(|r| (r.pos, r.end)).collect();
        if !self.options.no_resolve {
            for (reference, &span) in referenced.iter().zip(&reference_spans) {
                let resolved = if root_length(reference) != 0 {
                    normalize_path(reference)
                } else {
                    normalize_path(&combine_paths(directory_path(file_name), reference))
                };
                checker_refs.push(resolved.clone());
                let target = self.source_file_from_reference(&resolved, is_default_lib, false);
                let has_extension = resolved.rsplit('/').next().is_some_and(|base| base.contains('.'));
                if has_extension {
                    if !self.options.allow_non_ts_extensions && !self.is_supported_extension(&resolved) {
                        let lower = resolved.to_ascii_lowercase();
                        if JS_EXTENSIONS.iter().chain([".mjs", ".cjs"].iter()).any(|e| lower.ends_with(e)) {
                            reference_errors.push(error(
                                span,
                                d::File_0_is_a_JavaScript_file_Did_you_mean_to_enable_the_allowJs_option,
                                &[&resolved],
                            ));
                        } else {
                            let supported = self.supported_extensions();
                            reference_errors.push(error(
                                span,
                                d::File_0_has_an_unsupported_extension_The_only_supported_extensions_are_1,
                                &[&resolved, &supported],
                            ));
                        }
                    } else if target.is_none() {
                        reference_errors.push(error(span, d::File_0_not_found, &[&resolved]));
                    } else if target == Some(index) {
                        reference_errors.push(error(span, d::A_file_cannot_have_a_reference_to_itself, &[]));
                    }
                } else if target.is_none() {
                    if self.options.allow_non_ts_extensions {
                        reference_errors.push(error(span, d::File_0_not_found, &[&resolved]));
                    } else {
                        let supported = self.supported_extensions();
                        reference_errors.push(error(
                            span,
                            d::Could_not_resolve_the_path_0_with_the_extensions_Colon_1,
                            &[&resolved, &supported],
                        ));
                    }
                }
            }
            for (span, name) in &type_references {
                match self.resolve_type_reference(name, file_name) {
                    Some(resolved) => {
                        self.find_source_file(&resolved, false, false);
                    }
                    None => reference_errors.push(error(*span, d::Cannot_find_type_definition_file_for_0, &[name])),
                }
            }
        }
        if !self.options.no_lib {
            for (lib, &span) in libs.iter().zip(&lib_spans) {
                let name = lib.to_ascii_lowercase();
                if let Some(lib_file) = lib_file_of(&name) {
                    let path = combine_paths(&self.default_lib_path, lib_file);
                    self.process_root(&path, true, true);
                } else {
                    let unqualified = name.strip_prefix("lib.").unwrap_or(&name);
                    let unqualified = unqualified.strip_suffix(".d.ts").unwrap_or(unqualified);
                    let unqualified: Vec<u16> = unqualified.encode_utf16().collect();
                    match spelling_suggestion(&unqualified, LIBS.iter().map(|&(n, _)| n)) {
                        Some(suggestion) => reference_errors.push(error(
                            span,
                            d::Cannot_find_lib_definition_for_0_Did_you_mean_1,
                            &[&name, suggestion],
                        )),
                        None => reference_errors.push(error(span, d::Cannot_find_lib_definition_for_0, &[&name])),
                    }
                }
            }
        }
        let mut resolved_imports = HashMap::default();
        let mut resolutions = HashMap::default();
        let mut require_only = Vec::new();
        // Only Node's own resolution reads an `import` and a `require` apart.
        let by_require = matches!(self.options.emit_module_resolution_kind(), 3 | 99)
            && !is_esm_file(file_name, &|t: &str| self.host.read(t).map(|text| String::from_utf16_lossy(&text)));
        for (i, name) in module_names.iter().enumerate() {
            let resolved = self.resolve_module(name, file_name, None);
            if by_require {
                let imported = self.resolve_module(name, file_name, Some(true));
                if imported.map(|r| r.file_name) != resolved.as_ref().map(|r| r.file_name.clone()) {
                    require_only.push(String::from_utf16_lossy(name));
                }
            }
            let Some(resolved) = resolved else { continue };
            let is_js_target = matches!(resolved.extension.as_str(), ".js" | ".jsx" | ".mjs" | ".cjs");
            let needs_jsx = matches!(resolved.extension.as_str(), ".tsx" | ".jsx") && self.options.jsx.is_none();
            // A script from a package is not read, nor one the options do not take.
            let should_add = !self.options.no_resolve
                && !needs_jsx
                && !(is_js_target && (resolved.is_external_library() || !self.options.allow_js() && self.options.no_implicit_any()))
                && !(resolved.extension == ".json" && !self.options.resolve_json_module())
                && (is_js || !in_jsdoc[i]);
            let target = if should_add {
                self.find_source_file(&resolved.file_name, false, false)
            } else {
                self.by_name.get(&resolved.file_name).copied().flatten()
            };
            let specifier = String::from_utf16_lossy(name);
            if let Some(target) = target {
                resolved_imports.insert(specifier.clone(), target);
            }
            resolutions.insert(specifier, resolved);
        }

        let mut file = file;
        file.is_default_lib = is_default_lib;
        file.resolved_imports = resolved_imports;
        file.resolutions = resolutions;
        file.require_only = require_only;
        file.implied_format = {
            let read = |t: &str| self.host.read(t).map(|text| String::from_utf16_lossy(&text));
            implied_format(file_name, matches!(self.options.emit_module_kind(), 100..=199), &read)
        };
        if matches!(self.options.emit_module_kind(), 100..=199) {
            let read = |t: &str| self.host.read(t).map(|text| String::from_utf16_lossy(&text));
            file.package_scope = package_scope(file_name, &read);
        }
        file.checker_reference_files = checker_refs;
        file.reference_errors = reference_errors;
        self.files[index] = Some(file);
        if is_default_lib {
            self.default_libs.push(index);
        } else {
            self.others.push(index);
        }
        Some(index)
    }

    /// Resolves an import as the language service does for a host that resolves nothing itself.
    fn resolve_module(&self, name: &[u16], containing_file: &str, as_import: Option<bool>) -> Option<Resolved> {
        let name = String::from_utf16_lossy(name);
        let exists = |t: &str| self.by_name.get(t).map_or_else(|| self.host.read(t).is_some(), |f| f.is_some());
        let read = |t: &str| self.host.read(t).map(|text| String::from_utf16_lossy(&text));
        let kind = match self.options.emit_module_resolution_kind() {
            1 => Kind::Classic,
            2 => Kind::Node10,
            3 | 99 => Kind::Node16,
            _ => Kind::Bundler,
        };
        // The format of the importing file decides how Node reads its imports.
        let esm = match kind {
            _ if as_import.is_some() => as_import == Some(true),
            Kind::Bundler => true,
            Kind::Node16 => is_esm_file(containing_file, &read),
            _ => false,
        };
        let mapping = Mapping::new(&self.options.written);
        let resolver = Resolver { mapping: &mapping, exists: &exists, read: &read, kind, resolve_json: self.options.resolve_json_module(), esm };
        resolver.resolve(&name, containing_file)
    }

    fn load(&mut self, file_name: &str, text: Vec<u16>) -> SourceFile {
        let parsed = match self.cache.files.get(file_name) {
            Some(parsed) if *parsed.text == text => parsed.clone(),
            _ => {
                let mut parsed = self.parse(file_name, text);
                let mut atom_map = vec![0];
                while let Some(text) = parsed.tree.atoms.try_get(atom_map.len() as Atom) {
                    atom_map.push(self.cache.atoms.intern(text));
                }
                parsed.atom_map = Rc::new(atom_map);
                self.cache.files.insert(file_name.to_string(), parsed.clone());
                parsed
            }
        };
        let Parsed { text, tree, bound, imports, module_augmentations, ambient_module_names, synthetic_references, atom_map } = parsed;
        SourceFile {
            file_name: file_name.to_string(),
            text,
            tree,
            bound,
            atom_map,
            is_default_lib: false,
            external_library: false,
            imports,
            module_augmentations,
            ambient_module_names,
            resolved_imports: HashMap::default(),
            resolutions: HashMap::default(),
            require_only: Vec::new(),
            implied_format: 0,
            package_scope: None,
            checker_reference_files: Vec::new(),
            synthetic_references,
            reference_errors: Vec::new(),
        }
    }

    fn parse(&self, file_name: &str, text: Vec<u16>) -> Parsed {
        let detection = match self.options.emit_module_detection_kind() {
            1 => ModuleDetection::Syntax,
            3 => ModuleDetection::Force,
            _ => ModuleDetection::Auto {
                react_jsx: matches!(self.options.jsx, Some(JSX_REACT_JSX) | Some(JSX_REACT_JSXDEV)),
            },
        };
        let script_kind = script_kind_of(file_name, self.options);
        let mut tree = parse_source_file(
            file_name,
            &text,
            ParseOptions { language_version: self.options.emit_script_target(), script_kind, module_detection: detection },
        );
        let bind_options = BindOptions {
            target: self.options.emit_script_target(),
            always_strict: self.options.always_strict(),
            allow_unreachable_code: self.options.allow_unreachable_code,
            allow_unused_labels: self.options.allow_unused_labels,
            preserve_const_enums: self.options.preserve_const_enums(),
            no_fallthrough_cases_in_switch: self.options.no_fallthrough_cases_in_switch,
        };
        let synthetic_references = synthesize_property_references(&mut tree);
        let bound = bind_source_file(&mut tree, &text, file_name, bind_options);
        let (imports, module_augmentations, ambient_module_names) = module_references(&mut tree, &bound, self.options);
        Parsed {
            atom_map: Rc::default(),
            text: Rc::new(text),
            tree: Rc::new(tree),
            bound: Rc::new(bound),
            imports,
            module_augmentations,
            ambient_module_names,
            synthetic_references,
        }
    }
}

/// `getScriptKind` of Monaco's TypeScript worker.
pub fn script_kind_of(file_name: &str, options: &CompilerOptions) -> u8 {
    use ferroedit_ts_syntax::parser::{SCRIPT_KIND_JS, SCRIPT_KIND_JSX, SCRIPT_KIND_TS, SCRIPT_KIND_TSX};
    match &file_name[file_name.rfind('.').map_or(0, |i| i + 1)..] {
        "ts" => SCRIPT_KIND_TS,
        "tsx" => SCRIPT_KIND_TSX,
        "js" => SCRIPT_KIND_JS,
        "jsx" => SCRIPT_KIND_JSX,
        _ if options.allow_js() => SCRIPT_KIND_JS,
        _ => SCRIPT_KIND_TS,
    }
}

/// `getJSXRuntimeImport` of `getJSXImplicitImportBase`.
fn jsx_runtime_import(tree: &Tree, options: &CompilerOptions) -> Option<String> {
    let pragma = |name: &str| {
        tree.jsx_pragmas.iter().rfind(|p| p.0 == name).and_then(|p| p.1.as_ref()).map(|v| String::from_utf16_lossy(v))
    };
    let (source, runtime) = (pragma("jsximportsource"), pragma("jsxruntime"));
    if runtime.as_deref() == Some("classic") {
        return None;
    }
    let dev = options.jsx == Some(crate::options::JSX_REACT_JSXDEV);
    let automatic = dev
        || options.jsx == Some(crate::options::JSX_REACT_JSX)
        || options.jsx_import_source.as_ref().is_some_and(|s| !s.is_empty())
        || source.is_some()
        || runtime.as_deref() == Some("automatic");
    if !automatic {
        return None;
    }
    let base = source.or_else(|| options.jsx_import_source.clone()).unwrap_or_else(|| "react".to_string());
    Some(format!("{base}/{}", if dev { "jsx-dev-runtime" } else { "jsx-runtime" }))
}

/// `collectExternalModuleReferences`.
fn module_references(tree: &mut Tree, bound: &Bound, options: &CompilerOptions) -> (Vec<NodeId>, Vec<NodeId>, Vec<Vec<u16>>) {
    let _ = bound;
    let root = tree.root;
    let is_js = tree.flags(root) & flags::JAVASCRIPT_FILE != 0;
    let external = tree.external_module_indicator != 0;
    let mut out = (Vec::new(), Vec::new(), Vec::new());
    let statements = tree.elements(root, F::Statements).to_vec();
    for statement in statements {
        collect_module_references(tree, statement, false, external, &mut out);
    }
    if tree.flags(root) & flags::POSSIBLY_CONTAINS_DYNAMIC_IMPORT != 0 || is_js {
        dynamic_imports(tree, root, is_js, &mut out.0);
    }
    let _ = options;
    out
}

fn external_module_name(tree: &Tree, node: NodeId) -> NodeId {
    match tree.kind(node) {
        k::IMPORT_DECLARATION | k::EXPORT_DECLARATION | k::JS_DOC_IMPORT_TAG => tree.child(node, F::ModuleSpecifier),
        k::IMPORT_EQUALS_DECLARATION => {
            let reference = tree.child(node, F::ModuleReference);
            if tree.kind(reference) == k::EXTERNAL_MODULE_REFERENCE {
                tree.child(reference, F::Expression)
            } else {
                0
            }
        }
        _ => 0,
    }
}

fn collect_module_references(
    tree: &mut Tree,
    node: NodeId,
    in_ambient: bool,
    external: bool,
    out: &mut (Vec<NodeId>, Vec<NodeId>, Vec<Vec<u16>>),
) {
    match tree.kind(node) {
        k::IMPORT_DECLARATION | k::IMPORT_EQUALS_DECLARATION | k::EXPORT_DECLARATION => {
            let name = external_module_name(tree, node);
            if name != 0 && tree.kind(name) == k::STRING_LITERAL {
                let text = tree.text(name);
                if !text.is_empty() && (!in_ambient || !is_external_module_name_relative(text)) {
                    out.0.push(name);
                }
            }
        }
        k::MODULE_DECLARATION => {
            if u::is_ambient_module(tree, node)
                && (in_ambient || u::has_syntactic_modifier(tree, node, 128) || tree.is_declaration_file)
            {
                let name = tree.child(node, F::Name);
                let name_text = u::text_of_identifier_or_literal(tree, name);
                if external || (in_ambient && !is_external_module_name_relative(&name_text)) {
                    out.1.push(name);
                } else if !in_ambient {
                    if tree.is_declaration_file {
                        out.2.push(name_text);
                    }
                    let body = tree.child(node, F::Body);
                    if body != 0 {
                        let statements = tree.elements(body, F::Statements).to_vec();
                        for statement in statements {
                            collect_module_references(tree, statement, true, external, out);
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

/// `forEachDynamicImportOrRequireCall`: `import()`, `require()` in JavaScript, and import types.
fn dynamic_imports(tree: &Tree, node: NodeId, is_js: bool, out: &mut Vec<NodeId>) {
    let string_arg = |tree: &Tree, call: NodeId| -> NodeId {
        let arguments = tree.elements(call, F::Arguments);
        match arguments.first() {
            Some(&a) if u::is_string_literal_like(tree, a) => a,
            _ => 0,
        }
    };
    let mut found = 0;
    match tree.kind(node) {
        k::CALL_EXPRESSION => {
            let expression = tree.child(node, F::Expression);
            let arguments = tree.elements(node, F::Arguments);
            if tree.kind(expression) == k::IMPORT_KEYWORD && !arguments.is_empty() {
                found = string_arg(tree, node);
            } else if is_js
                && tree.kind(expression) == k::IDENTIFIER
                && u::text_is(tree.text(expression), "require")
                && arguments.len() == 1
            {
                found = string_arg(tree, node);
            }
        }
        k::IMPORT_TYPE => {
            let argument = tree.child(node, F::Argument);
            if tree.kind(argument) == k::LITERAL_TYPE {
                let literal = tree.child(argument, F::Literal);
                if tree.kind(literal) == k::STRING_LITERAL {
                    found = literal;
                }
            }
        }
        k::JS_DOC_IMPORT_TAG => {
            let name = tree.child(node, F::ModuleSpecifier);
            if name != 0 && tree.kind(name) == k::STRING_LITERAL && !tree.text(name).is_empty() {
                found = name;
            }
        }
        _ => {}
    }
    if found != 0 {
        out.push(found);
    }
    tree.for_each_child(node, &mut |child| {
        dynamic_imports(tree, child, is_js, out);
        false
    });
    if is_js {
        for &doc in tree.js_doc(node) {
            dynamic_imports(tree, doc, is_js, out);
        }
    }
}

impl Program {
    /// `createProgram` over the root files a host lists.
    pub fn new(host: &dyn Host, root_names: &[String], options: CompilerOptions) -> Program {
        Program::new_cached(host, root_names, options, &mut ParseCache::default())
    }

    /// `new`, reusing what `cache` holds of files whose text has not changed.
    pub fn new_cached(host: &dyn Host, root_names: &[String], options: CompilerOptions, cache: &mut ParseCache) -> Program {
        let key = format!("{options:?}");
        if cache.options != key {
            cache.files.clear();
            cache.atoms = Atoms::default();
            cache.options = key;
        }
        let has = |name: &str| host.read(name).is_some();
        let default_lib = default_lib_file_name(&options, &has);
        let mut builder = Builder {
            host,
            options: &options,
            default_lib_path: directory_path(&default_lib).to_string(),
            files: Vec::new(),
            by_name: HashMap::default(),
            default_libs: Vec::new(),
            others: Vec::new(),
            skip_default_lib: false,
            cache,
        };
        for name in root_names {
            builder.process_root(name, false, false);
        }
        let mut global_errors = Vec::new();
        // The entry points `types` names.
        if !root_names.is_empty() {
            for name in options.types.iter().flatten() {
                match builder.resolve_type_reference(name, "__inferred type names__.ts") {
                    Some(resolved) => {
                        builder.find_source_file(&resolved, false, false);
                    }
                    None => global_errors.push(not_included(
                        d::Cannot_find_type_definition_file_for_0,
                        name,
                        d::Entry_point_of_type_library_0_specified_in_compilerOptions,
                    )),
                }
            }
        }
        if !root_names.is_empty() && !(options.no_lib || builder.skip_default_lib) {
            match &options.lib {
                None => builder.process_root(&default_lib, true, false),
                Some(libs) => {
                    for lib in libs {
                        builder.process_root(lib, true, false);
                        if !builder.has_file(lib) {
                            global_errors.push(not_included(d::File_0_not_found, lib, d::Library_0_specified_in_compilerOptions));
                        }
                    }
                }
            }
        }
        let Builder { files, by_name, mut default_libs, others, cache, .. } = builder;
        let mut files: Vec<Option<SourceFile>> = files;
        default_libs.sort_by_key(|&i| lib_priority(&files[i].as_ref().unwrap().file_name));
        let order: Vec<usize> = default_libs.into_iter().chain(others).collect();
        let mut new_index = vec![0; files.len()];
        for (new, &old) in order.iter().enumerate() {
            new_index[old] = new;
        }
        let mut sorted: Vec<SourceFile> = order.iter().map(|&i| files[i].take().unwrap()).collect();
        for file in &mut sorted {
            for target in file.resolved_imports.values_mut() {
                *target = new_index[*target];
            }
        }
        let by_name = by_name.into_iter().filter_map(|(k, v)| v.map(|v| (k, new_index[v]))).collect();
        cache.atoms.freeze();
        let atoms = cache.atoms.clone();
        for file in &mut sorted {
            file.external_library = file.file_name.contains("/node_modules/") && !root_names.iter().any(|r| normalize_path(r) == normalize_path(&file.file_name));
        }
        Program { options, files: sorted, global_errors, atoms, by_name }
    }

    pub fn file_index(&self, file_name: &str) -> Option<usize> {
        self.by_name.get(&normalize_path(file_name)).copied()
    }
}

/// TypeScript makes up a `this.name` node to ask whether a constructor or a static block assigns a
/// property. The tree is not changed once checking starts, so the nodes are made here. Nothing
/// reaches them from the root.
fn synthesize_property_references(tree: &mut Tree) -> HashMap<(NodeId, NodeId), NodeId> {
    let mut references = HashMap::default();
    if tree.is_declaration_file {
        return references;
    }
    for class in 1..tree.nodes.len() as NodeId {
        if !matches!(tree.kind(class), k::CLASS_DECLARATION | k::CLASS_EXPRESSION) {
            continue;
        }
        let members = tree.elements(class, F::Members).to_vec();
        let constructor = members.iter().copied().find(|&m| tree.kind(m) == k::CONSTRUCTOR && tree.child(m, F::Body) != 0);
        let blocks: Vec<NodeId> = members.iter().copied().filter(|&m| tree.kind(m) == k::CLASS_STATIC_BLOCK_DECLARATION).collect();
        for &member in &members {
            if tree.kind(member) != k::PROPERTY_DECLARATION {
                continue;
            }
            let name = tree.child(member, F::Name);
            let is_static = tree.elements(member, F::Modifiers).iter().any(|&m| tree.kind(m) == k::STATIC_KEYWORD);
            let containers: Vec<NodeId> = if is_static { blocks.clone() } else { constructor.into_iter().collect() };
            if name == 0 || containers.is_empty() {
                continue;
            }
            let (kind, field, argument) = match tree.kind(name) {
                k::IDENTIFIER | k::PRIVATE_IDENTIFIER => (k::PROPERTY_ACCESS_EXPRESSION, F::Name, name),
                k::COMPUTED_PROPERTY_NAME => (k::ELEMENT_ACCESS_EXPRESSION, F::ArgumentExpression, tree.child(name, F::Expression)),
                _ => continue,
            };
            for container in containers {
                let this = tree.alloc(k::THIS_KEYWORD);
                let access = tree.alloc(kind);
                tree.node_mut(this).parent = access;
                tree.node_mut(access).parent = container;
                tree.set(access, F::Expression, this);
                tree.set(access, field, argument);
                references.insert((member, container), access);
            }
        }
    }
    // JavaScript declares properties by assigning to `this` in a constructor.
    if tree.flags(tree.root) & flags::JAVASCRIPT_FILE != 0 {
        for node in 1..tree.nodes.len() as NodeId {
            if tree.kind(node) != k::BINARY_EXPRESSION {
                continue;
            }
            let left = tree.child(node, F::Left);
            let (kind, field) = match tree.kind(left) {
                k::PROPERTY_ACCESS_EXPRESSION => (k::PROPERTY_ACCESS_EXPRESSION, F::Name),
                k::ELEMENT_ACCESS_EXPRESSION => (k::ELEMENT_ACCESS_EXPRESSION, F::ArgumentExpression),
                _ => continue,
            };
            if tree.kind(tree.child(left, F::Expression)) != k::THIS_KEYWORD {
                continue;
            }
            let argument = tree.child(left, field);
            let container = ferroedit_ts_syntax::utilities::this_container(tree, node, false, false);
            if !matches!(tree.kind(container), k::CONSTRUCTOR | k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION) {
                continue;
            }
            let this = tree.alloc(k::THIS_KEYWORD);
            let access = tree.alloc(kind);
            tree.node_mut(this).parent = access;
            tree.node_mut(access).parent = container;
            tree.set(access, F::Expression, this);
            tree.set(access, field, argument);
            references.insert((node, container), access);
        }
    }
    references
}
