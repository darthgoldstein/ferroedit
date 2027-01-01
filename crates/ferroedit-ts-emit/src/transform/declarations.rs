//! `transformDeclarations`: the tree of a TypeScript file's declaration file.

use ferroedit_ts_syntax::ast::{flags, NodeId, LIST_BIT};
use ferroedit_ts_syntax::chars::{leading_comment_ranges, skip_trivia_ex, trailing_comment_ranges, CommentRange};
use ferroedit_ts_syntax::hash::{HashMap, HashSet};
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities::{self as u, modifier as mf};

use crate::factory::{visit_each_child, Factory, NameKind, Visited, Visitor};
use crate::node::emit as ef;
use ferroedit_ts_syntax::diagnostic::Message;
use ferroedit_ts_syntax::diagnostics as d;

/// What makes a name usable where the declaration file writes it.
#[derive(Clone, Debug, Default)]
pub struct Visibility {
    /// The statements that must be written for it, though they are not exported.
    pub aliases: Vec<NodeId>,
    /// Why a name cannot be written there, in the order met.
    pub problems: Vec<Problem>,
}

/// What a declaration file cannot say.
#[derive(Clone, Debug)]
pub enum Problem {
    /// A name that cannot be used where it would be written (`isSymbolAccessible`).
    Inaccessible {
        /// It is in another module, which the file has no way to name.
        cannot_be_named: bool,
        name: Vec<u16>,
        module: Option<Vec<u16>>,
        /// Where to report it, if not at the declaration being written.
        node: Option<NodeId>,
    },
    /// A class written out as a type cannot keep a member to itself.
    PrivateProperty(Vec<u16>),
    /// A property named by a symbol that nothing declares.
    NonSerializableProperty(Vec<u16>),
    This,
    UniqueSymbol,
    /// A module only reachable through `node_modules`.
    UnsafeImport(Vec<u16>),
    Truncation,
}

/// A diagnostic of the declaration file, at a node of the parsed tree.
#[derive(Clone, Debug)]
pub struct Reported {
    pub node: NodeId,
    pub message: Message,
    pub args: Vec<Vec<u16>>,
    pub related: Vec<Reported>,
}

/// Which declaration is being written, for what is said about a name it cannot use.
#[derive(Clone, Copy)]
enum Context {
    None,
    /// `createGetSymbolAccessibilityDiagnosticForNode`
    Node(NodeId),
    /// `createGetSymbolAccessibilityDiagnosticForNodeName`
    Name(NodeId),
    ClassBase { clause: NodeId, name: NodeId },
    DefaultExport(NodeId),
}

/// A type as the checker writes it, and what using it asks of the file.
#[derive(Clone, Debug, Default)]
pub struct Written {
    pub text: Vec<u16>,
    pub visibility: Visibility,
}

/// The value a `const` or `readonly` declaration is written with in place of its type.
#[derive(Clone, Debug)]
pub enum Literal {
    String(Vec<u16>),
    Number(f64),
    BigInt(Vec<u16>),
    Boolean(bool),
    /// An enum member by its name.
    Entity(Written),
}

/// What the declaration transform asks the checker. Nodes are those of the parsed tree.
pub trait DeclarationResolver {
    fn is_declaration_visible(&mut self, node: NodeId) -> bool;
    fn entity_name_visibility(&mut self, name: NodeId, enclosing: NodeId) -> Visibility;
    fn is_implementation_of_overload(&mut self, node: NodeId) -> bool;
    fn is_literal_const_declaration(&mut self, node: NodeId) -> bool;
    fn literal_const_value(&mut self, node: NodeId, enclosing: NodeId) -> Literal;
    fn is_optional_parameter(&mut self, node: NodeId) -> bool;
    fn requires_adding_implicit_undefined(&mut self, parameter: NodeId) -> bool;
    fn type_of_declaration(&mut self, node: NodeId, enclosing: NodeId) -> Written;
    fn return_type_of_signature(&mut self, node: NodeId, enclosing: NodeId) -> Written;
    fn type_of_expression(&mut self, expression: NodeId, enclosing: NodeId) -> Written;
    fn enum_value(&mut self, member: NodeId) -> Option<super::Constant>;
    fn is_late_bound(&mut self, node: NodeId) -> bool;
    fn is_import_required_by_augmentation(&mut self, import: NodeId) -> bool;
    fn is_expando_function_declaration(&mut self, node: NodeId) -> bool;
    /// Whether a written type can be kept as it is at `enclosing`.
    /// Whether the name is the global `undefined`.
    fn is_undefined(&mut self, name: NodeId) -> bool;
    /// The name, in the one file written, of the module that a specifier asks for.
    fn bundled_specifier(&mut self, specifier: NodeId) -> Option<Vec<u16>>;
    /// Whether a module declaration adds to a module declared elsewhere.
    fn is_augmentation(&mut self, declaration: NodeId) -> bool;
    fn can_reuse_type(&mut self, written: NodeId, enclosing: NodeId) -> bool;
    /// Whether the variable is declared once, as far as other variable declarations go.
    fn is_only_variable_declaration(&mut self, node: NodeId) -> bool;
    /// The `get` and `set` accessors of the property the accessor declares.
    fn accessors(&mut self, accessor: NodeId) -> (NodeId, NodeId);
    /// Whether the expression is `Symbol.name` of the global `Symbol`.
    fn is_global_symbol_reference(&mut self, expression: NodeId) -> bool;
    /// Whether an enum member's value was read from a variable.
    fn has_external_references(&mut self, member: NodeId) -> bool;
    /// The names assigned to a function, each with the assignment that declares it.
    fn container_function_properties(&mut self, node: NodeId) -> Vec<(Vec<u16>, NodeId)>;
    /// The statements of a JavaScript file's declarations, which its symbols say
    /// (`getDeclarationStatementsForSourceFile`).
    fn javascript_statements(&mut self, factory: &mut Factory, bundled: bool) -> (Vec<NodeId>, Vec<(Problem, NodeId)>);
}

pub struct DeclarationOptions {
    pub strip_internal: bool,
    pub strict_null_checks: bool,
    /// `isolatedDeclarations`: a type that the syntax alone does not give is an error.
    pub isolated: bool,
    /// Whether the file is a JavaScript one, which that says nothing of.
    pub javascript: bool,
    /// Whether the program's declarations are written as one file (`outFile`).
    pub bundled: bool,
    /// The name of this file's module in that file, where the file is a module.
    pub module_name: Option<Vec<u16>>,
}

mod isolated;

struct Declarations<'a> {
    f: &'a mut Factory,
    resolver: &'a mut dyn DeclarationResolver,
    text: &'a [u16],
    line_starts: Vec<usize>,
    options: &'a DeclarationOptions,
    needs_declare: bool,
    has_module_indicator: bool,
    needs_scope_fix: bool,
    has_scope_marker: bool,
    enclosing: NodeId,
    late_marked: Vec<NodeId>,
    late_replacements: HashMap<NodeId, Option<Vec<NodeId>>>,
    failed: bool,
    unsupported: bool,
    context: Context,
    /// `errorNameNode` and `errorFallbackNode`
    name_node: NodeId,
    fallback_node: NodeId,
    /// `suppressNewDiagnosticContexts`
    quiet: bool,
    diagnostics: Vec<Reported>,
    /// The names of the file's identifiers, for the names made to differ from them.
    made: HashSet<NodeId>,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

impl Visitor for Declarations<'_> {
    fn factory(&mut self) -> &mut Factory {
        self.f
    }

    fn visit(&mut self, node: NodeId) -> Visited {
        self.subtree(node)
    }
}

fn is_enclosing(kind: u16) -> bool {
    matches!(
        kind,
        k::SOURCE_FILE
            | k::TYPE_ALIAS_DECLARATION
            | k::MODULE_DECLARATION
            | k::CLASS_DECLARATION
            | k::INTERFACE_DECLARATION
            | k::INDEX_SIGNATURE
            | k::MAPPED_TYPE
    ) || is_function_like(kind)
}

fn is_function_like(kind: u16) -> bool {
    matches!(
        kind,
        k::FUNCTION_DECLARATION
            | k::METHOD_DECLARATION
            | k::CONSTRUCTOR
            | k::GET_ACCESSOR
            | k::SET_ACCESSOR
            | k::FUNCTION_EXPRESSION
            | k::ARROW_FUNCTION
            | k::METHOD_SIGNATURE
            | k::CALL_SIGNATURE
            | k::CONSTRUCT_SIGNATURE
            | k::INDEX_SIGNATURE
            | k::FUNCTION_TYPE
            | k::CONSTRUCTOR_TYPE
    )
}

/// `isLateVisibilityPaintedStatement`
fn is_late_painted(kind: u16) -> bool {
    matches!(
        kind,
        k::IMPORT_DECLARATION
            | k::IMPORT_EQUALS_DECLARATION
            | k::VARIABLE_STATEMENT
            | k::CLASS_DECLARATION
            | k::FUNCTION_DECLARATION
            | k::MODULE_DECLARATION
            | k::TYPE_ALIAS_DECLARATION
            | k::INTERFACE_DECLARATION
            | k::ENUM_DECLARATION
    )
}

