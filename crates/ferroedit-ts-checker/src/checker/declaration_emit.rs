//! What the declaration transform of `ferroedit-ts-emit` asks: which declarations can be
//! seen from outside a file, and what types the file writes.

use ferroedit_ts_emit::transform::{Constant, DeclarationResolver, Literal, Problem, Visibility, Written};
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::data::*;
use super::Checker;
use crate::generated::flags::{modifier_flags as mf, symbol_flags as sf, type_flags as tf};

const CONST_OR_USING: u32 = ferroedit_ts_syntax::ast::flags::CONST | ferroedit_ts_syntax::ast::flags::USING;

/// What writing a type met that a declaration file has to answer for.
pub(crate) enum Tracked {
    Symbol(SymbolId, u32),
    Problem(Problem),
}

/// `isSymbolAccessible`: the statements to write for the symbol to be seen, or why it cannot be.
pub(crate) enum Access {
    Seen(Vec<Node>),
    Hidden(Problem),
}

impl Access {
    pub(crate) fn is_hidden(&self) -> bool {
        matches!(self, Access::Hidden(_))
    }
}

/// What looking for one of several symbols found.
enum Found {
    Seen(Vec<Node>),
    /// The last symbol with a chain of names to it, none of them one that can be written.
    Hidden(SymbolId),
    Nothing,
}

pub(super) struct DeclarationFile<'c, 'p> {
    checker: &'c mut Checker<'p>,
    file: u32,
}

