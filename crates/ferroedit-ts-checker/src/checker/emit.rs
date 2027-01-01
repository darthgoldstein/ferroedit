//! `getEmitResolver`: what the transforms of `ferroedit-ts-emit` ask about one file, and the
//! file's JavaScript.

use ferroedit_ts_emit::source_map::Generator;
use ferroedit_ts_emit::transform::{Reported, declarations, transform, Constant, DeclarationOptions, Options, Resolver, Transformed};
use ferroedit_ts_emit::{print_bundle, reference_lines, BundleFile, Printer, PrinterOptions};
use ferroedit_ts_syntax::ast::flags as node_flags;
use ferroedit_ts_syntax::ast::FileReference;
use ferroedit_ts_syntax::hash::HashSet;
use ferroedit_ts_syntax::utilities as u;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::data::Node;
use super::declaration_emit::DeclarationFile;
use super::option_diagnostics::{emitted_files, source_directory};
use crate::diagnostics::{sort_and_deduplicate, Diagnostic, MessageChain};
use crate::program::{combine_paths, directory_path, normalize_path, root_length, Program};
use crate::options::{CompilerOptions, TARGET_ES5};
use super::{Checker, LiteralValue};
use crate::generated::flags::{modifier_flags as mf, node_check_flags as ncf, symbol_flags as sf, type_flags as tf};

fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// `getPathComponents` of a normalized path: its root, then its names.
fn components(path: &str) -> (String, Vec<String>) {
    let path = normalize_path(path);
    let root = root_length(&path);
    (path[..root].to_string(), path[root..].split('/').filter(|p| !p.is_empty()).map(str::to_string).collect())
}

/// `getRelativePathToDirectoryOrUrl`
fn relative_path(directory: &str, to: &str) -> String {
    let (from_root, from) = components(directory);
    let (root, names) = components(to);
    if !from_root.eq_ignore_ascii_case(&root) {
        // A disk path that shares nothing is written as a URL.
        let prefix = if root.starts_with('/') { "file://" } else if root.get(1..2) == Some(":") { "file:///" } else { "" };
        return format!("{prefix}{root}{}", names.join("/"));
    }
    let same = from.iter().zip(&names).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<&str> = vec![".."; from.len() - same];
    parts.extend(names[same..].iter().map(String::as_str));
    parts.join("/")
}

/// The reference comments that say a declaration file keeps them.
fn preserved(directives: &[FileReference]) -> Vec<FileReference> {
    directives.iter().filter(|d| d.preserve).cloned().collect()
}

/// The preserved `path` references of a file, as they read from the declaration file in
/// `directory` (`getReferencedFiles`): each names the declarations of what it named. A file that
/// is written into the same one as this is not referred to.
fn preserved_paths(program: &Program, file: usize, directory: &str, together: &[usize]) -> Vec<FileReference> {
    let source = &program.files[file];
    let mut kept = Vec::new();
    for (reference, resolved) in source.tree.referenced_files.iter().zip(&source.checker_reference_files) {
        if !reference.preserve {
            continue;
        }
        let target = program.file_index(resolved).or_else(|| {
            [".ts", ".tsx", ".d.ts", ".js", ".jsx"].iter().find_map(|e| program.file_index(&format!("{resolved}{e}")))
        });
        let Some(target) = target else { continue };
        let declared = &program.files[target];
        let name = if declared.tree.is_declaration_file {
            declared.file_name.clone()
        } else if together.contains(&target) {
            continue;
        } else {
            declaration_name(program, &declared.file_name).unwrap_or_else(|| declared.file_name.clone())
        };
        let written = relative_path(directory, &name);
        kept.push(FileReference { file_name: written.encode_utf16().collect(), ..reference.clone() });
    }
    kept
}

/// `getSourceFilePathInNewDir`
fn path_in(program: &Program, name: &str, directory: &str) -> String {
    let path = normalize_path(name);
    let common = source_directory(program);
    let rest = path.strip_prefix(&common).unwrap_or(&path);
    combine_paths(&directory.replace('\\', "/"), rest)
}

/// The directory the source map of `name` speaks from under `mapRoot` (`getSourceMapDirectory`),
/// and whether it was given as a relative one.
fn map_root(program: &Program, name: &str) -> Option<(String, bool)> {
    let root = program.options.text("mapRoot")?.replace('\\', "/");
    let directory = directory_path(&path_in(program, name, &root)).to_string();
    let relative = root_length(&directory) == 0;
    Some((if relative { combine_paths(&source_directory(program), &directory) } else { directory }, relative))
}

/// What `mapRoot` comes to for the one file that the program is written as.
fn bundle_map_root(program: &Program) -> Option<(String, bool)> {
    let root = program.options.text("mapRoot")?.replace('\\', "/");
    let relative = root_length(&root) == 0;
    Some((if relative { combine_paths(&source_directory(program), &root) } else { root }, relative))
}

/// The name a file is written as, or `None` where the file has no JavaScript of its own.
fn output_name(program: &Program, name: &str) -> Option<String> {
    let options = &program.options;
    let lower = name.to_ascii_lowercase();
    let preserve = options.jsx == Some(1);
    let outdir = options.text("outDir");
    // A JavaScript file is only written to another directory than its own.
    let extensions: &[(&str, &str)] = &[
        (".ts", ".js"), (".tsx", if preserve { ".jsx" } else { ".js" }), (".mts", ".mjs"), (".cts", ".cjs"),
        (".js", ".js"), (".jsx", if preserve { ".jsx" } else { ".js" }), (".mjs", ".mjs"), (".cjs", ".cjs"), (".json", ".json"),
    ];
    let (extension, to) = extensions.iter().find(|(e, _)| lower.ends_with(e))?;
    let path = match outdir {
        Some(directory) => path_in(program, name, directory),
        None => name.to_string(),
    };
    Some(format!("{}{to}", &path[..path.len() - extension.len()]))
}

/// `verifyEmitFilePath`: a file is not written over a source, nor two files over each other.
fn blocked(program: &Program, output: &str) -> bool {
    let output = normalize_path(output);
    program.files.iter().any(|f| normalize_path(&f.file_name) == output)
        || emitted_files(program)
            .iter()
            .filter(|name| output_name(program, name).is_some_and(|other| normalize_path(&other) == output))
            .count()
            > 1
}

/// A diagnostic of the parser as one of the program's.
fn parse_diagnostic(file: usize, d: &ferroedit_ts_syntax::diagnostic::Diagnostic) -> Diagnostic {
    let message = MessageChain { code: d.code, category: d.category, text: d.message.clone(), next: Vec::new(), canonical_head: None };
    let mut out = Diagnostic::new(Some(file), d.start, d.length, message);
    out.related = d.related.iter().map(|r| parse_diagnostic(file, r)).collect();
    out
}

fn printer_options(options: &CompilerOptions) -> PrinterOptions {
    PrinterOptions {
        crlf: options.written.get("newLine").is_some_and(|v| v == "0" || v.eq_ignore_ascii_case("crlf")),
        remove_comments: options.written.get("removeComments").is_some_and(|v| v == "true"),
        target: options.emit_script_target(),
        never_ascii_escape: false,
        declaration_file: false,
    }
}

/// The name a module has of its own accord (`tryGetModuleNameFromFile`): the one its
/// `amd-module` comment gives, or in one file for all its place in the program.
pub(super) fn module_name_of(program: &Program, file: usize) -> Option<Vec<u16>> {
    let source = &program.files[file];
    if let Some(name) = &source.tree.module_name {
        return Some(name.clone());
    }
    if source.tree.is_declaration_file || program.options.text("outFile").is_none() {
        return None;
    }
    let directory = source_directory(program);
    let relative = relative_path(&directory, &source.file_name);
    let lower = relative.to_ascii_lowercase();
    let extension = [".d.ts", ".d.mts", ".d.cts", ".mjs", ".mts", ".cjs", ".cts", ".ts", ".js", ".tsx", ".jsx", ".json"].iter().find(|e| lower.ends_with(*e));
    Some(relative[..relative.len() - extension.map_or(0, |e| e.len())].encode_utf16().collect())
}

