//! Which names a symbol can be reached by from a place in a file: the chain the node builder
//! writes for it there.

use ferroedit_ts_emit::transform::Problem;

use super::declaration_emit::Tracked;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::data::*;
use super::Checker;
use crate::generated::flags::{symbol_flags as sf, type_flags as tf};

/// Which declarations of a table's alias a chain may go through.
struct Search {
    enclosing: Node,
    meaning: u32,
    /// The tables each symbol is being looked for in (`visitedSymbolTablesMap`).
    visited: Vec<(SymbolId, TableId)>,
    /// Only aliases that import an external module may stand in the chain.
    external_only: bool,
}

impl<'p> Checker<'p> {
    /// The symbol tables a name is looked up in from `enclosing`, innermost first, ending with the
    /// globals. The second value of each says whether it is a lookup of local names.
    fn symbol_tables_in_scope(&mut self, enclosing: Node) -> Vec<(TableId, bool)> {
        let mut tables = Vec::new();
        let mut location = enclosing;
        while location.is_some() {
            let locals = self.node_locals(location);
            if locals != 0 && !self.is_global_source_file(location) {
                tables.push((locals, true));
            }
            let kind = self.kind(location);
            match kind {
                k::SOURCE_FILE | k::MODULE_DECLARATION => {
                    if kind == k::MODULE_DECLARATION || self.is_external_or_common_js_module(location.file) {
                        let symbol = self.get_symbol_of_declaration(location);
                        let exports = if symbol != 0 { self.symbol(symbol).exports } else { 0 };
                        tables.push((if exports != 0 { exports } else { self.empty_symbols }, true));
                    }
                }
                k::CLASS_DECLARATION | k::CLASS_EXPRESSION | k::INTERFACE_DECLARATION => {
                    let symbol = self.get_symbol_of_declaration(location);
                    let members = self.symbol(symbol).members;
                    let types: Vec<(ferroedit_ts_syntax::ast::Atom, SymbolId)> = self
                        .table_entries(members)
                        .into_iter()
                        .filter(|&(_, s)| self.symbol(s).flags & (sf::TYPE & !sf::ASSIGNMENT) != 0)
                        .collect();
                    if !types.is_empty() {
                        let table = self.create_symbol_table();
                        for (name, symbol) in types {
                            self.table_set(table, name, symbol);
                        }
                        tables.push((table, false));
                    }
                }
                _ => {}
            }
            location = self.parent(location);
        }
        tables.push((self.globals, true));
        tables
    }

    fn qualified_left_meaning(meaning: u32) -> u32 {
        if meaning == sf::VALUE {
            sf::VALUE
        } else {
            sf::NAMESPACE
        }
    }

    /// `needsQualification`
    pub(crate) fn needs_qualification(&mut self, symbol: SymbolId, enclosing: Node, meaning: u32) -> bool {
        let name = self.symbol(symbol).name;
        for (table, _) in self.symbol_tables_in_scope(enclosing) {
            let found = self.table_get(table, name);
            if found == 0 {
                continue;
            }
            let mut found = self.get_merged_symbol(found);
            if found == symbol {
                return false;
            }
            let resolve = self.symbol(found).flags & sf::ALIAS != 0
                && self.get_declaration_of_kind(found, k::EXPORT_SPECIFIER).is_none();
            let flags = if resolve {
                found = self.resolve_alias(found);
                self.get_symbol_flags(found)
            } else {
                self.symbol(found).flags
            };
            if flags & meaning != 0 {
                return true;
            }
        }
        false
    }

    fn is_property_or_method_declaration_symbol(&self, symbol: SymbolId) -> bool {
        let declarations = &self.symbol(symbol).declarations;
        !declarations.is_empty()
            && declarations.iter().all(|&d| {
                matches!(self.kind(d), k::PROPERTY_DECLARATION | k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR)
            })
    }

    /// `getAccessibleSymbolChain`
    pub(crate) fn accessible_symbol_chain(&mut self, symbol: SymbolId, enclosing: Node, meaning: u32) -> Option<Vec<SymbolId>> {
        let mut search = Search { enclosing, meaning, visited: Vec::new(), external_only: self.external_aliases_only };
        self.accessible_chain(symbol, &mut search)
    }