impl Checker<'_> {
    /// Whether an enum member's initializer takes its value from a variable
    /// (`hasExternalReferences`).
    fn reads_a_variable(&mut self, expression: Node, depth: u32) -> bool {
        if expression.is_none() || depth > 16 {
            return false;
        }
        if matches!(self.kind(expression), k::IDENTIFIER | k::PROPERTY_ACCESS_EXPRESSION) {
            let mut first = expression;
            while self.kind(first) == k::PROPERTY_ACCESS_EXPRESSION {
                first = self.expression(first);
            }
            if self.kind(first) != k::IDENTIFIER {
                return false;
            }
            let symbol = self.resolve_entity_name(expression, sf::VALUE, true, false, Node::NONE);
            if symbol == 0 {
                return false;
            }
            let declaration = self.symbol(symbol).value_declaration;
            if declaration.is_none() {
                return false;
            }
            return match self.kind(declaration) {
                k::ENUM_MEMBER => {
                    // A member of another enum is taken from outside whatever its value is.
                    let initializer = self.child(declaration, F::Initializer);
                    let mut member = expression;
                    while member.is_some() && self.kind(member) != k::ENUM_MEMBER {
                        member = self.parent(member);
                    }
                    member.is_some()
                        && (self.parent(member) != self.parent(declaration)
                            || declaration != member && self.reads_a_variable(initializer, depth + 1))
                }
                k::VARIABLE_DECLARATION => {
                    self.combined_node_flags(declaration) & ferroedit_ts_syntax::ast::flags::CONST != 0
                        && self.type_node(declaration).is_none()
                        && self.child(declaration, F::Initializer).is_some()
                }
                _ => false,
            };
        }
        let mut children = Vec::new();
        self.tree(expression).for_each_child(expression.id, &mut |child| {
            children.push(Node { file: expression.file, id: child });
            false
        });
        children.into_iter().any(|child| self.reads_a_variable(child, depth + 1))
    }

    /// `isDeclarationVisible`
    pub(crate) fn seen_outside(&mut self, node: Node) -> bool {
        if self.made_visible.contains(&node) {
            return true;
        }
        let c = self;
        let parent = c.parent(node);
        match c.kind(node) {
            k::SOURCE_FILE | k::TYPE_PARAMETER | k::NAMESPACE_EXPORT_DECLARATION => true,
            k::BINDING_ELEMENT => {
                let outer = c.parent(parent);
                c.seen_outside(outer)
            }
            kind @ (k::VARIABLE_DECLARATION
            | k::MODULE_DECLARATION
            | k::CLASS_DECLARATION
            | k::INTERFACE_DECLARATION
            | k::TYPE_ALIAS_DECLARATION
            | k::FUNCTION_DECLARATION
            | k::ENUM_DECLARATION
            | k::IMPORT_EQUALS_DECLARATION) => {
                if kind == k::VARIABLE_DECLARATION {
                    let name = c.name(node);
                    if matches!(c.kind(name), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN)
                        && c.elements(name, F::Elements).is_empty()
                    {
                        return false;
                    }
                }
                if c.is_ambient_module(node) && c.is_external_module_augmentation(node) {
                    return true;
                }
                // `getDeclarationContainer`
                let mut container = node;
                while matches!(c.kind(container), k::VARIABLE_DECLARATION | k::VARIABLE_DECLARATION_LIST) {
                    container = c.parent(container);
                }
                let container = c.parent(container);
                let exported = u::combined_modifier_flags(c.tree(node), node.id) & mf::EXPORT != 0;
                let ambient = kind != k::IMPORT_EQUALS_DECLARATION
                    && c.kind(container) != k::SOURCE_FILE
                    && c.node_flags(container) & ferroedit_ts_syntax::ast::flags::AMBIENT != 0;
                if !exported && !ambient {
                    return c.is_global_source_file(container);
                }
                c.seen_outside(container)
            }
            k::PROPERTY_DECLARATION | k::PROPERTY_SIGNATURE | k::GET_ACCESSOR | k::SET_ACCESSOR | k::METHOD_DECLARATION
            | k::METHOD_SIGNATURE => !c.has_modifier(node, mf::PRIVATE | mf::PROTECTED) && c.seen_outside(parent),
            k::CONSTRUCTOR | k::CONSTRUCT_SIGNATURE | k::CALL_SIGNATURE | k::INDEX_SIGNATURE | k::PARAMETER | k::MODULE_BLOCK
            | k::FUNCTION_TYPE | k::CONSTRUCTOR_TYPE | k::TYPE_LITERAL | k::TYPE_REFERENCE | k::ARRAY_TYPE | k::TUPLE_TYPE
            | k::UNION_TYPE | k::INTERSECTION_TYPE | k::PARENTHESIZED_TYPE | k::NAMED_TUPLE_MEMBER => c.seen_outside(parent),
            _ => false,
        }
    }

    /// `hasVisibleDeclarations`: the statements to write for the symbol to be seen, or nothing
    /// where it cannot be.
    pub(crate) fn visible_declarations(&mut self, symbol: SymbolId, mark: bool) -> Option<Vec<Node>> {
        let mut aliases = Vec::new();
        for declaration in self.symbol(symbol).declarations.clone() {
            if self.kind(declaration) == k::IDENTIFIER || self.seen_outside(declaration) {
                continue;
            }
            let c = &mut *self;
            let exported = |c: &Checker, n: Node| c.has_modifier(n, mf::EXPORT);
            let import = match c.kind(declaration) {
                k::IMPORT_EQUALS_DECLARATION => declaration,
                k::IMPORT_CLAUSE => c.parent(declaration),
                k::NAMESPACE_IMPORT => c.parent(c.parent(declaration)),
                k::IMPORT_SPECIFIER => c.parent(c.parent(c.parent(declaration))),
                _ => Node::NONE,
            };
            let statement = if import.is_some() && !exported(c, import) {
                import
            } else if c.kind(declaration) == k::VARIABLE_DECLARATION
                && c.kind(c.parent(c.parent(declaration))) == k::VARIABLE_STATEMENT
                && !exported(c, c.parent(c.parent(declaration)))
            {
                c.parent(c.parent(declaration))
            } else if matches!(
                c.kind(declaration),
                k::CLASS_DECLARATION
                    | k::FUNCTION_DECLARATION
                    | k::MODULE_DECLARATION
                    | k::TYPE_ALIAS_DECLARATION
                    | k::INTERFACE_DECLARATION
                    | k::ENUM_DECLARATION
            ) && !exported(c, declaration)
            {
                declaration
            } else if c.kind(declaration) == k::BINDING_ELEMENT && c.symbol(symbol).flags & sf::BLOCK_SCOPED_VARIABLE != 0 {
                let mut root = declaration;
                while c.kind(root) == k::BINDING_ELEMENT {
                    root = c.parent(c.parent(root));
                }
                if c.kind(root) == k::PARAMETER {
                    return None;
                }
                let statement = c.parent(c.parent(root));
                if c.kind(statement) != k::VARIABLE_STATEMENT {
                    return None;
                }
                if exported(c, statement) {
                    continue;
                }
                statement
            } else {
                return None;
            };
            let container = c.parent(statement);
            if !c.seen_outside(container) {
                return None;
            }
            if mark {
                c.made_visible.insert(declaration);
            }
            if !aliases.contains(&statement) {
                aliases.push(statement);
            }
        }
        Some(aliases)
    }

    /// `isAnySymbolAccessible`: what to write for one of the symbols to be seen.
    fn any_accessible(&mut self, symbols: &[SymbolId], enclosing: Node, initial: SymbolId, meaning: u32, mark: bool, depth: u32) -> Found {
        if symbols.is_empty() || depth > 8 {
            return Found::Nothing;
        }
        let mut had_chain = 0;
        let mut module_bail = false;
        for &symbol in symbols {
            if let Some(chain) = self.accessible_symbol_chain(symbol, enclosing, meaning) {
                had_chain = symbol;
                if let Some(aliases) = self.visible_declarations(chain[0], mark) {
                    return Found::Seen(aliases);
                }
            }
            let c = &mut *self;
            let module = c.symbol(symbol).declarations.clone().into_iter().any(|d| {
                c.kind(d) == k::MODULE_DECLARATION && c.kind(c.name(d)) == k::STRING_LITERAL
                    || c.kind(d) == k::SOURCE_FILE && c.is_external_or_common_js_module(d.file)
            });
            if module {
                module_bail = true;
                continue;
            }
            let containers = c.containers_of_symbol(symbol, enclosing, meaning);
            let next = if initial == symbol && meaning != sf::VALUE { sf::NAMESPACE } else { meaning };
            match self.any_accessible(&containers, enclosing, initial, next, mark, depth + 1) {
                Found::Nothing => {}
                result => return result,
            }
        }
        if module_bail {
            return Found::Seen(Vec::new());
        }
        if had_chain != 0 {
            Found::Hidden(had_chain)
        } else {
            Found::Nothing
        }
    }

    /// `isSymbolAccessible`
    pub(crate) fn symbol_accessibility(&mut self, symbol: SymbolId, enclosing: Node, meaning: u32, mark: bool) -> Access {
        // The names said of a symbol that cannot be seen are not names the file writes.
        let tracked = self.tracked_symbols.take();
        let access = self.access(symbol, enclosing, meaning, mark);
        self.tracked_symbols = tracked;
        access
    }

    fn access(&mut self, symbol: SymbolId, enclosing: Node, meaning: u32, mark: bool) -> Access {
        match self.any_accessible(&[symbol], enclosing, symbol, meaning, mark, 0) {
            Found::Seen(aliases) => Access::Seen(aliases),
            Found::Hidden(chain) => {
                let name = self.symbol_to_display(symbol, enclosing, meaning);
                let module = (chain != symbol).then(|| self.symbol_to_display(chain, enclosing, sf::NAMESPACE));
                Access::Hidden(Problem::Inaccessible { cannot_be_named: false, name, module, node: None })
            }
            Found::Nothing => {
                let declarations = self.symbol(symbol).declarations.clone();
                let module = declarations.into_iter().map(|d| self.external_module_container(d)).find(|&m| m != 0);
                if let Some(module) = module {
                    if module != self.external_module_container(enclosing) {
                        let name = self.symbol_to_display(symbol, enclosing, meaning);
                        let module = Some(self.symbol_to_display(module, Node::NONE, 0));
                        return Access::Hidden(Problem::Inaccessible { cannot_be_named: true, name, module, node: None });
                    }
                }
                let name = self.symbol_to_display(symbol, enclosing, meaning);
                Access::Hidden(Problem::Inaccessible { cannot_be_named: false, name, module: None, node: None })
            }
        }
    }
}