/// `getSourceMappingURL`, where `map_root` is what `mapRoot` comes to for the output.
fn source_map_url(program: &Program, output: &str, map_name: &str, json: &[u16], map_root: Option<(String, bool)>) -> String {
    if program.options.text("inlineSourceMap").is_some() {
        let bytes = String::from_utf16_lossy(json).into_bytes();
        return format!("data:application/json;base64,{}", base64(&bytes));
    }
    match map_root {
        Some((directory, relative)) => {
            let target = combine_paths(&directory, base_name(map_name));
            encode_uri(&if relative { relative_path(directory_path(&normalize_path(output)), &target) } else { target })
        }
        None => encode_uri(base_name(map_name)),
    }
}

/// The source map of what was written from `sources`, each with its text. `source` is the
/// one file a map of a single file is of.
fn source_map_json(program: &Program, output: &str, source: Option<&str>, sources: &[(&str, &[u16])], mappings: String) -> Vec<u16> {
    let options = &program.options;
    let quoted = |value: &str| super::completions::json_quoted(&value.encode_utf16().collect::<Vec<_>>());
    let mut root = options.written.get("sourceRoot").cloned().unwrap_or_default().replace('\\', "/");
    if !root.is_empty() && !root.ends_with('/') {
        root.push('/');
    }
    let sources_from = if options.text("sourceRoot").is_some() {
        source_directory(program)
    } else {
        match source {
            Some(source) => map_root(program, source).map(|(directory, _)| directory),
            None => bundle_map_root(program).map(|(directory, _)| directory),
        }
        .unwrap_or_else(|| directory_path(&normalize_path(output)).to_string())
    };
    let mut json: Vec<u16> = "{\"version\":3,\"file\":".encode_utf16().collect();
    let names: Vec<String> = sources
        .iter()
        .map(|(name, _)| String::from_utf16_lossy(&quoted(&relative_path(&sources_from, name))))
        .collect();
    json.extend(quoted(base_name(output)));
    json.extend(",\"sourceRoot\":".encode_utf16());
    json.extend(quoted(&root));
    json.extend(format!(",\"sources\":[{}],\"names\":[],\"mappings\":", names.join(",")).encode_utf16());
    json.extend(quoted(&mappings));
    if options.text("inlineSources").is_some() {
        json.extend(",\"sourcesContent\":[".encode_utf16());
        for (i, (_, text)) in sources.iter().enumerate() {
            if i > 0 {
                json.push(u16::from(b','));
            }
            json.extend(super::completions::json_quoted(text));
        }
        json.push(u16::from(b']'));
    }
    json.push(u16::from(b'}'));
    json
}

fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let group = chunk.iter().enumerate().fold(0u32, |all, (i, &b)| all | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(DIGITS[(group >> (18 - 6 * i)) as usize & 63]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// `encodeURI`
fn encode_uri(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b";,/?:@&=+$-_.!~*'()#".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

struct FileResolver<'c, 'p> {
    checker: &'c mut Checker<'p>,
    file: u32,
    /// The aliases that something in the file uses as a value.
    referenced: HashSet<u32>,
}

impl FileResolver<'_, '_> {
    fn at(&self, id: u32) -> Node {
        Node { file: self.file, id }
    }

    /// `markLinkedReferences` over a node and what is in it.
    fn mark_references(&mut self, node: Node) {
        let c = &mut *self.checker;
        let kind = c.kind(node);
        match kind {
            k::IMPORT_DECLARATION | k::INTERFACE_DECLARATION | k::TYPE_ALIAS_DECLARATION => return,
            k::IMPORT_EQUALS_DECLARATION if c.modifier_flags(node) & mf::EXPORT == 0 => return,
            k::HERITAGE_CLAUSE if c.tree(node).node(node.id).aux as u16 == k::IMPLEMENTS_KEYWORD => return,
            _ => {}
        }
        if (k::TYPE_PREDICATE..=k::IMPORT_TYPE).contains(&kind) && kind != k::EXPRESSION_WITH_TYPE_ARGUMENTS && kind != k::TYPE_QUERY {
            return;
        }
        if c.node_flags(node) & node_flags::AMBIENT == 0 {
            if c.program.options.emit_decorator_metadata && c.program.options.experimental_decorators {
                self.mark_decorated(node);
            }
            match kind {
                k::IDENTIFIER => self.mark_identifier(node),
                k::PROPERTY_ACCESS_EXPRESSION | k::QUALIFIED_NAME => self.mark_property(node),
                k::EXPORT_ASSIGNMENT => self.mark_export_assignment(node),
                k::JSX_OPENING_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT | k::JSX_OPENING_FRAGMENT => self.mark_jsx(node),
                k::EXPORT_SPECIFIER => self.mark_export_specifier(node),
                k::IMPORT_EQUALS_DECLARATION => self.mark_export(node),
                _ => {}
            }
        }
        let mut children = Vec::new();
        self.checker.tree(node).for_each_child(node.id, &mut |child| {
            children.push(Node { file: node.file, id: child });
            false
        });
        for child in children {
            self.mark_references(child);
        }
    }

    /// `markDecoratorAliasReferenced`
    fn mark_decorated(&mut self, node: Node) {
        let c = &mut *self.checker;
        let kind = c.kind(node);
        if !matches!(kind, k::CLASS_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR | k::METHOD_DECLARATION | k::PROPERTY_DECLARATION | k::PARAMETER)
            || !c.elements(node, F::Modifiers).into_iter().any(|m| c.kind(m) == k::DECORATOR)
        {
            return;
        }
        let mut written = Vec::new();
        let parameters = |c: &mut Checker<'_>, signature: Node, written: &mut Vec<Node>| {
            for parameter in c.elements(signature, F::Parameters) {
                let mut t = c.child(parameter, F::Type);
                if t.is_some() && c.child(parameter, F::DotDotDotToken).is_some() {
                    t = match c.kind(t) {
                        k::ARRAY_TYPE => c.child(t, F::ElementType),
                        k::TYPE_REFERENCE => match c.elements(t, F::TypeArguments)[..] {
                            [only] => only,
                            _ => Node::NONE,
                        },
                        _ => Node::NONE,
                    };
                }
                written.push(t);
            }
        };
        match kind {
            k::CLASS_DECLARATION => {
                let constructor = c.elements(node, F::Members).into_iter().find(|&m| c.kind(m) == k::CONSTRUCTOR && c.body(m).is_some());
                if let Some(constructor) = constructor {
                    parameters(c, constructor, &mut written);
                }
            }
            k::GET_ACCESSOR | k::SET_ACCESSOR => {
                let symbol = c.get_symbol_of_declaration(node);
                let declarations = if symbol != 0 { c.symbol(symbol).declarations.clone() } else { Default::default() };
                let annotation = |c: &mut Checker<'_>, accessor: Node| {
                    if c.kind(accessor) == k::GET_ACCESSOR {
                        c.child(accessor, F::Type)
                    } else {
                        c.elements(accessor, F::Parameters).first().map_or(Node::NONE, |&p| c.child(p, F::Type))
                    }
                };
                let mut found = annotation(c, node);
                if found.is_none() {
                    let other = if kind == k::GET_ACCESSOR { k::SET_ACCESSOR } else { k::GET_ACCESSOR };
                    if let Some(&other) = declarations.iter().find(|&&d| c.kind(d) == other) {
                        found = annotation(c, other);
                    }
                }
                written.push(found);
            }
            k::METHOD_DECLARATION => {
                parameters(c, node, &mut written);
                written.push(c.child(node, F::Type));
            }
            k::PROPERTY_DECLARATION => written.push(c.child(node, F::Type)),
            _ => {
                let signature = c.parent(node);
                parameters(c, signature, &mut written);
                written.push(c.child(signature, F::Type));
            }
        }
        for t in written {
            self.mark_type_name(t);
        }
    }

    /// `markDecoratorMedataDataTypeNodeAsReferenced`
    fn mark_type_name(&mut self, written: Node) {
        let Some(mut name) = self.metadata_name(written) else { return };
        let c = &mut *self.checker;
        let qualified = c.kind(name) == k::QUALIFIED_NAME;
        while c.kind(name) == k::QUALIFIED_NAME {
            name = c.child(name, F::Left);
        }
        let meaning = if qualified { sf::NAMESPACE } else { sf::TYPE };
        let text = c.text(name);
        let symbol = c.resolve_name(name, text, meaning | sf::ALIAS, None, true, false);
        if symbol == 0 || c.symbol(symbol).flags & sf::ALIAS == 0 {
            return;
        }
        let target = c.resolve_alias(symbol);
        if c.get_symbol_flags(symbol) & sf::VALUE != 0 && !self.is_const_enum_only(target) && self.checker.get_type_only_alias_declaration(symbol, !0).is_none() {
            self.mark_alias_symbol(symbol);
        }
    }

    /// `getEntityNameForDecoratorMetadata`
    fn metadata_name(&mut self, written: Node) -> Option<Node> {
        if written.is_none() {
            return None;
        }
        let c = &mut *self.checker;
        let types = match c.kind(written) {
            k::INTERSECTION_TYPE | k::UNION_TYPE => c.elements(written, F::Types),
            k::CONDITIONAL_TYPE => vec![c.child(written, F::TrueType), c.child(written, F::FalseType)],
            k::PARENTHESIZED_TYPE | k::NAMED_TUPLE_MEMBER => {
                let inner = c.child(written, F::Type);
                return self.metadata_name(inner);
            }
            k::TYPE_REFERENCE => return Some(c.child(written, F::TypeName)),
            _ => return None,
        };
        let strict = c.strict_null_checks();
        let mut common: Option<Node> = None;
        for mut t in types {
            let c = &mut *self.checker;
            while matches!(c.kind(t), k::PARENTHESIZED_TYPE | k::NAMED_TUPLE_MEMBER) {
                t = c.child(t, F::Type);
            }
            if c.kind(t) == k::NEVER_KEYWORD {
                continue;
            }
            let null = c.kind(t) == k::LITERAL_TYPE && {
                let literal = c.child(t, F::Literal);
                c.kind(literal) == k::NULL_KEYWORD
            };
            if !strict && (null || c.kind(t) == k::UNDEFINED_KEYWORD) {
                continue;
            }
            let name = self.metadata_name(t)?;
            let c = &mut *self.checker;
            match common {
                Some(first) => {
                    if c.kind(first) != k::IDENTIFIER || c.kind(name) != k::IDENTIFIER || c.text(first) != c.text(name) {
                        return None;
                    }
                }
                None => common = Some(name),
            }
        }
        common
    }

    /// The classic runtime uses the name its factory is reached by.
    fn mark_jsx(&mut self, node: Node) {
        if self.checker.jsx_runtime_import(node).is_some() {
            return;
        }
        let namespace = self.checker.jsx_namespace_name(node);
        let Some(name) = self.checker.atoms.find(&namespace) else { return };
        let symbol = self.checker.resolve_name(node, name, sf::VALUE, None, true, false);
        if symbol != 0 && self.checker.symbol(symbol).flags & sf::ALIAS != 0 && self.checker.get_type_only_alias_declaration(symbol, !0).is_none() {
            self.mark_alias_symbol(symbol);
        }
    }

    fn mark_identifier(&mut self, node: Node) {
        let c = &mut *self.checker;
        let parent = c.parent(node);
        let value = u::is_expression_node(c.tree(node), node.id)
            || c.kind(parent) == k::SHORTHAND_PROPERTY_ASSIGNMENT && c.name(parent) == node;
        // What a property is read from is marked with the property, the name after the dot is
        // no reference, and neither is the name of an intrinsic element.
        if !value || c.kind(parent) == k::PROPERTY_ACCESS_EXPRESSION {
            return;
        }
        if matches!(c.kind(parent), k::JSX_OPENING_ELEMENT | k::JSX_CLOSING_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT)
            && c.is_jsx_intrinsic_tag(node)
        {
            return;
        }
        let symbol = c.get_resolved_symbol(node);
        if symbol != c.unknown_symbol {
            self.mark_alias(symbol, node);
        }
    }

    fn mark_property(&mut self, node: Node) {
        let c = &mut *self.checker;
        let mut top = node;
        while matches!(c.kind(top), k::PROPERTY_ACCESS_EXPRESSION | k::QUALIFIED_NAME) {
            if c.is_in_type_query(top) {
                return;
            }
            top = c.parent(top);
        }
        let left = Node { file: node.file, id: c.tree(node).child(node.id, if c.kind(node) == k::QUALIFIED_NAME { F::Left } else { F::Expression }) };
        if c.kind(left) != k::IDENTIFIER {
            return;
        }
        let parent = c.get_resolved_symbol(left);
        if parent == c.unknown_symbol {
            return;
        }
        // A member of a `const` enum is written as its value, and needs no import.
        let property = c.get_symbol_at_location(node);
        if !self.preserves_const_enums() && property != 0 && self.is_const_enum_only(property) {
            return;
        }
        if !self.preserves_const_enums() && property != 0 && self.checker.symbol(property).flags & sf::ENUM_MEMBER != 0 {
            let member = self.checker.symbol(property).value_declaration;
            if member.is_some() && self.checker.has_modifier(self.checker.parent(member), mf::CONST) {
                return;
            }
        }
        self.mark_alias(parent, left);
    }

    fn mark_export_assignment(&mut self, node: Node) {
        let c = &mut *self.checker;
        let expression = c.expression(node);
        if c.kind(expression) != k::IDENTIFIER {
            return;
        }
        let symbol = c.resolve_entity_name(expression, !0, true, true, node);
        let symbol = c.get_export_symbol_of_value_symbol_if_exported(symbol);
        if symbol != 0 {
            self.mark_alias(symbol, expression);
        }
    }

    fn mark_export_specifier(&mut self, node: Node) {
        let c = &mut *self.checker;
        let declaration = c.parent(c.parent(node));
        if c.tree(declaration).child(declaration.id, F::ModuleSpecifier) != 0 || c.is_type_only_import_or_export_declaration(node) {
            return;
        }
        let property = c.tree(node).child(node.id, F::PropertyName);
        let exported = if property != 0 { Node { file: node.file, id: property } } else { c.name(node) };
        if c.kind(exported) == k::STRING_LITERAL {
            return;
        }
        let name = c.text(exported);
        let symbol = c.resolve_name(exported, name, sf::VALUE | sf::TYPE | sf::NAMESPACE | sf::ALIAS, None, true, false);
        let target = if symbol != 0 && c.symbol(symbol).flags & sf::ALIAS != 0 { c.resolve_alias(symbol) } else { symbol };
        if target == 0 || c.get_symbol_flags(target) & sf::VALUE != 0 {
            self.mark_export(node);
            self.mark_identifier(exported);
            if symbol != 0 {
                self.mark_alias(symbol, exported);
            }
        }
    }

    /// `markExportAsReferenced`
    fn mark_export(&mut self, node: Node) {
        let symbol = self.checker.get_symbol_of_declaration(node);
        if symbol == 0 || self.checker.symbol(symbol).flags & sf::ALIAS == 0 {
            return;
        }
        let target = self.checker.resolve_alias(symbol);
        if target == self.checker.unknown_symbol
            || self.checker.get_symbol_flags_excluding(symbol, true, false) & sf::VALUE != 0
                && (self.preserves_const_enums() || !self.is_const_enum_only(target))
        {
            self.mark_alias_symbol(symbol);
        }
    }

    /// `markAliasReferenced`
    fn mark_alias(&mut self, symbol: u32, location: Node) {
        let c = &mut *self.checker;
        let flags = c.symbol(symbol).flags;
        let alias = flags & (sf::ALIAS | sf::VALUE) == sf::ALIAS || flags & sf::ALIAS != 0 && flags & sf::ASSIGNMENT != 0;
        if !alias || c.is_in_type_query(location) {
            return;
        }
        let target = c.resolve_alias(symbol);
        if c.get_symbol_flags_excluding(symbol, true, false) & (sf::VALUE | sf::EXPORT_VALUE) != 0 {
            let exported = c.get_export_symbol_of_value_symbol_if_exported(target);
            if self.preserves_const_enums() || !self.is_const_enum_only(exported) {
                self.mark_alias_symbol(symbol);
            }
        }
    }

    fn mark_alias_symbol(&mut self, symbol: u32) {
        if !self.referenced.insert(symbol) {
            return;
        }
        let c = &mut *self.checker;
        let node = c.get_declaration_of_alias_symbol(symbol);
        if node.is_none() || c.kind(node) != k::IMPORT_EQUALS_DECLARATION {
            return;
        }
        let mut name = Node { file: node.file, id: c.tree(node).child(node.id, F::ModuleReference) };
        if c.kind(name) == k::EXTERNAL_MODULE_REFERENCE {
            return;
        }
        let target = c.resolve_alias(symbol);
        if c.get_symbol_flags(target) & sf::VALUE != 0 {
            while c.kind(name) == k::QUALIFIED_NAME {
                name = Node { file: name.file, id: c.tree(name).child(name.id, F::Left) };
            }
            let first = c.get_resolved_symbol(name);
            if first != c.unknown_symbol {
                self.mark_alias(first, name);
            }
        }
    }

    /// Whether an alias stands for something that is there when the program runs.
    fn alias_is_value(&mut self, symbol: u32, exclude_type_only: bool) -> bool {
        if symbol == 0 {
            return false;
        }
        let c = &mut *self.checker;
        let resolved = c.resolve_alias(symbol);
        let target = c.get_export_symbol_of_value_symbol_if_exported(resolved);
        if target == c.unknown_symbol {
            return !exclude_type_only || c.get_type_only_alias_declaration(symbol, !0).is_none();
        }
        let flags = c.get_symbol_flags_excluding(symbol, exclude_type_only, true);
        flags & sf::VALUE != 0 && (self.preserves_const_enums() || !self.is_const_enum_only(target))
    }

    fn preserves_const_enums(&self) -> bool {
        self.checker.program.options.preserve_const_enums() || self.checker.program.options.isolated_modules()
    }

    fn is_const_enum_only(&self, symbol: u32) -> bool {
        self.checker.symbol(symbol).flags & sf::CONST_ENUM != 0
    }

    /// `isSymbolOfDeclarationWithCollidingName`: whether a block-scoped name has to be renamed
    /// where it becomes a `var`.
    fn symbol_has_colliding_name(&mut self, symbol: u32) -> bool {
        let c = &mut *self.checker;
        let data = c.symbol(symbol);
        let declaration = data.value_declaration;
        if data.flags & sf::BLOCK_SCOPED != 0 && declaration.is_some() && c.kind(declaration) != k::SOURCE_FILE {
            let name = data.name;
            let container = c.enclosing_block_scope_container(declaration);
            // `isSymbolOfDestructuredElementOfCatchBinding`
            let of_catch = c.kind(declaration) == k::BINDING_ELEMENT && {
                let mut current = declaration;
                while c.kind(current) == k::BINDING_ELEMENT {
                    let pattern = c.parent(current);
                    current = c.parent(pattern);
                }
                c.kind(c.parent(current)) == k::CATCH_CLAUSE
            };
            if matches!(c.kind(container), k::BLOCK | k::CASE_BLOCK | k::FOR_STATEMENT | k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT) || of_catch {
                let outer = c.parent(container);
                if c.resolve_name(outer, name, sf::VALUE, None, false, false) != 0 {
                    return true;
                }
                let flags = c.node_links(declaration).flags;
                if flags & ncf::CAPTURED_BLOCK_SCOPED_BINDING != 0 {
                    let in_loop = flags & ncf::BLOCK_SCOPED_BINDING_IN_LOOP != 0;
                    let loop_initializer = c.is_iteration_statement(container, false);
                    let loop_body = c.kind(container) == k::BLOCK && {
                        let parent = c.parent(container);
                        c.is_iteration_statement(parent, false)
                    };
                    let top_level = matches!(c.kind(container), k::SOURCE_FILE | k::MODULE_BLOCK | k::CLASS_STATIC_BLOCK_DECLARATION) || c.is_function_like(container);
                    return !top_level && (!in_loop || !loop_initializer && !loop_body);
                }
            }
        }
        false
    }

    /// `getReferencedValueSymbol`
    fn value_symbol(&mut self, name: Node) -> u32 {
        let text = self.checker.text(name);
        let parent = self.checker.parent(name);
        let declares = matches!(self.checker.kind(parent), k::MODULE_DECLARATION | k::ENUM_DECLARATION) && self.checker.name(parent) == name;
        let location = if declares { self.checker.parent(parent) } else { name };
        self.checker.resolve_name(location, text, sf::VALUE | sf::EXPORT_VALUE | sf::ALIAS, None, false, false)
    }
}

impl Resolver for FileResolver<'_, '_> {
    fn external_module_name(&mut self, specifier: u32) -> Option<Vec<u16>> {
        let specifier = self.at(specifier);
        let module = self.checker.resolve_external_module_name(specifier, specifier, true);
        if module == 0 {
            return None;
        }
        let file = self.checker.get_declaration_of_kind(module, k::SOURCE_FILE);
        if !file.is_some() {
            return None;
        }
        module_name_of(self.checker.program, file.file as usize)
    }

    fn has_node_check_flag(&mut self, node: u32, flag: u32) -> bool {
        let node = self.at(node);
        self.checker.node_links(node).flags & flag != 0
    }

    fn is_declaration_with_colliding_name(&mut self, declaration: u32) -> bool {
        let declaration = self.at(declaration);
        let symbol = self.checker.get_symbol_of_declaration(declaration);
        symbol != 0 && self.symbol_has_colliding_name(symbol)
    }

    fn declaration_with_colliding_name(&mut self, name: u32) -> u32 {
        let name = self.at(name);
        let symbol = self.value_symbol(name);
        if symbol == 0 || !self.symbol_has_colliding_name(symbol) {
            return 0;
        }
        let declaration = self.checker.symbol(symbol).value_declaration;
        if declaration.file == self.file { declaration.id } else { 0 }
    }

    fn is_binding_captured_by_node(&mut self, node: u32, declaration: u32) -> bool {
        let (node, declaration) = (self.at(node), self.at(declaration));
        let symbol = self.checker.get_symbol_of_declaration(declaration);
        self.checker.captured_bindings.get(&node).is_some_and(|captured| captured.contains(&symbol))
    }

    fn is_arguments_local_binding(&mut self, name: u32) -> bool {
        let name = self.at(name);
        let parent = self.checker.parent(name);
        let is_property_name = matches!(self.checker.kind(parent), k::PROPERTY_ACCESS_EXPRESSION | k::PROPERTY_ASSIGNMENT) && self.checker.name(parent) == name;
        !is_property_name && self.value_symbol(name) == self.checker.arguments_symbol
    }

    fn is_referenced_alias_declaration(&mut self, node: u32) -> bool {
        let node = self.at(node);
        if !self.checker.is_alias_symbol_declaration(node) {
            return false;
        }
        let symbol = self.checker.get_symbol_of_declaration(node);
        if symbol == 0 {
            return false;
        }
        if self.referenced.contains(&symbol) {
            return true;
        }
        let target = self.checker.links(symbol).alias_target;
        target != 0
            && self.checker.modifier_flags(node) & mf::EXPORT != 0
            && self.checker.get_symbol_flags(target) & sf::VALUE != 0
            && (self.preserves_const_enums() || !self.is_const_enum_only(target))
    }

    fn is_value_alias_declaration(&mut self, node: u32) -> bool {
        let node = self.at(node);
        match self.checker.kind(node) {
            k::IMPORT_EQUALS_DECLARATION => {
                let symbol = self.checker.get_symbol_of_declaration(node);
                self.alias_is_value(symbol, false)
            }
            k::IMPORT_CLAUSE | k::NAMESPACE_IMPORT | k::IMPORT_SPECIFIER | k::EXPORT_SPECIFIER => {
                let symbol = self.checker.get_symbol_of_declaration(node);
                self.alias_is_value(symbol, true)
            }
            k::EXPORT_ASSIGNMENT => {
                if self.checker.kind(self.checker.expression(node)) == k::IDENTIFIER {
                    let symbol = self.checker.get_symbol_of_declaration(node);
                    self.alias_is_value(symbol, true)
                } else {
                    true
                }
            }
            _ => false,
        }
    }

    fn is_top_level_value_import_equals(&mut self, node: u32) -> bool {
        let node = self.at(node);
        if self.checker.kind(self.checker.parent(node)) != k::SOURCE_FILE {
            return false;
        }
        let symbol = self.checker.get_symbol_of_declaration(node);
        self.alias_is_value(symbol, false)
    }

    fn enum_member_value(&mut self, member: u32) -> (Option<Constant>, bool) {
        let member = self.at(member);
        let value = self.checker.get_enum_member_value(member);
        let constant = match value.value {
            Some(LiteralValue::Number(n)) => Some(Constant::Number(n)),
            Some(LiteralValue::String(atom)) => Some(Constant::String(self.checker.atoms.get(atom).to_vec())),
            _ => None,
        };
        (constant, value.syntactically_string)
    }

    fn type_serialization_kind(&mut self, type_name: u32, class: u32) -> u32 {
        let (name, class) = (self.at(type_name), self.at(class));
        let c = &mut *self.checker;
        let mut type_only = false;
        if c.kind(name) == k::QUALIFIED_NAME {
            let mut first = name;
            while c.kind(first) == k::QUALIFIED_NAME {
                first = c.child(first, F::Left);
            }
            let root = c.resolve_entity_name(first, sf::VALUE, true, true, class);
            type_only = root != 0 && {
                let declarations = c.symbol(root).declarations.clone();
                declarations.iter().all(|&d| c.is_type_only_import_or_export_declaration(d))
            };
        }
        let value = c.resolve_entity_name(name, sf::VALUE, true, true, class);
        let resolved_value = if value != 0 && c.symbol(value).flags & sf::ALIAS != 0 { c.resolve_alias(value) } else { value };
        type_only |= value != 0 && c.get_type_only_alias_declaration(value, sf::VALUE).is_some();
        let declared = c.resolve_entity_name(name, sf::TYPE, true, true, class);
        let resolved_type = if declared != 0 && c.symbol(declared).flags & sf::ALIAS != 0 { c.resolve_alias(declared) } else { declared };
        if value == 0 {
            type_only |= declared != 0 && c.get_type_only_alias_declaration(declared, sf::TYPE).is_some();
        }
        if resolved_value != 0 && resolved_value == resolved_type {
            let promise = c.get_global_symbol("Promise", sf::VALUE, false);
            if promise != 0 && resolved_value == promise {
                return 9;
            }
            let constructor = c.get_type_of_symbol(resolved_value);
            if c.is_constructor_type(constructor) {
                return if type_only { 10 } else { 1 };
            }
        }
        let unknown = if type_only { 11 } else { 0 };
        if resolved_type == 0 {
            return unknown;
        }
        let t = c.get_declared_type_of_symbol(resolved_type);
        if c.is_error_type(t) {
            unknown
        } else if c.flags(t) & tf::ANY_OR_UNKNOWN != 0 {
            11
        } else if c.is_type_assignable_to_kind(t, tf::VOID | tf::NULLABLE | tf::NEVER) {
            2
        } else if c.is_type_assignable_to_kind(t, tf::BOOLEAN_LIKE) {
            6
        } else if c.is_type_assignable_to_kind(t, tf::NUMBER_LIKE) {
            3
        } else if c.is_type_assignable_to_kind(t, tf::BIG_INT_LIKE) {
            4
        } else if c.is_type_assignable_to_kind(t, tf::STRING_LIKE) {
            5
        } else if c.is_tuple_type(t) {
            7
        } else if c.is_type_assignable_to_kind(t, tf::ES_SYMBOL_LIKE) {
            8
        } else if c.is_function_type(t) {
            10
        } else if c.is_array_type(t) {
            7
        } else {
            11
        }
    }

    fn constant_value(&mut self, access: u32) -> Option<Constant> {
        let node = self.at(access);
        let resolved = self.checker.node_links(node).resolved_symbol;
        let symbol = resolved.filter(|&s| s != 0).unwrap_or_else(|| self.checker.get_symbol_at_location(node));
        if symbol == 0 || self.checker.symbol(symbol).flags & sf::ENUM_MEMBER == 0 {
            return None;
        }
        let member = self.checker.symbol(symbol).value_declaration;
        if member.is_none() {
            return None;
        }
        let parent = self.checker.parent(member);
        if !self.checker.has_modifier(parent, mf::CONST) {
            return None;
        }
        match self.checker.get_enum_member_value(member).value {
            Some(LiteralValue::Number(n)) => Some(Constant::Number(n)),
            Some(LiteralValue::String(atom)) => Some(Constant::String(self.checker.atoms.get(atom).to_vec())),
            _ => None,
        }
    }

    fn referenced_export_container(&mut self, name: u32) -> u32 {
        let name = self.at(name);
        let mut symbol = self.value_symbol(name);
        if symbol == 0 {
            return 0;
        }
        if self.checker.symbol(symbol).flags & sf::EXPORT_VALUE != 0 {
            let export = self.checker.symbol(symbol).export_symbol;
            let export = self.checker.get_merged_symbol(export);
            let flags = self.checker.symbol(export).flags;
            if flags & sf::EXPORT_HAS_LOCAL != 0 && flags & sf::VARIABLE == 0 {
                return 0;
            }
            symbol = export;
        }
        let parent = self.checker.get_parent_of_symbol(symbol);
        if parent == 0 {
            return 0;
        }
        // An export of the file itself.
        let declaration = self.checker.symbol(parent).value_declaration;
        if declaration.is_some() && self.checker.kind(declaration) == k::SOURCE_FILE {
            return if declaration.file == self.file { declaration.id } else { 0 };
        }
        let mut n = self.checker.parent(name);
        while n.is_some() {
            if matches!(self.checker.kind(n), k::MODULE_DECLARATION | k::ENUM_DECLARATION) && self.checker.get_symbol_of_declaration(n) == parent {
                return n.id;
            }
            n = self.checker.parent(n);
        }
        0
    }

    fn referenced_import(&mut self, location: u32, name: &[u16]) -> u32 {
        let location = self.at(location);
        let Some(atom) = self.checker.atoms.find(name) else { return 0 };
        let identifier = self.checker.kind(location) == k::IDENTIFIER;
        let symbol = match self.checker.node_links(location).resolved_symbol {
            Some(s) if identifier && s != 0 => s,
            _ => self.checker.resolve_name(location, atom, sf::VALUE | sf::EXPORT_VALUE | sf::ALIAS, None, false, false),
        };
        if symbol == 0 || symbol == self.checker.unknown_symbol {
            return 0;
        }
        let flags = self.checker.symbol(symbol).flags;
        let alias = flags & (sf::ALIAS | sf::VALUE) == sf::ALIAS || flags & sf::ALIAS != 0 && flags & sf::ASSIGNMENT != 0;
        if !alias || self.checker.get_type_only_alias_declaration(symbol, sf::VALUE).is_some() {
            return 0;
        }
        let declaration = self.checker.get_declaration_of_alias_symbol(symbol);
        if declaration.is_some() && declaration.file == self.file {
            declaration.id
        } else {
            0
        }
    }

    fn referenced_value_declaration(&mut self, name: u32) -> u32 {
        let name = self.at(name);
        let mut symbol = self.value_symbol(name);
        if symbol == 0 {
            return 0;
        }
        symbol = self.checker.get_export_symbol_of_value_symbol_if_exported(symbol);
        let declaration = self.checker.symbol(symbol).value_declaration;
        if declaration.is_some() && declaration.file == self.file {
            declaration.id
        } else {
            0
        }
    }

    /// The names inside the members of `class` that refer to it, each with its member.
    fn class_references(&mut self, class: u32) -> Vec<(u32, u32)> {
        let class = self.at(class);
        let symbol = self.checker.get_symbol_of_declaration(class);
        let name = self.checker.name(class);
        if symbol == 0 || name.is_none() {
            return Vec::new();
        }
        let text = self.checker.text(name);
        let mut out = Vec::new();
        let mut stack = vec![class];
        while let Some(node) = stack.pop() {
            if node != name && self.checker.kind(node) == k::IDENTIFIER && self.checker.text(node) == text && u::is_expression_node(self.checker.tree(node), node.id) {
                let found = self.checker.get_resolved_symbol(node);
                if self.checker.get_export_symbol_of_value_symbol_if_exported(found) == symbol {
                    // `getThisContainer`: a computed name or a decorator is outside its member.
                    let tree = self.checker.tree(node);
                    let mut current = node.id;
                    loop {
                        let parent = tree.node(current).parent;
                        if parent == 0 {
                            break;
                        }
                        if parent == class.id {
                            if tree.kind(current) != k::HERITAGE_CLAUSE && tree.kind(current) != k::DECORATOR {
                                out.push((node.id, current));
                            }
                            break;
                        }
                        current = match tree.kind(parent) {
                            k::COMPUTED_PROPERTY_NAME => tree.node(tree.node(parent).parent).parent,
                            k::DECORATOR => tree.node(parent).parent,
                            _ => parent,
                        };
                    }
                }
            }
            self.checker.tree(node).for_each_child(node.id, &mut |child| {
                stack.push(Node { file: node.file, id: child });
                false
            });
        }
        out
    }

    fn jsx_factory(&mut self, location: u32) -> Vec<Vec<u16>> {
        let location = self.at(location);
        self.checker.jsx_factory_entity(location)
    }

    fn jsx_fragment_factory(&mut self) -> Option<Vec<Vec<u16>>> {
        let root = self.at(self.checker.program.files[self.file as usize].tree.root);
        self.checker.jsx_fragment_factory(root)
    }

    fn is_unique_local_name(&mut self, name: &[u16], container: u32) -> bool {
        let Some(atom) = self.checker.atoms.find(name) else { return true };
        let container = self.at(container);
        let mut stack = vec![container];
        while let Some(node) = stack.pop() {
            let locals = self.checker.node_locals(node);
            if locals != 0 {
                let local = self.checker.table_get(locals, atom);
                if local != 0 && self.checker.symbol(local).flags & (sf::VALUE | sf::EXPORT_VALUE | sf::ALIAS) != 0 {
                    return false;
                }
            }
            let mut children = Vec::new();
            self.checker.tree(node).for_each_child(node.id, &mut |child| {
                children.push(Node { file: node.file, id: child });
                false
            });
            stack.extend(children);
        }
        true
    }
}

/// What `getEmitOutput` answers: the files written, each with its name, and whether nothing was.
pub struct EmitOutput {
    pub skipped: bool,
    pub files: Vec<(String, Vec<u16>)>,
    /// `emitBOM`: the files are to be written with a byte order mark.
    pub byte_order_mark: bool,
    /// What `noEmitOnError` wrote nothing for.
    pub diagnostics: Vec<Diagnostic>,
}

impl EmitOutput {
    fn nothing(skipped: bool) -> EmitOutput {
        EmitOutput { skipped, files: Vec::new(), byte_order_mark: false, diagnostics: Vec::new() }
    }
}

/// Whether the options ask only for what the transforms write: ECMAScript modules of the newest
/// target, without declarations, source maps or legacy decorators. The rest is not ported yet.
fn ported(options: &CompilerOptions) -> bool {
    let module = options.emit_module_kind();
    options.emit_script_target() >= TARGET_ES5
        && (matches!(module, 0..=7 | 99..=102 | 199 | 200))
        && options.text("out").is_none()
}

/// `getEmitDeclarations`
fn emits_declarations(options: &CompilerOptions) -> bool {
    ["declaration", "composite"].iter().any(|name| options.written.get(*name).is_some_and(|v| v == "true"))
}

/// The name a file's declarations are written as.
fn declaration_name(program: &Program, name: &str) -> Option<String> {
    let options = &program.options;
    let lower = name.to_ascii_lowercase();
    let directory = options.text("declarationDir").or_else(|| options.text("outDir"));
    let extensions = [
        (".mts", ".d.mts"), (".cts", ".d.cts"), (".tsx", ".d.ts"), (".ts", ".d.ts"),
        (".mjs", ".d.mts"), (".cjs", ".d.cts"), (".jsx", ".d.ts"), (".js", ".d.ts"),
    ];
    let (extension, to) = extensions.iter().find(|(e, _)| lower.ends_with(e))?;
    let path = match directory {
        Some(directory) => path_in(program, name, directory),
        None => name.to_string(),
    };
    Some(format!("{}{to}", &path[..path.len() - extension.len()]))
}

fn is_javascript(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".js", ".jsx", ".mjs", ".cjs"].iter().any(|e| lower.ends_with(e))
}