    fn accessible_chain(&mut self, symbol: SymbolId, search: &mut Search) -> Option<Vec<SymbolId>> {
        if symbol == 0 || self.is_property_or_method_declaration_symbol(symbol) {
            return None;
        }
        for (table, local) in self.symbol_tables_in_scope(search.enclosing) {
            if let Some(chain) = self.chain_from_table(symbol, table, false, local, search) {
                return Some(chain);
            }
        }
        None
    }

    fn chain_from_table(
        &mut self,
        symbol: SymbolId,
        table: TableId,
        ignore_qualification: bool,
        local: bool,
        search: &mut Search,
    ) -> Option<Vec<SymbolId>> {
        if search.visited.contains(&(symbol, table)) {
            return None;
        }
        search.visited.push((symbol, table));
        let result = self.try_symbol_table(symbol, table, ignore_qualification, local, search);
        search.visited.pop();
        result
    }

    fn has_external_module_declaration(&self, symbol: SymbolId) -> bool {
        self.symbol(symbol).declarations.iter().any(|&d| self.is_non_global_augmentation_external_module(d))
    }

    /// A module with a string name, or the file of a module.
    fn is_non_global_augmentation_external_module(&self, d: Node) -> bool {
        match self.kind(d) {
            k::MODULE_DECLARATION => self.kind(self.name(d)) == k::STRING_LITERAL,
            k::SOURCE_FILE => self.is_external_or_common_js_module(d.file),
            _ => false,
        }
    }

    fn can_qualify(&mut self, found: SymbolId, meaning: u32, search: &mut Search) -> bool {
        if !self.needs_qualification(found, search.enclosing, meaning) {
            return true;
        }
        let parent = self.symbol(found).parent;
        let saved = search.meaning;
        search.meaning = Self::qualified_left_meaning(meaning);
        let chain = self.accessible_chain(parent, search);
        search.meaning = saved;
        chain.is_some()
    }

    fn is_accessible_as(
        &mut self,
        symbol: SymbolId,
        found: SymbolId,
        resolved: SymbolId,
        ignore_qualification: bool,
        search: &mut Search,
    ) -> bool {
        let target = if resolved != 0 { resolved } else { found };
        if target == 0 || (symbol != target && self.get_merged_symbol(symbol) != self.get_merged_symbol(target)) {
            return false;
        }
        if self.has_external_module_declaration(found) {
            return false;
        }
        if ignore_qualification {
            return true;
        }
        let merged = self.get_merged_symbol(found);
        self.can_qualify(merged, search.meaning, search)
    }

    fn try_symbol_table(
        &mut self,
        symbol: SymbolId,
        table: TableId,
        ignore_qualification: bool,
        local: bool,
        search: &mut Search,
    ) -> Option<Vec<SymbolId>> {
        let name = self.symbol(symbol).name;
        let direct = self.table_get(table, name);
        if self.is_accessible_as(symbol, direct, 0, ignore_qualification, search) {
            return Some(vec![symbol]);
        }
        for (entry_name, entry) in self.table_entries(table) {
            let entry_flags = self.symbol(entry).flags;
            if entry_flags & sf::ALIAS != 0
                && entry_name != self.names.export_equals
                && entry_name != self.names.default
                && !(self.is_umd_export_symbol(entry)
                    && search.enclosing.is_some()
                    && self.is_external_module(search.enclosing.file))
                && (!search.external_only || self.has_external_import_equals_declaration(entry))
                && (!local || !self.has_namespace_reexport_declaration(entry))
                && (ignore_qualification || self.get_declaration_of_kind(entry, k::EXPORT_SPECIFIER).is_none())
            {
                let resolved = self.resolve_alias(entry);
                if let Some(chain) = self.candidate_chain(symbol, entry, resolved, ignore_qualification, search) {
                    return Some(chain);
                }
            }
            if entry_name == name && self.symbol(entry).export_symbol != 0 {
                let export = self.get_merged_symbol(self.symbol(entry).export_symbol);
                if self.is_accessible_as(symbol, export, 0, ignore_qualification, search) {
                    return Some(vec![symbol]);
                }
            }
        }
        if table == self.globals {
            let global_this = self.global_this_symbol;
            return self.candidate_chain(symbol, global_this, global_this, ignore_qualification, search);
        }
        None
    }

    fn candidate_chain(
        &mut self,
        symbol: SymbolId,
        entry: SymbolId,
        resolved: SymbolId,
        ignore_qualification: bool,
        search: &mut Search,
    ) -> Option<Vec<SymbolId>> {
        if self.is_accessible_as(symbol, entry, resolved, ignore_qualification, search) {
            return Some(vec![entry]);
        }
        let exports = self.get_exports_of_symbol(resolved);
        let mut chain = self.chain_from_table(symbol, exports, true, false, search)?;
        let meaning = Self::qualified_left_meaning(search.meaning);
        if !self.can_qualify(entry, meaning, search) {
            return None;
        }
        chain.insert(0, entry);
        Some(chain)
    }

