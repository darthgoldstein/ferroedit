//! `symbolTableToDeclarationStatements`: the declaration file of a JavaScript file is written
//! from what its symbols are, not from its syntax.

use ferroedit_ts_emit::factory::Factory;
use ferroedit_ts_syntax::ast::flags as node_flags;
use ferroedit_ts_syntax::ast::NodeId;
use ferroedit_ts_syntax::hash::{HashMap, HashSet};
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use ferroedit_ts_emit::transform::Problem;

use super::data::{Node, SymbolId, TypeId};
use super::declaration_emit::Tracked;
use super::Checker;
use crate::generated::flags::{modifier_flags as mf, object_flags as of, symbol_flags as sf, type_flags as tf};

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

struct Serializer<'c, 'p, 'f> {
    c: &'c mut Checker<'p>,
    f: &'f mut Factory,
    file: u32,
    /// `context.enclosingDeclaration`: the file, or the class or type being written.
    enclosing: Node,
    /// Whether what is written is inside a namespace that stands for a value, which no
    /// declaration of the file is inside of.
    in_namespace: bool,
    results: Vec<NodeId>,
    visited: HashSet<SymbolId>,
    /// `deferredPrivatesStack`: what is named but not exported, written after its table.
    deferred: Vec<Vec<SymbolId>>,
    used_names: HashSet<Vec<u16>>,
    remapped: HashMap<SymbolId, Vec<u16>>,
    adding_declare: bool,
    /// Symbols that must not be tracked while `export =` names them.
    quiet: bool,
    /// `errorFallbackNode`: what is said of a symbol is said of its declaration here.
    fallback: NodeId,
    problems: Vec<(Problem, NodeId)>,
}

/// `getDeclarationStatementsForSourceFile`, with what it could not say and where.
pub(super) fn statements(checker: &mut Checker, factory: &mut Factory, file: u32, bundled: bool) -> (Vec<NodeId>, Vec<(Problem, NodeId)>) {
    let root = Node { file, id: checker.program.files[file as usize].tree.root };
    let symbol = checker.get_symbol_of_declaration(root);
    let table = if symbol == 0 {
        checker.node_locals(root)
    } else {
        checker.resolve_external_module_symbol(symbol, false);
        checker.symbol(symbol).exports
    };
    if table == 0 {
        return (Vec::new(), Vec::new());
    }
    let mut serializer = Serializer {
        c: checker,
        f: factory,
        file,
        enclosing: root,
        in_namespace: false,
        results: Vec::new(),
        visited: HashSet::default(),
        deferred: Vec::new(),
        used_names: HashSet::default(),
        remapped: HashMap::default(),
        adding_declare: !bundled,
        quiet: false,
        fallback: 0,
        problems: Vec::new(),
    };
    let statements = serializer.table(table);
    (statements, serializer.problems)
}