impl<'c, 'p> DeclarationFile<'c, 'p> {
    pub(super) fn new(checker: &'c mut Checker<'p>, file: u32) -> DeclarationFile<'c, 'p> {
        checker.made_visible.clear();
        checker.declaring = Some(file);
        let mut this = DeclarationFile { checker, file };
        this.collect_linked_aliases();
        this
    }

    fn at(&self, id: u32) -> Node {
        Node { file: self.file, id }
    }

    /// `collectLinkedAliases`: what an export names, by its local name, is seen outside.
    fn collect_linked_aliases(&mut self) {
        let meaning = sf::VALUE | sf::TYPE | sf::NAMESPACE | sf::ALIAS;
        let root = self.at(self.checker.program.files[self.file as usize].tree.root);
        let mut stack = vec![root];
        while let Some(node) = stack.pop() {
            let c = &mut *self.checker;
            let symbol = match c.kind(node) {
                k::EXPORT_ASSIGNMENT => {
                    let expression = c.expression(node);
                    if c.kind(expression) != k::IDENTIFIER {
                        continue;
                    }
                    let name = c.text(expression);
                    c.resolve_name(expression, name, meaning, None, false, false)
                }
                k::EXPORT_SPECIFIER => c.get_target_of_export_specifier(node, meaning, true),
                _ => {
                    let mut children = Vec::new();
                    c.tree(node).for_each_child(node.id, &mut |child| {
                        children.push(Node { file: node.file, id: child });
                        false
                    });
                    stack.extend(children);
                    continue;
                }
            };
            if symbol != 0 {
                self.make_symbol_visible(symbol);
            }
        }
    }