impl Declarations<'_> {
    fn kind(&self, n: NodeId) -> u16 {
        self.f.tree.kind(n)
    }

    fn child(&self, n: NodeId, field: F) -> NodeId {
        self.f.tree.child(n, field)
    }

    fn elements(&self, n: NodeId, field: F) -> Vec<NodeId> {
        self.f.tree.elements(n, field).to_vec()
    }

    fn parent(&self, n: NodeId) -> NodeId {
        self.f.tree.node(n).parent
    }

    fn flags_of(&self, n: NodeId) -> u32 {
        u::effective_modifier_flags(&self.f.tree, n)
    }

    fn has(&self, n: NodeId, mask: u32) -> bool {
        self.flags_of(n) & mask != 0
    }

    fn allow(&mut self, visibility: Visibility) {
        for problem in visibility.problems {
            self.report(problem);
        }
        for alias in visibility.aliases {
            if !self.late_marked.contains(&alias) {
                self.late_marked.push(alias);
            }
        }
    }

    /// A type the checker wrote, as one node of the tree.
    fn written(&mut self, written: Written) -> NodeId {
        self.allow(written.visibility);
        let node = self.f.identifier(&written.text);
        self.made.insert(node);
        node
    }

    /// A list of the same range as the one the field holds.
    fn relist(&mut self, node: NodeId, field: F, nodes: Vec<NodeId>) -> u32 {
        let (pos, end) = self.f.tree.list(node, field).map_or((-1, -1), |l| (l.pos, l.end));
        if self.f.tree.slot(node, field) != 0 && self.f.tree.elements(node, field) == nodes.as_slice() {
            return self.f.tree.slot(node, field);
        }
        self.f.list_at(nodes, pos, end)
    }

    fn optional_list(&mut self, nodes: Vec<NodeId>) -> u32 {
        if nodes.is_empty() {
            0
        } else {
            self.f.list(nodes)
        }
    }

    fn visit_nodes(&mut self, node: NodeId, field: F) -> u32 {
        if self.f.tree.slot(node, field) & LIST_BIT == 0 {
            return self.f.tree.slot(node, field);
        }
        let mut nodes = Vec::new();
        for element in self.elements(node, field) {
            match self.subtree(element) {
                Visited::Removed => {}
                Visited::One(n) => nodes.push(n),
                Visited::Many(n) => nodes.extend(n),
            }
        }
        self.relist(node, field, nodes)
    }

    fn visit_one(&mut self, node: NodeId) -> NodeId {
        if node == 0 {
            return 0;
        }
        match self.subtree(node) {
            Visited::Removed => 0,
            Visited::One(n) => n,
            Visited::Many(n) => n.first().copied().unwrap_or(0),
        }
    }

    fn keyword(&mut self, kind: u16) -> NodeId {
        self.f.token(kind)
    }

    /// `createModifiersFromModifierFlags`
    fn modifiers_of(&mut self, flags: u32) -> u32 {
        const ORDER: [(u32, u16); 15] = [
            (mf::EXPORT, k::EXPORT_KEYWORD),
            (mf::AMBIENT, k::DECLARE_KEYWORD),
            (mf::DEFAULT, k::DEFAULT_KEYWORD),
            (mf::CONST, k::CONST_KEYWORD),
            (mf::PUBLIC, k::PUBLIC_KEYWORD),
            (mf::PRIVATE, k::PRIVATE_KEYWORD),
            (mf::PROTECTED, k::PROTECTED_KEYWORD),
            (mf::ABSTRACT, k::ABSTRACT_KEYWORD),
            (mf::STATIC, k::STATIC_KEYWORD),
            (mf::OVERRIDE, k::OVERRIDE_KEYWORD),
            (mf::READONLY, k::READONLY_KEYWORD),
            (mf::ACCESSOR, k::ACCESSOR_KEYWORD),
            (mf::ASYNC, k::ASYNC_KEYWORD),
            (mf::IN, k::IN_KEYWORD),
            (mf::OUT, k::OUT_KEYWORD),
        ];
        let mut made = Vec::new();
        for (flag, token) in ORDER {
            if flags & flag != 0 {
                made.push(self.f.token(token));
            }
        }
        self.optional_list(made)
    }

    /// `maskModifierFlags`
    fn masked(&self, node: NodeId, mask: u32, additions: u32) -> u32 {
        let mut flags = self.flags_of(node) & mask | additions;
        if flags & mf::DEFAULT != 0 && flags & mf::EXPORT == 0 {
            flags ^= mf::EXPORT;
        }
        if flags & mf::DEFAULT != 0 && flags & mf::AMBIENT != 0 {
            flags ^= mf::AMBIENT;
        }
        flags
    }

    /// `ensureModifiers`
    fn modifiers(&mut self, node: NodeId) -> u32 {
        let all = 131071;
        let mut mask = all ^ (mf::PUBLIC | mf::ASYNC | mf::OVERRIDE);
        let mut additions = if self.needs_declare && self.kind(node) != k::INTERFACE_DECLARATION { mf::AMBIENT } else { 0 };
        let parent = self.parent(node);
        if parent == 0 || self.kind(parent) != k::SOURCE_FILE || self.options.module_name.is_some() {
            mask &= !mf::AMBIENT;
            additions = 0;
        }
        let new = self.masked(node, mask, additions);
        if self.flags_of(node) == new {
            // Decorators are not written.
            let kept: Vec<NodeId> = self
                .elements(node, F::Modifiers)
                .into_iter()
                .filter(|&m| self.kind(m) != k::DECORATOR)
                .collect();
            if kept.is_empty() {
                return 0;
            }
            return self.relist(node, F::Modifiers, kept);
        }
        self.modifiers_of(new)
    }

    fn comment_range(&mut self, node: NodeId) -> (u32, u32) {
        let own = (self.f.tree.node(node).pos, self.f.tree.node(node).end);
        self.f.info(node).comment_range.unwrap_or(own)
    }

    /// `setOriginalNode` with `preserveJsDoc`.
    fn preserve(&mut self, updated: NodeId, original: NodeId) -> NodeId {
        if updated != original && updated != 0 {
            let range = self.comment_range(original);
            if self.f.original(updated) != original {
                self.f.set_original(updated, original);
            }
            self.f.info(updated).comment_range = Some(range);
        }
        updated
    }

    fn line_of(&self, pos: usize) -> usize {
        match self.line_starts.binary_search(&pos) {
            Ok(line) => line,
            Err(next) => next - 1,
        }
    }

    /// `isInternalDeclaration`, where `stripInternal` asks for it.
    fn stripped(&self, node: NodeId) -> bool {
        if !self.options.strip_internal || node == 0 {
            return false;
        }
        let internal = |range: &CommentRange| String::from_utf16_lossy(&self.text[range.pos..range.end]).contains("@internal");
        let n = self.f.tree.node(node);
        if n.pos == u32::MAX {
            return false;
        }
        let pos = n.pos as usize;
        if n.kind == k::PARAMETER {
            let parameters = self.f.tree.elements(n.parent, F::Parameters);
            let index = parameters.iter().position(|&p| p == node).unwrap_or(0);
            let ranges = if index > 0 {
                let previous = self.f.tree.node(parameters[index - 1]).end as usize;
                let at = skip_trivia_ex(self.text, previous + 1, false, true, false);
                let mut ranges = trailing_comment_ranges(self.text, at);
                ranges.extend(leading_comment_ranges(self.text, pos));
                ranges
            } else {
                trailing_comment_ranges(self.text, skip_trivia_ex(self.text, pos, false, true, false))
            };
            return ranges.last().is_some_and(internal);
        }
        leading_comment_ranges(self.text, pos).iter().any(internal)
    }

    fn check_entity_name(&mut self, name: NodeId, enclosing: NodeId) {
        let visibility = self.resolver.entity_name_visibility(name, enclosing);
        self.allow(visibility);
    }

    fn literal_initializer(&self, node: NodeId) -> bool {
        match self.kind(node) {
            k::PROPERTY_DECLARATION | k::PROPERTY_SIGNATURE => !self.has(node, mf::PRIVATE),
            k::PARAMETER | k::VARIABLE_DECLARATION => true,
            _ => false,
        }
    }

    fn prints_with_initializer(&mut self, node: NodeId) -> bool {
        self.literal_initializer(node) && self.child(node, F::Initializer) != 0 && self.resolver.is_literal_const_declaration(node)
    }

    /// `ensureNoInitializer`
    fn initializer(&mut self, node: NodeId) -> NodeId {
        if !self.prints_with_initializer(node) {
            return 0;
        }
        let mut unwrapped = self.child(node, F::Initializer);
        while self.kind(unwrapped) == k::PARENTHESIZED_EXPRESSION {
            unwrapped = self.child(unwrapped, F::Expression);
        }
        if !self.primitive_literal(unwrapped) {
            self.fallback(node);
        }
        match self.resolver.literal_const_value(node, self.enclosing) {
            Literal::String(text) => self.f.string(&text),
            Literal::Number(value) => {
                let text = ferroedit_ts_syntax::scanner::number_to_string(value.abs());
                let number = self.f.number(&String::from_utf16_lossy(&text));
                if value < 0.0 {
                    let operator = u32::from(k::MINUS_TOKEN);
                    let made = self.f.make(k::PREFIX_UNARY_EXPRESSION, &[(F::Operand, number)]);
                    self.f.tree.node_mut(made).aux = operator as _;
                    made
                } else {
                    number
                }
            }
            Literal::BigInt(text) => self.written(Written { text, ..Written::default() }),
            Literal::Boolean(value) => self.keyword(if value { k::TRUE_KEYWORD } else { k::FALSE_KEYWORD }),
            Literal::Entity(written) => self.written(written),
        }
    }

    /// `ensureType`: the type a declaration is written with.
    fn type_of(&mut self, node: NodeId, ignore_private: bool) -> NodeId {
        if !ignore_private && self.has(node, mf::PRIVATE) {
            return 0;
        }
        if self.prints_with_initializer(node) {
            return 0;
        }
        let kind = self.kind(node);
        if kind != k::EXPORT_ASSIGNMENT && kind != k::BINDING_ELEMENT {
            let written = self.child(node, F::Type);
            if written != 0 && (kind != k::PARAMETER || !self.resolver.requires_adding_implicit_undefined(node)) {
                return self.visit_one(written);
            }
        }
        let name = self.child(node, F::Name);
        let outer_name = std::mem::replace(&mut self.name_node, name);
        let outer = self.context;
        if !self.quiet && can_produce_diagnostics(kind) {
            self.context = Context::Node(node);
        }
        let made = self.inferred_type(node, kind);
        self.name_node = outer_name;
        if !self.quiet {
            self.context = outer;
        }
        made
    }

    fn inferred_type(&mut self, node: NodeId, kind: u16) -> NodeId {
        if self.options.isolated {
            self.isolated_type(node);
        }
        // What the initializer, or the one expression returned, writes out is kept as written.
        let source = match kind {
            k::EXPORT_ASSIGNMENT => self.child(node, F::Expression),
            k::VARIABLE_DECLARATION | k::PARAMETER | k::PROPERTY_DECLARATION
                if self.kind(self.child(node, F::Name)) != k::OBJECT_BINDING_PATTERN
                    && self.kind(self.child(node, F::Name)) != k::ARRAY_BINDING_PATTERN =>
            {
                if kind == k::VARIABLE_DECLARATION && self.resolver.is_expando_function_declaration(node) {
                    0
                } else {
                    self.child(node, F::Initializer)
                }
            }
            k::FUNCTION_DECLARATION | k::METHOD_DECLARATION | k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION
                if self.child(node, F::Type) == 0 =>
            {
                self.single_return(node)
            }
            _ => 0,
        };
        if source != 0 {
            if let Some(made) = self.from_expression(source) {
                return made;
            }
        }
        let written = if matches!(
            kind,
            k::PARAMETER
                | k::PROPERTY_SIGNATURE
                | k::PROPERTY_DECLARATION
                | k::BINDING_ELEMENT
                | k::VARIABLE_DECLARATION
                | k::EXPORT_ASSIGNMENT
        ) {
            self.resolver.type_of_declaration(node, self.enclosing)
        } else {
            self.resolver.return_type_of_signature(node, self.enclosing)
        };
        self.written(written)
    }

    /// `isPrimitiveLiteralValue`
    fn primitive_literal(&self, mut expression: NodeId) -> bool {
        while self.kind(expression) == k::PARENTHESIZED_EXPRESSION {
            expression = self.child(expression, F::Expression);
        }
        match self.kind(expression) {
            k::TRUE_KEYWORD | k::FALSE_KEYWORD | k::NUMERIC_LITERAL | k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL
            | k::BIG_INT_LITERAL => true,
            k::PREFIX_UNARY_EXPRESSION => {
                let operator = self.f.tree.node(expression).aux;
                let operand = self.kind(self.child(expression, F::Operand));
                operator == u32::from(k::MINUS_TOKEN) && matches!(operand, k::NUMERIC_LITERAL | k::BIG_INT_LITERAL)
                    || operator == u32::from(k::PLUS_TOKEN) && operand == k::NUMERIC_LITERAL
            }
            _ => false,
        }
    }

    /// The single expression a function returns, when all it does is return it.
    fn single_return(&mut self, function: NodeId) -> NodeId {
        let body = self.child(function, F::Body);
        if body == 0 || self.has(function, mf::ASYNC) || self.f.tree.slot(function, F::AsteriskToken) != 0 {
            return 0;
        }
        if self.kind(body) != k::BLOCK {
            return body;
        }
        let mut found = 0;
        let mut stack = self.elements(body, F::Statements);
        while let Some(node) = stack.pop() {
            let kind = self.kind(node);
            if kind == k::RETURN_STATEMENT {
                let expression = self.child(node, F::Expression);
                if self.parent(node) != body || found != 0 || expression == 0 {
                    return 0;
                }
                found = expression;
            } else if !is_function_like(kind) {
                self.f.tree.for_each_child(node, &mut |child| {
                    stack.push(child);
                    false
                });
            }
        }
        found
    }

    /// `typeFromExpression`, for what is written by the expression's own syntax: an assertion's
    /// type, or the shape of a function.
    fn from_expression(&mut self, mut expression: NodeId) -> Option<NodeId> {
        while self.kind(expression) == k::PARENTHESIZED_EXPRESSION {
            expression = self.child(expression, F::Expression);
        }
        match self.kind(expression) {
            k::NULL_KEYWORD => Some(if self.options.strict_null_checks {
                let null = self.keyword(k::NULL_KEYWORD);
                self.f.make(k::LITERAL_TYPE, &[(F::Literal, null)])
            } else {
                self.keyword(k::ANY_KEYWORD)
            }),
            k::IDENTIFIER if self.resolver.is_undefined(expression) => {
                Some(self.keyword(if self.options.strict_null_checks { k::UNDEFINED_KEYWORD } else { k::ANY_KEYWORD }))
            }
            k::AS_EXPRESSION | k::TYPE_ASSERTION_EXPRESSION => {
                let written = self.child(expression, F::Type);
                let constant = self.kind(written) == k::TYPE_REFERENCE && {
                    let name = self.child(written, F::TypeName);
                    self.kind(name) == k::IDENTIFIER && self.f.tree.text(name) == wide("const").as_slice()
                };
                (!constant && self.resolver.can_reuse_type(written, self.enclosing)).then(|| self.visit_one(written))
            }
            k::ARROW_FUNCTION | k::FUNCTION_EXPRESSION => {
                let outer = self.enclosing;
                self.enclosing = expression;
                let type_parameters = self.elements(expression, F::TypeParameters);
                let type_parameters: Vec<NodeId> = type_parameters.into_iter().map(|p| self.visit_one(p)).collect();
                let type_parameters = self.optional_list(type_parameters);
                let parameters = self.elements(expression, F::Parameters);
                let parameters: Vec<NodeId> = parameters
                    .into_iter()
                    .map(|p| {
                        let made = self.parameter(p, None);
                        // The name is a copy that stands for no place.
                        let name = self.child(made, F::Name);
                        if self.kind(name) != k::IDENTIFIER {
                            return made;
                        }
                        let copy = self.f.clone_node(name);
                        self.f.update(made, &[(F::Name, copy)])
                    })
                    .collect();
                let parameters = self.f.list(parameters);
                let returned = self.type_of(expression, false);
                self.enclosing = outer;
                Some(self.f.make(k::FUNCTION_TYPE, &[(F::TypeParameters, type_parameters), (F::Parameters, parameters), (F::Type, returned)]))
            }
            _ => None,
        }
    }

    fn filter_pattern(&mut self, name: NodeId) -> NodeId {
        if self.kind(name) == k::IDENTIFIER {
            return name;
        }
        let mut elements = Vec::new();
        for element in self.elements(name, F::Elements) {
            if self.kind(element) == k::OMITTED_EXPRESSION {
                elements.push(element);
                continue;
            }
            let property = self.child(element, F::PropertyName);
            if property != 0 && self.kind(property) == k::COMPUTED_PROPERTY_NAME {
                let expression = self.child(property, F::Expression);
                if u::is_entity_name_expression(&self.f.tree, expression) {
                    self.check_entity_name(expression, self.enclosing);
                }
            }
            let inner = self.child(element, F::Name);
            let inner = self.filter_pattern(inner);
            elements.push(self.f.update(element, &[(F::Name, inner), (F::Initializer, 0)]));
        }
        let slot = self.relist(name, F::Elements, elements);
        self.f.update(name, &[(F::Elements, slot)])
    }

    /// `ensureParameter`
    fn parameter(&mut self, p: NodeId, mask: Option<u32>) -> NodeId {
        let outer = self.context;
        if !self.quiet {
            self.context = Context::Node(p);
        }
        let made = self.parameter_worker(p, mask);
        if !self.quiet {
            self.context = outer;
        }
        made
    }

    fn parameter_worker(&mut self, p: NodeId, mask: Option<u32>) -> NodeId {
        let flags = self.masked(p, mask.unwrap_or(131071 ^ mf::PUBLIC), 0);
        let modifiers = self.modifiers_of(flags);
        let name = self.child(p, F::Name);
        let name = self.filter_pattern(name);
        let question = if self.resolver.is_optional_parameter(p) {
            match self.child(p, F::QuestionToken) {
                0 => self.f.token(k::QUESTION_TOKEN),
                token => token,
            }
        } else {
            0
        };
        let annotation = self.type_of(p, true);
        let initializer = self.initializer(p);
        self.f.update(
            p,
            &[(F::Modifiers, modifiers), (F::Name, name), (F::QuestionToken, question), (F::Type, annotation), (F::Initializer, initializer)],
        )
    }

    /// `updateParamsList`
    fn parameters(&mut self, node: NodeId, mask: Option<u32>) -> u32 {
        if self.has(node, mf::PRIVATE) {
            return self.f.list(Vec::new());
        }
        let list: Vec<NodeId> = self.elements(node, F::Parameters);
        let made: Vec<NodeId> = list.into_iter().map(|p| self.parameter(p, mask)).collect();
        self.relist(node, F::Parameters, made)
    }

    /// `updateAccessorParamsList`
    fn accessor_parameters(&mut self, node: NodeId, private: bool) -> u32 {
        let mut made = Vec::new();
        let parameters = self.elements(node, F::Parameters);
        let is_this = |d: &Self, p: NodeId| {
            let name = d.child(p, F::Name);
            d.kind(name) == k::IDENTIFIER && d.f.tree.text(name) == wide("this").as_slice()
        };
        let this = parameters.first().copied().filter(|&p| is_this(self, p));
        if !private {
            if let Some(this) = this {
                made.push(self.parameter(this, None));
            }
        }
        if self.kind(node) == k::SET_ACCESSOR {
            let value = parameters.iter().copied().find(|&p| !is_this(self, p));
            match value.filter(|_| !private) {
                Some(value) => made.push(self.parameter(value, None)),
                None => {
                    let name = self.f.identifier(&wide("value"));
                    made.push(self.f.make(k::PARAMETER, &[(F::Name, name)]));
                }
            }
        }
        self.f.list(made)
    }

    /// `ensureTypeParams`
    fn type_parameters(&mut self, node: NodeId) -> u32 {
        if self.has(node, mf::PRIVATE) {
            return 0;
        }
        self.visit_nodes(node, F::TypeParameters)
    }

    fn is_declaration_and_not_visible(&mut self, node: NodeId) -> bool {
        match self.kind(node) {
            k::FUNCTION_DECLARATION
            | k::MODULE_DECLARATION
            | k::INTERFACE_DECLARATION
            | k::CLASS_DECLARATION
            | k::TYPE_ALIAS_DECLARATION
            | k::ENUM_DECLARATION => !self.resolver.is_declaration_visible(node),
            k::VARIABLE_DECLARATION => !self.binding_visible(node),
            k::CLASS_STATIC_BLOCK_DECLARATION => true,
            _ => false,
        }
    }

    fn binding_visible(&mut self, element: NodeId) -> bool {
        if self.kind(element) == k::OMITTED_EXPRESSION {
            return false;
        }
        let name = self.child(element, F::Name);
        if matches!(self.kind(name), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN) {
            let elements = self.elements(name, F::Elements);
            elements.into_iter().any(|e| self.binding_visible(e))
        } else {
            self.resolver.is_declaration_visible(element)
        }
    }

    /// `recreateBindingPattern`: each name of a pattern, declared on its own.
    fn recreate_pattern(&mut self, pattern: NodeId, made: &mut Vec<NodeId>) {
        for element in self.elements(pattern, F::Elements) {
            if self.kind(element) == k::OMITTED_EXPRESSION {
                continue;
            }
            let name = self.child(element, F::Name);
            if name == 0 || !self.binding_visible(element) {
                continue;
            }
            if matches!(self.kind(name), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN) {
                self.recreate_pattern(name, made);
            } else {
                let annotation = self.type_of(element, false);
                made.push(self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, name), (F::Type, annotation)]));
            }
        }
    }

    /// `rewriteModuleSpecifier`
    fn specifier(&mut self, parent: NodeId, input: NodeId) -> NodeId {
        if input == 0 {
            return 0;
        }
        let kind = self.kind(parent);
        self.has_module_indicator |= kind != k::MODULE_DECLARATION && kind != k::IMPORT_TYPE;
        if self.options.bundled && matches!(self.kind(input), k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL) {
            if let Some(name) = self.resolver.bundled_specifier(input) {
                return self.f.string(&name);
            }
        }
        input
    }

    fn import_equals(&mut self, declaration: NodeId) -> Option<NodeId> {
        if !self.resolver.is_declaration_visible(declaration) {
            return None;
        }
        let reference = self.child(declaration, F::ModuleReference);
        if self.kind(reference) == k::EXTERNAL_MODULE_REFERENCE {
            let expression = self.child(reference, F::Expression);
            let written = self.specifier(declaration, expression);
            if written != expression {
                let reference_made = self.f.update(reference, &[(F::Expression, written)]);
                return Some(self.f.update(declaration, &[(F::ModuleReference, reference_made)]));
            }
        } else {
            let outer = std::mem::replace(&mut self.context, Context::Node(declaration));
            self.check_entity_name(reference, self.enclosing);
            self.context = outer;
        }
        Some(declaration)
    }

    fn import_declaration(&mut self, declaration: NodeId) -> Option<NodeId> {
        let clause = self.child(declaration, F::ImportClause);
        let module = self.child(declaration, F::ModuleSpecifier);
        let attributes = self.resolution_mode(self.child(declaration, F::Attributes));
        if clause == 0 {
            let module = self.specifier(declaration, module);
            return Some(self.f.update(declaration, &[(F::ModuleSpecifier, module), (F::Attributes, attributes)]));
        }
        let name = self.child(clause, F::Name);
        let default = if name != 0 && self.resolver.is_declaration_visible(clause) { name } else { 0 };
        let bindings = self.child(clause, F::NamedBindings);
        // `import defer` is not kept.
        let defer = self.f.tree.node(clause).aux == u32::from(k::DEFER_KEYWORD) as _;
        let kept = if bindings == 0 {
            (default != 0).then_some(0)
        } else if self.kind(bindings) == k::NAMESPACE_IMPORT {
            let visible = if self.resolver.is_declaration_visible(bindings) { bindings } else { 0 };
            (default != 0 || visible != 0).then_some(visible)
        } else {
            let elements: Vec<NodeId> = self
                .elements(bindings, F::Elements)
                .into_iter()
                .filter(|&b| self.resolver.is_declaration_visible(b))
                .collect();
            if elements.is_empty() && default == 0 {
                None
            } else if elements.is_empty() {
                Some(0)
            } else {
                // A new list: the written one's trailing comma goes.
                let slot = self.f.list(elements);
                Some(self.f.update(bindings, &[(F::Elements, slot)]))
            }
        };
        match kept {
            Some(kept) => {
                let clause_made = self.f.update(clause, &[(F::Name, default), (F::NamedBindings, kept)]);
                if defer {
                    self.f.tree.node_mut(clause_made).aux = 0;
                }
                let module = self.specifier(declaration, module);
                Some(self.f.update(declaration, &[(F::ImportClause, clause_made), (F::ModuleSpecifier, module), (F::Attributes, attributes)]))
            }
            None if self.resolver.is_import_required_by_augmentation(declaration) => {
                let module = self.specifier(declaration, module);
                Some(self.f.update(declaration, &[(F::ImportClause, 0), (F::ModuleSpecifier, module), (F::Attributes, attributes)]))
            }
            None => None,
        }
    }

    /// `tryGetResolutionModeOverride`: attributes are written only where they set the mode.
    fn resolution_mode(&self, attributes: NodeId) -> NodeId {
        if attributes == 0 {
            return 0;
        }
        let elements = self.f.tree.elements(attributes, F::Elements);
        let [element] = elements else { return 0 };
        let name = self.f.tree.text(self.child(*element, F::Name));
        let value = self.child(*element, F::Value);
        let value = self.f.tree.text(value);
        let mode = name == wide("resolution-mode").as_slice() && (value == wide("import").as_slice() || value == wide("require").as_slice());
        if mode {
            attributes
        } else {
            0
        }
    }

    /// `transformAndReplaceLatePaintedStatements`
    fn replace_late_painted(&mut self, statements: Vec<NodeId>) -> Vec<NodeId> {
        while !self.late_marked.is_empty() {
            let statement = self.late_marked.remove(0);
            let prior = self.needs_declare;
            let parent = self.parent(statement);
            self.needs_declare = parent != 0 && self.kind(parent) == k::SOURCE_FILE && self.options.module_name.is_none();
            let result = self.top_level(statement);
            self.needs_declare = prior;
            self.late_replacements.insert(statement, result);
        }
        let mut out = Vec::new();
        for statement in statements {
            if is_late_painted(self.kind(statement)) {
                if let Some(result) = self.late_replacements.remove(&statement) {
                    if let Some(result) = result {
                        if result.iter().any(|&r| self.needs_scope_marker(r)) {
                            self.needs_scope_fix = true;
                        }
                        let parent = self.parent(statement);
                        if parent != 0 && self.kind(parent) == k::SOURCE_FILE && result.iter().any(|&r| self.is_module_indicator(r)) {
                            self.has_module_indicator = true;
                        }
                        out.extend(result);
                    }
                    continue;
                }
            }
            out.push(statement);
        }
        out
    }

    fn needs_scope_marker(&self, node: NodeId) -> bool {
        !matches!(
            self.kind(node),
            k::IMPORT_DECLARATION | k::IMPORT_EQUALS_DECLARATION | k::EXPORT_DECLARATION | k::EXPORT_ASSIGNMENT
        ) && !self.has_export(node)
            && !u::is_ambient_module(&self.f.tree, node)
    }

    fn has_export(&self, node: NodeId) -> bool {
        u::syntactic_modifier_flags(&self.f.tree, node) & mf::EXPORT != 0
    }

    fn is_module_indicator(&self, node: NodeId) -> bool {
        matches!(
            self.kind(node),
            k::IMPORT_DECLARATION | k::IMPORT_EQUALS_DECLARATION | k::EXPORT_DECLARATION | k::EXPORT_ASSIGNMENT
        ) || self.has_export(node)
    }

    /// `visitDeclarationSubtree`
    fn subtree(&mut self, input: NodeId) -> Visited {
        if self.stripped(input) {
            return Visited::Removed;
        }
        let kind = self.kind(input);
        if u::is_declaration(&self.f.tree, input) {
            if self.is_declaration_and_not_visible(input) {
                return Visited::Removed;
            }
            if u::has_dynamic_name(&self.f.tree, input) {
                let name = self.child(input, F::Name);
                let entity = name != 0
                    && self.kind(name) == k::COMPUTED_PROPERTY_NAME
                    && u::is_entity_name_expression(&self.f.tree, self.child(name, F::Expression));
                if self.options.isolated {
                    let expression = self.child(name, F::Expression);
                    if name != 0 && !self.resolver.is_global_symbol_reference(expression) {
                        let parent = self.kind(self.parent(input));
                        if matches!(parent, k::CLASS_DECLARATION | k::OBJECT_LITERAL_EXPRESSION) {
                            let message = d::Computed_property_names_on_class_or_object_literals_cannot_be_inferred_with_isolatedDeclarations;
                            self.say(input, message, Vec::new(), Vec::new());
                            return Visited::Removed;
                        }
                        if matches!(parent, k::INTERFACE_DECLARATION | k::TYPE_LITERAL) && !entity {
                            let message = d::Computed_properties_must_be_number_or_string_literals_variables_or_dotted_expressions_with_isolatedDeclarations;
                            self.say(input, message, Vec::new(), Vec::new());
                            return Visited::Removed;
                        }
                    }
                } else if !self.resolver.is_late_bound(input) || !entity {
                    return Visited::Removed;
                }
            }
        }
        if is_function_like(kind) && self.resolver.is_implementation_of_overload(input) {
            return Visited::Removed;
        }
        if kind == k::SEMICOLON_CLASS_ELEMENT {
            return Visited::Removed;
        }
        let previous = self.enclosing;
        if is_enclosing(kind) {
            self.enclosing = input;
        }
        let produces = can_produce_diagnostics(kind);
        let outer = self.context;
        let was_quiet = self.quiet;
        if produces && !self.quiet {
            self.context = Context::Node(input);
        }
        // What is written inside a type literal, or a variable's type, is said of what holds it.
        let parent = self.parent(input);
        let name = self.child(input, F::Name);
        if matches!(kind, k::TYPE_LITERAL | k::MAPPED_TYPE) && self.kind(parent) != k::TYPE_ALIAS_DECLARATION
            || kind == k::VARIABLE_DECLARATION && !matches!(self.kind(name), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN)
        {
            self.quiet = true;
        }
        let result = self.subtree_worker(input, kind);
        let result = match result {
            Some(node) => {
                if node != 0 && u::has_dynamic_name(&self.f.tree, input) {
                    let name = self.child(input, F::Name);
                    if name != 0 && self.kind(name) == k::COMPUTED_PROPERTY_NAME {
                        let expression = self.child(name, F::Expression);
                        if produces && u::is_entity_name_expression(&self.f.tree, expression) {
                            // `checkName`
                            let before = self.context;
                            if !self.quiet {
                                self.context = Context::Name(input);
                            }
                            self.name_node = name;
                            self.check_entity_name(expression, self.enclosing);
                            if !self.quiet {
                                self.context = before;
                            }
                            self.name_node = 0;
                        }
                    }
                }
                if node == 0 {
                    Visited::Removed
                } else {
                    Visited::One(self.preserve(node, input))
                }
            }
            // A variable of a binding pattern is written as one for each name.
            None => {
                let mut made = Vec::new();
                let name = self.child(input, F::Name);
                self.recreate_pattern(name, &mut made);
                Visited::Many(made)
            }
        };
        self.enclosing = previous;
        self.quiet = was_quiet;
        if produces && !self.quiet {
            self.context = outer;
        }
        result
    }

    fn subtree_worker(&mut self, input: NodeId, kind: u16) -> Option<NodeId> {
        if matches!(kind, k::METHOD_DECLARATION | k::METHOD_SIGNATURE) && self.has(input, mf::PRIVATE) {
            let symbol_first = self.resolver.is_implementation_of_overload(input);
            let parent = self.parent(input);
            let name = self.child(input, F::Name);
            let text = self.f.tree.text(name).to_vec();
            // Only the first declaration of the name is written.
            let first = self
                .elements(parent, F::Members)
                .into_iter()
                .find(|&m| {
                    matches!(self.kind(m), k::METHOD_DECLARATION | k::METHOD_SIGNATURE)
                        && self.f.tree.text(self.child(m, F::Name)) == text.as_slice()
                        && self.has(m, mf::STATIC) == self.has(input, mf::STATIC)
                });
            let _ = symbol_first;
            if first.is_some_and(|f| f != input) {
                return Some(0);
            }
            let modifiers = self.modifiers(input);
            return Some(self.f.make(k::PROPERTY_DECLARATION, &[(F::Modifiers, modifiers), (F::Name, name)]));
        }
        if kind == k::TYPE_QUERY {
            let name = self.child(input, F::ExprName);
            self.check_entity_name(name, self.enclosing);
        }
        let private_name = |d: &Self| {
            let name = d.child(input, F::Name);
            name != 0 && d.kind(name) == k::PRIVATE_IDENTIFIER
        };
        Some(match kind {
            k::EXPRESSION_WITH_TYPE_ARGUMENTS => {
                let expression = self.child(input, F::Expression);
                if u::is_entity_name_expression(&self.f.tree, expression) {
                    self.check_entity_name(expression, self.enclosing);
                }
                visit_each_child(self, input)
            }
            k::TYPE_REFERENCE => {
                let name = self.child(input, F::TypeName);
                self.check_entity_name(name, self.enclosing);
                visit_each_child(self, input)
            }
            k::CONSTRUCT_SIGNATURE | k::CALL_SIGNATURE => {
                let type_parameters = self.type_parameters(input);
                let parameters = self.parameters(input, None);
                let annotation = self.type_of(input, false);
                self.f.update(input, &[(F::TypeParameters, type_parameters), (F::Parameters, parameters), (F::Type, annotation)])
            }
            k::CONSTRUCTOR => {
                let modifiers = self.modifiers(input);
                let parameters = self.parameters(input, Some(0));
                self.f.make(k::CONSTRUCTOR, &[(F::Modifiers, modifiers), (F::Parameters, parameters)])
            }
            k::METHOD_DECLARATION => {
                if private_name(self) {
                    return Some(0);
                }
                let modifiers = self.modifiers(input);
                let type_parameters = self.type_parameters(input);
                let parameters = self.parameters(input, None);
                let annotation = self.type_of(input, false);
                let name = self.child(input, F::Name);
                let question = self.child(input, F::QuestionToken);
                self.f.make(
                    k::METHOD_DECLARATION,
                    &[
                        (F::Modifiers, modifiers),
                        (F::Name, name),
                        (F::QuestionToken, question),
                        (F::TypeParameters, type_parameters),
                        (F::Parameters, parameters),
                        (F::Type, annotation),
                    ],
                )
            }
            k::GET_ACCESSOR | k::SET_ACCESSOR => {
                if private_name(self) {
                    return Some(0);
                }
                let modifiers = self.modifiers(input);
                let private = self.has(input, mf::PRIVATE);
                let parameters = self.accessor_parameters(input, private);
                let annotation = if kind == k::GET_ACCESSOR { self.type_of(input, false) } else { 0 };
                self.f.update(
                    input,
                    &[(F::Modifiers, modifiers), (F::Parameters, parameters), (F::TypeParameters, 0), (F::Type, annotation), (F::Body, 0)],
                )
            }
            k::PROPERTY_DECLARATION => {
                if private_name(self) {
                    return Some(0);
                }
                let modifiers = self.modifiers(input);
                let annotation = self.type_of(input, false);
                let initializer = self.initializer(input);
                self.f.update(input, &[(F::Modifiers, modifiers), (F::Type, annotation), (F::Initializer, initializer), (F::ExclamationToken, 0)])
            }
            k::PROPERTY_SIGNATURE => {
                if private_name(self) {
                    return Some(0);
                }
                let modifiers = self.modifiers(input);
                let annotation = self.type_of(input, false);
                self.f.update(input, &[(F::Modifiers, modifiers), (F::Type, annotation)])
            }
            k::METHOD_SIGNATURE => {
                if private_name(self) {
                    return Some(0);
                }
                let modifiers = self.modifiers(input);
                let type_parameters = self.type_parameters(input);
                let parameters = self.parameters(input, None);
                let annotation = self.type_of(input, false);
                self.f.update(
                    input,
                    &[(F::Modifiers, modifiers), (F::TypeParameters, type_parameters), (F::Parameters, parameters), (F::Type, annotation)],
                )
            }
            k::INDEX_SIGNATURE => {
                let modifiers = self.modifiers(input);
                let parameters = self.parameters(input, None);
                let written = self.child(input, F::Type);
                let mut annotation = self.visit_one(written);
                if annotation == 0 {
                    annotation = self.keyword(k::ANY_KEYWORD);
                }
                self.f.update(input, &[(F::Modifiers, modifiers), (F::Parameters, parameters), (F::Type, annotation)])
            }
            k::VARIABLE_DECLARATION => {
                let name = self.child(input, F::Name);
                if matches!(self.kind(name), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN) {
                    return None;
                }
                let annotation = self.type_of(input, false);
                let initializer = self.initializer(input);
                self.f.update(input, &[(F::Type, annotation), (F::Initializer, initializer), (F::ExclamationToken, 0)])
            }
            k::TYPE_PARAMETER => {
                let parent = self.parent(input);
                let private_method = self.kind(parent) == k::METHOD_DECLARATION && self.has(parent, mf::PRIVATE);
                if private_method && (self.child(input, F::Default) != 0 || self.child(input, F::Constraint) != 0) {
                    self.f.update(input, &[(F::Constraint, 0), (F::Default, 0)])
                } else {
                    visit_each_child(self, input)
                }
            }
            k::CONDITIONAL_TYPE => {
                let check = self.visit_one(self.child(input, F::CheckType));
                let extends = self.visit_one(self.child(input, F::ExtendsType));
                let outer = self.enclosing;
                let written = self.child(input, F::TrueType);
                self.enclosing = written;
                let true_type = self.visit_one(written);
                self.enclosing = outer;
                let false_type = self.visit_one(self.child(input, F::FalseType));
                self.f.update(input, &[(F::CheckType, check), (F::ExtendsType, extends), (F::TrueType, true_type), (F::FalseType, false_type)])
            }
            k::FUNCTION_TYPE | k::CONSTRUCTOR_TYPE => {
                let modifiers = if kind == k::CONSTRUCTOR_TYPE { self.modifiers(input) } else { self.f.tree.slot(input, F::Modifiers) };
                let type_parameters = self.visit_nodes(input, F::TypeParameters);
                let parameters = self.parameters(input, None);
                let annotation = self.visit_one(self.child(input, F::Type));
                self.f.update(
                    input,
                    &[(F::Modifiers, modifiers), (F::TypeParameters, type_parameters), (F::Parameters, parameters), (F::Type, annotation)],
                )
            }
            k::IMPORT_TYPE => {
                let argument = self.child(input, F::Argument);
                if self.kind(argument) != k::LITERAL_TYPE {
                    return Some(input);
                }
                let literal = self.child(argument, F::Literal);
                let written = self.specifier(input, literal);
                let argument = self.f.update(argument, &[(F::Literal, written)]);
                let arguments = self.visit_nodes(input, F::TypeArguments);
                self.f.update(input, &[(F::Argument, argument), (F::TypeArguments, arguments)])
            }
            _ => {
                if kind == k::TUPLE_TYPE {
                    let n = self.f.tree.node(input);
                    if n.pos != u32::MAX && self.line_of(n.pos as usize) == self.line_of(n.end as usize) {
                        self.f.add_emit_flags(input, ef::SINGLE_LINE);
                    }
                }
                visit_each_child(self, input)
            }
        })
    }

    /// `visitDeclarationStatements`
    fn statement(&mut self, input: NodeId, out: &mut Vec<NodeId>) {
        let kind = self.kind(input);
        let preserved = matches!(
            kind,
            k::FUNCTION_DECLARATION
                | k::MODULE_DECLARATION
                | k::IMPORT_EQUALS_DECLARATION
                | k::INTERFACE_DECLARATION
                | k::CLASS_DECLARATION
                | k::TYPE_ALIAS_DECLARATION
                | k::ENUM_DECLARATION
                | k::VARIABLE_STATEMENT
                | k::IMPORT_DECLARATION
                | k::EXPORT_DECLARATION
                | k::EXPORT_ASSIGNMENT
        );
        if !preserved || self.stripped(input) {
            return;
        }
        let at_file = self.kind(self.parent(input)) == k::SOURCE_FILE;
        match kind {
            k::EXPORT_DECLARATION => {
                self.has_module_indicator |= at_file;
                self.has_scope_marker = true;
                let module = self.child(input, F::ModuleSpecifier);
                let module = self.specifier(input, module);
                let attributes = self.resolution_mode(self.child(input, F::Attributes));
                out.push(self.f.update(input, &[(F::ModuleSpecifier, module), (F::Attributes, attributes)]));
            }
            k::EXPORT_ASSIGNMENT => {
                self.has_module_indicator |= at_file;
                self.has_scope_marker = true;
                let expression = self.child(input, F::Expression);
                if self.kind(expression) == k::IDENTIFIER {
                    // What the name declares is written too.
                    self.check_entity_name_of_export(input, expression);
                    out.push(input);
                    return;
                }
                let name = self.f.named("_default", NameKind::OfTheFile);
                let declared = self.f.ordered_identifier(name);
                let exported = self.f.ordered_identifier(name);
                self.context = Context::DefaultExport(input);
                self.fallback_node = input;
                let annotation = self.type_of(input, false);
                self.fallback_node = 0;
                let declaration = self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, declared), (F::Type, annotation)]);
                let declarations = self.f.list(vec![declaration]);
                let list = self.f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, declarations)]);
                self.f.tree.node_mut(list).flags |= flags::CONST;
                let modifiers = if self.needs_declare { self.modifiers_of(mf::AMBIENT) } else { 0 };
                let statement = self.f.make(k::VARIABLE_STATEMENT, &[(F::Modifiers, modifiers), (F::DeclarationList, list)]);
                let range = self.comment_range(input);
                self.f.info(statement).comment_range = Some(range);
                self.f.add_emit_flags(input, ef::NO_COMMENTS);
                out.push(statement);
                let assignment = self.f.update(input, &[(F::Expression, exported)]);
                self.f.add_emit_flags(assignment, ef::NO_COMMENTS);
                out.push(assignment);
            }
            _ => {
                let result = self.top_level(input);
                self.late_replacements.insert(input, result);
                out.push(input);
            }
        }
    }

    fn check_entity_name_of_export(&mut self, assignment: NodeId, name: NodeId) {
        let visibility = self.resolver.entity_name_visibility(name, assignment);
        self.allow(visibility);
    }

    /// `transformTopLevelDeclaration`: `None` where nothing is written.
    fn top_level(&mut self, input: NodeId) -> Option<Vec<NodeId>> {
        self.late_marked.retain(|&m| m != input);
        if self.stripped(input) {
            return None;
        }
        let kind = self.kind(input);
        match kind {
            k::IMPORT_EQUALS_DECLARATION => return self.import_equals(input).map(|n| vec![n]),
            k::IMPORT_DECLARATION => return self.import_declaration(input).map(|n| vec![n]),
            _ => {}
        }
        if u::is_declaration(&self.f.tree, input) && self.is_declaration_and_not_visible(input) {
            return None;
        }
        if is_function_like(kind) && self.resolver.is_implementation_of_overload(input) {
            return None;
        }
        let previous = self.enclosing;
        if is_enclosing(kind) {
            self.enclosing = input;
        }
        let previous_declare = self.needs_declare;
        let outer = self.context;
        if can_produce_diagnostics(kind) {
            self.context = Context::Node(input);
        }
        if kind == k::CLASS_DECLARATION {
            self.name_node = self.child(input, F::Name);
            self.fallback_node = input;
        }
        let result = self.top_level_worker(input, kind);
        self.context = outer;
        self.name_node = 0;
        self.fallback_node = 0;
        self.enclosing = previous;
        if kind == k::MODULE_DECLARATION {
            self.needs_declare = previous_declare;
        }
        result.map(|nodes| nodes.into_iter().map(|n| self.preserve(n, input)).collect())
    }

    fn top_level_worker(&mut self, input: NodeId, kind: u16) -> Option<Vec<NodeId>> {
        let previous_declare = self.needs_declare;
        Some(vec![match kind {
            k::TYPE_ALIAS_DECLARATION => {
                self.needs_declare = false;
                let modifiers = self.modifiers(input);
                let type_parameters = self.visit_nodes(input, F::TypeParameters);
                let annotation = self.visit_one(self.child(input, F::Type));
                self.needs_declare = previous_declare;
                // `needsDeclare` is read by `ensureModifiers` before it is put back.
                let modifiers = if previous_declare && self.kind(self.parent(input)) == k::SOURCE_FILE {
                    let flags = self.masked(input, 131071 ^ (mf::PUBLIC | mf::ASYNC | mf::OVERRIDE), 0);
                    if flags == self.flags_of(input) { modifiers } else { self.modifiers_of(flags) }
                } else {
                    modifiers
                };
                self.f.update(input, &[(F::Modifiers, modifiers), (F::TypeParameters, type_parameters), (F::Type, annotation)])
            }
            k::INTERFACE_DECLARATION => {
                let modifiers = self.modifiers(input);
                let type_parameters = self.type_parameters(input);
                let heritage = self.heritage_clauses(input);
                let members = self.visit_nodes(input, F::Members);
                self.f.update(
                    input,
                    &[(F::Modifiers, modifiers), (F::TypeParameters, type_parameters), (F::HeritageClauses, heritage), (F::Members, members)],
                )
            }
            k::FUNCTION_DECLARATION => return Some(self.function_declaration(input)),
            k::MODULE_DECLARATION => return self.module_declaration(input),
            k::CLASS_DECLARATION => return Some(self.class_declaration(input)),
            k::VARIABLE_STATEMENT => return self.variable_statement(input).map(|n| vec![n]),
            k::ENUM_DECLARATION => {
                let mut members = Vec::new();
                for member in self.elements(input, F::Members) {
                    if self.stripped(member) {
                        continue;
                    }
                    if self.options.isolated
                        && self.child(member, F::Initializer) != 0
                        && self.kind(self.child(member, F::Name)) != k::COMPUTED_PROPERTY_NAME
                        && self.resolver.has_external_references(member)
                    {
                        let message = d::Enum_member_initializers_must_be_computable_without_references_to_external_symbols_with_isolatedDeclarations;
                        self.say(member, message, Vec::new(), Vec::new());
                    }
                    let initializer = match self.resolver.enum_value(member) {
                        Some(super::Constant::String(text)) => self.f.string(&text),
                        Some(super::Constant::Number(value)) => {
                            let text = ferroedit_ts_syntax::scanner::number_to_string(value.abs());
                            if value < 0.0 {
                                let number = self.f.number(&String::from_utf16_lossy(&text));
                                let made = self.f.make(k::PREFIX_UNARY_EXPRESSION, &[(F::Operand, number)]);
                                self.f.tree.node_mut(made).aux = u32::from(k::MINUS_TOKEN) as _;
                                made
                            } else {
                                self.f.number(&String::from_utf16_lossy(&text))
                            }
                        }
                        None => 0,
                    };
                    let made = self.f.update(member, &[(F::Initializer, initializer)]);
                    members.push(self.preserve(made, member));
                }
                let modifiers = self.modifiers(input);
                let members = self.f.list(members);
                self.f.update(input, &[(F::Modifiers, modifiers), (F::Members, members)])
            }
            _ => {
                self.unsupported = true;
                return None;
            }
        }])
    }

    /// `transformHeritageClauses`
    fn heritage_clauses(&mut self, node: NodeId) -> u32 {
        let mut clauses = Vec::new();
        for clause in self.elements(node, F::HeritageClauses) {
            let extends = self.f.tree.node(clause).aux == u32::from(k::EXTENDS_KEYWORD) as _;
            let types: Vec<NodeId> = self
                .elements(clause, F::Types)
                .into_iter()
                .filter(|&t| {
                    let expression = self.child(t, F::Expression);
                    u::is_entity_name_expression(&self.f.tree, expression) || extends && self.kind(expression) == k::NULL_KEYWORD
                })
                .collect();
            let types: Vec<NodeId> = types.into_iter().map(|t| self.visit_one(t)).filter(|&t| t != 0).collect();
            if types.is_empty() {
                continue;
            }
            let slot = self.relist(clause, F::Types, types);
            clauses.push(self.f.update(clause, &[(F::Types, slot)]));
        }
        if clauses.is_empty() {
            0
        } else {
            self.relist(node, F::HeritageClauses, clauses)
        }
    }

    fn function_declaration(&mut self, input: NodeId) -> Vec<NodeId> {
        let modifiers = self.modifiers(input);
        let type_parameters = self.type_parameters(input);
        let parameters = self.parameters(input, None);
        let annotation = self.type_of(input, false);
        let clean = self.f.update(
            input,
            &[
                (F::Modifiers, modifiers),
                (F::TypeParameters, type_parameters),
                (F::Parameters, parameters),
                (F::Type, annotation),
                (F::Body, 0),
                (F::AsteriskToken, 0),
            ],
        );
        if !self.resolver.is_expando_function_declaration(input) || self.child(input, F::Body) == 0 {
            return vec![clean];
        }
        if self.options.isolated {
            self.expando_errors(input);
        }
        let properties = self.resolver.container_function_properties(input);
        let mut declarations = Vec::new();
        let mut exports = Vec::new();
        for (name, assignment) in properties {
            if !ferroedit_ts_syntax::chars::is_identifier_text(&name, 99) {
                continue;
            }
            let outer = std::mem::replace(&mut self.context, Context::Node(assignment));
            let written = self.resolver.type_of_declaration(assignment, input);
            let annotation = self.written(written);
            self.context = outer;
            let reserved = ferroedit_ts_syntax::scanner::string_to_token(&name).is_some_and(|t| t <= k::WITH_KEYWORD);
            let declared = if reserved {
                let made = self.f.unique_identifier(&name);
                let exported = self.f.identifier(&name);
                exports.push((made, exported));
                made
            } else {
                self.f.identifier(&name)
            };
            let declaration = self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, declared), (F::Type, annotation)]);
            let list_of = self.f.list(vec![declaration]);
            let list = self.f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, list_of)]);
            declarations.push((list, reserved));
        }
        let has_exports = !exports.is_empty();
        let mut statements = Vec::new();
        for (list, reserved) in declarations {
            let modifiers = if has_exports && !reserved { self.modifiers_of(mf::EXPORT) } else { 0 };
            statements.push(self.f.make(k::VARIABLE_STATEMENT, &[(F::Modifiers, modifiers), (F::DeclarationList, list)]));
        }
        if has_exports {
            let specifiers: Vec<NodeId> = exports
                .into_iter()
                .map(|(local, exported)| self.f.make(k::EXPORT_SPECIFIER, &[(F::PropertyName, local), (F::Name, exported)]))
                .collect();
            let elements = self.f.list(specifiers);
            let clause = self.f.make(k::NAMED_EXPORTS, &[(F::Elements, elements)]);
            statements.push(self.f.make(k::EXPORT_DECLARATION, &[(F::ExportClause, clause)]));
        }
        let name = match self.child(input, F::Name) {
            0 => self.f.identifier(&wide("_default")),
            name => name,
        };
        let statements = self.f.list(statements);
        let body = self.f.make(k::MODULE_BLOCK, &[(F::Statements, statements)]);
        let modifiers = self.modifiers(input);
        let namespace = self.f.make(k::MODULE_DECLARATION, &[(F::Modifiers, modifiers), (F::Name, name), (F::Body, body)]);
        self.f.tree.node_mut(namespace).flags |= flags::NAMESPACE;
        if u::syntactic_modifier_flags(&self.f.tree, input) & mf::DEFAULT == 0 {
            return vec![clean, namespace];
        }
        // `export default` is written after both.
        let flags = self.masked(input, 131071 ^ (mf::PUBLIC | mf::ASYNC | mf::OVERRIDE | mf::EXPORT | mf::DEFAULT), mf::AMBIENT);
        let modifiers = self.modifiers_of(flags);
        let clean = self.f.update(clean, &[(F::Modifiers, modifiers)]);
        let modifiers = self.modifiers_of(flags);
        let namespace = self.f.update(namespace, &[(F::Modifiers, modifiers)]);
        let exported = self.f.clone_node(name);
        let assignment = self.f.make(k::EXPORT_ASSIGNMENT, &[(F::Expression, exported)]);
        if self.kind(self.parent(input)) == k::SOURCE_FILE {
            self.has_module_indicator = true;
        }
        self.has_scope_marker = true;
        vec![clean, namespace, assignment]
    }

    fn module_declaration(&mut self, input: NodeId) -> Option<Vec<NodeId>> {
        self.needs_declare = false;
        let previous = self.kind(self.parent(input)) == k::SOURCE_FILE;
        let inner = self.child(input, F::Body);
        let body = if inner != 0 && self.kind(inner) == k::MODULE_BLOCK {
            let (old_fix, old_marker) = (self.needs_scope_fix, self.has_scope_marker);
            self.has_scope_marker = false;
            self.needs_scope_fix = false;
            let mut statements = Vec::new();
            for statement in self.elements(inner, F::Statements) {
                self.statement(statement, &mut statements);
            }
            let mut late = self.replace_late_painted(statements);
            if self.f.tree.flags(input) & flags::AMBIENT != 0 {
                self.needs_scope_fix = false;
            }
            let global = u::is_global_scope_augmentation(&self.f.tree, input);
            let marked = late.iter().any(|&s| matches!(self.kind(s), k::EXPORT_ASSIGNMENT | k::EXPORT_DECLARATION));
            if !global && !marked && !self.has_scope_marker {
                if self.needs_scope_fix {
                    late.push(self.empty_exports());
                } else {
                    late = late.into_iter().map(|s| self.strip_export(s)).collect();
                }
            }
            let slot = self.relist(inner, F::Statements, late);
            let body = self.f.update(inner, &[(F::Statements, slot)]);
            self.needs_scope_fix = old_fix;
            self.has_scope_marker = old_marker;
            self.needs_declare = previous;
            body
        } else if inner != 0 {
            self.needs_declare = previous;
            let modifiers_first = self.modifiers(input);
            self.needs_declare = false;
            let mut unused = Vec::new();
            self.statement(inner, &mut unused);
            let body = self.late_replacements.remove(&inner).flatten().and_then(|r| r.first().copied()).unwrap_or(0);
            return Some(vec![self.update_module(input, modifiers_first, body)]);
        } else {
            self.needs_declare = previous;
            0
        };
        let modifiers = self.modifiers(input);
        Some(vec![self.update_module(input, modifiers, body)])
    }

    /// `updateModuleDeclarationAndKeyword`: a namespace is written with its own word.
    fn update_module(&mut self, input: NodeId, modifiers: u32, body: NodeId) -> NodeId {
        let mut name = self.child(input, F::Name);
        if self.kind(name) == k::STRING_LITERAL && self.resolver.is_augmentation(input) {
            name = self.specifier(input, name);
        }
        let updated = self.f.update(input, &[(F::Modifiers, modifiers), (F::Name, name), (F::Body, body)]);
        let ambient = u::is_ambient_module(&self.f.tree, input);
        if ambient || self.f.tree.flags(updated) & flags::NAMESPACE != 0 {
            return updated;
        }
        let fixed = if updated == input { self.f.clone_node(input) } else { updated };
        if updated == input {
            let n = self.f.tree.node(input);
            let (pos, end) = (n.pos, n.end);
            self.f.set_range(fixed, pos, end);
        }
        self.f.tree.node_mut(fixed).flags |= flags::NAMESPACE;
        fixed
    }

    fn empty_exports(&mut self) -> NodeId {
        let elements = self.f.list(Vec::new());
        let clause = self.f.make(k::NAMED_EXPORTS, &[(F::Elements, elements)]);
        self.f.make(k::EXPORT_DECLARATION, &[(F::ExportClause, clause)])
    }

    /// `stripExportModifiers`
    fn strip_export(&mut self, statement: NodeId) -> NodeId {
        if self.kind(statement) == k::IMPORT_EQUALS_DECLARATION
            || self.has(statement, mf::DEFAULT)
            || !u::can_have_modifiers(self.kind(statement))
        {
            return statement;
        }
        let flags = self.flags_of(statement) & (131071 ^ mf::EXPORT);
        if flags == self.flags_of(statement) {
            return statement;
        }
        let modifiers = self.modifiers_of(flags);
        // The modifiers of a made node are read from the node itself.
        self.f.update(statement, &[(F::Modifiers, modifiers)])
    }

    fn variable_statement(&mut self, input: NodeId) -> Option<NodeId> {
        let list = self.child(input, F::DeclarationList);
        let declarations = self.elements(list, F::Declarations);
        if !declarations.iter().any(|&d| self.binding_visible(d)) {
            return None;
        }
        let mut nodes = Vec::new();
        for declaration in declarations {
            match self.subtree(declaration) {
                Visited::Removed => {}
                Visited::One(n) => nodes.push(n),
                Visited::Many(n) => nodes.extend(n),
            }
        }
        if nodes.is_empty() {
            return None;
        }
        let modifiers = self.modifiers(input);
        let slot = self.relist(list, F::Declarations, nodes);
        let new_list = self.f.update(list, &[(F::Declarations, slot)]);
        let using = self.f.tree.flags(list) & flags::USING != 0;
        let new_list = if using {
            let made = if new_list == list { self.f.clone_node(list) } else { new_list };
            let flags_now = self.f.tree.flags(made);
            self.f.tree.node_mut(made).flags = flags_now & !(flags::CONST | flags::USING) | flags::CONST;
            let n = self.f.tree.node(list);
            let (pos, end) = (n.pos, n.end);
            self.f.set_range(made, pos, end);
            made
        } else {
            new_list
        };
        Some(self.f.update(input, &[(F::Modifiers, modifiers), (F::DeclarationList, new_list)]))
    }

    fn class_declaration(&mut self, input: NodeId) -> Vec<NodeId> {
        let modifiers = self.modifiers(input);
        let type_parameters = self.type_parameters(input);
        let constructor = self
            .elements(input, F::Members)
            .into_iter()
            .find(|&m| self.kind(m) == k::CONSTRUCTOR && self.child(m, F::Body) != 0);
        let mut properties = Vec::new();
        if let Some(constructor) = constructor {
            for parameter in self.elements(constructor, F::Parameters) {
                if !self.has(parameter, mf::PARAMETER_PROPERTY) || self.stripped(parameter) {
                    continue;
                }
                let name = self.child(parameter, F::Name);
                self.context = Context::Node(parameter);
                if self.kind(name) == k::IDENTIFIER {
                    let modifiers = self.modifiers(parameter);
                    let question = self.child(parameter, F::QuestionToken);
                    let annotation = self.type_of(parameter, false);
                    let initializer = self.initializer(parameter);
                    let made = self.f.make(
                        k::PROPERTY_DECLARATION,
                        &[
                            (F::Modifiers, modifiers),
                            (F::Name, name),
                            (F::QuestionToken, question),
                            (F::Type, annotation),
                            (F::Initializer, initializer),
                        ],
                    );
                    properties.push(self.preserve(made, parameter));
                } else {
                    self.pattern_properties(parameter, name, &mut properties);
                }
            }
        }
        let members = self.elements(input, F::Members);
        let private_name = members.iter().any(|&m| {
            let name = self.child(m, F::Name);
            name != 0 && self.kind(name) == k::PRIVATE_IDENTIFIER
        });
        let mut made = Vec::new();
        if private_name {
            let atom = self.f.tree.atoms.intern(&wide("#private"));
            let name = self.f.identifier(&wide("#private"));
            self.f.tree.node_mut(name).kind = k::PRIVATE_IDENTIFIER;
            self.f.tree.node_mut(name).text = atom;
            made.push(self.f.make(k::PROPERTY_DECLARATION, &[(F::Name, name)]));
        }
        made.extend(properties);
        for member in members {
            match self.subtree(member) {
                Visited::Removed => {}
                Visited::One(n) => made.push(n),
                Visited::Many(n) => made.extend(n),
            }
        }
        let members = self.relist(input, F::Members, made);
        let base = self.elements(input, F::HeritageClauses).into_iter().find_map(|clause| {
            (self.f.tree.node(clause).aux == u32::from(k::EXTENDS_KEYWORD) as _)
                .then(|| self.elements(clause, F::Types).first().copied())
                .flatten()
        });
        let computed = base.filter(|&b| {
            let expression = self.child(b, F::Expression);
            !u::is_entity_name_expression(&self.f.tree, expression) && self.kind(expression) != k::NULL_KEYWORD
        });
        let Some(base) = computed else {
            let heritage = self.heritage_clauses(input);
            return vec![self.f.update(
                input,
                &[(F::Modifiers, modifiers), (F::TypeParameters, type_parameters), (F::HeritageClauses, heritage), (F::Members, members)],
            )];
        };
        let class_name = self.child(input, F::Name);
        let old = if class_name != 0 { String::from_utf16_lossy(self.f.tree.text(class_name)) } else { "default".to_string() };
        let name = self.f.named(&format!("{old}_base"), NameKind::OfTheFile);
        let declared = self.f.ordered_identifier(name);
        let expression = self.child(base, F::Expression);
        let outer = std::mem::replace(&mut self.context, Context::ClassBase { clause: base, name: class_name });
        if self.options.isolated {
            self.isolated_expression(expression, false);
        }
        let written = self.resolver.type_of_expression(expression, input);
        let annotation = self.written(written);
        self.context = outer;
        let declaration = self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, declared), (F::Type, annotation)]);
        let declarations = self.f.list(vec![declaration]);
        let list = self.f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, declarations)]);
        self.f.tree.node_mut(list).flags |= flags::CONST;
        let declare = if self.needs_declare { self.modifiers_of(mf::AMBIENT) } else { 0 };
        let statement = self.f.make(k::VARIABLE_STATEMENT, &[(F::Modifiers, declare), (F::DeclarationList, list)]);
        let mut clauses = Vec::new();
        for clause in self.elements(input, F::HeritageClauses) {
            if self.f.tree.node(clause).aux == u32::from(k::EXTENDS_KEYWORD) as _ {
                let mut types = Vec::new();
                if let Some(&first) = self.elements(clause, F::Types).first() {
                    self.context = Context::Node(first);
                }
                for t in self.elements(clause, F::Types) {
                    let exported = self.f.ordered_identifier(name);
                    let arguments = self.visit_nodes(t, F::TypeArguments);
                    types.push(self.f.update(t, &[(F::Expression, exported), (F::TypeArguments, arguments)]));
                }
                let slot = self.relist(clause, F::Types, types);
                clauses.push(self.f.update(clause, &[(F::Types, slot)]));
            } else {
                let types: Vec<NodeId> = self
                    .elements(clause, F::Types)
                    .into_iter()
                    .filter(|&t| u::is_entity_name_expression(&self.f.tree, self.child(t, F::Expression)))
                    .collect();
                let types: Vec<NodeId> = types.into_iter().map(|t| self.visit_one(t)).collect();
                if types.is_empty() {
                    continue;
                }
                let slot = self.relist(clause, F::Types, types);
                clauses.push(self.f.update(clause, &[(F::Types, slot)]));
            }
        }
        let clauses = self.relist(input, F::HeritageClauses, clauses);
        let class = self.f.update(
            input,
            &[(F::Modifiers, modifiers), (F::TypeParameters, type_parameters), (F::HeritageClauses, clauses), (F::Members, members)],
        );
        vec![statement, class]
    }

    fn pattern_properties(&mut self, parameter: NodeId, pattern: NodeId, out: &mut Vec<NodeId>) {
        for element in self.elements(pattern, F::Elements) {
            if self.kind(element) == k::OMITTED_EXPRESSION {
                continue;
            }
            let name = self.child(element, F::Name);
            if matches!(self.kind(name), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN) {
                self.pattern_properties(parameter, name, out);
            }
            let modifiers = self.modifiers(parameter);
            let annotation = self.type_of(element, false);
            out.push(self.f.make(k::PROPERTY_DECLARATION, &[(F::Modifiers, modifiers), (F::Name, name), (F::Type, annotation)]));
        }
    }
}