impl Serializer<'_, '_, '_> {
    fn root(&self) -> Node {
        Node { file: self.file, id: self.c.program.files[self.file as usize].tree.root }
    }

    fn table(&mut self, table: u32) -> Vec<NodeId> {
        let entries = self.c.table_entries(table);
        for &(name, symbol) in &entries {
            let name = self.unescaped(name);
            self.internal_name(symbol, name);
        }
        let mut symbols: Vec<SymbolId> = entries.iter().map(|&(_, s)| s).collect();
        let export_equals = self.c.table_get(table, self.c.names.export_equals);
        if export_equals != 0 && entries.len() > 1 && self.c.symbol(export_equals).flags & (sf::ALIAS | sf::MODULE) != 0 {
            symbols = vec![export_equals];
        }
        self.symbols(symbols, false, false);
        let results = std::mem::take(&mut self.results);
        self.merged_statements(results)
    }

    fn unescaped(&self, name: ferroedit_ts_syntax::ast::Atom) -> Vec<u16> {
        let name = self.c.atoms.get(name);
        if name.starts_with(&[95, 95, 95]) {
            name[1..].to_vec()
        } else {
            name.to_vec()
        }
    }

    fn escaped_name(&self, symbol: SymbolId) -> Vec<u16> {
        let name = self.c.symbol(symbol).name;
        self.unescaped(name)
    }

    /// `visitSymbolTable`
    fn symbols(&mut self, symbols: Vec<SymbolId>, suppress_new_private_context: bool, property_as_alias: bool) {
        if !suppress_new_private_context {
            self.deferred.push(Vec::new());
        }
        for symbol in symbols {
            self.symbol(symbol, false, property_as_alias);
        }
        if !suppress_new_private_context {
            // What is found while these are written joins them.
            let mut i = 0;
            while let Some(&symbol) = self.deferred.last().and_then(|list| list.get(i)) {
                self.symbol(symbol, true, property_as_alias);
                i += 1;
            }
            self.deferred.pop();
        }
    }

    /// `serializeSymbol`
    fn symbol(&mut self, symbol: SymbolId, private: bool, property_as_alias: bool) {
        let merged = self.c.get_merged_symbol(symbol);
        if !self.visited.insert(merged) {
            return;
        }
        let member = !private || {
            let enclosing = self.enclosing;
            !self.in_namespace
                && self.c.symbol(symbol).declarations.clone().iter().any(|&d| self.c.find_ancestor(d, |_, n| n == enclosing).is_some())
        };
        if member {
            let name = self.c.symbol(symbol).name;
            let name = self.c.atoms.get(name).to_vec();
            let file = self.file;
            let declaration = self.c.symbol(symbol).declarations.iter().find(|d| d.file == file).map_or(0, |d| d.id);
            let outer = std::mem::replace(&mut self.fallback, declaration);
            self.worker(symbol, private, property_as_alias, name);
            self.fallback = outer;
        }
    }

    /// `serializeSymbolWorker`
    fn worker(&mut self, symbol: SymbolId, mut private: bool, property_as_alias: bool, escaped: Vec<u16>) {
        let name = if escaped.starts_with(&[95, 95, 95]) { escaped[1..].to_vec() } else { escaped.clone() };
        let is_default = escaped == utf16("default");
        let keyword = is_non_contextual_keyword(&name);
        if private && keyword && !is_default {
            return;
        }
        let flags = self.c.symbol(symbol).flags;
        let mut post_export_default = is_default
            && (flags & !(sf::FUNCTION | sf::CLASS | sf::INTERFACE) != 0
                || flags & sf::FUNCTION != 0 && {
                    let t = self.c.get_type_of_symbol(symbol);
                    !self.c.get_properties_of_type(t).is_empty()
                })
            && flags & sf::ALIAS == 0;
        let mut export_declaration = !post_export_default && !private && keyword && !is_default;
        if post_export_default || export_declaration {
            private = true;
        }
        let modifiers = if private { 0 } else { mf::EXPORT } | if is_default && !post_export_default { mf::DEFAULT } else { 0 };
        let export_equals = escaped == utf16("export=");
        let const_merged = flags & sf::MODULE != 0
            && flags & (sf::BLOCK_SCOPED_VARIABLE | sf::FUNCTION_SCOPED_VARIABLE | sf::PROPERTY) != 0
            && !export_equals;
        let merged_as_signature = const_merged && {
            let t = self.c.get_type_of_symbol(symbol);
            self.is_function_namespace(t, symbol)
        };
        if flags & (sf::FUNCTION | sf::METHOD) != 0 || merged_as_signature {
            let t = self.c.get_type_of_symbol(symbol);
            let local = self.internal_name(symbol, name.clone());
            self.function_namespace(t, symbol, local, modifiers);
        }
        if flags & sf::TYPE_ALIAS != 0 {
            self.type_alias(symbol, name.clone(), modifiers);
        }
        if flags & (sf::BLOCK_SCOPED_VARIABLE | sf::FUNCTION_SCOPED_VARIABLE | sf::PROPERTY | sf::ACCESSOR) != 0
            && !export_equals
            && flags & (sf::PROTOTYPE | sf::CLASS | sf::METHOD) == 0
            && !merged_as_signature
        {
            if property_as_alias {
                if self.maybe_alias_assignment(symbol) {
                    export_declaration = false;
                    post_export_default = false;
                }
            } else {
                let t = self.c.get_type_of_symbol(symbol);
                let local = self.internal_name(symbol, name.clone());
                let type_symbol = self.c.ty(t).symbol;
                if type_symbol != 0
                    && type_symbol != symbol
                    && self.c.symbol(type_symbol).flags & sf::FUNCTION != 0
                    && self.c.symbol(type_symbol).declarations.clone().iter().any(|&d| {
                        matches!(self.c.kind(d), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION)
                    })
                    && (self.c.table_len(self.c.symbol(type_symbol).members) != 0 || self.c.table_len(self.c.symbol(type_symbol).exports) != 0)
                {
                    self.c.remapped_references.insert(type_symbol, symbol);
                    self.worker(type_symbol, private, property_as_alias, escaped.clone());
                    self.c.remapped_references.remove(&type_symbol);
                } else if flags & sf::FUNCTION == 0 && self.is_function_namespace(t, symbol) {
                    self.function_namespace(t, symbol, local, modifiers);
                } else {
                    let list_flags = if flags & sf::BLOCK_SCOPED_VARIABLE == 0 {
                        let parent = self.c.symbol(symbol).parent;
                        let declaration = if parent == 0 { Node::NONE } else { self.c.symbol(parent).value_declaration };
                        if declaration.is_some() && self.c.kind(declaration) == k::SOURCE_FILE {
                            node_flags::CONST
                        } else {
                            0
                        }
                    } else if self.c.is_constant_variable(symbol) {
                        node_flags::CONST
                    } else {
                        node_flags::LET
                    };
                    let written = if post_export_default || flags & sf::PROPERTY == 0 {
                        local.clone()
                    } else {
                        self.unused_name(local.clone(), Some(symbol))
                    };
                    let declarations = self.c.symbol(symbol).declarations.clone();
                    let mut range = declarations.iter().copied().find(|&d| self.c.kind(d) == k::VARIABLE_DECLARATION).unwrap_or(Node::NONE);
                    if range.is_some() {
                        let list = self.c.parent(range);
                        if self.c.kind(list) == k::VARIABLE_DECLARATION_LIST && self.c.elements(list, F::Declarations).len() == 1 {
                            range = self.c.parent(list);
                        }
                    }
                    let required = declarations.iter().copied().find(|&d| self.c.kind(d) == k::PROPERTY_ACCESS_EXPRESSION);
                    let reexported = required.is_some_and(|access| {
                        let parent = self.c.parent(access);
                        self.c.kind(parent) == k::BINARY_EXPRESSION && {
                            let right = self.c.child(parent, F::Right);
                            let value = if type_symbol == 0 { Node::NONE } else { self.c.symbol(type_symbol).value_declaration };
                            self.c.kind(right) == k::IDENTIFIER && value.is_some() && self.c.kind(value) == k::SOURCE_FILE
                        }
                    });
                    if reexported {
                        let parent = self.c.parent(required.unwrap_or(Node::NONE));
                        let right = self.c.child(parent, F::Right);
                        let right = self.c.text_u16(right).to_vec();
                        let alias = (local != right).then_some(right);
                        let statement = self.export_named(vec![(alias, local.clone())], None, false);
                        self.add_result(statement, 0);
                        self.track(type_symbol, sf::VALUE);
                    } else {
                        let type_text = self.symbol_type(symbol, t);
                        let statement = self.variable(&written, type_text, list_flags);
                        self.range(statement, range);
                        self.add_result(statement, if written != local { modifiers & !mf::EXPORT } else { modifiers });
                        if written != local && !private {
                            let export = self.export_named(vec![(Some(written), local)], None, false);
                            self.add_result(export, 0);
                            export_declaration = false;
                            post_export_default = false;
                        }
                    }
                }
            }
        }
        if flags & sf::ENUM != 0 {
            self.enumeration(symbol, name.clone(), modifiers);
        }
        if flags & sf::CLASS != 0 {
            let value = self.c.symbol(symbol).value_declaration;
            let assigned = flags & sf::PROPERTY != 0 && value.is_some() && {
                let parent = self.c.parent(value);
                self.c.kind(parent) == k::BINARY_EXPRESSION && {
                    let right = self.c.child(parent, F::Right);
                    self.c.kind(right) == k::CLASS_EXPRESSION
                }
            };
            let local = self.internal_name(symbol, name.clone());
            if assigned {
                self.alias(symbol, local, modifiers);
            } else {
                self.class(symbol, local, modifiers);
            }
        }
        if flags & (sf::VALUE_MODULE | sf::NAMESPACE_MODULE) != 0 && (!const_merged || self.is_type_only_namespace(symbol)) || merged_as_signature {
            self.module(symbol, name.clone(), modifiers);
        }
        if flags & sf::ALIAS != 0 {
            let local = self.internal_name(symbol, name.clone());
            self.alias(symbol, local, modifiers);
        }
        if flags & sf::PROPERTY != 0 && export_equals {
            self.maybe_alias_assignment(symbol);
        }
        if flags & sf::EXPORT_STAR != 0 {
            for declaration in self.c.symbol(symbol).declarations.clone() {
                let specifier = self.c.child(declaration, F::ModuleSpecifier);
                let module = self.c.resolve_external_module_name(declaration, specifier, false);
                if module == 0 {
                    continue;
                }
                let type_only = self.c.tree(declaration).node(declaration.id).bits & ferroedit_ts_syntax::ast::bits::TYPE_ONLY != 0;
                let from = self.specifier(module);
                let statement = self.export_star(from, type_only);
                self.add_result(statement, 0);
            }
        }
        if post_export_default {
            let local = self.internal_name(symbol, name.clone());
            let expression = self.f.identifier(&local);
            let statement = self.f.make(k::EXPORT_ASSIGNMENT, &[(F::Expression, expression)]);
            self.add_result(statement, 0);
        } else if export_declaration {
            let local = self.internal_name(symbol, name.clone());
            let statement = self.export_named(vec![(Some(local), name)], None, false);
            self.add_result(statement, 0);
        }
    }

    // ---- names and tracking ----------------------------------------------------------------

    /// `includePrivateSymbol`
    fn include_private(&mut self, symbol: SymbolId) {
        if symbol == 0 {
            return;
        }
        let declarations = self.c.symbol(symbol).declarations.clone();
        if declarations.iter().any(|&d| self.c.is_part_of_parameter_declaration(d)) || self.deferred.is_empty() {
            return;
        }
        let name = self.escaped_name(symbol);
        self.unused_name(name, Some(symbol));
        let external_alias = self.c.symbol(symbol).flags & sf::ALIAS != 0
            && !declarations.iter().any(|&d| {
                self.c.find_ancestor(d, |c, n| c.kind(n) == k::EXPORT_DECLARATION).is_some()
                    || self.c.kind(d) == k::NAMESPACE_EXPORT
                    || self.c.kind(d) == k::IMPORT_EQUALS_DECLARATION && {
                        let reference = self.c.child(d, F::ModuleReference);
                        self.c.kind(reference) != k::EXTERNAL_MODULE_REFERENCE
                    }
            });
        let at = if external_alias { 0 } else { self.deferred.len() - 1 };
        if !self.deferred[at].contains(&symbol) {
            self.deferred[at].push(symbol);
        }
    }

    /// `trackSymbol`: a name that the file declares and does not export is written as well.
    fn track(&mut self, symbol: SymbolId, meaning: u32) {
        if self.quiet || self.remapped.contains_key(&symbol) || self.c.symbol(symbol).flags & sf::TYPE_PARAMETER != 0 {
            return;
        }
        let enclosing = self.enclosing;
        let access = self.c.symbol_accessibility(symbol, enclosing, meaning, false);
        if let super::declaration_emit::Access::Hidden(problem) = access {
            self.problems.push((problem, self.fallback));
        } else {
            if self.c.symbol(symbol).flags & sf::PROPERTY == 0 {
                // What is declared here is the name it is reached by.
                let root = self.c.symbol_chain(symbol, enclosing, meaning).first().copied().unwrap_or(symbol);
                let file = self.file;
                if self.c.symbol(root).declarations.iter().any(|d| d.file == file) {
                    self.include_private(root);
                }
            }
        }
    }

    /// Runs what writes a type, and tracks the names it wrote.
    fn written<T>(&mut self, write: impl FnOnce(&mut Checker, Node) -> T) -> T {
        let outer = self.c.tracked_symbols.replace(Vec::new());
        let enclosing = self.enclosing;
        let written = write(self.c, enclosing);
        let tracked = std::mem::replace(&mut self.c.tracked_symbols, outer).unwrap_or_default();
        for met in tracked {
            match met {
                Tracked::Symbol(symbol, meaning) => self.track(symbol, meaning),
                Tracked::Problem(problem) => self.problems.push((problem, self.fallback)),
            }
        }
        written
    }

    fn type_text(&mut self, t: TypeId) -> Vec<u16> {
        self.written(|c, enclosing| c.declaration_type_text(t, enclosing, false))
    }

    fn symbol_type(&mut self, symbol: SymbolId, t: TypeId) -> Vec<u16> {
        self.written(|c, enclosing| c.declaration_symbol_type_text(symbol, t, enclosing))
    }

    /// `getUnusedName`
    fn unused_name(&mut self, mut input: Vec<u16>, symbol: Option<SymbolId>) -> Vec<u16> {
        if let Some(symbol) = symbol {
            if let Some(name) = self.remapped.get(&symbol) {
                return name.clone();
            }
            input = self.name_candidate(symbol, input);
        }
        let original = input.clone();
        let mut i = 0;
        while self.used_names.contains(&input) {
            i += 1;
            input = original.clone();
            input.extend(utf16(&format!("_{i}")));
        }
        self.used_names.insert(input.clone());
        if let Some(symbol) = symbol {
            self.remapped.insert(symbol, input.clone());
        }
        input
    }

    /// `getNameCandidateWorker`
    fn name_candidate(&mut self, symbol: SymbolId, mut name: Vec<u16>) -> Vec<u16> {
        if name == utf16("default") || name == utf16("__class") || name == utf16("__function") {
            let written = self.c.symbol_name_as_written(symbol);
            let quoted = written.len() > 1 && (written[0] == u16::from(b'"') || written[0] == u16::from(b'\''));
            name = if quoted { written[1..written.len() - 1].to_vec() } else { written };
        }
        if name == utf16("default") {
            name = utf16("_default");
        } else if name == utf16("export=") {
            name = utf16("_exports");
        }
        let target = self.c.program.options.emit_script_target();
        if ferroedit_ts_syntax::chars::is_identifier_text(&name, target) && !is_non_contextual_keyword(&name) {
            name
        } else {
            let mut out = utf16("_");
            out.extend(name.iter().map(|&c| if c < 128 && (c as u8).is_ascii_alphanumeric() { c } else { u16::from(b'_') }));
            out
        }
    }

    /// `getInternalSymbolName`
    fn internal_name(&mut self, symbol: SymbolId, local: Vec<u16>) -> Vec<u16> {
        if let Some(name) = self.remapped.get(&symbol) {
            return name.clone();
        }
        let name = self.name_candidate(symbol, local);
        self.remapped.insert(symbol, name.clone());
        name
    }

    fn specifier(&mut self, module: SymbolId) -> Vec<u16> {
        // Anything else is written as the module of the file that declares it.
        let mut module = module;
        if self.c.get_declaration_of_kind(module, k::SOURCE_FILE).is_none() {
            let declaration = {
                let symbol = self.c.symbol(module);
                if symbol.value_declaration.is_some() { Some(symbol.value_declaration) } else { symbol.declarations.first().copied() }
            };
            if let Some(declaration) = declaration {
                let root = Node { file: declaration.file, id: self.c.program.files[declaration.file as usize].tree.root };
                let file_symbol = self.c.get_symbol_of_declaration(root);
                if file_symbol != 0 {
                    module = file_symbol;
                }
            }
        }
        let outer = self.c.tracked_symbols.replace(Vec::new());
        let specifier = self.c.module_specifier_of(module);
        self.c.tracked_symbols = outer;
        match specifier {
            Some(specifier) => specifier,
            None => self.escaped_name(module),
        }
    }

    // ---- making nodes ----------------------------------------------------------------------

    fn range(&mut self, node: NodeId, location: Node) {
        if location.is_some() && location.file == self.file {
            let n = self.c.tree(location).node(location.id);
            self.f.set_range(node, n.pos, n.end);
        }
    }

    fn list(&mut self, nodes: Vec<NodeId>) -> u32 {
        self.f.list(nodes)
    }

    fn optional_list(&mut self, nodes: Vec<NodeId>) -> u32 {
        if nodes.is_empty() {
            0
        } else {
            self.f.list(nodes)
        }
    }

    fn texts(&mut self, texts: Vec<Vec<u16>>) -> u32 {
        let nodes = texts.iter().map(|t| self.f.identifier(t)).collect();
        self.optional_list(nodes)
    }

    fn modifiers(&mut self, flags: u32) -> u32 {
        const ORDER: [(u32, u16); 9] = [
            (mf::EXPORT, k::EXPORT_KEYWORD),
            (mf::AMBIENT, k::DECLARE_KEYWORD),
            (mf::DEFAULT, k::DEFAULT_KEYWORD),
            (mf::CONST, k::CONST_KEYWORD),
            (mf::PUBLIC, k::PUBLIC_KEYWORD),
            (mf::PRIVATE, k::PRIVATE_KEYWORD),
            (mf::PROTECTED, k::PROTECTED_KEYWORD),
            (mf::STATIC, k::STATIC_KEYWORD),
            (mf::READONLY, k::READONLY_KEYWORD),
        ];
        let mut made = Vec::new();
        for (flag, kind) in ORDER {
            if flags & flag != 0 {
                made.push(self.f.token(kind));
            }
        }
        self.optional_list(made)
    }

    fn flags_of(&self, node: NodeId) -> u32 {
        let slot = self.f.tree.slot(node, F::Modifiers);
        if slot == 0 {
            return 0;
        }
        self.f.tree.elements(node, F::Modifiers).iter().fold(0, |flags, &m| {
            flags
                | match self.f.tree.kind(m) {
                    k::EXPORT_KEYWORD => mf::EXPORT,
                    k::DECLARE_KEYWORD => mf::AMBIENT,
                    k::DEFAULT_KEYWORD => mf::DEFAULT,
                    k::CONST_KEYWORD => mf::CONST,
                    k::PUBLIC_KEYWORD => mf::PUBLIC,
                    k::PRIVATE_KEYWORD => mf::PRIVATE,
                    k::PROTECTED_KEYWORD => mf::PROTECTED,
                    k::STATIC_KEYWORD => mf::STATIC,
                    k::READONLY_KEYWORD => mf::READONLY,
                    _ => 0,
                }
        })
    }

    fn with_modifiers(&mut self, node: NodeId, flags: u32) -> NodeId {
        let modifiers = self.modifiers(flags);
        self.f.update(node, &[(F::Modifiers, modifiers)])
    }

    fn variable(&mut self, name: &[u16], type_text: Vec<u16>, flags: u32) -> NodeId {
        let name = self.f.identifier(name);
        let type_node = self.f.identifier(&type_text);
        let declaration = self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, name), (F::Type, type_node)]);
        let declarations = self.list(vec![declaration]);
        let list = self.f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, declarations)]);
        self.f.tree.node_mut(list).flags |= flags;
        self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, list)])
    }

    /// `export { a as b }`, with or without `from`.
    fn export_named(&mut self, names: Vec<(Option<Vec<u16>>, Vec<u16>)>, from: Option<Vec<u16>>, type_only: bool) -> NodeId {
        let specifiers: Vec<NodeId> = names
            .into_iter()
            .map(|(property, name)| {
                let property = match property {
                    Some(property) if property != name => self.f.identifier(&property),
                    _ => 0,
                };
                let name = self.f.identifier(&name);
                self.f.make(k::EXPORT_SPECIFIER, &[(F::PropertyName, property), (F::Name, name)])
            })
            .collect();
        let elements = self.list(specifiers);
        let clause = self.f.make(k::NAMED_EXPORTS, &[(F::Elements, elements)]);
        let from = match from {
            Some(from) => self.f.string(&from),
            None => 0,
        };
        let node = self.f.make(k::EXPORT_DECLARATION, &[(F::ExportClause, clause), (F::ModuleSpecifier, from)]);
        if type_only {
            self.f.tree.node_mut(node).bits |= ferroedit_ts_syntax::ast::bits::TYPE_ONLY;
        }
        node
    }

    fn export_star(&mut self, from: Vec<u16>, type_only: bool) -> NodeId {
        let from = self.f.string(&from);
        let node = self.f.make(k::EXPORT_DECLARATION, &[(F::ModuleSpecifier, from)]);
        if type_only {
            self.f.tree.node_mut(node).bits |= ferroedit_ts_syntax::ast::bits::TYPE_ONLY;
        }
        node
    }

    /// `addResult`
    fn add_result(&mut self, mut node: NodeId, extra: u32) {
        let kind = self.f.tree.kind(node);
        if u::can_have_modifiers(kind) {
            let old = self.flags_of(node);
            let mut new = 0;
            let exportable = matches!(
                kind,
                k::ENUM_DECLARATION
                    | k::VARIABLE_STATEMENT
                    | k::FUNCTION_DECLARATION
                    | k::CLASS_DECLARATION
                    | k::INTERFACE_DECLARATION
                    | k::TYPE_ALIAS_DECLARATION
                    | k::MODULE_DECLARATION
            );
            // A JSDoc type alias stands in the file.
            let in_file = self.enclosing == self.root()
                || self.enclosing.is_none()
                || matches!(self.c.kind(self.enclosing), k::JS_DOC_TYPEDEF_TAG | k::JS_DOC_CALLBACK_TAG | k::JS_DOC_ENUM_TAG);
            let exporting = self.in_namespace || !in_file || self.c.is_external_or_common_js_module(self.file);
            if extra & mf::EXPORT != 0 && exporting && exportable {
                new |= mf::EXPORT;
            }
            if self.adding_declare
                && new & mf::EXPORT == 0
                && matches!(kind, k::ENUM_DECLARATION | k::VARIABLE_STATEMENT | k::FUNCTION_DECLARATION | k::CLASS_DECLARATION | k::MODULE_DECLARATION)
            {
                new |= mf::AMBIENT;
            }
            if extra & mf::DEFAULT != 0 && matches!(kind, k::CLASS_DECLARATION | k::INTERFACE_DECLARATION | k::FUNCTION_DECLARATION) {
                new |= mf::DEFAULT;
            }
            if new != 0 {
                node = self.with_modifiers(node, new | old);
            }
        }
        self.results.push(node);
    }

    // ---- types -------------------------------------------------------------------------------

    /// `serializeTypeAlias`
    fn type_alias(&mut self, symbol: SymbolId, name: Vec<u16>, modifiers: u32) {
        let alias_type = self.c.get_declared_type_of_type_alias(symbol);
        let parameters = self.c.links(symbol).type_parameters.clone().unwrap_or_else(super::data::empty_list);
        let parameters: Vec<Vec<u16>> =
            parameters.iter().map(|&p| self.written(|c, enclosing| c.declaration_type_parameter_text(p, enclosing))).collect();
        let declarations = self.c.symbol(symbol).declarations.clone();
        let tag = declarations
            .iter()
            .copied()
            .find(|&d| matches!(self.c.kind(d), k::JS_DOC_TYPEDEF_TAG | k::JS_DOC_CALLBACK_TAG | k::JS_DOC_ENUM_TAG));
        let comment = tag.and_then(|tag| {
            let own = self.c.js_doc_comment_text(tag);
            own.or_else(|| {
                let parent = self.c.parent(tag);
                self.c.js_doc_comment_text(parent)
            })
        });
        let outer = self.enclosing;
        self.enclosing = tag.unwrap_or(Node::NONE);
        let written = tag.and_then(|tag| {
            let expression = self.c.child(tag, F::TypeExpression);
            if expression.is_some() && self.c.kind(expression) == k::JS_DOC_TYPE_EXPRESSION {
                let node = self.c.type_node(expression);
                self.written(|c, enclosing| c.declaration_reused_text(node, enclosing))
            } else {
                None
            }
        });
        let type_text = match written {
            Some(text) => text,
            None => self.written(|c, enclosing| c.declaration_alias_body_text(alias_type, enclosing)),
        };
        let local = self.internal_name(symbol, name);
        let name = self.f.identifier(&local);
        let parameters = self.texts(parameters);
        let type_node = self.f.identifier(&type_text);
        let node =
            self.f.make(k::TYPE_ALIAS_DECLARATION, &[(F::Name, name), (F::TypeParameters, parameters), (F::Type, type_node)]);
        if let Some(comment) = comment {
            let mut text = utf16("*\n * ");
            for &unit in &comment {
                text.push(unit);
                if unit == 10 {
                    text.extend(utf16(" * "));
                }
            }
            text.extend(utf16("\n "));
            // A mark that a line break follows the comment.
            text.push(10);
            self.f.info(node).leading_comments.push(text);
        }
        self.add_result(node, modifiers);
        self.enclosing = outer;
    }

    /// `serializeEnum`
    fn enumeration(&mut self, symbol: SymbolId, name: Vec<u16>, modifiers: u32) {
        let local = self.internal_name(symbol, name);
        let t = self.c.get_type_of_symbol(symbol);
        let properties = self.c.get_properties_of_type(t);
        let mut members = Vec::new();
        for &property in properties.iter() {
            if self.c.symbol(property).flags & sf::ENUM_MEMBER == 0 {
                continue;
            }
            let declaration = self.c.symbol(property).declarations.first().copied().filter(|&d| self.c.kind(d) == k::ENUM_MEMBER);
            let value = declaration.and_then(|d| self.c.get_enum_member_value(d).value);
            let initializer = match value {
                Some(super::LiteralValue::Number(n)) => {
                    let text = String::from_utf16_lossy(&ferroedit_ts_syntax::scanner::number_to_string(n));
                    self.f.number(&text)
                }
                Some(super::LiteralValue::String(atom)) => {
                    let text = self.c.atoms.get(atom).to_vec();
                    self.f.string(&text)
                }
                _ => 0,
            };
            let member = self.escaped_name(property);
            let member = self.f.identifier(&member);
            members.push(self.f.make(k::ENUM_MEMBER, &[(F::Name, member), (F::Initializer, initializer)]));
        }
        let constant = self.c.symbol(symbol).flags & sf::CONST_ENUM != 0;
        let name = self.f.identifier(&local);
        let members = self.list(members);
        let modifier_list = self.modifiers(if constant { mf::CONST } else { 0 });
        let node = self.f.make(k::ENUM_DECLARATION, &[(F::Modifiers, modifier_list), (F::Name, name), (F::Members, members)]);
        self.add_result(node, modifiers);
    }

    // ---- functions and namespaces ------------------------------------------------------------

    /// `serializeAsFunctionNamespaceMerge`
    fn function_namespace(&mut self, t: TypeId, symbol: SymbolId, local: Vec<u16>, modifiers: u32) {
        let signatures = self.c.get_signatures_of_type(t, false);
        for &signature in signatures.iter() {
            let parts = self.written(|c, enclosing| c.declaration_signature_parts(signature, enclosing));
            let name = self.f.identifier(&local);
            let type_parameters = self.texts(parts.type_parameters);
            let parameters = self.parameters(parts.parameters);
            let result = self.f.identifier(&parts.result);
            let node = self.f.make(
                k::FUNCTION_DECLARATION,
                &[(F::Name, name), (F::TypeParameters, type_parameters), (F::Parameters, parameters), (F::Type, result)],
            );
            let location = self.signature_location(signature);
            self.range(node, location);
            self.overload_comment(node, signature);
            self.add_result(node, modifiers);
        }
        let flags = self.c.symbol(symbol).flags;
        if !(flags & (sf::VALUE_MODULE | sf::NAMESPACE_MODULE) != 0 && self.c.table_len(self.c.symbol(symbol).exports) != 0) {
            let properties = self.c.get_properties_of_type(t);
            let properties: Vec<SymbolId> = properties.iter().copied().filter(|&p| self.is_namespace_member(p)).collect();
            self.namespace(properties, local, modifiers, true);
        }
    }

    fn parameters(&mut self, texts: Vec<Vec<u16>>) -> u32 {
        let nodes = texts.iter().map(|t| self.f.identifier(t)).collect();
        self.list(nodes)
    }

    /// The comment of an `@overload` is written above the signature it declares.
    fn overload_comment(&mut self, node: NodeId, signature: super::data::SignatureId) {
        let declaration = self.c.signatures[signature as usize].declaration;
        if declaration.is_none() || self.c.kind(declaration) != k::JS_DOC_SIGNATURE {
            return;
        }
        let tag = self.c.parent(declaration);
        if self.c.kind(tag) != k::JS_DOC_OVERLOAD_TAG {
            return;
        }
        let comment = self.c.parent(tag);
        // The whole comment: skipping trivia would pass over it.
        let (start, end) = (self.c.pos(comment) as usize, self.c.end(comment) as usize);
        let written = self.c.program.files[comment.file as usize].text[start..end].to_vec();
        let inner = &written[2.min(written.len())..written.len().saturating_sub(2)];
        let mut text = Vec::new();
        for (i, line) in inner.split(|&c| c == 10).enumerate() {
            if i > 0 {
                text.push(10);
            }
            let line = line.strip_suffix(&[13]).unwrap_or(line);
            let blanks = line.iter().take_while(|&&c| c == 32 || c == 9).count();
            if blanks > 0 {
                text.push(32);
            }
            text.extend_from_slice(&line[blanks..]);
        }
        // A mark that a line break follows the comment.
        text.push(10);
        self.f.info(node).leading_comments.push(text);
    }

    /// `getSignatureTextRangeLocation`
    fn signature_location(&mut self, signature: super::data::SignatureId) -> Node {
        let declaration = self.c.signatures[signature as usize].declaration;
        if declaration.is_none() {
            return declaration;
        }
        let parent = self.c.parent(declaration);
        if parent.is_none() {
            return declaration;
        }
        if self.c.kind(parent) == k::BINARY_EXPRESSION && self.is_property_assignment(parent) {
            return parent;
        }
        if self.c.kind(parent) == k::VARIABLE_DECLARATION && self.c.parent(parent).is_some() {
            return self.c.parent(parent);
        }
        declaration
    }

    /// `getAssignmentDeclarationKind` is `Property`: `f.name = value`.
    fn is_property_assignment(&mut self, node: Node) -> bool {
        let left = self.c.child(node, F::Left);
        if !matches!(self.c.kind(left), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION) {
            return false;
        }
        let object = self.c.expression(left);
        if !self.is_entity_name_expression(object) {
            return false;
        }
        match self.c.kind(object) {
            k::IDENTIFIER => {
                let object_name = self.c.text_u16(object);
                object_name != utf16("exports").as_slice()
                    && !(object_name == utf16("module").as_slice() && {
                        let name = self.c.name(left);
                        name.is_some() && self.c.text_u16(name) == utf16("exports").as_slice()
                    })
            }
            _ => {
                let name = self.c.name(object);
                let inner = self.c.expression(object);
                let member = self.c.text_u16(name);
                member != utf16("prototype").as_slice()
                    && !(member == utf16("exports").as_slice()
                        && self.c.kind(inner) == k::IDENTIFIER
                        && self.c.text_u16(inner) == utf16("module").as_slice())
            }
        }
    }

    /// `getAssignmentDeclarationKind` is `PrototypeProperty`: `C.prototype.name = value`.
    fn is_prototype_property_assignment(&mut self, node: Node) -> bool {
        if self.c.kind(node) != k::BINARY_EXPRESSION {
            return false;
        }
        let left = self.c.child(node, F::Left);
        if !matches!(self.c.kind(left), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION) {
            return false;
        }
        let object = self.c.expression(left);
        self.c.kind(object) == k::PROPERTY_ACCESS_EXPRESSION && {
            let name = self.c.name(object);
            self.c.text_u16(name) == utf16("prototype").as_slice()
        }
    }

    fn is_namespace_member(&mut self, property: SymbolId) -> bool {
        let symbol = self.c.symbol(property);
        let (flags, name, value) = (symbol.flags, symbol.name, symbol.value_declaration);
        flags & (sf::TYPE | sf::NAMESPACE | sf::ALIAS) != 0
            || !(flags & sf::PROTOTYPE != 0
                || self.c.atoms.get(name) == utf16("prototype").as_slice()
                || value.is_some() && self.c.modifier_flags(value) & mf::STATIC != 0 && {
                    let parent = self.c.parent(value);
                    self.c.is_class_like(parent)
                })
    }

    /// `serializeAsNamespaceDeclaration`
    fn namespace(&mut self, properties: Vec<SymbolId>, local: Vec<u16>, modifiers: u32, suppress_new_private_context: bool) {
        if properties.is_empty() {
            return;
        }
        let file = self.file;
        let own: Vec<SymbolId> = properties
            .into_iter()
            .filter(|&p| {
                let declarations = &self.c.symbol(p).declarations;
                declarations.is_empty() || declarations.iter().any(|d| d.file == file)
            })
            .collect();
        let outer_results = std::mem::take(&mut self.results);
        let outer_declare = std::mem::replace(&mut self.adding_declare, false);
        let outer_namespace = std::mem::replace(&mut self.in_namespace, true);
        self.symbols(own, suppress_new_private_context, true);
        self.in_namespace = outer_namespace;
        self.adding_declare = outer_declare;
        let mut declarations = std::mem::replace(&mut self.results, outer_results);
        for declaration in declarations.iter_mut() {
            let node = *declaration;
            if self.f.tree.kind(node) == k::EXPORT_ASSIGNMENT && self.f.tree.node(node).bits & ferroedit_ts_syntax::ast::bits::EXPORT_EQUALS == 0 {
                let expression = self.f.tree.child(node, F::Expression);
                if self.f.tree.kind(expression) == k::IDENTIFIER {
                    let text = self.f.id_text(expression);
                    *declaration = self.export_named(vec![(Some(text), utf16("default"))], None, false);
                }
            }
        }
        if declarations.iter().all(|&d| self.flags_of(d) & mf::EXPORT != 0) {
            for declaration in declarations.iter_mut() {
                let flags = self.flags_of(*declaration) & !mf::EXPORT;
                *declaration = self.with_modifiers(*declaration, flags);
            }
        }
        let node = self.module_node(&local, declarations);
        self.add_result(node, modifiers);
    }

    fn module_node(&mut self, name: &[u16], statements: Vec<NodeId>) -> NodeId {
        let name = self.f.identifier(name);
        let statements = self.list(statements);
        let body = self.f.make(k::MODULE_BLOCK, &[(F::Statements, statements)]);
        let node = self.f.make(k::MODULE_DECLARATION, &[(F::Name, name), (F::Body, body)]);
        self.f.tree.node_mut(node).flags |= node_flags::NAMESPACE;
        node
    }

    /// `getNamespaceMembersForSerialization`
    fn namespace_members(&mut self, symbol: SymbolId) -> Vec<SymbolId> {
        let table = self.c.get_exports_of_symbol(symbol);
        let mut exports: Vec<SymbolId> = self.c.table_entries(table).into_iter().map(|(_, s)| s).collect();
        let merged = self.c.get_merged_symbol(symbol);
        if merged != symbol {
            let table = self.c.get_exports_of_symbol(merged);
            for (_, exported) in self.c.table_entries(table) {
                let resolved = self.c.resolve_symbol(exported);
                if self.c.get_symbol_flags(resolved) & sf::VALUE == 0 && !exports.contains(&exported) {
                    exports.push(exported);
                }
            }
        }
        exports
            .into_iter()
            .filter(|&m| {
                let name = self.escaped_name(m);
                self.is_namespace_member(m) && ferroedit_ts_syntax::chars::is_identifier_text(&name, 99)
            })
            .collect()
    }

    fn is_type_only_namespace(&mut self, symbol: SymbolId) -> bool {
        let members = self.namespace_members(symbol);
        members.into_iter().all(|m| {
            let resolved = self.c.resolve_symbol(m);
            self.c.get_symbol_flags(resolved) & sf::VALUE == 0
        })
    }

    /// `serializeModule`
    fn module(&mut self, symbol: SymbolId, name: Vec<u16>, modifiers: u32) {
        let members = self.namespace_members(symbol);
        let (real, merged): (Vec<SymbolId>, Vec<SymbolId>) =
            members.into_iter().partition(|&m| self.c.symbol(m).parent == symbol);
        if !real.is_empty() {
            let local = self.internal_name(symbol, name.clone());
            let suppress = self.c.symbol(symbol).flags & (sf::FUNCTION | sf::ASSIGNMENT) != 0;
            self.namespace(real, local, modifiers, suppress);
        }
        if !merged.is_empty() {
            let file = self.file;
            let local = self.internal_name(symbol, name);
            let mut names = Vec::new();
            for member in merged {
                let name = self.escaped_name(member);
                if name == utf16("export=") {
                    continue;
                }
                let local = self.internal_name(member, name.clone());
                let declarations = self.c.symbol(member).declarations.clone();
                let alias = if declarations.is_empty() { Node::NONE } else { self.c.get_declaration_of_alias_symbol(member) };
                let elsewhere =
                    if alias.is_some() { alias.file != file } else { !declarations.iter().any(|d| d.file == file) };
                if elsewhere {
                    continue;
                }
                let target = if alias.is_some() { self.c.get_target_of_alias_declaration(alias, true) } else { 0 };
                self.include_private(if target != 0 { target } else { member });
                let target_name = if target != 0 {
                    let escaped = self.escaped_name(target);
                    self.internal_name(target, escaped)
                } else {
                    local
                };
                names.push((Some(target_name), name));
            }
            let export = self.export_named(names, None, false);
            let node = self.module_node(&local, vec![export]);
            self.add_result(node, 0);
        }
    }

    /// `isTypeRepresentableAsFunctionNamespaceMerge`
    fn is_function_namespace(&mut self, t: TypeId, host: SymbolId) -> bool {
        if self.c.object_flags(t) & (of::ANONYMOUS | of::MAPPED) == 0 {
            return false;
        }
        let symbol = self.c.ty(t).symbol;
        if symbol != 0 {
            let declarations = self.c.symbol(symbol).declarations.clone();
            if declarations.iter().any(|&d| self.c.is_type_node_kind(d)) {
                return false;
            }
        }
        if !self.c.get_index_infos_of_type(t).is_empty() {
            return false;
        }
        if symbol != 0 && self.c.symbol(symbol).flags & sf::CLASS != 0 {
            let instance = self.c.get_declared_type_of_class_or_interface(symbol);
            if t == instance || self.c.flags(t) & tf::OBJECT != 0 && self.c.object_flags(t) & of::IS_CLASS_INSTANCE_CLONE != 0 {
                return false;
            }
        }
        let properties = self.c.get_properties_of_type(t);
        if !properties.iter().any(|&p| self.is_namespace_member(p)) && self.c.get_signatures_of_type(t, false).is_empty() {
            return false;
        }
        if !self.c.get_signatures_of_type(t, true).is_empty() {
            return false;
        }
        let enclosing = self.enclosing;
        let declarations = self.c.symbol(host).declarations.clone();
        if declarations.iter().any(|&d| {
            self.c.get_effective_type_annotation_node(d).is_some()
                && (enclosing.is_none() || self.c.find_ancestor(d, |_, n| n == enclosing).is_some())
        }) {
            return false;
        }
        let file = self.file;
        if symbol != 0 && self.c.symbol(symbol).declarations.iter().any(|d| d.file != file) {
            return false;
        }
        properties.iter().all(|&p| {
            let name = self.c.symbol_name(p);
            let late = self.c.atoms.get(self.c.symbol(p).name).starts_with(&[95, 95, 64]);
            if late || self.c.symbol(p).declarations.iter().any(|d| d.file != file) {
                return false;
            }
            if !ferroedit_ts_syntax::chars::is_identifier_text(&name, self.c.program.options.emit_script_target()) {
                return false;
            }
            self.c.symbol(p).flags & sf::ACCESSOR == 0 || {
                let read = self.c.get_non_missing_type_of_symbol(p);
                read == self.c.get_write_type_of_symbol(p)
            }
        })
    }

    // ---- aliases -----------------------------------------------------------------------------

    /// `serializeAsAlias`
    fn alias(&mut self, symbol: SymbolId, local: Vec<u16>, modifiers: u32) {
        let node = self.c.get_declaration_of_alias_symbol(symbol);
        if node.is_none() {
            return;
        }
        let target = self.c.get_target_of_alias_declaration(node, true);
        let target = self.c.get_merged_symbol(target);
        if target == 0 {
            return;
        }
        let mut verbatim = self.escaped_name(target);
        if verbatim == utf16("export=") && self.c.program.options.allow_synthetic_default_imports() {
            verbatim = utf16("default");
        }
        let target_name = self.internal_name(target, verbatim.clone());
        self.include_private(target);
        let kind = self.c.kind(node);
        let parent = self.c.parent(node);
        let module_of_target = {
            let parent = self.c.symbol(target).parent;
            if parent != 0 { parent } else { target }
        };
        match kind {
            k::BINDING_ELEMENT => {
                let from = self.specifier(module_of_target);
                let from = self.f.string(&from);
                let property = self.c.child(node, F::PropertyName);
                let property =
                    (property.is_some() && self.c.kind(property) == k::IDENTIFIER).then(|| self.c.text_u16(property).to_vec());
                let statement = self.import_named(property, local, from);
                self.add_result(statement, 0);
            }
            k::SHORTHAND_PROPERTY_ASSIGNMENT => {
                let grandparent = self.c.parent(parent);
                if grandparent.is_some() && self.c.kind(grandparent) == k::BINARY_EXPRESSION {
                    let name = self.escaped_name(symbol);
                    self.export_specifier(name, target_name, None);
                }
            }
            k::VARIABLE_DECLARATION | k::IMPORT_EQUALS_DECLARATION => {
                let initializer = if kind == k::VARIABLE_DECLARATION { self.c.initializer(node) } else { Node::NONE };
                if initializer.is_some() && self.c.kind(initializer) == k::PROPERTY_ACCESS_EXPRESSION {
                    let mut unique = local.clone();
                    unique.extend(utf16("_1"));
                    let from = self.specifier(module_of_target);
                    let statement = self.import_equals_module(unique.clone(), from);
                    self.add_result(statement, 0);
                    let left = self.f.identifier(&unique);
                    let member = self.c.name(initializer);
                    let right = if member.file == self.file {
                        member.id
                    } else {
                        let text = self.c.text_u16(member).to_vec();
                        self.f.identifier(&text)
                    };
                    let qualified = self.f.make(k::QUALIFIED_NAME, &[(F::Left, left), (F::Right, right)]);
                    let name = self.f.identifier(&local);
                    let statement = self.f.make(k::IMPORT_EQUALS_DECLARATION, &[(F::Name, name), (F::ModuleReference, qualified)]);
                    self.add_result(statement, modifiers);
                    return;
                }
                let json = self.escaped_name(target) == utf16("export=")
                    && self.c.symbol(target).declarations.iter().any(|d| {
                        self.c.program.files[d.file as usize].file_name.ends_with(".json")
                    });
                if json {
                    self.maybe_alias_assignment(symbol);
                    return;
                }
                let local_import = self.c.symbol(target).flags & sf::VALUE_MODULE == 0 && kind != k::VARIABLE_DECLARATION;
                let statement = if local_import {
                    let name = self.f.identifier(&local);
                    let reference = self.symbol_text(target);
                    let reference = self.f.identifier(&reference);
                    self.f.make(k::IMPORT_EQUALS_DECLARATION, &[(F::Name, name), (F::ModuleReference, reference)])
                } else {
                    let from = self.specifier(target);
                    self.import_equals_module(local, from)
                };
                self.add_result(statement, if local_import { modifiers } else { 0 });
            }
            k::NAMESPACE_EXPORT_DECLARATION => {
                let name = self.c.name(node);
                let name = self.c.text_u16(name).to_vec();
                let name = self.f.identifier(&name);
                let statement = self.f.make(k::NAMESPACE_EXPORT_DECLARATION, &[(F::Name, name)]);
                self.add_result(statement, 0);
            }
            k::IMPORT_CLAUSE => {
                let from = self.import_specifier_of(parent, module_of_target);
                let name = self.f.identifier(&local);
                let clause = self.f.make(k::IMPORT_CLAUSE, &[(F::Name, name)]);
                self.type_only_import(clause, parent);
                let statement = self.f.make(k::IMPORT_DECLARATION, &[(F::ImportClause, clause), (F::ModuleSpecifier, from)]);
                self.add_result(statement, 0);
            }
            k::NAMESPACE_IMPORT => {
                let declaration = self.c.parent(parent);
                let from = self.import_specifier_of(declaration, module_of_target);
                let name = self.f.identifier(&local);
                let bindings = self.f.make(k::NAMESPACE_IMPORT, &[(F::Name, name)]);
                let clause = self.f.make(k::IMPORT_CLAUSE, &[(F::NamedBindings, bindings)]);
                self.type_only_import(clause, declaration);
                let statement = self.f.make(k::IMPORT_DECLARATION, &[(F::ImportClause, clause), (F::ModuleSpecifier, from)]);
                self.add_result(statement, 0);
            }
            k::NAMESPACE_EXPORT => {
                let from = self.specifier(target);
                let name = self.f.identifier(&local);
                let clause = self.f.make(k::NAMESPACE_EXPORT, &[(F::Name, name)]);
                let from = self.f.string(&from);
                let statement = self.f.make(k::EXPORT_DECLARATION, &[(F::ExportClause, clause), (F::ModuleSpecifier, from)]);
                self.add_result(statement, 0);
            }
            k::IMPORT_SPECIFIER => {
                let clause = self.c.parent(parent);
                let declaration = self.c.parent(clause);
                let from = self.import_specifier_of(declaration, module_of_target);
                let property = (local != verbatim).then_some(verbatim);
                let statement = self.import_named(property, local, from);
                let clause = self.f.tree.child(statement, F::ImportClause);
                self.type_only_import(clause, declaration);
                self.add_result(statement, 0);
            }
            k::EXPORT_SPECIFIER => {
                let declaration = self.c.parent(parent);
                let specifier = self.c.child(declaration, F::ModuleSpecifier);
                if specifier.is_some() {
                    let property = self.c.child(node, F::PropertyName);
                    if property.is_some() && self.c.text_u16(property) == utf16("default").as_slice() {
                        verbatim = utf16("default");
                    }
                }
                let name = self.escaped_name(symbol);
                let from = (specifier.is_some() && self.c.kind(specifier) == k::STRING_LITERAL)
                    .then(|| self.c.text_u16(specifier).to_vec());
                let target = if specifier.is_some() { verbatim } else { target_name };
                self.export_specifier(name, target, from);
            }
            k::EXPORT_ASSIGNMENT => {
                self.maybe_alias_assignment(symbol);
            }
            k::BINARY_EXPRESSION | k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION => {
                let name = self.escaped_name(symbol);
                if name == utf16("default") || name == utf16("export=") {
                    self.maybe_alias_assignment(symbol);
                } else {
                    self.export_specifier(local, target_name, None);
                }
            }
            _ => {}
        }
    }

    /// The specifier an import is written with: as it stands, unless all is one file.
    fn import_specifier_of(&mut self, declaration: Node, module: SymbolId) -> NodeId {
        let specifier = self.c.child(declaration, F::ModuleSpecifier);
        if self.adding_declare && specifier.is_some() && specifier.file == self.file {
            specifier.id
        } else {
            let text = self.specifier(module);
            self.f.string(&text)
        }
    }

    /// A comment's `@import` brings in types alone.
    fn type_only_import(&mut self, clause: NodeId, declaration: Node) {
        if self.c.kind(declaration) == k::JS_DOC_IMPORT_TAG {
            self.f.tree.node_mut(clause).aux = k::TYPE_KEYWORD as _;
        }
    }

    fn import_named(&mut self, property: Option<Vec<u16>>, local: Vec<u16>, from: NodeId) -> NodeId {
        let property = match property {
            Some(property) => self.f.identifier(&property),
            None => 0,
        };
        let name = self.f.identifier(&local);
        let specifier = self.f.make(k::IMPORT_SPECIFIER, &[(F::PropertyName, property), (F::Name, name)]);
        let elements = self.list(vec![specifier]);
        let bindings = self.f.make(k::NAMED_IMPORTS, &[(F::Elements, elements)]);
        let clause = self.f.make(k::IMPORT_CLAUSE, &[(F::NamedBindings, bindings)]);
        self.f.make(k::IMPORT_DECLARATION, &[(F::ImportClause, clause), (F::ModuleSpecifier, from)])
    }

    fn import_equals_module(&mut self, local: Vec<u16>, from: Vec<u16>) -> NodeId {
        let name = self.f.identifier(&local);
        let from = self.f.string(&from);
        let reference = self.f.make(k::EXTERNAL_MODULE_REFERENCE, &[(F::Expression, from)]);
        self.f.make(k::IMPORT_EQUALS_DECLARATION, &[(F::Name, name), (F::ModuleReference, reference)])
    }

    fn export_specifier(&mut self, local: Vec<u16>, target: Vec<u16>, from: Option<Vec<u16>>) {
        let property = (local != target).then_some(target);
        let statement = self.export_named(vec![(property, local)], from, false);
        self.add_result(statement, 0);
    }

    /// `symbolToName` and `symbolToExpression` of a symbol as a value.
    fn symbol_text(&mut self, symbol: SymbolId) -> Vec<u16> {
        self.written(|c, enclosing| c.declaration_symbol_text(symbol, enclosing, sf::VALUE))
    }

    /// The expression an `export =` or a default export assigns.
    fn assigned_expression(&mut self, declaration: Node) -> Node {
        match self.c.kind(declaration) {
            k::EXPORT_ASSIGNMENT => self.c.expression(declaration),
            k::BINARY_EXPRESSION => self.c.child(declaration, F::Right),
            k::PROPERTY_ASSIGNMENT => self.c.initializer(declaration),
            k::SHORTHAND_PROPERTY_ASSIGNMENT => self.c.name(declaration),
            k::PROPERTY_ACCESS_EXPRESSION => {
                let parent = self.c.parent(declaration);
                if self.c.kind(parent) == k::BINARY_EXPRESSION && self.c.child(parent, F::Left) == declaration {
                    self.c.child(parent, F::Right)
                } else {
                    Node::NONE
                }
            }
            _ => Node::NONE,
        }
    }

    fn is_entity_name_expression(&self, node: Node) -> bool {
        u::is_entity_name_expression(self.c.tree(node), node.id)
    }

    /// `serializeMaybeAliasAssignment`
    fn maybe_alias_assignment(&mut self, symbol: SymbolId) -> bool {
        if self.c.symbol(symbol).flags & sf::PROTOTYPE != 0 {
            return false;
        }
        let name = self.escaped_name(symbol);
        let equals = name == utf16("export=");
        let is_default = name == utf16("default");
        let assignable = equals || is_default;
        let alias =
            if self.c.symbol(symbol).declarations.is_empty() { Node::NONE } else { self.c.get_declaration_of_alias_symbol(symbol) };
        let target = if alias.is_some() { self.c.get_target_of_alias_declaration(alias, true) } else { 0 };
        let file = self.file;
        if target != 0 && self.c.symbol(target).declarations.iter().any(|d| d.file == file) {
            let expression = self.assigned_expression(alias);
            let first = if expression.is_some() && self.is_entity_name_expression(expression) {
                self.first_name(expression)
            } else {
                Node::NONE
            };
            let referenced = if first.is_some() {
                let text = self.c.text(first);
                let root = self.root();
                self.c.resolve_name(root, text, sf::ALL, None, false, false)
            } else {
                0
            };
            self.include_private(if referenced != 0 { referenced } else { target });
            let quiet = std::mem::replace(&mut self.quiet, true);
            if assignable {
                let text = self.symbol_text(target);
                let expression = self.f.identifier(&text);
                let node = self.f.make(k::EXPORT_ASSIGNMENT, &[(F::Expression, expression)]);
                if equals {
                    self.f.tree.node_mut(node).bits |= ferroedit_ts_syntax::ast::bits::EXPORT_EQUALS;
                }
                self.results.push(node);
            } else if first.is_some() && first == expression {
                let first = self.c.text_u16(first).to_vec();
                self.export_specifier(name, first, None);
            } else if expression.is_some() && self.c.kind(expression) == k::CLASS_EXPRESSION {
                let escaped = self.escaped_name(target);
                let internal = self.internal_name(target, escaped);
                self.export_specifier(name, internal, None);
            } else {
                let variable = self.unused_name(name.clone(), Some(symbol));
                let reference = self.symbol_text(target);
                let reference = self.f.identifier(&reference);
                let local = self.f.identifier(&variable);
                let node = self.f.make(k::IMPORT_EQUALS_DECLARATION, &[(F::Name, local), (F::ModuleReference, reference)]);
                self.add_result(node, 0);
                self.export_specifier(name, variable, None);
            }
            self.quiet = quiet;
            true
        } else {
            let variable = self.unused_name(name.clone(), Some(symbol));
            let merged = self.c.get_merged_symbol(symbol);
            let t = self.c.get_type_of_symbol(merged);
            let t = self.c.get_widened_type(t);
            if self.is_function_namespace(t, symbol) {
                self.function_namespace(t, symbol, variable.clone(), if assignable { 0 } else { mf::EXPORT });
            } else {
                let flags = self.c.symbol(symbol).flags;
                let enclosing_namespace = self.in_namespace;
                let list_flags = if enclosing_namespace && (flags & sf::ACCESSOR == 0 || flags & sf::SET_ACCESSOR != 0) {
                    node_flags::LET
                } else {
                    node_flags::CONST
                };
                let type_text = self.symbol_type(symbol, t);
                let statement = self.variable(&variable, type_text, list_flags);
                let export_equals_property = target != 0
                    && self.c.symbol(target).flags & sf::PROPERTY != 0
                    && self.escaped_name(target) == utf16("export=");
                self.add_result(
                    statement,
                    if export_equals_property {
                        mf::AMBIENT
                    } else if name == variable {
                        mf::EXPORT
                    } else {
                        0
                    },
                );
            }
            if assignable {
                let expression = self.f.identifier(&variable);
                let node = self.f.make(k::EXPORT_ASSIGNMENT, &[(F::Expression, expression)]);
                if equals {
                    self.f.tree.node_mut(node).bits |= ferroedit_ts_syntax::ast::bits::EXPORT_EQUALS;
                }
                self.results.push(node);
                true
            } else if name != variable {
                self.export_specifier(name, variable, None);
                true
            } else {
                false
            }
        }
    }

    /// `getFirstNonModuleExportsIdentifier`
    fn first_name(&mut self, mut expression: Node) -> Node {
        loop {
            match self.c.kind(expression) {
                k::IDENTIFIER => return expression,
                k::QUALIFIED_NAME => expression = self.c.child(expression, F::Left),
                k::PROPERTY_ACCESS_EXPRESSION => {
                    let object = self.c.expression(expression);
                    let exports = self.c.kind(object) == k::IDENTIFIER && self.c.text_u16(object) == utf16("exports").as_slice();
                    let module = self.c.kind(object) == k::PROPERTY_ACCESS_EXPRESSION && {
                        let inner = self.c.expression(object);
                        self.c.kind(inner) == k::IDENTIFIER && self.c.text_u16(inner) == utf16("module").as_slice()
                    };
                    let module_exports = self.c.kind(object) == k::IDENTIFIER
                        && self.c.text_u16(object) == utf16("module").as_slice();
                    if exports || module || module_exports {
                        return self.c.name(expression);
                    }
                    expression = object;
                }
                _ => return Node::NONE,
            }
        }
    }

    // ---- classes -----------------------------------------------------------------------------

    /// `serializeAsClass`
    fn class(&mut self, symbol: SymbolId, local: Vec<u16>, modifiers: u32) {
        let declarations = self.c.symbol(symbol).declarations.clone();
        let original = declarations.iter().copied().find(|&d| self.c.is_class_like(d));
        let outer = self.enclosing;
        self.enclosing = original.unwrap_or(outer);
        let local_parameters = self
            .c
            .get_local_type_parameters_of_class_or_interface_or_type_alias(symbol)
            .unwrap_or_else(super::data::empty_list);
        let type_parameters: Vec<Vec<u16>> =
            local_parameters.iter().map(|&p| self.written(|c, enclosing| c.declaration_type_parameter_text(p, enclosing))).collect();
        let declared = self.c.get_declared_type_of_class_or_interface(symbol);
        let class_type = self.c.get_type_with_this_argument(declared, 0, false);
        let bases = self.c.get_base_types(class_type);
        let implements = self.implemented(original);
        let static_type = self.c.get_type_of_symbol(symbol);
        let static_symbol = self.c.ty(static_type).symbol;
        let is_class = static_symbol != 0 && {
            let value = self.c.symbol(static_symbol).value_declaration;
            value.is_some() && self.c.is_class_like(value)
        };
        let static_base =
            if is_class { self.c.get_base_constructor_type_of_class(declared) } else { self.c.intrinsics.any };
        let mut heritage = Vec::new();
        if !bases.is_empty() {
            let types: Vec<NodeId> = bases.iter().map(|&b| self.base_type(b, static_base, &local)).collect();
            heritage.push(self.heritage_clause(k::EXTENDS_KEYWORD, types));
        }
        if !implements.is_empty() {
            heritage.push(self.heritage_clause(k::IMPLEMENTS_KEYWORD, implements));
        }
        let all = self.c.get_properties_of_type(class_type);
        let own: Vec<SymbolId> = all
            .iter()
            .copied()
            .filter(|&p| !self.is_inherited(p, declared, &bases))
            .collect();
        let private_names = own.iter().any(|&p| self.is_hash_private(p));
        let public: Vec<SymbolId> = own.into_iter().filter(|&p| !self.is_hash_private(p)).collect();
        let first_base = bases.first().copied();
        let mut members = Vec::new();
        let info = self.c.get_index_infos_of_type(class_type);
        let index = self.index_signatures(&info, first_base);
        members.extend(index);
        let statics = self.c.get_properties_of_type(static_type);
        let statics: Vec<SymbolId> = statics
            .iter()
            .copied()
            .filter(|&p| {
                let name = self.escaped_name(p);
                self.c.symbol(p).flags & sf::PROTOTYPE == 0 && name != utf16("prototype") && !self.is_namespace_member(p)
            })
            .collect();
        for property in statics {
            let member = self.class_property(property, true, Some(static_base));
            members.extend(member);
        }
        let value = self.c.symbol(symbol).value_declaration;
        let constructs = self.c.get_signatures_of_type(static_type, true);
        if !is_class && value.is_some() && self.c.is_in_js_file(value) && constructs.is_empty() {
            let modifiers = self.modifiers(mf::PRIVATE);
            let parameters = self.list(Vec::new());
            members.push(self.f.make(k::CONSTRUCTOR, &[(F::Modifiers, modifiers), (F::Parameters, parameters)]));
        } else {
            let constructors = self.constructors(static_type, Some(static_base));
            members.extend(constructors);
        }
        let mut properties = Vec::new();
        for property in public {
            let member = self.class_property(property, false, first_base);
            properties.extend(member);
        }
        members.extend(properties);
        if private_names {
            let name = self.f.identifier(&utf16("#private"));
            members.push(self.f.make(k::PROPERTY_DECLARATION, &[(F::Name, name)]));
        }
        self.enclosing = outer;
        let name = self.f.identifier(&local);
        let type_parameters = self.texts(type_parameters);
        let heritage = self.optional_list(heritage);
        let members = self.list(members);
        let node = self.f.make(
            k::CLASS_DECLARATION,
            &[(F::Name, name), (F::TypeParameters, type_parameters), (F::HeritageClauses, heritage), (F::Members, members)],
        );
        let location = declarations.iter().copied().find(|&d| matches!(self.c.kind(d), k::CLASS_DECLARATION | k::CLASS_EXPRESSION));
        if let Some(location) = location {
            self.range(node, location);
        }
        self.add_result(node, modifiers);
    }

    fn heritage_clause(&mut self, token: u16, types: Vec<NodeId>) -> NodeId {
        let types = self.list(types);
        let clause = self.f.make(k::HERITAGE_CLAUSE, &[(F::Types, types)]);
        self.f.tree.node_mut(clause).aux = token as _;
        clause
    }

    /// The types a class says it implements, as written where that can be.
    fn implemented(&mut self, original: Option<Node>) -> Vec<NodeId> {
        let written: Vec<Node> = match original {
            Some(class) if self.c.is_in_js_file(class) => u::js_doc_tags(self.c.tree(class), class.id)
                .into_iter()
                .filter(|&t| self.c.tree(class).kind(t) == k::JS_DOC_IMPLEMENTS_TAG)
                .map(|t| self.c.child(Node { file: class.file, id: t }, F::Class))
                .collect(),
            Some(class) => self.c.heritage_types(class, k::IMPLEMENTS_KEYWORD).unwrap_or_default(),
            None => Vec::new(),
        };
        let mut types = Vec::new();
        for &node in &written {
            let t = self.c.get_type_from_type_node(node);
            if self.c.is_error_type(t) {
                continue;
            }
            let text = self.type_text(t);
            // A name written as it was keeps its place.
            let name = self.c.child(node, F::Expression);
            let same = name.is_some()
                && name.file == self.file
                && self.c.elements(node, F::TypeArguments).is_empty()
                && self.c.kind(name) == k::IDENTIFIER
                && self.c.text_u16(name) == text.as_slice();
            let expression = if same { name.id } else { self.f.identifier(&text) };
            types.push(self.f.make(k::EXPRESSION_WITH_TYPE_ARGUMENTS, &[(F::Expression, expression)]));
        }
        types
    }

    /// `serializeBaseType`
    fn base_type(&mut self, base: TypeId, static_type: TypeId, root_name: &[u16]) -> NodeId {
        let target = self.c.ty(base).symbol;
        let enclosing = self.enclosing;
        let accessible = target != 0
            && matches!(self.c.symbol_accessibility(target, enclosing, sf::VALUE, false), super::declaration_emit::Access::Seen(_));
        let text = if accessible {
            self.type_text(base)
        } else {
            let mut name = root_name.to_vec();
            name.extend(utf16("_base"));
            let temporary = self.unused_name(name, None);
            let type_text = self.type_text(static_type);
            let statement = self.variable(&temporary, type_text, node_flags::CONST);
            self.add_result(statement, 0);
            temporary
        };
        let expression = self.f.identifier(&text);
        self.f.make(k::EXPRESSION_WITH_TYPE_ARGUMENTS, &[(F::Expression, expression)])
    }

    fn is_hash_private(&mut self, property: SymbolId) -> bool {
        let value = self.c.symbol(property).value_declaration;
        value.is_some() && {
            let name = self.c.name(value);
            name.is_some() && self.c.kind(name) == k::PRIVATE_IDENTIFIER
        }
    }

    /// `getNonInheritedProperties`: whether a property of a class is a base's own.
    fn is_inherited(&mut self, property: SymbolId, declared: TypeId, bases: &[TypeId]) -> bool {
        let (name, parent) = (self.c.symbol(property).name, self.c.symbol(property).parent);
        bases.iter().any(|&base| {
            let this = self.c.object(declared).this_type;
            let with_this = self.c.get_type_with_this_argument(base, this, false);
            let inherited = self.c.get_properties_of_type(with_this);
            inherited.iter().any(|&p| self.c.symbol(p).name == name && self.c.symbol(p).parent == parent)
        })
    }

    fn index_signatures(&mut self, infos: &[u32], base: Option<TypeId>) -> Vec<NodeId> {
        let mut out = Vec::new();
        for &info in infos {
            let (key, value) = (self.c.index_infos[info as usize].key_type, self.c.index_infos[info as usize].type_);
            if let Some(base) = base {
                if let Some(inherited) = self.c.get_index_info_of_type(base, key) {
                    let inherited = self.c.index_infos[inherited as usize].type_;
                    if self.c.is_type_identical_to(value, inherited) {
                        continue;
                    }
                }
            }
            let text = self.written(|c, enclosing| c.declaration_index_text(info, enclosing));
            out.push(self.f.identifier(&text));
        }
        out
    }

    /// `serializeSignatures` of the construct signatures.
    fn constructors(&mut self, input: TypeId, base: Option<TypeId>) -> Vec<NodeId> {
        let signatures = self.c.get_signatures_of_type(input, true);
        let parameterless = signatures.iter().all(|&s| self.c.signatures[s as usize].parameters.is_empty());
        match base {
            None => {
                if parameterless {
                    return Vec::new();
                }
            }
            Some(base) => {
                let inherited = self.c.get_signatures_of_type(base, true);
                if inherited.is_empty() && parameterless {
                    return Vec::new();
                }
                if inherited.len() == signatures.len()
                    && (0..inherited.len()).all(|i| {
                        self.c.compare_signatures_identical(signatures[i], inherited[i], false, false, true, &mut |c, a, b| {
                            c.compare_types_identical(a, b)
                        }) != 0
                    })
                {
                    return Vec::new();
                }
            }
        }
        let mut private = 0;
        for &s in signatures.iter() {
            let declaration = self.c.signatures[s as usize].declaration;
            if declaration.is_some() {
                private |= self.c.modifier_flags(declaration) & (mf::PRIVATE | mf::PROTECTED);
            }
        }
        if private != 0 {
            let modifiers = self.modifiers(private);
            let parameters = self.list(Vec::new());
            let node = self.f.make(k::CONSTRUCTOR, &[(F::Modifiers, modifiers), (F::Parameters, parameters)]);
            let declaration = self.c.signatures[signatures[0] as usize].declaration;
            self.range(node, declaration);
            return vec![node];
        }
        let mut out = Vec::new();
        for &signature in signatures.iter() {
            let parts = self.written(|c, enclosing| c.declaration_signature_parts(signature, enclosing));
            let parameters = self.parameters(parts.parameters);
            let node = self.f.make(k::CONSTRUCTOR, &[(F::Parameters, parameters)]);
            let declaration = self.c.signatures[signature as usize].declaration;
            self.range(node, declaration);
            self.overload_comment(node, signature);
            out.push(node);
        }
        out
    }

    /// `serializePropertySymbolForClass`
    fn class_property(&mut self, p: SymbolId, is_static: bool, base: Option<TypeId>) -> Vec<NodeId> {
        let modifiers = self.c.get_declaration_modifier_flags_from_symbol(p, false);
        let omit = modifiers & mf::PRIVATE != 0;
        let flags = self.c.symbol(p).flags;
        if is_static && flags & (sf::TYPE | sf::NAMESPACE | sf::ALIAS) != 0 {
            return Vec::new();
        }
        if flags & sf::PROTOTYPE != 0 || self.escaped_name(p) == utf16("constructor") {
            return Vec::new();
        }
        if let Some(base) = base {
            let name = self.c.symbol(p).name;
            let inherited = self.c.get_property_of_type(base, name);
            if inherited != 0
                && self.c.is_readonly_symbol(inherited) == self.c.is_readonly_symbol(p)
                && flags & sf::OPTIONAL == self.c.symbol(inherited).flags & sf::OPTIONAL
            {
                let own = self.c.get_type_of_symbol(p);
                let theirs = self.c.get_type_of_symbol(inherited);
                if self.c.is_type_identical_to(own, theirs) {
                    return Vec::new();
                }
            }
        }
        let flag = modifiers & (mf::PRIVATE | mf::PROTECTED | mf::READONLY) | if is_static { mf::STATIC } else { 0 };
        let name = self.written(|c, enclosing| c.declaration_property_name(p, enclosing));
        let declarations = self.c.symbol(p).declarations.clone();
        let first = declarations
            .iter()
            .copied()
            .find(|&d| {
                matches!(
                    self.c.kind(d),
                    k::PROPERTY_DECLARATION
                        | k::GET_ACCESSOR
                        | k::SET_ACCESSOR
                        | k::VARIABLE_DECLARATION
                        | k::PROPERTY_SIGNATURE
                        | k::BINARY_EXPRESSION
                        | k::PROPERTY_ACCESS_EXPRESSION
                )
            })
            .unwrap_or(Node::NONE);
        let find = |this: &Self, kind: u16| declarations.iter().copied().find(|&d| this.c.kind(d) == kind);
        if flags & sf::ACCESSOR != 0 {
            let mut out = Vec::new();
            if flags & sf::SET_ACCESSOR != 0 {
                let setter = find(self, k::SET_ACCESSOR);
                let parameter = setter.and_then(|s| self.c.elements(s, F::Parameters).first().copied());
                let parameter_name = match parameter {
                    Some(parameter) => {
                        let name = self.c.name(parameter);
                        self.c.text_u16(name).to_vec()
                    }
                    None => utf16("value"),
                };
                let mut text = parameter_name;
                if !omit {
                    let t = self.c.get_write_type_of_symbol(p);
                    let type_text = match setter {
                        Some(setter) => self.written(|c, enclosing| c.declaration_accessor_type_text(setter, t, enclosing)),
                        None => self.symbol_type(p, t),
                    };
                    text.extend(utf16(": "));
                    text.extend(type_text);
                }
                let modifier_list = self.modifiers(flag);
                let name_node = self.f.identifier(&name);
                let parameters = self.parameters(vec![text]);
                let node = self.f.make(k::SET_ACCESSOR, &[(F::Modifiers, modifier_list), (F::Name, name_node), (F::Parameters, parameters)]);
                self.range(node, setter.unwrap_or(first));
                out.push(node);
            }
            if flags & sf::GET_ACCESSOR != 0 {
                let getter = find(self, k::GET_ACCESSOR);
                let type_node = if omit {
                    0
                } else {
                    let t = self.c.get_type_of_symbol(p);
                    let text = match getter {
                        Some(getter) => self.written(|c, enclosing| c.declaration_accessor_type_text(getter, t, enclosing)),
                        None => self.symbol_type(p, t),
                    };
                    self.f.identifier(&text)
                };
                let modifier_list = self.modifiers(flag);
                let name_node = self.f.identifier(&name);
                let parameters = self.parameters(Vec::new());
                let node = self.f.make(
                    k::GET_ACCESSOR,
                    &[(F::Modifiers, modifier_list), (F::Name, name_node), (F::Parameters, parameters), (F::Type, type_node)],
                );
                self.range(node, getter.unwrap_or(first));
                out.push(node);
            }
            return out;
        }
        if flags & (sf::PROPERTY | sf::FUNCTION_SCOPED_VARIABLE | sf::BLOCK_SCOPED_VARIABLE) != 0 {
            let readonly = if self.c.is_readonly_symbol(p) { mf::READONLY } else { 0 };
            let type_node = if omit {
                0
            } else {
                let t = self.c.get_write_type_of_symbol(p);
                let text = self.symbol_type(p, t);
                self.f.identifier(&text)
            };
            let modifier_list = self.modifiers(readonly | flag);
            let name_node = self.f.identifier(&name);
            let question = if flags & sf::OPTIONAL != 0 { self.f.token(k::QUESTION_TOKEN) } else { 0 };
            let node = self.f.make(
                k::PROPERTY_DECLARATION,
                &[(F::Modifiers, modifier_list), (F::Name, name_node), (F::QuestionToken, question), (F::Type, type_node)],
            );
            let location = declarations
                .iter()
                .copied()
                .find(|&d| matches!(self.c.kind(d), k::PROPERTY_DECLARATION | k::VARIABLE_DECLARATION))
                .unwrap_or(first);
            self.range(node, location);
            return vec![node];
        }
        if flags & (sf::METHOD | sf::FUNCTION) != 0 {
            let t = self.c.get_type_of_symbol(p);
            let signatures = self.c.get_signatures_of_type(t, false);
            let optional = flags & sf::OPTIONAL != 0;
            if omit {
                let modifier_list = self.modifiers(flag);
                let name_node = self.f.identifier(&name);
                let question = if optional { self.f.token(k::QUESTION_TOKEN) } else { 0 };
                let node = self.f.make(
                    k::PROPERTY_DECLARATION,
                    &[(F::Modifiers, modifier_list), (F::Name, name_node), (F::QuestionToken, question)],
                );
                let location = declarations
                    .first()
                    .copied()
                    .unwrap_or(Node::NONE);
                self.range(node, location);
                return vec![node];
            }
            let mut out = Vec::new();
            for &signature in signatures.iter() {
                let parts = self.written(|c, enclosing| c.declaration_signature_parts(signature, enclosing));
                let modifier_list = self.modifiers(flag);
                let name_node = self.f.identifier(&name);
                let question = if optional { self.f.token(k::QUESTION_TOKEN) } else { 0 };
                let type_parameters = self.texts(parts.type_parameters);
                let parameters = self.parameters(parts.parameters);
                let result = self.f.identifier(&parts.result);
                let node = self.f.make(
                    k::METHOD_DECLARATION,
                    &[
                        (F::Modifiers, modifier_list),
                        (F::Name, name_node),
                        (F::QuestionToken, question),
                        (F::TypeParameters, type_parameters),
                        (F::Parameters, parameters),
                        (F::Type, result),
                    ],
                );
                let declaration = self.c.signatures[signature as usize].declaration;
                let location = if declaration.is_some() {
                    let parent = self.c.parent(declaration);
                    if parent.is_some() && self.is_prototype_property_assignment(parent) { parent } else { declaration }
                } else {
                    declaration
                };
                self.range(node, location);
                self.overload_comment(node, signature);
                out.push(node);
            }
            return out;
        }
        Vec::new()
    }

    // ---- merging what was written -------------------------------------------------------------

    /// `mergeRedundantStatements`
    fn merged_statements(&mut self, statements: Vec<NodeId>) -> Vec<NodeId> {
        let statements = self.flatten_export_assigned_namespace(statements);
        let statements = self.merge_export_declarations(statements);
        let mut statements = self.inline_export_modifiers(statements);
        if self.c.is_external_or_common_js_module(self.file) {
            let indicator = statements.iter().any(|&s| self.is_module_indicator(s));
            let marker = statements.iter().any(|&s| matches!(self.f.tree.kind(s), k::EXPORT_ASSIGNMENT | k::EXPORT_DECLARATION));
            let needs = statements
                .iter()
                .any(|&s| !matches!(self.f.tree.kind(s), k::IMPORT_DECLARATION | k::IMPORT_EQUALS_DECLARATION) && self.flags_of(s) & mf::EXPORT == 0
                    && !matches!(self.f.tree.kind(s), k::EXPORT_ASSIGNMENT | k::EXPORT_DECLARATION)
                    && !self.is_ambient_module(s));
            if !indicator || !marker && needs {
                let empty = self.export_named(Vec::new(), None, false);
                statements.push(empty);
            }
        }
        statements
    }

    fn is_ambient_module(&self, node: NodeId) -> bool {
        self.f.tree.kind(node) == k::MODULE_DECLARATION && {
            let name = self.f.tree.child(node, F::Name);
            self.f.tree.kind(name) == k::STRING_LITERAL
        }
    }

    /// `isExternalModuleIndicator`
    fn is_module_indicator(&self, node: NodeId) -> bool {
        match self.f.tree.kind(node) {
            k::IMPORT_DECLARATION | k::EXPORT_ASSIGNMENT | k::EXPORT_DECLARATION => true,
            k::IMPORT_EQUALS_DECLARATION => {
                let reference = self.f.tree.child(node, F::ModuleReference);
                self.f.tree.kind(reference) == k::EXTERNAL_MODULE_REFERENCE
            }
            _ => self.flags_of(node) & mf::EXPORT != 0,
        }
    }

    /// The names a statement declares.
    fn statement_names(&self, node: NodeId) -> Vec<Vec<u16>> {
        let tree = &self.f.tree;
        if tree.kind(node) == k::VARIABLE_STATEMENT {
            let list = tree.child(node, F::DeclarationList);
            return tree
                .elements(list, F::Declarations)
                .iter()
                .map(|&d| tree.child(d, F::Name))
                .filter(|&n| n != 0 && tree.kind(n) == k::IDENTIFIER)
                .map(|n| self.f.id_text(n))
                .collect();
        }
        if tree.slot(node, F::Name) == 0 {
            return Vec::new();
        }
        let name = tree.child(node, F::Name);
        if name != 0 && tree.kind(name) == k::IDENTIFIER {
            vec![self.f.id_text(name)]
        } else {
            Vec::new()
        }
    }

    fn can_have_export_modifier(&self, node: NodeId) -> bool {
        match self.f.tree.kind(node) {
            k::ENUM_DECLARATION
            | k::VARIABLE_STATEMENT
            | k::FUNCTION_DECLARATION
            | k::CLASS_DECLARATION
            | k::INTERFACE_DECLARATION
            | k::TYPE_ALIAS_DECLARATION => true,
            k::MODULE_DECLARATION => !self.is_ambient_module(node),
            _ => false,
        }
    }

    fn flatten_export_assigned_namespace(&mut self, mut statements: Vec<NodeId>) -> Vec<NodeId> {
        let assignment = statements.iter().copied().find(|&s| self.f.tree.kind(s) == k::EXPORT_ASSIGNMENT);
        let Some(at) = statements.iter().position(|&s| self.f.tree.kind(s) == k::MODULE_DECLARATION) else { return statements };
        let mut namespace = statements[at];
        let Some(assignment) = assignment else { return statements };
        if self.f.tree.node(assignment).bits & ferroedit_ts_syntax::ast::bits::EXPORT_EQUALS == 0 {
            return statements;
        }
        let expression = self.f.tree.child(assignment, F::Expression);
        let name = self.f.tree.child(namespace, F::Name);
        if self.f.tree.kind(expression) != k::IDENTIFIER
            || self.f.tree.kind(name) != k::IDENTIFIER
            || self.f.id_text(expression) != self.f.id_text(name)
        {
            return statements;
        }
        let mut body = self.f.tree.child(namespace, F::Body);
        if body == 0 || self.f.tree.kind(body) != k::MODULE_BLOCK {
            return statements;
        }
        let excess: Vec<NodeId> = statements.iter().copied().filter(|&s| self.flags_of(s) & mf::EXPORT != 0).collect();
        let name_text = self.f.id_text(name);
        if !excess.is_empty() {
            let names: Vec<(Option<Vec<u16>>, Vec<u16>)> =
                excess.iter().flat_map(|&e| self.statement_names(e)).map(|n| (None, n)).collect();
            let export = self.export_named(names, None, false);
            let mut inner = self.f.tree.elements(body, F::Statements).to_vec();
            inner.push(export);
            let inner = self.list(inner);
            body = self.f.update(body, &[(F::Statements, inner)]);
            namespace = self.f.update(namespace, &[(F::Body, body)]);
            statements[at] = namespace;
        }
        if !statements.iter().any(|&s| s != namespace && self.statement_names(s).contains(&name_text)) {
            self.results.clear();
            let inner = self.f.tree.elements(body, F::Statements).to_vec();
            let mixin = !inner
                .iter()
                .any(|&s| self.flags_of(s) & mf::EXPORT != 0 || matches!(self.f.tree.kind(s), k::EXPORT_ASSIGNMENT | k::EXPORT_DECLARATION));
            for statement in inner {
                self.add_result(statement, if mixin { mf::EXPORT } else { 0 });
            }
            let added = std::mem::take(&mut self.results);
            statements.retain(|&s| s != namespace && s != assignment);
            statements.extend(added);
        }
        statements
    }

    /// The specifiers of an `export { … }`, and its module.
    fn named_exports(&self, node: NodeId) -> Option<(Vec<NodeId>, Option<Vec<u16>>)> {
        if self.f.tree.kind(node) != k::EXPORT_DECLARATION {
            return None;
        }
        let clause = self.f.tree.child(node, F::ExportClause);
        if clause == 0 || self.f.tree.kind(clause) != k::NAMED_EXPORTS {
            return None;
        }
        let from = self.f.tree.child(node, F::ModuleSpecifier);
        let from = (from != 0).then(|| self.f.tree.text(from).to_vec());
        Some((self.f.tree.elements(clause, F::Elements).to_vec(), from))
    }

    fn export_of(&mut self, elements: Vec<NodeId>, from: Option<Vec<u16>>) -> NodeId {
        let elements = self.list(elements);
        let clause = self.f.make(k::NAMED_EXPORTS, &[(F::Elements, elements)]);
        let from = match from {
            Some(from) => self.f.string(&from),
            None => 0,
        };
        self.f.make(k::EXPORT_DECLARATION, &[(F::ExportClause, clause), (F::ModuleSpecifier, from)])
    }

    fn merge_export_declarations(&mut self, mut statements: Vec<NodeId>) -> Vec<NodeId> {
        let local: Vec<NodeId> =
            statements.iter().copied().filter(|&s| matches!(self.named_exports(s), Some((_, None)))).collect();
        if local.len() > 1 {
            let elements = local.iter().flat_map(|&s| self.named_exports(s).map_or_else(Vec::new, |e| e.0)).collect();
            statements.retain(|s| !local.contains(s));
            let merged = self.export_of(elements, None);
            statements.push(merged);
        }
        let mut modules: Vec<(Vec<u16>, Vec<NodeId>)> = Vec::new();
        for &statement in &statements {
            if let Some((_, Some(from))) = self.named_exports(statement) {
                match modules.iter_mut().find(|m| m.0 == from) {
                    Some(module) => module.1.push(statement),
                    None => modules.push((from, vec![statement])),
                }
            }
        }
        for (from, group) in modules {
            if group.len() > 1 {
                let elements = group.iter().flat_map(|&s| self.named_exports(s).map_or_else(Vec::new, |e| e.0)).collect();
                statements.retain(|s| !group.contains(s));
                let merged = self.export_of(elements, Some(from));
                statements.push(merged);
            }
        }
        statements
    }

    fn inline_export_modifiers(&mut self, mut statements: Vec<NodeId>) -> Vec<NodeId> {
        let Some(at) = statements.iter().position(|&s| matches!(self.named_exports(s), Some((_, None)))) else { return statements };
        let Some((elements, _)) = self.named_exports(statements[at]) else { return statements };
        let mut left = Vec::new();
        for element in elements {
            if self.f.tree.child(element, F::PropertyName) == 0 {
                let name = self.f.tree.child(element, F::Name);
                if self.f.tree.kind(name) == k::IDENTIFIER {
                    let name = self.f.id_text(name);
                    let matching: Vec<usize> =
                        (0..statements.len()).filter(|&i| self.statement_names(statements[i]).contains(&name)).collect();
                    if !matching.is_empty() && matching.iter().all(|&i| self.can_have_export_modifier(statements[i])) {
                        for i in matching {
                            let flags = (self.flags_of(statements[i]) | mf::EXPORT) & !mf::AMBIENT;
                            statements[i] = self.with_modifiers(statements[i], flags);
                        }
                        continue;
                    }
                }
            }
            left.push(element);
        }
        if left.is_empty() {
            statements.remove(at);
        } else {
            statements[at] = self.export_of(left, None);
        }
        statements
    }
}

fn is_non_contextual_keyword(name: &[u16]) -> bool {
    ferroedit_ts_syntax::scanner::string_to_token(name).is_some_and(|t| (k::BREAK_KEYWORD..=k::YIELD_KEYWORD).contains(&t))
}