    fn make_symbol_visible(&mut self, symbol: SymbolId) {
        let mut visited = vec![symbol];
        let mut at = 0;
        while at < visited.len() {
            let declarations = self.checker.symbol(visited[at]).declarations.clone();
            at += 1;
            for declaration in declarations {
                self.checker.made_visible.insert(declaration);
                let c = &mut *self.checker;
                if c.kind(declaration) != k::IMPORT_EQUALS_DECLARATION {
                    continue;
                }
                let reference = c.child(declaration, F::ModuleReference);
                if c.kind(reference) == k::EXTERNAL_MODULE_REFERENCE {
                    continue;
                }
                let first = c.get_first_identifier(reference);
                let name = c.text(first);
                let imported = c.resolve_name(declaration, name, sf::VALUE | sf::TYPE | sf::NAMESPACE, None, false, false);
                if imported != 0 && !visited.contains(&imported) {
                    visited.push(imported);
                }
            }
        }
    }

    /// Runs what writes a type, and gathers what the names it wrote ask for.
    fn writing(&mut self, enclosing: Node, write: impl FnOnce(&mut Checker<'p>) -> Vec<u16>) -> Written {
        self.checker.tracked_symbols = Some(Vec::new());
        let text = write(self.checker);
        let tracked = self.checker.tracked_symbols.take().unwrap_or_default();
        let mut visibility = Visibility::default();
        for met in tracked {
            match met {
                Tracked::Problem(problem) => visibility.problems.push(problem),
                Tracked::Symbol(symbol, meaning) => match self.checker.symbol_accessibility(symbol, enclosing, meaning, true) {
                    Access::Seen(aliases) => visibility.aliases.extend(aliases.into_iter().map(|n| n.id)),
                    Access::Hidden(problem) => visibility.problems.push(problem),
                },
            }
        }
        Written { text, visibility }
    }

    fn expression_text(&mut self, expression: Node, enclosing: Node, literal: bool) -> Vec<u16> {
        let c = &mut *self.checker;
        let t = c.get_type_of_expression(expression);
        let t = c.get_regular_type_of_literal_type(t);
        let t = if literal { t } else { c.get_widened_type(t) };
        c.declaration_type_text(t, enclosing, false)
    }
}

impl Drop for DeclarationFile<'_, '_> {
    fn drop(&mut self) {
        self.checker.declaring = None;
    }
}

impl DeclarationResolver for DeclarationFile<'_, '_> {
    fn javascript_statements(&mut self, factory: &mut ferroedit_ts_emit::factory::Factory, bundled: bool) -> (Vec<u32>, Vec<(Problem, u32)>) {
        super::js_declarations::statements(self.checker, factory, self.file, bundled)
    }

    fn is_declaration_visible(&mut self, node: u32) -> bool {
        let node = self.at(node);
        self.checker.seen_outside(node)
    }