/// The module format a file is written in (`getEmitModuleFormatOfFile`). The worker has no
/// `package.json`, so under the Node formats only `.mts` files are ECMAScript modules.
fn module_format(module: u32, name: &str) -> u32 {
    let lower = name.to_ascii_lowercase();
    match module {
        2..=4 | 200 => module,
        // No module system is written as CommonJS where a file is a module all the same.
        0 if !lower.ends_with(".mts") && !lower.ends_with(".mjs") => 1,
        _ if lower.ends_with(".mts") || lower.ends_with(".mjs") => 99,
        _ if lower.ends_with(".cts") || lower.ends_with(".cjs") => 1,
        100..=199 => 1,
        _ => module,
    }
}

/// The declaration files written, whether something stood in the way, and what it was.
type Declarations = (Vec<(String, Vec<u16>)>, bool, Vec<Diagnostic>);

impl Checker<'_> {
    /// `getEmitOutput`: `only_dts` writes the declarations alone, and `force` writes them
    /// whatever stands in the way (`forceDtsEmit`).
    pub fn emit_output(&mut self, file: usize, only_dts: bool, force: bool) -> EmitOutput {
        let program = self.program;
        let source = &program.files[file];
        let name = &source.file_name;
        let options = &program.options;
        let no_emit = options.text("noEmit") == Some("true");
        if no_emit && !force {
            return EmitOutput::nothing(true);
        }
        if options.text("noEmitOnError").is_some() && !force {
            let mut diagnostics = self.compiler_options_diagnostics(std::slice::from_ref(name));
            let mut parsed: Vec<Diagnostic> = source.tree.parse_diagnostics.iter().map(|d| parse_diagnostic(file, d)).collect();
            parsed.sort_by_key(|d| (d.start, d.length, d.code()));
            diagnostics.extend(parsed);
            diagnostics.extend(self.semantic_diagnostics(file));
            if diagnostics.is_empty() && emits_declarations(options) {
                diagnostics = self.declaration_diagnostics(file);
                let names: Vec<&str> = program.files.iter().map(|f| f.file_name.as_str()).collect();
                diagnostics = sort_and_deduplicate(diagnostics, &names);
            }
            if !diagnostics.is_empty() {
                return EmitOutput { diagnostics, ..EmitOutput::nothing(true) };
            }
        }
        // Declarations alone, without the option that asks for them, is nothing to write.
        let declarations = emits_declarations(options) || force;
        let declarations_only = options.text("emitDeclarationOnly").is_some() || only_dts || no_emit;
        if declarations_only && !declarations || !ported(options) {
            return EmitOutput::nothing(true);
        }
        // With `outFile`, whichever file is asked about, the whole program is written.
        if let Some(out_file) = options.text("outFile") {
            // The declarations of one file are written once everything has been checked, the
            // declaration files too (`getEmitResolver` of no file), which orders the types.
            if declarations {
                for file in 0..program.files.len() {
                    self.check_source_file(file as u32);
                }
            }
            let mut written = if declarations_only { EmitOutput::nothing(false) } else { self.emit_bundle(out_file) };
            if declarations {
                let (files, blocked, diagnostics) = self.emit_bundled_declarations(out_file, force);
                let names: Vec<&str> = program.files.iter().map(|f| f.file_name.as_str()).collect();
                written.diagnostics = sort_and_deduplicate(diagnostics, &names);
                written.files.extend(files);
                written.skipped |= blocked || no_emit;
                written.byte_order_mark = options.text("emitBOM") == Some("true");
            }
            return written;
        }
        if source.tree.is_declaration_file {
            return EmitOutput::nothing(false);
        }
        let Some(output) = output_name(program, name) else { return EmitOutput::nothing(true) };
        // The declarations of a file are written even where its JavaScript cannot be.
        let overwrites = !declarations_only && blocked(program, &output);
        if overwrites && !(declarations && is_javascript(name)) {
            return EmitOutput::nothing(true);
        }
        let mut files = Vec::new();
        let mut skipped = no_emit || overwrites;
        let mut diagnostics = Vec::new();
        if !declarations_only && !overwrites {
            let inline = options.text("inlineSourceMap").is_some();
            // A `.json` file written on its own has no source map.
            let mapped = (inline || options.text("sourceMap").is_some()) && !output.ends_with(".json");
            let Some((mut text, mappings)) = self.emit_javascript(file, mapped) else { return EmitOutput::nothing(true) };
            if let Some(mappings) = mappings {
                let map_name = format!("{output}.map");
                let json = source_map_json(program, &output, Some(name), &[(name, &source.text)], mappings);
                let url = source_map_url(program, &output, &map_name, &json, map_root(program, name));
                if text.last().is_some_and(|&c| c != 10) {
                    text.push(10);
                }
                text.extend("//# sourceMappingURL=".encode_utf16().chain(url.encode_utf16()));
                if !inline {
                    files.push((map_name, json));
                }
            }
            files.push((output, text));
        }
        if declarations && !name.to_ascii_lowercase().ends_with(".json") {
            let (written, blocked, said) = self.emit_declarations(file, force);
            files.extend(written);
            skipped |= blocked;
            let names: Vec<&str> = program.files.iter().map(|f| f.file_name.as_str()).collect();
            diagnostics = sort_and_deduplicate(said, &names);
        }
        EmitOutput { files, diagnostics, byte_order_mark: options.text("emitBOM") == Some("true"), ..EmitOutput::nothing(skipped) }
    }

    /// The declarations of the whole program as one file (`outFile`).
    /// Returns what is written, and whether something stood in the way of it.
    fn emit_bundled_declarations(&mut self, out_file: &str, force: bool) -> Declarations {
        let program = self.program;
        let options = &program.options;
        let lower = out_file.to_ascii_lowercase();
        let extension = [".js", ".mjs", ".cjs", ".ts", ".jsx"].iter().find(|e| lower.ends_with(*e)).map_or(0, |e| e.len());
        let output = format!("{}.d.ts", &out_file[..out_file.len() - extension]);
        if blocked(program, &output) {
            return (Vec::new(), true, Vec::new());
        }
        // Without modules that one file can hold, only scripts are written beside JavaScript.
        let modules = options.text("emitDeclarationOnly").is_some() || matches!(options.emit_module_kind(), 2 | 4);
        let emitted: HashSet<&str> = emitted_files(program).into_iter().collect();
        let files: Vec<usize> = (0..program.files.len())
            .filter(|&i| {
                let file = &program.files[i];
                emitted.contains(file.file_name.as_str())
                    && !file.file_name.to_ascii_lowercase().ends_with(".json")
                    && (modules || file.tree.external_module_indicator == 0)
            })
            .collect();
        if files.is_empty() {
            return (Vec::new(), false, Vec::new());
        }
        let mut incomplete = false;
        let mut said = Vec::new();
        let mut outputs = Vec::new();
        for &file in &files {
            let source = &program.files[file];
            if declaration_name(program, &source.file_name).is_none() {
                return (Vec::new(), true, said);
            }
            let module = self.is_external_or_common_js_module(file as u32);
            let settings = DeclarationOptions {
                strip_internal: options.text("stripInternal").is_some(),
                strict_null_checks: self.strict_null_checks(),
                isolated: options.text("isolatedDeclarations").is_some(),
                javascript: is_javascript(&source.file_name),
                bundled: true,
                module_name: module_name_of(program, file).filter(|_| module),
            };
            let out = {
                let mut resolver = DeclarationFile::new(self, file as u32);
                declarations(&source.tree, &source.text, &mut resolver, &settings)
            };
            incomplete |= !out.complete;
            if out.unsupported {
                return (Vec::new(), true, said);
            }
            said.extend(self.reported(file, &out.diagnostics));
            outputs.push(out);
        }
        if incomplete && !force {
            return (Vec::new(), true, said);
        }
        // Each file keeps what AMD asks of it; the references of all are written once, at the top.
        let directory = directory_path(&normalize_path(&output)).to_string();
        let (mut paths, mut types, mut libs) = (Vec::new(), Vec::new(), Vec::new());
        let mut no_default_lib = false;
        for (&file, out) in files.iter().zip(&mut outputs) {
            no_default_lib |= program.files[file].tree.has_no_default_lib;
            paths.extend(preserved_paths(program, file, &directory, &files));
            types.extend(preserved(&program.files[file].tree.type_reference_directives));
            libs.extend(preserved(&program.files[file].tree.lib_reference_directives));
            out.tree.is_declaration_file = true;
            out.tree.has_no_default_lib = false;
            out.tree.referenced_files.clear();
            out.tree.type_reference_directives.clear();
            out.tree.lib_reference_directives.clear();
        }
        let mut head = Vec::new();
        if no_default_lib {
            head.push("/// <reference no-default-lib=\"true\"/>".encode_utf16().collect());
        }
        head.extend(reference_lines(&paths, &types, &libs));
        let (substitutions, block_helpers) = (Default::default(), Default::default());
        let parts: Vec<BundleFile> = files
            .iter()
            .zip(&outputs)
            .map(|(&file, out)| BundleFile {
                tree: &out.tree,
                text: &program.files[file].text,
                nodes: &out.nodes,
                substitutions: &substitutions,
                helpers: &[],
                block_helpers: &block_helpers,
                key: file,
                mapped: true,
            })
            .collect();
        let inline = options.text("inlineSourceMap").is_some();
        let mut generator = (inline || options.text("declarationMap").is_some()).then(Generator::default);
        let printed = PrinterOptions { declaration_file: true, ..printer_options(options) };
        let mut text = print_bundle(&parts, &printed, false, false, generator.as_mut(), &head);
        let mut written = Vec::new();
        if let Some(generator) = generator {
            let sources: Vec<(&str, &[u16])> =
                generator.sources().iter().map(|&i| (program.files[i].file_name.as_str(), program.files[i].text.as_slice())).collect();
            let map_name = format!("{output}.map");
            let json = source_map_json(program, &output, None, &sources, generator.finish());
            let url = source_map_url(program, &output, &map_name, &json, bundle_map_root(program));
            if text.last().is_some_and(|&c| c != 10) {
                text.push(10);
            }
            text.extend("//# sourceMappingURL=".encode_utf16().chain(url.encode_utf16()));
            if !inline {
                written.push((map_name, json));
            }
        }
        written.push((output, text));
        (written, incomplete, said)
    }

    /// The declaration file and its source map, and whether something stood in the way.
    fn emit_declarations(&mut self, file: usize, force: bool) -> Declarations {
        self.check_source_file(file as u32);
        let program = self.program;
        let source = &program.files[file];
        let options = &program.options;
        let name = &source.file_name;
        let Some(output) = declaration_name(program, name) else { return (Vec::new(), true, Vec::new()) };
        if source.tree.is_declaration_file {
            return (Vec::new(), false, Vec::new());
        }
        if blocked(program, &output) {
            return (Vec::new(), true, Vec::new());
        }
        let mut out = {
            let settings = DeclarationOptions { strip_internal: options.text("stripInternal").is_some(), strict_null_checks: self.strict_null_checks(), isolated: options.text("isolatedDeclarations").is_some(),
                javascript: is_javascript(name), bundled: false, module_name: None };
            let mut resolver = DeclarationFile::new(self, file as u32);
            declarations(&source.tree, &source.text, &mut resolver, &settings)
        };
        let said = self.reported(file, &out.diagnostics);
        if out.unsupported || !out.complete && !force {
            return (Vec::new(), true, said);
        }
        let inline = options.text("inlineSourceMap").is_some();
        let mapped = inline || options.text("declarationMap").is_some();
        let printed = PrinterOptions { declaration_file: true, ..printer_options(options) };
        let directory = directory_path(&normalize_path(&output)).to_string();
        out.tree.is_declaration_file = true;
        out.tree.referenced_files = preserved_paths(program, file, &directory, &[]);
        out.tree.type_reference_directives = preserved(&source.tree.type_reference_directives);
        out.tree.lib_reference_directives = preserved(&source.tree.lib_reference_directives);
        let mut printer = Printer::new(&out.tree, &source.text, &out.nodes, printed);
        let mut generator = mapped.then(Generator::default);
        if let Some(map) = generator.as_mut() {
            map.set_source(file);
            printer.source_map = Some(map);
        }
        let mut text = printer.print();
        let mut files = Vec::new();
        if let Some(mappings) = generator.map(Generator::finish) {
            let map_name = format!("{output}.map");
            let json = source_map_json(program, &output, Some(name), &[(name, &source.text)], mappings);
            let url = source_map_url(program, &output, &map_name, &json, map_root(program, name));
            if text.last().is_some_and(|&c| c != 10) {
                text.push(10);
            }
            text.extend("//# sourceMappingURL=".encode_utf16().chain(url.encode_utf16()));
            if !inline {
                files.push((map_name, json));
            }
        }
        files.push((output, text));
        (files, !out.complete, said)
    }

    /// What the declaration file of a file cannot say (`getDeclarationDiagnostics`),
    /// in the order met.
    pub fn declaration_diagnostics(&mut self, file: usize) -> Vec<Diagnostic> {
        let program = self.program;
        let source = &program.files[file];
        let options = &program.options;
        // Those of JavaScript files are not ported.
        if source.tree.is_declaration_file || declaration_name(program, &source.file_name).is_none() {
            return Vec::new();
        }
        self.check_source_file(file as u32);
        let settings = DeclarationOptions {
            strip_internal: options.text("stripInternal").is_some(),
            strict_null_checks: self.strict_null_checks(),
            isolated: options.text("isolatedDeclarations").is_some(),
                javascript: is_javascript(&source.file_name),
            bundled: false,
            module_name: None,
        };
        let out = {
            let mut resolver = DeclarationFile::new(self, file as u32);
            declarations(&source.tree, &source.text, &mut resolver, &settings)
        };
        self.reported(file, &out.diagnostics)
    }

    /// `getSemanticDiagnostics` of the language service: those of the declaration file follow,
    /// where one is asked for.
    pub fn service_diagnostics(&mut self, file: usize) -> Vec<Diagnostic> {
        let mut list = self.semantic_diagnostics(file);
        if emits_declarations(&self.program.options) {
            let declared = self.declaration_diagnostics(file);
            let names: Vec<&str> = self.program.files.iter().map(|f| f.file_name.as_str()).collect();
            list.extend(sort_and_deduplicate(declared, &names));
        }
        list
    }

    fn reported(&mut self, file: usize, reported: &[Reported]) -> Vec<Diagnostic> {
        reported
            .iter()
            .map(|r| {
                let args: Vec<&[u16]> = r.args.iter().map(Vec::as_slice).collect();
                let mut made = self.diagnostic_for_node(Node { file: file as u32, id: r.node }, r.message, &args);
                made.related = self.reported(file, &r.related);
                made
            })
            .collect()
    }

    /// The text of the JavaScript that the file is written as.
    pub fn emit_javascript(&mut self, file: usize, mapped: bool) -> Option<(Vec<u16>, Option<String>)> {
        // The whole file is checked first: what is referenced decides what is kept.
        self.check_source_file(file as u32);
        let program = self.program;
        let source = &program.files[file];
        let options = &program.options;
        let out = self.transform_file(file, None, HashSet::default());
        let mut printer = Printer::new(&out.tree, &source.text, &out.nodes, printer_options(options));
        printer.substitutions = Some(&out.substitutions);
        if options.text("noEmitHelpers").is_none() {
            printer.helpers = &out.helpers;
            printer.block_helpers = Some(&out.block_helpers);
        }
        let mut generator = mapped.then(Generator::default);
        if let Some(map) = generator.as_mut() {
            map.set_source(file);
            printer.source_map = Some(map);
        }
        let text = printer.print();
        (!out.unsupported).then_some((text, generator.map(Generator::finish)))
    }

    /// The whole program as one file (`outFile`).
    fn emit_bundle(&mut self, output: &str) -> EmitOutput {
        let program = self.program;
        let options = &program.options;
        if blocked(program, output) {
            return EmitOutput::nothing(true);
        }
        // Everything is checked before anything is written.
        for file in 0..program.files.len() {
            if !program.files[file].tree.is_declaration_file {
                self.check_source_file(file as u32);
            }
        }
        // Only AMD and System have a way to put modules in one file.
        let modules = matches!(options.emit_module_kind(), 2 | 4);
        let emitted: HashSet<&str> = emitted_files(program).into_iter().collect();
        let files: Vec<usize> = (0..program.files.len())
            .filter(|&i| {
                let file = &program.files[i];
                emitted.contains(file.file_name.as_str()) && (modules || file.tree.external_module_indicator == 0)
            })
            .collect();
        if files.is_empty() {
            return EmitOutput::nothing(false);
        }
        let mut generated = HashSet::default();
        let mut outputs = Vec::new();
        for &file in &files {
            let mut out = self.transform_file(file, module_name_of(program, file), std::mem::take(&mut generated));
            generated = std::mem::take(&mut out.generated);
            if out.unsupported {
                return EmitOutput::nothing(true);
            }
            outputs.push(out);
        }
        let parts: Vec<BundleFile> = files
            .iter()
            .zip(&outputs)
            .map(|(&file, out)| BundleFile {
                tree: &out.tree,
                text: &program.files[file].text,
                nodes: &out.nodes,
                substitutions: &out.substitutions,
                helpers: &out.helpers,
                block_helpers: &out.block_helpers,
                key: file,
                mapped: !program.files[file].file_name.ends_with(".json"),
            })
            .collect();
        let inline = options.text("inlineSourceMap").is_some();
        let mut generator = (inline || options.text("sourceMap").is_some()).then(Generator::default);
        let emit_helpers = options.text("noEmitHelpers").is_none();
        let gathered = options.emit_module_kind() != 0;
        let mut text = print_bundle(&parts, &printer_options(options), emit_helpers, gathered, generator.as_mut(), &[]);
        let mut written = Vec::new();
        if let Some(generator) = generator {
            let sources: Vec<(&str, &[u16])> =
                generator.sources().iter().map(|&i| (program.files[i].file_name.as_str(), program.files[i].text.as_slice())).collect();
            let map_name = format!("{output}.map");
            let json = source_map_json(program, output, None, &sources, generator.finish());
            let url = source_map_url(program, output, &map_name, &json, bundle_map_root(program));
            if text.last().is_some_and(|&c| c != 10) {
                text.push(10);
            }
            text.extend("//# sourceMappingURL=".encode_utf16().chain(url.encode_utf16()));
            if !inline {
                written.push((map_name, json));
            }
        }
        written.push((output.to_string(), text));
        EmitOutput { files: written, byte_order_mark: options.text("emitBOM") == Some("true"), ..EmitOutput::nothing(false) }
    }

    /// The file as the transforms leave it. `generated` are the names that files written
    /// before it, in the same output, have taken.
    fn transform_file(&mut self, file: usize, bundle_name: Option<Vec<u16>>, generated: HashSet<Vec<u16>>) -> Transformed {
        let program = self.program;
        let source = &program.files[file];
        let options = &program.options;
        let target = options.emit_script_target();
        let transform_options = Options {
            target,
            module: module_format(options.emit_module_kind(), &source.file_name),
            module_option: options.emit_module_kind(),
            module_set: options.module.is_some(),
            always_strict: options.always_strict(),
            preserve_const_enums: options.preserve_const_enums(),
            isolated_modules: options.isolated_modules(),
            verbatim_module_syntax: options.verbatim_module_syntax,
            remove_comments: options.written.get("removeComments").is_some_and(|v| v == "true"),
            jsx: options.jsx.unwrap_or(0),
            jsx_import: None,
            react_namespace: Vec::new(),
            file_name: Vec::new(),
            common_js: source.bound.common_js_module_indicator != 0,
            experimental_decorators: options.experimental_decorators,
            emit_decorator_metadata: options.emit_decorator_metadata,
            strict_null_checks: self.strict_null_checks(),
            es_module_interop: options.es_module_interop(),
            import_helpers: options.import_helpers,
            use_define_for_class_fields: options.use_define_for_class_fields(),
            rewrite_import_extensions: options.rewrite_relative_import_extensions,
            downlevel_iteration: options.downlevel_iteration,
            ..Options::default()
        };
        let root = Node { file: file as u32, id: source.tree.root };
        let jsx_import = self.jsx_runtime_import(root).map(|runtime| {
            let at = runtime.iter().rposition(|&c| c == u16::from(b'/')).unwrap_or(runtime.len());
            runtime[..at].to_vec()
        });
        let react_namespace = options.react_namespace.as_deref().unwrap_or("React").encode_utf16().collect();
        let file_name = source.file_name.encode_utf16().collect();
        let mut resolver = FileResolver { checker: self, file: file as u32, referenced: HashSet::default() };
        if !matches!(source.tree.script_kind, 1 | 2) {
            resolver.mark_references(Node { file: file as u32, id: source.tree.root });
        }
        let bundle = options.text("outFile").is_some();
        let transform_options = Options { jsx_import, react_namespace, file_name, bundle, bundle_name, generated, ..transform_options };
        transform(&source.tree, &source.text, &mut resolver, &transform_options)
    }
}
