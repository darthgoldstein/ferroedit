//! `getEmitResolver`: what the transforms of `ferroedit-ts-emit` ask about one file, and the
//! file's JavaScript.

use ferroedit_ts_emit::source_map::Generator;
use ferroedit_ts_emit::transform::{transform, Constant, Options, Resolver};
use ferroedit_ts_emit::{Printer, PrinterOptions};
use ferroedit_ts_syntax::ast::flags as node_flags;
use ferroedit_ts_syntax::hash::HashSet;
use ferroedit_ts_syntax::utilities as u;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::data::Node;
use crate::options::{CompilerOptions, TARGET_ES2015};
use super::{Checker, LiteralValue};
use crate::generated::flags::{modifier_flags as mf, symbol_flags as sf};

fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn directory_of(path: &str) -> &str {
    &path[..path.rfind('/').map_or(0, |at| at + 1)]
}

/// The source map of a file written beside its source.
fn source_map_json(options: &CompilerOptions, output: &str, source: &str, text: &[u16], mappings: String) -> Vec<u16> {
    let quoted = |value: &str| super::completions::json_quoted(&value.encode_utf16().collect::<Vec<_>>());
    let mut root = options.written.get("sourceRoot").cloned().unwrap_or_default().replace('\\', "/");
    if !root.is_empty() && !root.ends_with('/') {
        root.push('/');
    }
    let mut json: Vec<u16> = "{\"version\":3,\"file\":".encode_utf16().collect();
    let parts: [(&str, Vec<u16>); 4] = [
        (",\"sourceRoot\":", quoted(base_name(output))),
        (",\"sources\":[", quoted(&root)),
        ("],\"names\":[],\"mappings\":", quoted(base_name(source))),
        ("", quoted(&mappings)),
    ];
    for (after, value) in parts {
        json.extend(value);
        json.extend(after.encode_utf16());
    }
    if options.text("inlineSources").is_some() {
        json.extend(",\"sourcesContent\":[".encode_utf16());
        json.extend(super::completions::json_quoted(text));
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
        if !value || c.kind(parent) == k::PROPERTY_ACCESS_EXPRESSION && c.expression(parent) == node {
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

    fn class_references(&mut self, class: u32) -> Vec<u32> {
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
                    out.push(node.id);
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
}

/// Whether the options ask only for what the transforms write: ECMAScript modules of the newest
/// target, without declarations, source maps or legacy decorators. The rest is not ported yet.
fn ported(options: &CompilerOptions) -> bool {
    let module = options.emit_module_kind();
    options.emit_script_target() >= TARGET_ES2015
        && (matches!(module, 1..=3 | 5..=7 | 99..=102 | 199 | 200))
        && !(options.experimental_decorators && options.emit_decorator_metadata)
        && !(options.text("sourceMap").is_some() && options.text("inlineSourceMap").is_some())
        && !["declaration", "mapRoot", "outDir", "outFile", "out", "importHelpers", "composite", "rewriteRelativeImportExtensions"]
            .iter()
            .any(|name| options.text(name).is_some())
}

/// The module format a file is written in (`getEmitModuleFormatOfFile`). The worker has no
/// `package.json`, so under the Node formats only `.mts` files are ECMAScript modules.
fn module_format(module: u32, name: &str) -> u32 {
    let lower = name.to_ascii_lowercase();
    match module {
        2..=4 | 200 => module,
        _ if lower.ends_with(".mts") || lower.ends_with(".mjs") => 99,
        _ if lower.ends_with(".cts") || lower.ends_with(".cjs") => 1,
        100..=199 => 1,
        _ => module,
    }
}

impl Checker<'_> {
    pub fn emit_output(&mut self, file: usize) -> EmitOutput {
        let program = self.program;
        let source = &program.files[file];
        let name = &source.file_name;
        if program.options.text("noEmit") == Some("true") {
            return EmitOutput { skipped: true, files: Vec::new(), byte_order_mark: false };
        }
        if !ported(&program.options) {
            return EmitOutput { skipped: true, files: Vec::new(), byte_order_mark: false };
        }
        if source.tree.is_declaration_file {
            return EmitOutput { skipped: false, files: Vec::new(), byte_order_mark: false };
        }
        let lower = name.to_ascii_lowercase();
        let extension = |e: &str| lower.strip_suffix(e).map(|stem| stem.len());
        let preserve = program.options.jsx == Some(1);
        // A JavaScript file would be written over itself.
        let (stem, to) = if let Some(at) = extension(".ts") {
            (at, ".js")
        } else if let Some(at) = extension(".tsx") {
            (at, if preserve { ".jsx" } else { ".js" })
        } else if let Some(at) = extension(".mts") {
            (at, ".mjs")
        } else if let Some(at) = extension(".cts") {
            (at, ".cjs")
        } else {
            return EmitOutput { skipped: true, files: Vec::new(), byte_order_mark: false };
        };
        let output = format!("{}{to}", &name[..stem]);
        let skipped = EmitOutput { skipped: true, files: Vec::new(), byte_order_mark: false };
        let options = &program.options;
        let inline = options.text("inlineSourceMap").is_some();
        let mapped = inline || options.text("sourceMap").is_some();
        // With a `sourceRoot`, sources are named from the directory all of them share.
        if mapped && options.text("sourceRoot").is_some() && program.files.iter().any(|f| !f.tree.is_declaration_file && directory_of(&f.file_name) != directory_of(name)) {
            return skipped;
        }
        let Some((mut text, mappings)) = self.emit_javascript(file, mapped) else { return skipped };
        let mut files = Vec::new();
        if let Some(mappings) = mappings {
            let map_name = format!("{output}.map");
            let json = source_map_json(options, &output, name, &program.files[file].text, mappings);
            let url = if inline {
                let bytes = String::from_utf16_lossy(&json).into_bytes();
                format!("data:application/json;base64,{}", base64(&bytes))
            } else {
                encode_uri(base_name(&map_name))
            };
            if text.last().is_some_and(|&c| c != 10) {
                text.push(10);
            }
            text.extend("//# sourceMappingURL=".encode_utf16().chain(url.encode_utf16()));
            if !inline {
                files.push((map_name, json));
            }
        }
        files.push((output, text));
        EmitOutput { skipped: false, files, byte_order_mark: options.text("emitBOM") == Some("true") }
    }

    /// The text of the JavaScript that the file is written as.
    pub fn emit_javascript(&mut self, file: usize, mapped: bool) -> Option<(Vec<u16>, Option<String>)> {
        // The whole file is checked first: what is referenced decides what is kept.
        self.check_source_file(file as u32);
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
            es_module_interop: options.es_module_interop(),
            use_define_for_class_fields: options.use_define_for_class_fields(),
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
        let transform_options = Options { jsx_import, react_namespace, file_name, ..transform_options };
        let out = transform(&source.tree, &source.text, &mut resolver, &transform_options);
        let printer_options = PrinterOptions {
            crlf: options.written.get("newLine").is_some_and(|v| v == "0" || v.eq_ignore_ascii_case("crlf")),
            remove_comments: transform_options.remove_comments,
            target,
            never_ascii_escape: false,
        };
        let mut printer = Printer::new(&out.tree, &source.text, &out.nodes, printer_options);
        printer.substitutions = Some(&out.substitutions);
        printer.helpers = &out.helpers;
        let mut generator = mapped.then(Generator::default);
        printer.source_map = generator.as_mut();
        let text = printer.print();
        (!out.unsupported).then_some((text, generator.map(Generator::finish)))
    }
}