    fn is_umd_export_symbol(&self, symbol: SymbolId) -> bool {
        self.symbol(symbol).declarations.first().is_some_and(|&d| self.kind(d) == k::NAMESPACE_EXPORT_DECLARATION)
    }

    fn has_external_import_equals_declaration(&self, symbol: SymbolId) -> bool {
        self.symbol(symbol).declarations.iter().any(|&d| {
            self.kind(d) == k::IMPORT_EQUALS_DECLARATION
                && self.kind(self.child(d, F::ModuleReference)) == k::EXTERNAL_MODULE_REFERENCE
        })
    }

    fn has_namespace_reexport_declaration(&self, symbol: SymbolId) -> bool {
        self.symbol(symbol).declarations.iter().any(|&d| {
            self.kind(d) == k::NAMESPACE_EXPORT && self.child(self.parent(d), F::ModuleSpecifier).is_some()
        })
    }

    fn resolves_to_same(&mut self, a: SymbolId, b: SymbolId) -> bool {
        let a = self.get_merged_symbol(a);
        let a = self.resolve_symbol(a);
        let b = self.get_merged_symbol(b);
        let b = self.resolve_symbol(b);
        self.get_merged_symbol(a) == self.get_merged_symbol(b)
    }

    fn alias_for_symbol_in_container(&mut self, container: SymbolId, symbol: SymbolId) -> SymbolId {
        if container == self.get_parent_of_symbol(symbol) {
            return symbol;
        }
        let export_equals = self.table_get(self.symbol(container).exports, self.names.export_equals);
        if export_equals != 0 && self.resolves_to_same(export_equals, symbol) {
            return container;
        }
        let exports = self.get_exports_of_symbol(container);
        let quick = self.table_get(exports, self.symbol(symbol).name);
        if quick != 0 && self.resolves_to_same(quick, symbol) {
            return quick;
        }
        for (_, exported) in self.table_entries(exports) {
            if self.resolves_to_same(exported, symbol) {
                return exported;
            }
        }
        0
    }

    /// Whether an `export { name }` of the file that declares the symbol reaches it.
    pub(crate) fn is_exported_from_its_module(&mut self, symbol: SymbolId) -> bool {
        let Some(declaration) = self.symbol(symbol).declarations.first().copied() else { return false };
        let container = self.external_module_container(declaration);
        container != 0 && self.alias_for_symbol_in_container(container, symbol) != 0
    }

    pub(crate) fn external_module_container(&mut self, declaration: Node) -> SymbolId {
        let node = self.find_ancestor(declaration, |c, n| {
            c.is_ambient_module(n) || (c.kind(n) == k::SOURCE_FILE && c.is_external_or_common_js_module(n.file))
        });
        if node.is_some() {
            self.get_symbol_of_declaration(node)
        } else {
            0
        }
    }

    fn containers_with_alternatives(&mut self, container: SymbolId, symbol: SymbolId, enclosing: Node, meaning: u32) -> Vec<SymbolId> {
        let mut additional = Vec::new();
        for declaration in self.symbol(container).declarations.clone() {
            let file_symbol = self.external_module_container(declaration);
            if file_symbol == 0 {
                continue;
            }
            let exported = self.table_get(self.symbol(file_symbol).exports, self.names.export_equals);
            if exported != 0 && self.resolves_to_same(exported, container) {
                additional.push(file_symbol);
            }
        }
        let reexports = self.alternative_containing_modules(symbol, enclosing);
        // The variable a written object type or object literal container belongs to.
        let mut literal = 0;
        if meaning & sf::VALUE != 0 {
            if let Some(&first) = self.symbol(container).declarations.first() {
                let parent = self.parent(first);
                if self.kind(parent) == k::VARIABLE_DECLARATION
                    && ((self.kind(first) == k::OBJECT_LITERAL_EXPRESSION && self.initializer(parent) == first)
                        || (self.kind(first) == k::TYPE_LITERAL && self.type_node(parent) == first))
                {
                    literal = self.get_symbol_of_declaration(parent);
                }
            }
        }
        let flags = self.symbol(container).flags;
        let mut result;
        if enclosing.is_some()
            && flags & Self::qualified_left_meaning(meaning) != 0
            && self.accessible_symbol_chain(container, enclosing, sf::NAMESPACE).is_some()
        {
            result = vec![container];
            result.extend(additional);
            result.extend(reexports);
            result.extend((literal != 0).then_some(literal));
            return result;
        } else {
            // `interface SymbolConstructor` is reached through `declare var Symbol`.
            result = self.variable_of_container_type(container, enclosing, meaning).into_iter().collect();
            result.extend(additional);
            result.push(container);
        }
        result.extend((literal != 0).then_some(literal));
        result.extend(reexports);
        result
    }