/// Changes the file's tree into that of its declaration file. Returns whether it could be named
/// throughout, and whether all of it is ported.
pub(super) fn transform(
    factory: &mut Factory,
    resolver: &mut dyn DeclarationResolver,
    text: &[u16],
    line_starts: Vec<usize>,
    options: &DeclarationOptions,
) -> (bool, bool, Vec<Reported>) {
    let root = factory.tree.root;
    let external = factory.tree.external_module_indicator != 0;
    let mut t = Declarations {
        f: factory,
        resolver,
        text,
        line_starts,
        options,
        needs_declare: options.module_name.is_none(),
        has_module_indicator: false,
        needs_scope_fix: false,
        has_scope_marker: false,
        enclosing: root,
        late_marked: Vec::new(),
        late_replacements: HashMap::default(),
        failed: false,
        unsupported: false,
        context: Context::None,
        name_node: 0,
        fallback_node: 0,
        quiet: false,
        diagnostics: Vec::new(),
        made: HashSet::default(),
    };
    let mut combined = if options.javascript {
        // Only a module of the one file is written as part of it.
        let (statements, problems) = t.resolver.javascript_statements(t.f, options.module_name.is_some());
        for (problem, declaration) in problems {
            t.report_in_javascript(problem, declaration);
        }
        statements
    } else {
        let mut statements = Vec::new();
        for statement in t.elements(root, F::Statements) {
            t.statement(statement, &mut statements);
        }
        t.replace_late_painted(statements)
    };
    let slot = match &options.module_name {
        // In one file for all, a module is declared by its name.
        Some(name) => {
            let statements = t.relist(root, F::Statements, combined);
            let body = t.f.make(k::MODULE_BLOCK, &[(F::Statements, statements)]);
            let name = t.f.string(name);
            let modifiers = t.modifiers_of(mf::AMBIENT);
            let module = t.f.make(k::MODULE_DECLARATION, &[(F::Modifiers, modifiers), (F::Name, name), (F::Body, body)]);
            t.f.list(vec![module])
        }
        // A JavaScript file's statements are made anew, without the range of the file's, so
        // the comments at its end are not carried over.
        None if options.javascript => t.f.list(combined),
        None => {
            if external && (!t.has_module_indicator || t.needs_scope_fix && !t.has_scope_marker) {
                combined.push(t.empty_exports());
            }
            t.relist(root, F::Statements, combined)
        }
    };
    let new = t.f.update(root, &[(F::Statements, slot)]);
    let result = (!t.failed, !t.unsupported, std::mem::take(&mut t.diagnostics));
    t.f.tree.root = new;
    result
}