    fn entity_name_visibility(&mut self, name: u32, enclosing: u32) -> Visibility {
        let (name, enclosing) = (self.at(name), self.at(enclosing));
        let c = &mut *self.checker;
        let parent = c.parent(name);
        let parent_kind = c.kind(parent);
        // `getMeaningOfEntityNameReference`
        let meaning = if parent_kind == k::TYPE_QUERY
            || parent_kind == k::EXPRESSION_WITH_TYPE_ARGUMENTS && c.kind(c.parent(parent)) != k::HERITAGE_CLAUSE
            || parent_kind == k::COMPUTED_PROPERTY_NAME
            || parent_kind == k::TYPE_PREDICATE && c.child(parent, F::ParameterName) == name
            || parent_kind == k::EXPORT_ASSIGNMENT
        {
            sf::VALUE | sf::EXPORT_VALUE
        } else if matches!(c.kind(name), k::QUALIFIED_NAME | k::PROPERTY_ACCESS_EXPRESSION)
            || parent_kind == k::IMPORT_EQUALS_DECLARATION
            || parent_kind == k::QUALIFIED_NAME && c.child(parent, F::Left) == name
        {
            sf::NAMESPACE
        } else {
            sf::TYPE
        };
        let meaning = if parent_kind == k::EXPORT_ASSIGNMENT { sf::VALUE | sf::TYPE | sf::NAMESPACE | sf::ALIAS } else { meaning };
        let mut first = name;
        loop {
            match c.kind(first) {
                k::QUALIFIED_NAME => first = c.child(first, F::Left),
                k::PROPERTY_ACCESS_EXPRESSION => first = c.expression(first),
                _ => break,
            }
        }
        if c.kind(first) != k::IDENTIFIER {
            return Visibility::default();
        }
        let atom = c.text(first);
        let symbol = c.resolve_name(enclosing, atom, meaning, None, false, false);
        if symbol == 0 || c.symbol(symbol).flags & sf::TYPE_PARAMETER != 0 && meaning & sf::TYPE != 0 {
            return Visibility::default();
        }
        match c.visible_declarations(symbol, true) {
            Some(aliases) => Visibility { aliases: aliases.into_iter().map(|n| n.id).collect(), problems: Vec::new() },
            None => {
                let name = c.atoms.get(atom).to_vec();
                let problem = Problem::Inaccessible { cannot_be_named: false, name, module: None, node: Some(first.id) };
                Visibility { aliases: Vec::new(), problems: vec![problem] }
            }
        }
    }

    fn is_implementation_of_overload(&mut self, node: u32) -> bool {
        let node = self.at(node);
        self.checker.is_implementation_of_overload(node)
    }

    fn is_literal_const_declaration(&mut self, node: u32) -> bool {
        let node = self.at(node);
        let c = &mut *self.checker;
        let const_like = c.kind(node) == k::VARIABLE_DECLARATION && c.combined_node_flags(node) & CONST_OR_USING != 0;
        if !const_like && !c.is_declaration_readonly(node) {
            return false;
        }
        let symbol = c.get_symbol_of_declaration(node);
        let t = c.get_type_of_symbol(symbol);
        c.is_fresh_literal_type(t)
    }

    fn literal_const_value(&mut self, node: u32, _enclosing: u32) -> Literal {
        let node = self.at(node);
        let c = &mut *self.checker;
        let symbol = c.get_symbol_of_declaration(node);
        let t = c.get_type_of_symbol(symbol);
        if c.flags(t) & (tf::ENUM_LITERAL | tf::ENUM) != 0 {
            let member = c.ty(t).symbol;
            let written = self.writing(node, |c| {
                c.track(member, sf::VALUE);
                c.symbol_to_display(member, node, sf::VALUE)
            });
            return Literal::Entity(written);
        }
        match &c.ty(t).data {
            TypeData::Literal { value, .. } => match value.clone() {
                LiteralValue::String(atom) => Literal::String(c.atoms.get(atom).to_vec()),
                LiteralValue::Number(number) => Literal::Number(number),
                LiteralValue::BigInt(negative, atom) => {
                    let mut text = if negative { vec![u16::from(b'-')] } else { Vec::new() };
                    text.extend_from_slice(c.atoms.get(atom));
                    text.push(u16::from(b'n'));
                    Literal::BigInt(text)
                }
            },
            _ => Literal::Boolean(t == c.intrinsics.true_ || t == c.intrinsics.regular_true),
        }
    }

    fn is_optional_parameter(&mut self, node: u32) -> bool {
        let node = self.at(node);
        self.checker.is_optional_parameter(node)
    }

    fn requires_adding_implicit_undefined(&mut self, parameter: u32) -> bool {
        let parameter = self.at(parameter);
        self.checker.requires_adding_implicit_undefined(parameter)
    }