    /// `getAlternativeContainingModules`: the modules the asking file imports that pass the symbol
    /// on, or failing those, any module that does. Looking through a module settles its `export =`.
    fn alternative_containing_modules(&mut self, symbol: SymbolId, enclosing: Node) -> Vec<SymbolId> {
        if enclosing.is_none() {
            return Vec::new();
        }
        let program = self.program;
        if let Some(found) = self.reexport_containers.get(&(enclosing.file, symbol)) {
            return found.clone();
        }
        let mut results = Vec::new();
        for &import in &program.files[enclosing.file as usize].imports {
            let specifier = Node { file: enclosing.file, id: import };
            let module = self.resolve_external_module_name(enclosing, specifier, true);
            if module != 0 && self.alias_for_symbol_in_container(module, symbol) != 0 {
                results.push(module);
            }
        }
        if !results.is_empty() {
            self.reexport_containers.insert((enclosing.file, symbol), results.clone());
            return results;
        }
        if let Some(found) = self.extended_containers.get(&symbol) {
            return found.clone();
        }
        for file in 0..program.files.len() as u32 {
            if !self.is_external_module(file) {
                continue;
            }
            let root = Node { file, id: program.files[file as usize].tree.root };
            let module = self.get_symbol_of_declaration(root);
            if module != 0 && self.alias_for_symbol_in_container(module, symbol) != 0 {
                results.push(module);
            }
        }
        self.extended_containers.insert(symbol, results.clone());
        results
    }

    /// The first variable in scope whose type is the one the container declares.
    fn variable_of_container_type(&mut self, container: SymbolId, enclosing: Node, meaning: u32) -> Option<SymbolId> {
        let flags = self.symbol(container).flags;
        let left = Self::qualified_left_meaning(meaning);
        if flags & left != 0 || flags & sf::TYPE == 0 {
            return None;
        }
        // TypeScript resolves the declared type before it looks at the meaning, which decides
        // the order of the types made later.
        let declared = self.get_declared_type_of_symbol(container);
        if self.flags(declared) & tf::OBJECT == 0 || meaning != sf::VALUE {
            return None;
        }
        for (table, _) in self.symbol_tables_in_scope(enclosing) {
            for (_, candidate) in self.table_entries(table) {
                if self.symbol(candidate).flags & left != 0 && self.get_type_of_symbol(candidate) == declared {
                    return Some(candidate);
                }
            }
        }
        None
    }

    /// `getContainersOfSymbol`
    pub(crate) fn containers_of_symbol(&mut self, symbol: SymbolId, enclosing: Node, meaning: u32) -> Vec<SymbolId> {
        let container = self.get_parent_of_symbol(symbol);
        if container != 0 && self.symbol(symbol).flags & sf::TYPE_PARAMETER == 0 {
            return self.containers_with_alternatives(container, symbol, enclosing, meaning);
        }
        let mut candidates = Vec::new();
        for d in self.symbol(symbol).declarations.clone() {
            let parent = self.parent(d);
            if self.is_ambient_module(d) || parent.is_none() {
                continue;
            }
            if self.is_non_global_augmentation_external_module(parent) {
                candidates.push(self.get_symbol_of_declaration(parent));
            } else if self.kind(parent) == k::MODULE_BLOCK && self.parent(parent).is_some() {
                let module = self.get_symbol_of_declaration(self.parent(parent));
                if self.resolve_external_module_symbol(module, false) == symbol {
                    candidates.push(module);
                }
            }
        }
        let mut best = Vec::new();
        let mut alternative = Vec::new();
        for candidate in candidates {
            if self.alias_for_symbol_in_container(candidate, symbol) == 0 {
                continue;
            }
            let mut all = self.containers_with_alternatives(candidate, symbol, enclosing, meaning).into_iter();
            best.extend(all.next());
            alternative.extend(all);
        }
        best.extend(alternative);
        best
    }