/// The messages of one kind of declaration: for a private name, a name of a private module, and
/// a name of an external module that cannot be named.
type Messages = (Message, Message, Option<Message>);

fn can_produce_diagnostics(kind: u16) -> bool {
    matches!(
        kind,
        k::VARIABLE_DECLARATION
            | k::PROPERTY_DECLARATION
            | k::PROPERTY_SIGNATURE
            | k::BINDING_ELEMENT
            | k::SET_ACCESSOR
            | k::GET_ACCESSOR
            | k::CONSTRUCT_SIGNATURE
            | k::CALL_SIGNATURE
            | k::METHOD_DECLARATION
            | k::METHOD_SIGNATURE
            | k::FUNCTION_DECLARATION
            | k::PARAMETER
            | k::TYPE_PARAMETER
            | k::EXPRESSION_WITH_TYPE_ARGUMENTS
            | k::IMPORT_EQUALS_DECLARATION
            | k::TYPE_ALIAS_DECLARATION
            | k::CONSTRUCTOR
            | k::INDEX_SIGNATURE
            | k::PROPERTY_ACCESS_EXPRESSION
            | k::ELEMENT_ACCESS_EXPRESSION
            | k::BINARY_EXPRESSION
    )
}

impl Declarations<'_> {
    fn source_text(&self, node: NodeId) -> Vec<u16> {
        let n = self.f.tree.node(node);
        if n.pos == u32::MAX {
            return self.f.tree.text(node).to_vec();
        }
        let start = ferroedit_ts_syntax::chars::skip_trivia(self.text, n.pos as usize);
        self.text[start..n.end as usize].to_vec()
    }

    /// `errorDeclarationNameWithFallback`
    fn declaration_name_of_error(&self) -> Vec<u16> {
        if self.name_node != 0 {
            return self.source_text(self.name_node);
        }
        let fallback = self.fallback_node;
        if fallback != 0 {
            let name = self.child(fallback, F::Name);
            if name != 0 {
                return self.source_text(name);
            }
            if self.kind(fallback) == k::EXPORT_ASSIGNMENT {
                let equals = self.f.tree.node(fallback).bits & ferroedit_ts_syntax::ast::bits::EXPORT_EQUALS != 0;
                return wide(if equals { "export=" } else { "default" });
            }
        }
        wide("(Missing)")
    }

    /// What the declaration file of a JavaScript file cannot say (`transformDeclarationsForJS`):
    /// a private name is said of the whole file.
    fn report_in_javascript(&mut self, problem: Problem, declaration: NodeId) {
        match problem {
            Problem::Inaccessible { name, module, node, .. } => {
                let message = match module {
                    Some(_) => d::Declaration_emit_for_this_file_requires_using_private_name_0_from_module_1_An_explicit_type_annotation_may_unblock_declaration_emit,
                    None => d::Declaration_emit_for_this_file_requires_using_private_name_0_An_explicit_type_annotation_may_unblock_declaration_emit,
                };
                let mut args = vec![name];
                args.extend(module);
                let root = self.f.tree.root;
                self.say(node.unwrap_or(root), message, args, Vec::new());
            }
            problem => {
                (self.name_node, self.fallback_node) = (0, declaration);
                self.report(problem);
                self.fallback_node = 0;
            }
        }
    }

    /// Adds a diagnostic: the file is then not written.
    fn say(&mut self, node: NodeId, message: Message, args: Vec<Vec<u16>>, related: Vec<Reported>) {
        self.failed = true;
        self.diagnostics.push(Reported { node, message, args, related });
    }

    fn report(&mut self, problem: Problem) {
        match problem {
            Problem::Inaccessible { cannot_be_named, name, module, node } => {
                let Some((messages, error_node, type_name)) = self.accessibility_messages() else { return };
                let (private, from_module, unnamed) = messages;
                let message = match (&module, unnamed) {
                    (Some(_), Some(unnamed)) if cannot_be_named => unnamed,
                    (Some(_), _) => from_module,
                    (None, _) => private,
                };
                let mut args = Vec::new();
                if type_name != 0 {
                    args.push(self.source_text(type_name));
                }
                args.push(name);
                args.extend(module);
                self.say(node.unwrap_or(error_node), message, args, Vec::new());
            }
            problem => {
                let node = if self.name_node != 0 { self.name_node } else { self.fallback_node };
                if node == 0 {
                    return;
                }
                let name = self.declaration_name_of_error();
                let (message, args) = match problem {
                    Problem::PrivateProperty(property) => {
                        (d::Property_0_of_exported_anonymous_class_type_may_not_be_private_or_protected, vec![property])
                    }
                    Problem::NonSerializableProperty(property) => {
                        (d::The_type_of_this_node_cannot_be_serialized_because_its_property_0_cannot_be_serialized, vec![property])
                    }
                    Problem::This => (d::The_inferred_type_of_0_references_an_inaccessible_1_type_A_type_annotation_is_necessary, vec![name.clone(), wide("this")]),
                    Problem::UniqueSymbol => (
                        d::The_inferred_type_of_0_references_an_inaccessible_1_type_A_type_annotation_is_necessary,
                        vec![name.clone(), wide("unique symbol")],
                    ),
                    Problem::UnsafeImport(specifier) => (
                        d::The_inferred_type_of_0_cannot_be_named_without_a_reference_to_1_This_is_likely_not_portable_A_type_annotation_is_necessary,
                        vec![name.clone(), specifier],
                    ),
                    Problem::Truncation => (
                        d::The_inferred_type_of_this_node_exceeds_the_maximum_length_the_compiler_will_serialize_An_explicit_type_annotation_is_needed,
                        Vec::new(),
                    ),
                    Problem::Inaccessible { .. } => return,
                };
                let parent = self.parent(node);
                let related = if message.code == d::Property_0_of_exported_anonymous_class_type_may_not_be_private_or_protected.code
                    && parent != 0
                    && self.kind(parent) == k::VARIABLE_DECLARATION
                {
                    vec![Reported { node, message: d::Add_a_type_annotation_to_the_variable_0, args: vec![name], related: Vec::new() }]
                } else {
                    Vec::new()
                };
                self.say(node, message, args, related);
            }
        }
    }

    /// The messages, the node they are reported at and the name they take, for the declaration
    /// being written.
    fn accessibility_messages(&self) -> Option<(Messages, NodeId, NodeId)> {
        match self.context {
            Context::None => None,
            Context::DefaultExport(node) => {
                let message = d::Default_export_of_the_module_has_or_is_using_private_name_0;
                Some(((message, message, None), node, 0))
            }
            Context::ClassBase { clause, name } => {
                let message = d::extends_clause_of_exported_class_0_has_or_is_using_private_name_1;
                Some(((message, message, None), clause, name))
            }
            Context::Name(node) => self.name_messages(node),
            Context::Node(node) => self.node_messages(node),
        }
    }

    fn name_messages(&self, node: NodeId) -> Option<(Messages, NodeId, NodeId)> {
        let kind = self.kind(node);
        let property = (
            d::Public_property_0_of_exported_class_has_or_is_using_private_name_1,
            d::Public_property_0_of_exported_class_has_or_is_using_name_1_from_private_module_2,
            Some(d::Public_property_0_of_exported_class_has_or_is_using_name_1_from_external_module_2_but_cannot_be_named),
        );
        let in_class = self.parent(node) != 0 && self.kind(self.parent(node)) == k::CLASS_DECLARATION;
        let static_ = self.has(node, mf::STATIC);
        let messages = match kind {
            k::GET_ACCESSOR | k::SET_ACCESSOR => {
                if static_ {
                    (
                        d::Public_static_property_0_of_exported_class_has_or_is_using_private_name_1,
                        d::Public_static_property_0_of_exported_class_has_or_is_using_name_1_from_private_module_2,
                        Some(d::Public_static_property_0_of_exported_class_has_or_is_using_name_1_from_external_module_2_but_cannot_be_named),
                    )
                } else if in_class {
                    property
                } else {
                    (
                        d::Property_0_of_exported_interface_has_or_is_using_private_name_1,
                        d::Property_0_of_exported_interface_has_or_is_using_name_1_from_private_module_2,
                        None,
                    )
                }
            }
            k::METHOD_DECLARATION | k::METHOD_SIGNATURE => {
                if static_ {
                    (
                        d::Public_static_method_0_of_exported_class_has_or_is_using_private_name_1,
                        d::Public_static_method_0_of_exported_class_has_or_is_using_name_1_from_private_module_2,
                        Some(d::Public_static_method_0_of_exported_class_has_or_is_using_name_1_from_external_module_2_but_cannot_be_named),
                    )
                } else if in_class {
                    (
                        d::Public_method_0_of_exported_class_has_or_is_using_private_name_1,
                        d::Public_method_0_of_exported_class_has_or_is_using_name_1_from_private_module_2,
                        Some(d::Public_method_0_of_exported_class_has_or_is_using_name_1_from_external_module_2_but_cannot_be_named),
                    )
                } else {
                    (
                        d::Method_0_of_exported_interface_has_or_is_using_private_name_1,
                        d::Method_0_of_exported_interface_has_or_is_using_name_1_from_private_module_2,
                        None,
                    )
                }
            }
            _ => return self.node_messages(node),
        };
        Some((messages, node, self.child(node, F::Name)))
    }

    fn node_messages(&self, node: NodeId) -> Option<(Messages, NodeId, NodeId)> {
        let kind = self.kind(node);
        let parent = self.parent(node);
        let name = self.child(node, F::Name);
        let static_ = self.has(node, mf::STATIC);
        let in_class = |n: NodeId| n != 0 && self.kind(n) == k::CLASS_DECLARATION;
        let parameter_property = kind == k::PARAMETER
            && self.has(node, mf::PARAMETER_PROPERTY)
            && self.kind(parent) == k::CONSTRUCTOR
            && self.has(parent, mf::PRIVATE);
        Some(match kind {
            k::VARIABLE_DECLARATION | k::BINDING_ELEMENT => (
                (
                    d::Exported_variable_0_has_or_is_using_private_name_1,
                    d::Exported_variable_0_has_or_is_using_name_1_from_private_module_2,
                    Some(d::Exported_variable_0_has_or_is_using_name_1_from_external_module_2_but_cannot_be_named),
                ),
                node,
                name,
            ),
            k::PROPERTY_DECLARATION | k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION | k::BINARY_EXPRESSION
            | k::PROPERTY_SIGNATURE | k::PARAMETER
                if kind != k::PARAMETER || parameter_property =>
            {
                let messages = if static_ {
                    (
                        d::Public_static_property_0_of_exported_class_has_or_is_using_private_name_1,
                        d::Public_static_property_0_of_exported_class_has_or_is_using_name_1_from_private_module_2,
                        Some(d::Public_static_property_0_of_exported_class_has_or_is_using_name_1_from_external_module_2_but_cannot_be_named),
                    )
                } else if in_class(parent) || kind == k::PARAMETER {
                    (
                        d::Public_property_0_of_exported_class_has_or_is_using_private_name_1,
                        d::Public_property_0_of_exported_class_has_or_is_using_name_1_from_private_module_2,
                        Some(d::Public_property_0_of_exported_class_has_or_is_using_name_1_from_external_module_2_but_cannot_be_named),
                    )
                } else {
                    (
                        d::Property_0_of_exported_interface_has_or_is_using_private_name_1,
                        d::Property_0_of_exported_interface_has_or_is_using_name_1_from_private_module_2,
                        None,
                    )
                };
                (messages, node, name)
            }
            k::CONSTRUCTOR => return None,
            k::GET_ACCESSOR | k::SET_ACCESSOR => {
                let messages = match (kind == k::SET_ACCESSOR, static_) {
                    (true, true) => (
                        d::Parameter_type_of_public_static_setter_0_from_exported_class_has_or_is_using_private_name_1,
                        d::Parameter_type_of_public_static_setter_0_from_exported_class_has_or_is_using_name_1_from_private_module_2,
                        None,
                    ),
                    (true, false) => (
                        d::Parameter_type_of_public_setter_0_from_exported_class_has_or_is_using_private_name_1,
                        d::Parameter_type_of_public_setter_0_from_exported_class_has_or_is_using_name_1_from_private_module_2,
                        None,
                    ),
                    (false, true) => (
                        d::Return_type_of_public_static_getter_0_from_exported_class_has_or_is_using_private_name_1,
                        d::Return_type_of_public_static_getter_0_from_exported_class_has_or_is_using_name_1_from_private_module_2,
                        Some(d::Return_type_of_public_static_getter_0_from_exported_class_has_or_is_using_name_1_from_external_module_2_but_cannot_be_named),
                    ),
                    (false, false) => (
                        d::Return_type_of_public_getter_0_from_exported_class_has_or_is_using_private_name_1,
                        d::Return_type_of_public_getter_0_from_exported_class_has_or_is_using_name_1_from_private_module_2,
                        Some(d::Return_type_of_public_getter_0_from_exported_class_has_or_is_using_name_1_from_external_module_2_but_cannot_be_named),
                    ),
                };
                (messages, name, name)
            }
            k::CONSTRUCT_SIGNATURE | k::CALL_SIGNATURE | k::METHOD_DECLARATION | k::METHOD_SIGNATURE | k::FUNCTION_DECLARATION
            | k::INDEX_SIGNATURE => {
                let messages = match kind {
                    k::CONSTRUCT_SIGNATURE => (
                        d::Return_type_of_constructor_signature_from_exported_interface_has_or_is_using_private_name_0,
                        d::Return_type_of_constructor_signature_from_exported_interface_has_or_is_using_name_0_from_private_module_1,
                        None,
                    ),
                    k::CALL_SIGNATURE => (
                        d::Return_type_of_call_signature_from_exported_interface_has_or_is_using_private_name_0,
                        d::Return_type_of_call_signature_from_exported_interface_has_or_is_using_name_0_from_private_module_1,
                        None,
                    ),
                    k::INDEX_SIGNATURE => (
                        d::Return_type_of_index_signature_from_exported_interface_has_or_is_using_private_name_0,
                        d::Return_type_of_index_signature_from_exported_interface_has_or_is_using_name_0_from_private_module_1,
                        None,
                    ),
                    k::FUNCTION_DECLARATION => (
                        d::Return_type_of_exported_function_has_or_is_using_private_name_0,
                        d::Return_type_of_exported_function_has_or_is_using_name_0_from_private_module_1,
                        Some(d::Return_type_of_exported_function_has_or_is_using_name_0_from_external_module_1_but_cannot_be_named),
                    ),
                    _ if static_ => (
                        d::Return_type_of_public_static_method_from_exported_class_has_or_is_using_private_name_0,
                        d::Return_type_of_public_static_method_from_exported_class_has_or_is_using_name_0_from_private_module_1,
                        Some(d::Return_type_of_public_static_method_from_exported_class_has_or_is_using_name_0_from_external_module_1_but_cannot_be_named),
                    ),
                    _ if in_class(parent) => (
                        d::Return_type_of_public_method_from_exported_class_has_or_is_using_private_name_0,
                        d::Return_type_of_public_method_from_exported_class_has_or_is_using_name_0_from_private_module_1,
                        Some(d::Return_type_of_public_method_from_exported_class_has_or_is_using_name_0_from_external_module_1_but_cannot_be_named),
                    ),
                    _ => (
                        d::Return_type_of_method_from_exported_interface_has_or_is_using_private_name_0,
                        d::Return_type_of_method_from_exported_interface_has_or_is_using_name_0_from_private_module_1,
                        None,
                    ),
                };
                (messages, if name != 0 { name } else { node }, 0)
            }
            k::PARAMETER => {
                let messages = match self.kind(parent) {
                    k::CONSTRUCTOR => (
                        d::Parameter_0_of_constructor_from_exported_class_has_or_is_using_private_name_1,
                        d::Parameter_0_of_constructor_from_exported_class_has_or_is_using_name_1_from_private_module_2,
                        Some(d::Parameter_0_of_constructor_from_exported_class_has_or_is_using_name_1_from_external_module_2_but_cannot_be_named),
                    ),
                    k::CONSTRUCT_SIGNATURE | k::CONSTRUCTOR_TYPE => (
                        d::Parameter_0_of_constructor_signature_from_exported_interface_has_or_is_using_private_name_1,
                        d::Parameter_0_of_constructor_signature_from_exported_interface_has_or_is_using_name_1_from_private_module_2,
                        None,
                    ),
                    k::CALL_SIGNATURE => (
                        d::Parameter_0_of_call_signature_from_exported_interface_has_or_is_using_private_name_1,
                        d::Parameter_0_of_call_signature_from_exported_interface_has_or_is_using_name_1_from_private_module_2,
                        None,
                    ),
                    k::INDEX_SIGNATURE => (
                        d::Parameter_0_of_index_signature_from_exported_interface_has_or_is_using_private_name_1,
                        d::Parameter_0_of_index_signature_from_exported_interface_has_or_is_using_name_1_from_private_module_2,
                        None,
                    ),
                    k::METHOD_DECLARATION | k::METHOD_SIGNATURE => {
                        if self.has(parent, mf::STATIC) {
                            (
                                d::Parameter_0_of_public_static_method_from_exported_class_has_or_is_using_private_name_1,
                                d::Parameter_0_of_public_static_method_from_exported_class_has_or_is_using_name_1_from_private_module_2,
                                Some(d::Parameter_0_of_public_static_method_from_exported_class_has_or_is_using_name_1_from_external_module_2_but_cannot_be_named),
                            )
                        } else if in_class(self.parent(parent)) {
                            (
                                d::Parameter_0_of_public_method_from_exported_class_has_or_is_using_private_name_1,
                                d::Parameter_0_of_public_method_from_exported_class_has_or_is_using_name_1_from_private_module_2,
                                Some(d::Parameter_0_of_public_method_from_exported_class_has_or_is_using_name_1_from_external_module_2_but_cannot_be_named),
                            )
                        } else {
                            (
                                d::Parameter_0_of_method_from_exported_interface_has_or_is_using_private_name_1,
                                d::Parameter_0_of_method_from_exported_interface_has_or_is_using_name_1_from_private_module_2,
                                None,
                            )
                        }
                    }
                    k::FUNCTION_DECLARATION | k::FUNCTION_TYPE => (
                        d::Parameter_0_of_exported_function_has_or_is_using_private_name_1,
                        d::Parameter_0_of_exported_function_has_or_is_using_name_1_from_private_module_2,
                        Some(d::Parameter_0_of_exported_function_has_or_is_using_name_1_from_external_module_2_but_cannot_be_named),
                    ),
                    k::SET_ACCESSOR | k::GET_ACCESSOR => (
                        d::Parameter_0_of_accessor_has_or_is_using_private_name_1,
                        d::Parameter_0_of_accessor_has_or_is_using_name_1_from_private_module_2,
                        Some(d::Parameter_0_of_accessor_has_or_is_using_name_1_from_external_module_2_but_cannot_be_named),
                    ),
                    _ => return None,
                };
                (messages, node, name)
            }
            k::TYPE_PARAMETER => {
                let message = match self.kind(parent) {
                    k::CLASS_DECLARATION => d::Type_parameter_0_of_exported_class_has_or_is_using_private_name_1,
                    k::INTERFACE_DECLARATION => d::Type_parameter_0_of_exported_interface_has_or_is_using_private_name_1,
                    k::MAPPED_TYPE => d::Type_parameter_0_of_exported_mapped_object_type_is_using_private_name_1,
                    k::CONSTRUCTOR_TYPE | k::CONSTRUCT_SIGNATURE => {
                        d::Type_parameter_0_of_constructor_signature_from_exported_interface_has_or_is_using_private_name_1
                    }
                    k::CALL_SIGNATURE => d::Type_parameter_0_of_call_signature_from_exported_interface_has_or_is_using_private_name_1,
                    k::METHOD_DECLARATION | k::METHOD_SIGNATURE => {
                        if self.has(parent, mf::STATIC) {
                            d::Type_parameter_0_of_public_static_method_from_exported_class_has_or_is_using_private_name_1
                        } else if in_class(self.parent(parent)) {
                            d::Type_parameter_0_of_public_method_from_exported_class_has_or_is_using_private_name_1
                        } else {
                            d::Type_parameter_0_of_method_from_exported_interface_has_or_is_using_private_name_1
                        }
                    }
                    k::FUNCTION_TYPE | k::FUNCTION_DECLARATION => d::Type_parameter_0_of_exported_function_has_or_is_using_private_name_1,
                    k::INFER_TYPE => d::Extends_clause_for_inferred_type_0_has_or_is_using_private_name_1,
                    k::TYPE_ALIAS_DECLARATION => d::Type_parameter_0_of_exported_type_alias_has_or_is_using_private_name_1,
                    _ => return None,
                };
                ((message, message, None), node, name)
            }
            k::EXPRESSION_WITH_TYPE_ARGUMENTS => {
                let clause = parent;
                let owner = self.parent(clause);
                let owner_name = self.child(owner, F::Name);
                let message = if self.kind(owner) == k::CLASS_DECLARATION {
                    if self.f.tree.node(clause).aux == u32::from(k::IMPLEMENTS_KEYWORD) as _ {
                        d::Implements_clause_of_exported_class_0_has_or_is_using_private_name_1
                    } else if owner_name != 0 {
                        d::extends_clause_of_exported_class_0_has_or_is_using_private_name_1
                    } else {
                        d::extends_clause_of_exported_class_has_or_is_using_private_name_0
                    }
                } else {
                    d::extends_clause_of_exported_interface_0_has_or_is_using_private_name_1
                };
                ((message, message, None), node, owner_name)
            }
            k::IMPORT_EQUALS_DECLARATION => {
                let message = d::Import_declaration_0_is_using_private_name_1;
                ((message, message, None), node, name)
            }
            k::TYPE_ALIAS_DECLARATION => (
                (
                    d::Exported_type_alias_0_has_or_is_using_private_name_1,
                    d::Exported_type_alias_0_has_or_is_using_private_name_1_from_module_2,
                    None,
                ),
                self.child(node, F::Type),
                name,
            ),
            _ => return None,
        })
    }
}