    fn type_of_declaration(&mut self, node: u32, enclosing: u32) -> Written {
        let (node, enclosing) = (self.at(node), self.at(enclosing));
        let kind = self.checker.kind(node);
        if kind == k::EXPORT_ASSIGNMENT {
            let expression = self.checker.expression(node);
            self.checker.tracked_symbols = Some(Vec::new());
            let text = self.expression_text(expression, enclosing, true);
            return self.finish(enclosing, text);
        }
        self.checker.tracked_symbols = Some(Vec::new());
        let c = &mut *self.checker;
        let symbol = c.get_symbol_of_declaration(node);
        let mut t = if symbol != 0 && c.symbol(symbol).flags & (sf::TYPE_LITERAL | sf::SIGNATURE) == 0 {
            let t = c.get_type_of_symbol(symbol);
            c.get_widened_literal_type(t)
        } else {
            c.intrinsics.error
        };
        if kind == k::PARAMETER && c.requires_adding_implicit_undefined(node) {
            t = c.get_optional_type(t, false);
        }
        let unique = c.flags(t) & tf::UNIQUE_ES_SYMBOL != 0 && c.ty(t).symbol == symbol;
        let text = c.declaration_type_text(t, enclosing, unique);
        self.finish(enclosing, text)
    }

    fn return_type_of_signature(&mut self, node: u32, enclosing: u32) -> Written {
        let (node, enclosing) = (self.at(node), self.at(enclosing));
        self.checker.tracked_symbols = Some(Vec::new());
        if self.checker.kind(node) == k::GET_ACCESSOR {
            // The type written on the setter stands for both.
            let c = &mut *self.checker;
            let symbol = c.get_symbol_of_declaration(node);
            let setter = c.get_declaration_of_kind(symbol, k::SET_ACCESSOR);
            if setter.is_some() {
                let written = c.elements(setter, F::Parameters).last().map(|&p| c.type_node(p));
                if let Some(written) = written.filter(|w| w.is_some()) {
                    if let Some(text) = c.declaration_reused_text(written, enclosing) {
                        return self.finish(enclosing, text);
                    }
                }
            }
        }
        let c = &mut *self.checker;
        let signature = c.get_signature_from_declaration(node);
        let text = c.declaration_return_text(signature, enclosing);
        self.finish(enclosing, text)
    }

    fn type_of_expression(&mut self, expression: u32, enclosing: u32) -> Written {
        let (expression, enclosing) = (self.at(expression), self.at(enclosing));
        self.checker.tracked_symbols = Some(Vec::new());
        let text = self.expression_text(expression, enclosing, false);
        self.finish(enclosing, text)
    }

    fn enum_value(&mut self, member: u32) -> Option<Constant> {
        let member = self.at(member);
        match self.checker.get_enum_member_value(member).value {
            Some(LiteralValue::Number(n)) => Some(Constant::Number(n)),
            Some(LiteralValue::String(atom)) => Some(Constant::String(self.checker.atoms.get(atom).to_vec())),
            _ => None,
        }
    }

    fn is_late_bound(&mut self, node: u32) -> bool {
        let node = self.at(node);
        self.checker.has_late_bindable_name(node)
    }

    fn is_import_required_by_augmentation(&mut self, import: u32) -> bool {
        let import = self.at(import);
        let file = self.at(self.checker.program.files[self.file as usize].tree.root);
        let c = &mut *self.checker;
        let symbol = c.get_symbol_of_declaration(file);
        let specifier = c.child(import, F::ModuleSpecifier);
        if symbol == 0 || specifier.is_none() {
            return false;
        }
        let target = c.resolve_external_module_name(import, specifier, true);
        if target == 0 {
            return false;
        }
        let target = c.symbol(target).declarations.iter().find(|&&d| c.kind(d) == k::SOURCE_FILE).map(|d| d.file);
        let Some(target) = target.filter(|&t| t != file.file) else { return false };
        let exports = c.get_exports_of_module(symbol);
        c.table_entries(exports).into_iter().any(|(_, s)| {
            let merged = c.get_merged_symbol(s);
            merged != s && c.symbol(merged).declarations.iter().any(|d| d.file == target)
        })
    }

    fn is_expando_function_declaration(&mut self, node: u32) -> bool {
        !self.container_function_properties(node).is_empty()
    }

    fn is_undefined(&mut self, name: u32) -> bool {
        let name = self.at(name);
        let c = &mut *self.checker;
        let atom = c.text(name);
        let symbol = c.resolve_name(name, atom, sf::VALUE, None, false, false);
        symbol != 0 && symbol == c.undefined_symbol
    }