    /// The names a symbol is written with at `enclosing`, outermost first.
    /// Whether `symbol` can be written at `enclosing`, itself or through what contains it.
    pub(crate) fn is_value_symbol_accessible(&mut self, symbol: SymbolId, enclosing: Node, depth: u32) -> bool {
        if enclosing.is_none() || self.accessible_symbol_chain(symbol, enclosing, sf::VALUE).is_some() {
            return true;
        }
        // A module can be named by importing it (`allowModules`).
        if self.has_external_module_declaration(symbol) {
            return true;
        }
        depth < 4
            && self
                .containers_of_symbol(symbol, enclosing, sf::VALUE)
                .into_iter()
                .any(|container| self.is_value_symbol_accessible(container, enclosing, depth + 1))
    }

    pub(crate) fn symbol_chain(&mut self, symbol: SymbolId, enclosing: Node, meaning: u32) -> Vec<SymbolId> {
        self.track(symbol, meaning);
        if self.symbol(symbol).flags & sf::TYPE_PARAMETER != 0 || enclosing.is_none() {
            return vec![symbol];
        }
        self.symbol_chain_of(symbol, enclosing, meaning, true, 0).unwrap_or_else(|| vec![symbol])
    }

    /// `trackSymbol`, while a declaration file writes a type.
    pub(crate) fn track(&mut self, symbol: SymbolId, meaning: u32) {
        if self.tracked_symbols.is_none() || self.symbol(symbol).flags & sf::TYPE_PARAMETER != 0 {
            return;
        }
        if let Some(tracked) = self.tracked_symbols.as_mut() {
            tracked.push(Tracked::Symbol(symbol, meaning));
        }
    }

    /// What a declaration file cannot say was written (`reportInaccessibleUniqueSymbolError` and
    /// its like).
    pub(crate) fn cannot_be_declared(&mut self, why: Problem) {
        if let Some(tracked) = self.tracked_symbols.as_mut() {
            tracked.push(Tracked::Problem(why));
        }
    }

    /// `symbol_chain` for a type that is written as a node, where the module a symbol is
    /// declared in heads the chain unless aliases out of sight may stand for it.
    pub(crate) fn type_symbol_chain(&mut self, symbol: SymbolId, enclosing: Node, meaning: u32, modules: bool) -> Vec<SymbolId> {
        let saved = std::mem::replace(&mut self.yield_modules, modules);
        let chain = self.symbol_chain(symbol, enclosing, meaning);
        self.yield_modules = saved;
        chain
    }

    fn symbol_chain_of(&mut self, symbol: SymbolId, enclosing: Node, meaning: u32, end: bool, depth: u32) -> Option<Vec<SymbolId>> {
        if depth > 32 {
            return Some(vec![symbol]);
        }
        let mut chain = self.accessible_symbol_chain(symbol, enclosing, meaning);
        let need = match &chain {
            None => true,
            Some(chain) => {
                let left = if chain.len() == 1 { meaning } else { Self::qualified_left_meaning(meaning) };
                let first = chain[0];
                self.needs_qualification(first, enclosing, left)
            }
        };
        if need {
            let start = chain.as_ref().map_or(symbol, |c| c[0]);
            for parent in self.containers_of_symbol(start, enclosing, meaning) {
                let left = Self::qualified_left_meaning(meaning);
                let Some(mut parent_chain) = self.symbol_chain_of(parent, enclosing, left, false, depth + 1) else { continue };
                let export_equals = self.table_get(self.symbol(parent).exports, self.names.export_equals);
                if export_equals != 0 && self.resolves_to_same(export_equals, symbol) {
                    chain = Some(parent_chain);
                    break;
                }
                match chain.take() {
                    Some(rest) => parent_chain.extend(rest),
                    None => {
                        let alias = self.alias_for_symbol_in_container(parent, symbol);
                        parent_chain.push(if alias != 0 { alias } else { symbol });
                    }
                }
                chain = Some(parent_chain);
                break;
            }
        }
        if chain.is_some() {
            return chain;
        }
        // An anonymous type as a container is not written.
        if end || self.symbol(symbol).flags & (sf::TYPE_LITERAL | sf::OBJECT_LITERAL) == 0 {
            if !end && !self.yield_modules && self.has_external_module_declaration(symbol) {
                return None;
            }
            return Some(vec![symbol]);
        }
        None
    }
}
