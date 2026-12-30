//! `getEmitResolver`: what the transforms of `ferroedit-ts-emit` ask about one file, and the
//! file's JavaScript.

use ferroedit_ts_emit::transform::{transform, Constant, Options, Resolver};
use ferroedit_ts_emit::{Printer, PrinterOptions};
use ferroedit_ts_syntax::kind as k;

use super::data::Node;
use super::{Checker, LiteralValue};
use crate::generated::flags::{modifier_flags as mf, symbol_flags as sf};

struct FileResolver<'c, 'p> {
    checker: &'c mut Checker<'p>,
    file: u32,
}

impl FileResolver<'_, '_> {
    fn at(&self, id: u32) -> Node {
        Node { file: self.file, id }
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
        let links = self.checker.links(symbol);
        let referenced = links.is_referenced || links.referenced & sf::VALUE != 0;
        // A name used only where a type is meant was not referenced as a value.
        let exported = self.checker.modifier_flags(node) & mf::EXPORT != 0;
        (referenced || exported) && self.alias_is_value(symbol, true)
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
        let symbol = self.checker.get_symbol_at_location(node);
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
        let mut n = self.checker.parent(name);
        while n.is_some() {
            if matches!(self.checker.kind(n), k::MODULE_DECLARATION | k::ENUM_DECLARATION) && self.checker.get_symbol_of_declaration(n) == parent {
                return n.id;
            }
            n = self.checker.parent(n);
        }
        0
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
}

impl Checker<'_> {
    pub fn emit_output(&mut self, file: usize) -> EmitOutput {
        let program = self.program;
        let source = &program.files[file];
        let name = &source.file_name;
        if source.tree.is_declaration_file {
            return EmitOutput { skipped: false, files: Vec::new() };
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
            return EmitOutput { skipped: true, files: Vec::new() };
        };
        let output = format!("{}{to}", &name[..stem]);
        let text = self.emit_javascript(file);
        EmitOutput { skipped: false, files: vec![(output, text)] }
    }

    /// The text of the JavaScript that the file is written as.
    pub fn emit_javascript(&mut self, file: usize) -> Vec<u16> {
        // The whole file is checked first: what is referenced decides what is kept.
        self.check_source_file(file as u32);
        let program = self.program;
        let source = &program.files[file];
        let options = &program.options;
        let target = options.emit_script_target();
        let transform_options = Options {
            target,
            module: options.emit_module_kind(),
            always_strict: options.always_strict(),
            preserve_const_enums: options.preserve_const_enums(),
            isolated_modules: options.isolated_modules(),
            verbatim_module_syntax: options.verbatim_module_syntax,
            remove_comments: options.written.get("removeComments").is_some_and(|v| v == "true"),
        };
        let mut resolver = FileResolver { checker: self, file: file as u32 };
        let out = transform(&source.tree, &source.text, &mut resolver, &transform_options);
        let printer_options = PrinterOptions {
            crlf: options.written.get("newLine").is_some_and(|v| v == "0" || v.eq_ignore_ascii_case("crlf")),
            remove_comments: transform_options.remove_comments,
            target,
            never_ascii_escape: false,
        };
        let mut printer = Printer::new(&out.tree, &source.text, &out.nodes, printer_options);
        printer.substitutions = Some(&out.substitutions);
        printer.print()
    }
}