    fn bundled_specifier(&mut self, specifier: u32) -> Option<Vec<u16>> {
        let specifier = self.at(specifier);
        let module = self.checker.resolve_external_module_name(specifier, specifier, true);
        if module == 0 {
            return None;
        }
        let file = self.checker.get_declaration_of_kind(module, k::SOURCE_FILE);
        if !file.is_some() {
            return None;
        }
        super::emit::module_name_of(self.checker.program, file.file as usize)
    }

    fn is_augmentation(&mut self, declaration: u32) -> bool {
        let declaration = self.at(declaration);
        self.checker.is_external_module_augmentation(declaration)
    }

    fn can_reuse_type(&mut self, written: u32, enclosing: u32) -> bool {
        let (written, enclosing) = (self.at(written), self.at(enclosing));
        self.checker.declaration_reused_text(written, enclosing).is_some()
    }

    fn is_only_variable_declaration(&mut self, node: u32) -> bool {
        let node = self.at(node);
        let c = &mut *self.checker;
        let symbol = c.get_symbol_of_declaration(node);
        if symbol == 0 {
            return true;
        }
        let declarations = c.symbol(symbol).declarations.clone();
        declarations.len() == 1 || declarations.iter().filter(|&&d| c.kind(d) == k::VARIABLE_DECLARATION).count() == 1
    }

    fn accessors(&mut self, accessor: u32) -> (u32, u32) {
        let accessor = self.at(accessor);
        let c = &mut *self.checker;
        let symbol = c.get_symbol_of_declaration(accessor);
        let find = |kind| {
            if symbol == 0 {
                return if c.kind(accessor) == kind { accessor.id } else { 0 };
            }
            c.get_declaration_of_kind(symbol, kind).id
        };
        (find(k::GET_ACCESSOR), find(k::SET_ACCESSOR))
    }

    fn is_global_symbol_reference(&mut self, expression: u32) -> bool {
        let expression = self.at(expression);
        let c = &mut *self.checker;
        if c.kind(expression) != k::PROPERTY_ACCESS_EXPRESSION || c.kind(c.name(expression)) != k::IDENTIFIER {
            return false;
        }
        let object = c.expression(expression);
        let (root, inner) = match c.kind(object) {
            k::IDENTIFIER => (object, None),
            k::PROPERTY_ACCESS_EXPRESSION if c.kind(c.expression(object)) == k::IDENTIFIER => {
                (c.expression(object), Some(c.name(object)))
            }
            _ => return false,
        };
        let written = String::from_utf16_lossy(c.text_u16(root));
        let atom = c.text(root);
        let symbol = c.resolve_name(root, atom, sf::VALUE | sf::EXPORT_VALUE, None, false, false);
        match inner {
            None => {
                let global = c.resolve_name(Node::NONE, atom, sf::VALUE | sf::EXPORT_VALUE, None, false, false);
                written == "Symbol" && symbol != 0 && (global == 0 || symbol == global)
            }
            Some(inner) => written == "globalThis" && String::from_utf16_lossy(c.text_u16(inner)) == "Symbol",
        }
    }

    fn has_external_references(&mut self, member: u32) -> bool {
        let member = self.at(member);
        let initializer = self.checker.child(member, F::Initializer);
        self.checker.reads_a_variable(initializer, 0)
    }

    fn container_function_properties(&mut self, node: u32) -> Vec<(Vec<u16>, u32)> {
        let node = self.at(node);
        let c = &mut *self.checker;
        let symbol = c.get_symbol_of_declaration(node);
        if symbol == 0 || c.symbol(symbol).flags & (sf::FUNCTION | sf::VARIABLE) == 0 {
            return Vec::new();
        }
        let t = c.get_type_of_symbol(symbol);
        let properties = c.get_properties_of_type(t);
        let mut out = Vec::new();
        for &property in properties.iter() {
            let declaration = c.symbol(property).value_declaration;
            let assigned = declaration.is_some()
                && matches!(
                    c.kind(declaration),
                    k::BINARY_EXPRESSION | k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION
                );
            if assigned && declaration.file == node.file {
                out.push((c.symbol_name(property), declaration.id));
            }
        }
        out
    }
}

impl DeclarationFile<'_, '_> {
    /// What the names tracked while `text` was written ask for.
    fn finish(&mut self, enclosing: Node, text: Vec<u16>) -> Written {
        let tracked = self.checker.tracked_symbols.take().unwrap_or_default();
        self.writing(enclosing, |c| {
            c.tracked_symbols = Some(tracked);
            text
        })
    }
}
