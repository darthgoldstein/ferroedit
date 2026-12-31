//! `transformModule` for CommonJS, AMD and UMD, and in `system` what it shares with
//! `transformSystemModule`. What cannot be written yet is reported, and the file is then written as
//! nothing rather than wrongly.

use ferroedit_ts_syntax::ast::{bits, flags, NodeId, Tree};
use ferroedit_ts_syntax::hash::{HashMap, HashSet};
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::flatten::Flattener;
use super::helpers as h;
use super::{Options, Resolver};
use crate::factory::{visit_each_child, Factory, Visited, Visitor};
use crate::node::{emit as ef, Substitutions};
use crate::paren::Paren;

const COMMONJS: u32 = 1;
const AMD: u32 = 2;
const UMD: u32 = 3;
const SYSTEM: u32 = 4;

#[path = "system.rs"]
mod system;

struct CommonJs<'a> {
    f: &'a mut Factory,
    substitutions: &'a mut Substitutions,
    parsed: &'a Tree,
    resolver: &'a mut dyn Resolver,
    options: &'a Options,
    /// `m_1` of each import and re-export.
    module_names: HashMap<NodeId, Vec<u16>>,
    generated: HashSet<Vec<u16>>,
    /// `export { a as b }` of a local name, by the local name.
    specifiers: HashMap<Vec<u16>, Vec<NodeId>>,
    /// The names each declaration is exported as.
    bindings: HashMap<NodeId, Vec<NodeId>>,
    export_equals: NodeId,
    hoisted: Vec<NodeId>,
    /// Whether the pattern being flattened is one an exported variable statement declares.
    declaring: bool,
    /// The names a System module body exports through and reads its context by.
    export_function: Vec<u16>,
    context: Vec<u16>,
    /// The functions a System module hoists, with their exports.
    functions: Vec<NodeId>,
    /// Whether the pattern being flattened is one a System module declares.
    system_declaring: bool,
    /// The modules an AMD or UMD module needs, with the parameter each is bound to.
    dependencies: Vec<(NodeId, Option<NodeId>)>,
    /// What AMD does to its parameters before the body.
    assignments: Vec<NodeId>,
    /// Whether an `import()` of a UMD module reads `__syncRequire`.
    sync_require: bool,
    unsupported: bool,
    /// Whether the `import()` being written reads `this`.
    lexical_this: bool,
}

#[derive(Default)]
struct Info {
    names: Vec<NodeId>,
    seen: HashSet<Vec<u16>>,
    functions: Vec<NodeId>,
    default: bool,
}

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// Whether the file was transformed as far as it asks: `false` where a construct is not ported.
pub fn transform(
    f: &mut Factory,
    substitutions: &mut Substitutions,
    parsed: &Tree,
    resolver: &mut dyn Resolver,
    options: &Options,
) -> bool {
    if !matches!(options.module, COMMONJS | AMD | UMD | SYSTEM) || f.tree.is_declaration_file {
        return true;
    }
    let external = parsed.external_module_indicator != 0;
    let dynamic = contains_import_call(parsed, parsed.root);
    if !external && !dynamic {
        return true;
    }
    let mut t = CommonJs {
        f,
        substitutions,
        parsed,
        resolver,
        options,
        module_names: HashMap::default(),
        generated: HashSet::default(),
        specifiers: HashMap::default(),
        bindings: HashMap::default(),
        export_equals: 0,
        hoisted: Vec::new(),
        declaring: false,
        export_function: Vec::new(),
        context: Vec::new(),
        functions: Vec::new(),
        system_declaring: false,
        unsupported: false,
        lexical_this: false,
        dependencies: Vec::new(),
        assignments: Vec::new(),
        sync_require: false,
    };
    if options.module == SYSTEM {
        t.system(external);
    } else {
        t.module(external);
    }
    !t.unsupported
}

fn contains_import_call(tree: &Tree, node: NodeId) -> bool {
    tree.kind(node) == k::CALL_EXPRESSION && tree.kind(tree.child(node, F::Expression)) == k::IMPORT_KEYWORD
        || tree.for_each_child(node, &mut |child| contains_import_call(tree, child))
}

impl Flattener for CommonJs<'_> {
    fn f(&self) -> &Factory {
        self.f
    }

    fn fm(&mut self) -> &mut Factory {
        self.f
    }

    fn visit_one(&mut self, n: NodeId) -> NodeId {
        self.one(n)
    }

    fn flatten_temporary(&mut self, declare: bool) -> NodeId {
        if declare { self.variable() } else { self.f.temporary() }
    }

    fn declare_temporary(&mut self, name: NodeId) {
        self.hoisted.push(name);
    }

    /// `createAllExportExpressions`: what a part of a pattern assigns is exported with it.
    fn flatten_assign(&mut self, target: NodeId, value: NodeId, location: NodeId, _original: NodeId) -> NodeId {
        if self.f.is_temporary(target) {
            return self.assign(target, value);
        }
        if self.system_declaring {
            return self.system_declared(target, value, location);
        }
        // The names exported beside the one assigned to.
        let (to, names) = if self.declaring {
            let text = self.text(target);
            let listed = self.specifiers.get(&text).cloned().unwrap_or_default();
            let names = listed.into_iter().map(|s| self.child(s, F::Name)).collect();
            let exports = self.identifier("exports");
            let to = self.access(exports, target);
            self.f.range_of(to, target);
            (to, names)
        } else {
            let names = self.exports_assigned(target);
            (self.one(target), names)
        };
        let mut assignment = self.assign(to, value);
        // A System module asks for no callback, so the flattening places the assignment itself.
        if self.is_system() && location != 0 {
            self.f.range_of(assignment, location);
        }
        for name in names {
            assignment = self.export_expression(name, assignment, false);
            if location != 0 && !self.is_system() {
                self.f.range_of(assignment, location);
            }
        }
        assignment
    }
}

impl Visitor for CommonJs<'_> {
    fn factory(&mut self) -> &mut Factory {
        self.f
    }

    fn visit(&mut self, n: NodeId) -> Visited {
        self.expression_like(n, false)
    }
}

impl CommonJs<'_> {
    fn kind(&self, n: NodeId) -> u16 {
        self.f.tree.kind(n)
    }

    fn child(&self, n: NodeId, field: F) -> NodeId {
        self.f.tree.child(n, field)
    }

    fn elements(&self, n: NodeId, field: F) -> Vec<NodeId> {
        self.f.tree.elements(n, field).to_vec()
    }

    fn text(&self, n: NodeId) -> Vec<u16> {
        self.f.tree.text(n).to_vec()
    }

    fn has_modifier(&self, n: NodeId, kind: u16) -> bool {
        self.f.tree.elements(n, F::Modifiers).iter().any(|&m| self.kind(m) == kind)
    }

    fn parsed_node(&self, n: NodeId) -> bool {
        n < self.f.parsed
    }

    /// Whether a declared name is one an `enum` or namespace was given here (`isLocalName`).
    fn local_name_of_declaration(&self, name: NodeId) -> bool {
        !self.parsed_node(name) && !self.f.plain_names.contains(&name)
    }

    /// The parsed name that a copy of it stands for, or the node itself.
    fn source_of(&self, n: NodeId) -> NodeId {
        match self.f.reference_locations.get(&n) {
            Some(&location) if !self.parsed_node(n) => location,
            _ => n,
        }
    }

    fn is_system(&self) -> bool {
        self.options.module == SYSTEM
    }

    // ---- the pieces --------------------------------------------------------------------------

    fn identifier(&mut self, text: &str) -> NodeId {
        self.f.identifier(&units(text))
    }

    fn access(&mut self, object: NodeId, name: NodeId) -> NodeId {
        if self.kind(name) == k::STRING_LITERAL {
            let text = self.text(name);
            let key = self.f.string(&text);
            return self.f.make(k::ELEMENT_ACCESS_EXPRESSION, &[(F::Expression, object), (F::ArgumentExpression, key)]);
        }
        let text = self.text(name);
        let name = self.f.identifier(&text);
        self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, object), (F::Name, name)])
    }

    fn exports_member(&mut self, name: NodeId) -> NodeId {
        let exports = self.identifier("exports");
        // A name of the source names the member itself, so it is mapped.
        if self.kind(name) == k::IDENTIFIER && self.parsed_node(name) {
            return self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, exports), (F::Name, name)]);
        }
        self.access(exports, name)
    }

    fn call(&mut self, callee: NodeId, arguments: Vec<NodeId>) -> NodeId {
        let arguments = self.f.list(arguments);
        self.f.make(k::CALL_EXPRESSION, &[(F::Expression, callee), (F::Arguments, arguments)])
    }

    fn method(&mut self, object: &str, name: &str, arguments: Vec<NodeId>) -> NodeId {
        let object = self.identifier(object);
        let name = self.identifier(name);
        let callee = self.access(object, name);
        self.call(callee, arguments)
    }

    fn binary(&mut self, left: NodeId, operator: u16, right: NodeId) -> NodeId {
        let token = self.f.token(operator);
        self.f.make(k::BINARY_EXPRESSION, &[(F::Left, left), (F::OperatorToken, token), (F::Right, right)])
    }

    fn assign(&mut self, left: NodeId, right: NodeId) -> NodeId {
        self.binary(left, k::EQUALS_TOKEN, right)
    }

    fn void_zero(&mut self) -> NodeId {
        let zero = self.f.number("0");
        self.f.make(k::VOID_EXPRESSION, &[(F::Expression, zero)])
    }

    fn statement(&mut self, expression: NodeId) -> NodeId {
        self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, expression)])
    }

    fn property(&mut self, name: &str, value: NodeId) -> NodeId {
        let name = self.identifier(name);
        self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, name), (F::Initializer, value)])
    }

    fn object(&mut self, properties: Vec<NodeId>, multi_line: bool) -> NodeId {
        let properties = self.f.list(properties);
        let object = self.f.make(k::OBJECT_LITERAL_EXPRESSION, &[(F::Properties, properties)]);
        if multi_line {
            self.f.tree.node_mut(object).bits |= ferroedit_ts_syntax::ast::bits::MULTI_LINE;
        }
        object
    }

    fn declarations(&mut self, declarations: Vec<NodeId>, constant: bool) -> NodeId {
        let declarations = self.f.list(declarations);
        let list = self.f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, declarations)]);
        if constant && self.options.target >= 2 {
            self.f.tree.node_mut(list).flags |= flags::CONST;
        }
        self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, list)])
    }

    fn declaration(&mut self, name: &[u16], value: NodeId) -> NodeId {
        let name = self.f.identifier(name);
        self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, name), (F::Initializer, value)])
    }

    fn helper_call(&mut self, name: &str, arguments: Vec<NodeId>) -> NodeId {
        let callee = self.identifier(name);
        self.call(callee, arguments)
    }

    fn call_helper(&mut self, name: &str, arguments: Vec<NodeId>) -> NodeId {
        let callee = self.f.helper_name(name);
        self.call(callee, arguments)
    }

    /// `import tslib_1 = require("tslib")`, where the file takes its helpers from there
    /// (`getOrCreateExternalHelpersModuleNameIfNeeded`), and the name it binds.
    fn helper_import(&mut self, statements: &[NodeId]) -> Option<(NodeId, Vec<u16>)> {
        if !self.options.import_helpers {
            return None;
        }
        // A System module asks for no helper of its own when it takes a module apart.
        let needed = self.f.helpers.iter().any(|h| !self.f.late_helpers.contains(h.2))
            || !self.is_system() && statements.iter().any(|&s| self.exports_star(s) || self.options.es_module_interop && self.imports_with_helper(s));
        if !needed {
            return None;
        }
        let name = self.unique("tslib");
        let local = self.f.identifier(&name);
        let module = self.f.string(&units("tslib"));
        let reference = self.f.make(k::EXTERNAL_MODULE_REFERENCE, &[(F::Expression, module)]);
        let import = self.f.make(k::IMPORT_EQUALS_DECLARATION, &[(F::Name, local), (F::ModuleReference, reference)]);
        self.f.external_helpers = true;
        Some((import, name))
    }

    /// `export * from "m"`
    fn exports_star(&self, statement: NodeId) -> bool {
        self.kind(statement) == k::EXPORT_DECLARATION && self.child(statement, F::ModuleSpecifier) != 0 && self.child(statement, F::ExportClause) == 0
    }

    /// Whether an import or re-export asks for `__importStar` or `__importDefault`.
    fn imports_with_helper(&self, statement: NodeId) -> bool {
        let is_default = |specifier: NodeId| {
            let property = self.child(specifier, F::PropertyName);
            let name = if property != 0 { property } else { self.child(specifier, F::Name) };
            self.f.tree.text(name) == units("default").as_slice()
        };
        match self.kind(statement) {
            k::IMPORT_DECLARATION => {
                let clause = self.child(statement, F::ImportClause);
                if clause == 0 {
                    return false;
                }
                let bindings = self.child(clause, F::NamedBindings);
                self.child(clause, F::Name) != 0
                    || bindings != 0 && (self.kind(bindings) == k::NAMESPACE_IMPORT || self.elements(bindings, F::Elements).into_iter().any(is_default))
            }
            k::EXPORT_DECLARATION => {
                let clause = self.child(statement, F::ExportClause);
                if self.child(statement, F::ModuleSpecifier) == 0 || clause == 0 {
                    return false;
                }
                self.kind(clause) == k::NAMESPACE_EXPORT || self.elements(clause, F::Elements).into_iter().any(is_default)
            }
            _ => false,
        }
    }

    fn import_star(&mut self, value: NodeId) -> NodeId {
        self.f.helper(h::CREATE_BINDING_PRIORITY, h::CREATE_BINDING);
        self.f.helper(h::SET_MODULE_DEFAULT_PRIORITY, h::SET_MODULE_DEFAULT);
        self.f.helper(h::IMPORT_STAR_PRIORITY, h::IMPORT_STAR);
        self.call_helper("__importStar", vec![value])
    }

    fn import_default(&mut self, value: NodeId) -> NodeId {
        self.f.late_helper(h::IMPORT_DEFAULT);
        self.call_helper("__importDefault", vec![value])
    }

    /// A name made from a module's, such as `m_1` for `"./m"`.
    fn unique(&mut self, base: &str) -> Vec<u16> {
        self.f.unique_name(base)
    }

    fn module_name(&mut self, declaration: NodeId) -> Vec<u16> {
        // A declaration that lost some of its names keeps the name it has as written.
        let key = self.f.original(declaration);
        if let Some(name) = self.module_names.get(&key) {
            return name.clone();
        }
        let specifier = self.specifier_of(declaration);
        let text = String::from_utf16_lossy(&self.text(specifier));
        let base = text.trim_end_matches('/').rsplit('/').next().unwrap_or("module");
        let mut base: String = base.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
        if base.starts_with(|c: char| c.is_ascii_digit()) {
            base.insert(0, '_');
        }
        let name = self.unique(&base);
        self.module_names.insert(key, name.clone());
        name
    }

    fn specifier_of(&self, declaration: NodeId) -> NodeId {
        match self.kind(declaration) {
            k::IMPORT_EQUALS_DECLARATION => self.child(self.child(declaration, F::ModuleReference), F::Expression),
            _ => self.child(declaration, F::ModuleSpecifier),
        }
    }

    /// The specifier as a module is asked for by: a clone, which is not mapped.
    fn module_specifier(&mut self, specifier: NodeId) -> NodeId {
        if self.kind(specifier) != k::STRING_LITERAL {
            return specifier;
        }
        let parsed = (specifier as usize) < self.parsed.nodes.len();
        match parsed.then(|| self.resolver.external_module_name(specifier)).flatten() {
            Some(name) => self.f.string(&name),
            None => self.f.clone_node(specifier),
        }
    }

    fn require(&mut self, declaration: NodeId) -> NodeId {
        let specifier = self.specifier_of(declaration);
        let arguments = if specifier != 0 {
            let written = self.module_specifier(specifier);
            vec![super::rewrite::specifier(self.f, self.options, written)]
        } else {
            Vec::new()
        };
        self.helper_call("require", arguments)
    }

    // ---- AMD and UMD -------------------------------------------------------------------------

    /// A module this one needs, and the parameter it is bound to.
    fn depend(&mut self, declaration: NodeId, parameter: Option<NodeId>) {
        let specifier = self.specifier_of(declaration);
        if specifier != 0 {
            let specifier = self.module_specifier(specifier);
            self.dependencies.push((specifier, parameter));
        }
    }

    fn string(&mut self, text: &str) -> NodeId {
        self.f.string(&units(text))
    }

    fn parameter(&mut self, name: NodeId) -> NodeId {
        self.f.make(k::PARAMETER, &[(F::Name, name)])
    }

    fn block(&mut self, statements: Vec<NodeId>, multi_line: bool) -> NodeId {
        let statements = self.f.list(statements);
        let block = self.f.make(k::BLOCK, &[(F::Statements, statements)]);
        if multi_line {
            self.f.tree.node_mut(block).bits |= bits::MULTI_LINE;
        }
        block
    }

    fn function_of(&mut self, parameters: Vec<NodeId>, body: NodeId) -> NodeId {
        let parameters = self.f.list(parameters);
        self.f.make(k::FUNCTION_EXPRESSION, &[(F::Parameters, parameters), (F::Body, body)])
    }

    /// `typeof name === "kind"`
    fn type_check(&mut self, value: NodeId, kind: &str) -> NodeId {
        let of = self.f.make(k::TYPE_OF_EXPRESSION, &[(F::Expression, value)]);
        let kind = self.string(kind);
        self.binary(of, k::EQUALS_EQUALS_EQUALS_TOKEN, kind)
    }

    /// `define(["require", "exports", ...], function (require, exports, ...) { ... });`, or the
    /// UMD header around the same.
    fn wrap(&mut self, mut body: Vec<NodeId>) -> Vec<NodeId> {
        let amd = self.options.module == AMD;
        if self.sync_require {
            // After "use strict" and the other directives.
            let at = body
                .iter()
                .take_while(|&&s| self.kind(s) == k::EXPRESSION_STATEMENT && self.kind(self.child(s, F::Expression)) == k::STRING_LITERAL)
                .count();
            let module = self.identifier("module");
            let first = self.type_check(module, "object");
            let module = self.identifier("module");
            let name = self.identifier("exports");
            let exports = self.access(module, name);
            let second = self.type_check(exports, "object");
            let value = self.binary(first, k::AMPERSAND_AMPERSAND_TOKEN, second);
            let declaration = self.declaration(&units("__syncRequire"), value);
            let statement = self.declarations(vec![declaration], false);
            body.insert(at, statement);
        }
        let mut aliased = Vec::new();
        let mut unaliased = Vec::new();
        let mut names = Vec::new();
        for dependency in self.parsed.amd_dependencies.clone() {
            let Some(path) = &dependency.path else { continue };
            let path = self.f.string(path);
            match &dependency.name {
                Some(name) => {
                    aliased.push(path);
                    let name = self.f.identifier(name);
                    names.push(name);
                }
                None => unaliased.push(path),
            }
        }
        for (specifier, parameter) in std::mem::take(&mut self.dependencies) {
            match parameter {
                Some(parameter) if amd => {
                    aliased.push(specifier);
                    names.push(parameter);
                }
                _ => unaliased.push(specifier),
            }
        }
        let module_name = self.options.bundle_name.clone().or_else(|| self.parsed.module_name.clone()).map(|name| self.f.string(&name));
        let mut dependencies = vec![self.string("require"), self.string("exports")];
        dependencies.extend(aliased);
        dependencies.extend(unaliased);
        let dependencies = self.f.list(dependencies);
        let dependencies = self.f.make(k::ARRAY_LITERAL_EXPRESSION, &[(F::Elements, dependencies)]);
        let require = self.identifier("require");
        let exports = self.identifier("exports");
        let mut parameters = vec![self.parameter(require), self.parameter(exports)];
        for name in names {
            let parameter = self.parameter(name);
            parameters.push(parameter);
        }
        let body = self.block(body, true);
        let function = self.function_of(parameters, body);
        let mut arguments: Vec<NodeId> = module_name.into_iter().collect();
        arguments.push(dependencies);
        let call = if amd {
            arguments.push(function);
            self.helper_call("define", arguments)
        } else {
            // if (typeof module === "object" && typeof module.exports === "object")
            let module = self.identifier("module");
            let first = self.type_check(module, "object");
            let module = self.identifier("module");
            let name = self.identifier("exports");
            let target = self.access(module, name);
            let second = self.type_check(target, "object");
            let condition = self.binary(first, k::AMPERSAND_AMPERSAND_TOKEN, second);
            let require = self.identifier("require");
            let exports = self.identifier("exports");
            let value = self.helper_call("factory", vec![require, exports]);
            let declaration = self.declaration(&units("v"), value);
            let declare = self.declarations(vec![declaration], false);
            let v = self.identifier("v");
            let undefined = self.identifier("undefined");
            let defined = self.binary(v, k::EXCLAMATION_EQUALS_EQUALS_TOKEN, undefined);
            let module = self.identifier("module");
            let name = self.identifier("exports");
            let target = self.access(module, name);
            let v = self.identifier("v");
            let assignment = self.assign(target, v);
            let assignment = self.statement(assignment);
            let replace = self.f.make(k::IF_STATEMENT, &[(F::Expression, defined), (F::ThenStatement, assignment)]);
            self.f.add_emit_flags(replace, ef::SINGLE_LINE);
            let node_branch = self.block(vec![declare, replace], false);
            // else if (typeof define === "function" && define.amd)
            let define = self.identifier("define");
            let is_function = self.type_check(define, "function");
            let define = self.identifier("define");
            let name = self.identifier("amd");
            let amd_member = self.access(define, name);
            let condition_amd = self.binary(is_function, k::AMPERSAND_AMPERSAND_TOKEN, amd_member);
            let factory = self.identifier("factory");
            arguments.push(factory);
            let call = self.helper_call("define", arguments);
            let statement = self.statement(call);
            let amd_branch = self.block(vec![statement], false);
            let otherwise = self.f.make(k::IF_STATEMENT, &[(F::Expression, condition_amd), (F::ThenStatement, amd_branch)]);
            let choice = self.f.make(k::IF_STATEMENT, &[(F::Expression, condition), (F::ThenStatement, node_branch), (F::ElseStatement, otherwise)]);
            let header = self.block(vec![choice], true);
            let factory = self.identifier("factory");
            let factory = self.parameter(factory);
            let header = self.function_of(vec![factory], header);
            let header = self.f.parenthesize(header, Paren::LeftSideOfAccess);
            self.call(header, vec![function])
        };
        vec![self.statement(call)]
    }

    // ---- the file ----------------------------------------------------------------------------

    fn module(&mut self, external: bool) {
        let root = self.f.tree.root;
        let statements = self.elements(root, F::Statements);
        let mut info = self.collect(&statements);
        let helpers = if external || self.options.common_js { self.helper_import(&statements) } else { None };

        let mut out = Vec::new();
        let prologue = statements
            .iter()
            .take_while(|&&s| self.kind(s) == k::EXPRESSION_STATEMENT && self.kind(self.child(s, F::Expression)) == k::STRING_LITERAL)
            .count();
        let hoisted = statements[prologue..].iter().take_while(|&&s| self.f.custom_prologue.contains(&s)).count();
        out.extend_from_slice(&statements[..prologue]);
        let strict = units("use strict");
        let wrapped = self.options.module != COMMONJS;
        if (self.options.always_strict || external || wrapped)
            && !out.iter().any(|&s| self.f.tree.text(self.child(s, F::Expression)) == strict.as_slice())
        {
            let text = self.f.string(&strict);
            let statement = self.statement(text);
            self.f.info(statement).starts_on_new_line = Some(true);
            out.push(statement);
        }
        let prologue_end = out.len();
        out.extend_from_slice(&statements[prologue..prologue + hoisted]);
        if external && self.export_equals == 0 {
            let exports = self.identifier("exports");
            let name = self.f.string(&units("__esModule"));
            let yes = self.f.token(k::TRUE_KEYWORD);
            let value = self.property("value", yes);
            let descriptor = self.object(vec![value], false);
            let define = self.method("Object", "defineProperty", vec![exports, name, descriptor]);
            out.push(self.statement(define));
        }
        for chunk in info.names.clone().chunks(50) {
            let mut value = self.void_zero();
            for &name in chunk {
                let exports = self.identifier("exports");
                let target = self.access(exports, name);
                value = self.assign(target, value);
            }
            out.push(self.statement(value));
        }
        for function in std::mem::take(&mut info.functions) {
            self.exports_of_hoisted(function, &mut out);
        }
        let body_start = out.len();
        if let Some((import, _)) = &helpers {
            self.top_level(*import, &mut out);
        }
        for &statement in &statements[prologue + hoisted..] {
            self.top_level(statement, &mut out);
        }
        // AMD binds its imports as parameters, and reworks them before the body.
        let assignments = std::mem::take(&mut self.assignments);
        out.splice(body_start..body_start, assignments);
        if self.export_equals != 0 {
            let original = self.export_equals;
            let expression = self.child(original, F::Expression);
            let expression = self.one(expression);
            let (statement, flags) = if wrapped {
                let statement = self.f.make(k::RETURN_STATEMENT, &[(F::Expression, expression)]);
                (statement, ef::NO_COMMENTS)
            } else {
                let module = self.identifier("module");
                let name = self.identifier("exports");
                let target = self.access(module, name);
                let value = self.assign(target, expression);
                (self.statement(value), ef::NO_LEADING_COMMENTS | ef::NO_TRAILING_COMMENTS)
            };
            self.f.range_of(statement, original);
            self.f.add_emit_flags(statement, flags);
            out.push(statement);
        }
        if !self.hoisted.is_empty() {
            let declarations = std::mem::take(&mut self.hoisted)
                .into_iter()
                .map(|name| self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, name)]))
                .collect();
            let statement = self.declarations(declarations, false);
            out.insert(prologue_end, statement);
        }
        // The helpers that were called are members of what was imported.
        if let Some((_, name)) = helpers {
            for reference in std::mem::take(&mut self.f.helper_references) {
                let module = self.f.identifier(&name);
                let member = self.f.tree.text(reference).to_vec();
                let member = self.f.identifier(&member);
                let access = self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, module), (F::Name, member)]);
                self.substitutions.insert(reference, access);
            }
        }
        if wrapped {
            out = self.wrap(out);
        }
        let list = self.f.tree.list(root, F::Statements).map_or((-1, -1), |l| (l.pos, l.end));
        let slot = self.f.list_at(out, list.0, list.1);
        self.f.tree.root = self.f.update(root, &[(F::Statements, slot)]);
    }

    // ---- what is exported --------------------------------------------------------------------

    fn add_name(&mut self, info: &mut Info, declaration: NodeId, name: NodeId) -> bool {
        if !info.seen.insert(self.text(name)) {
            return false;
        }
        if declaration != 0 {
            self.bindings.entry(declaration).or_default().push(name);
        }
        true
    }

    fn add_function(&mut self, info: &mut Info, function: NodeId, name: NodeId, default: bool) {
        if !info.functions.contains(&function) {
            info.functions.push(function);
        }
        let original = self.f.original(function);
        if default {
            if !info.default {
                info.default = true;
                let name = if name != 0 { name } else { self.identifier("default") };
                self.bindings.entry(original).or_default().push(name);
            }
        } else {
            let name = if name != 0 { name } else { self.child(function, F::Name) };
            self.add_name(info, original, name);
        }
    }

    /// `collectExternalModuleInfo`
    fn collect(&mut self, statements: &[NodeId]) -> Info {
        let mut info = Info::default();
        for &statement in statements {
            match self.kind(statement) {
                k::EXPORT_DECLARATION => {
                    let clause = self.child(statement, F::ExportClause);
                    let module = self.child(statement, F::ModuleSpecifier);
                    if module != 0 && clause != 0 && self.kind(clause) == k::NAMESPACE_EXPORT {
                        let name = self.child(clause, F::Name);
                        if self.add_name(&mut info, self.f.original(statement), name) {
                            info.names.push(name);
                        }
                    } else if clause != 0 && self.kind(clause) == k::NAMED_EXPORTS {
                        self.collect_specifiers(&mut info, statement, clause);
                    }
                }
                k::EXPORT_ASSIGNMENT => {
                    if self.f.tree.node(statement).bits & ferroedit_ts_syntax::ast::bits::EXPORT_EQUALS != 0 && self.export_equals == 0 {
                        self.export_equals = statement;
                    }
                }
                k::VARIABLE_STATEMENT if self.has_modifier(statement, k::EXPORT_KEYWORD) => {
                    let list = self.child(statement, F::DeclarationList);
                    for declaration in self.elements(list, F::Declarations) {
                        self.collect_variable(&mut info, declaration);
                    }
                }
                k::FUNCTION_DECLARATION if self.has_modifier(statement, k::EXPORT_KEYWORD) => {
                    let default = self.has_modifier(statement, k::DEFAULT_KEYWORD);
                    self.add_function(&mut info, statement, 0, default);
                }
                k::CLASS_DECLARATION if self.has_modifier(statement, k::EXPORT_KEYWORD) => {
                    let name = self.child(statement, F::Name);
                    let original = self.f.original(statement);
                    if self.has_modifier(statement, k::DEFAULT_KEYWORD) {
                        if !info.default {
                            info.default = true;
                            let name = self.identifier("default");
                            self.bindings.entry(original).or_default().push(name);
                        }
                    } else if name != 0 && self.add_name(&mut info, original, name) {
                        info.names.push(name);
                    }
                }
                _ => {}
            }
        }
        info
    }

    /// The names a declaration binds, through its patterns.
    fn collect_variable(&mut self, info: &mut Info, declaration: NodeId) {
        let name = self.child(declaration, F::Name);
        if matches!(self.kind(name), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN) {
            for element in self.elements(name, F::Elements) {
                if self.kind(element) == k::BINDING_ELEMENT {
                    self.collect_variable(info, element);
                }
            }
            return;
        }
        // The temporaries that flattening a pattern declares are not exported.
        if self.f.is_temporary(name) {
            return;
        }
        // A System module reaches an exported variable by its own name, so binds only the names
        // of an `enum` or namespace to their declarations.
        let original = if self.is_system() && !self.local_name_of_declaration(name) { 0 } else { self.f.original(declaration) };
        if self.add_name(info, original, name) {
            info.names.push(name);
        }
    }

    fn collect_specifiers(&mut self, info: &mut Info, declaration: NodeId, clause: NodeId) {
        let from = self.child(declaration, F::ModuleSpecifier);
        for specifier in self.elements(clause, F::Elements) {
            let name = self.child(specifier, F::Name);
            if info.seen.contains(&self.text(name)) {
                continue;
            }
            let property = self.child(specifier, F::PropertyName);
            let local = if property != 0 { property } else { name };
            if self.kind(local) != k::STRING_LITERAL {
                if from == 0 {
                    let text = self.text(local);
                    self.specifiers.entry(text).or_default().push(specifier);
                }
                let local = self.source_of(local);
                let found = if self.parsed_node(local) && from == 0 {
                    let import = self.resolver.referenced_import(local, &self.f.tree.text(local).to_vec());
                    if import != 0 { import } else { self.resolver.referenced_value_declaration(local) }
                } else {
                    0
                };
                if found != 0 {
                    if self.parsed.kind(found) == k::FUNCTION_DECLARATION {
                        let default = self.text(name) == units("default");
                        self.add_function(info, found, name, default);
                        continue;
                    }
                    self.bindings.entry(found).or_default().push(name);
                }
            }
            info.seen.insert(self.text(name));
            info.names.push(name);
        }
    }

    // ---- statements --------------------------------------------------------------------------

    /// `exports.name = value;`
    fn export_statement(&mut self, name: NodeId, value: NodeId, at: NodeId, comments: bool, live: bool) -> NodeId {
        let expression = self.export_expression(name, value, live);
        let statement = self.statement(expression);
        if at != 0 && !self.is_system() {
            self.f.range_of(statement, at);
        }
        self.f.info(statement).starts_on_new_line = Some(true);
        if !comments {
            self.f.add_emit_flags(statement, ef::NO_LEADING_COMMENTS | ef::NO_TRAILING_COMMENTS);
        }
        statement
    }

    fn export_expression(&mut self, name: NodeId, value: NodeId, live: bool) -> NodeId {
        if self.is_system() {
            return self.system_export(name, value);
        }
        if !live {
            // TypeScript names the member with a clone, which is not mapped.
            let exports = self.identifier("exports");
            let target = self.access(exports, name);
            return self.assign(target, value);
        }
        // `Object.defineProperty(exports, "name", { enumerable: true, get: ... })`
        let exports = self.identifier("exports");
        let text = self.text(name);
        let key = self.f.string(&text);
        let yes = self.f.token(k::TRUE_KEYWORD);
        let enumerable = self.property("enumerable", yes);
        let result = self.f.make(k::RETURN_STATEMENT, &[(F::Expression, value)]);
        let statements = self.f.list(vec![result]);
        let body = self.f.make(k::BLOCK, &[(F::Statements, statements)]);
        let parameters = self.f.list(Vec::new());
        let function = self.f.make(k::FUNCTION_EXPRESSION, &[(F::Parameters, parameters), (F::Body, body)]);
        let get = self.property("get", function);
        let descriptor = self.object(vec![enumerable, get], false);
        self.method("Object", "defineProperty", vec![exports, key, descriptor])
    }

    /// The exports of a local name that `export { ... }` lists, after its declaration.
    fn exports_of(&mut self, local: &[u16], location: NodeId, seen: &mut HashSet<Vec<u16>>, live: bool, out: &mut Vec<NodeId>) {
        let Some(specifiers) = self.specifiers.get(local).cloned() else { return };
        for specifier in specifiers {
            let name = self.child(specifier, F::Name);
            if seen.insert(self.text(name)) {
                let value = self.reference(local, location);
                let statement = self.export_statement(name, value, name, false, live);
                out.push(statement);
            }
        }
    }

    /// A name made to read what is declared at `location`, written as other uses of it are.
    fn reference(&mut self, name: &[u16], location: NodeId) -> NodeId {
        let value = self.f.identifier(name);
        if location != 0 {
            // What is substituted for it is mapped here; the name itself is not.
            if self.parsed_node(location) {
                self.f.range_of(value, location);
                self.f.add_emit_flags(value, ef::NO_COMMENTS | ef::NO_LEADING_SOURCE_MAP | ef::NO_TRAILING_SOURCE_MAP);
            }
            self.f.reference_locations.insert(value, location);
            if let Some(access) = self.substitution(value) {
                self.substitutions.insert(value, access);
            }
        }
        value
    }

    fn exports_of_hoisted(&mut self, declaration: NodeId, out: &mut Vec<NodeId>) {
        if self.export_equals != 0 {
            return;
        }
        let mut seen = HashSet::default();
        let name = self.child(declaration, F::Name);
        let local = if name != 0 { self.text(name) } else { self.default_name(declaration) };
        if self.has_modifier(declaration, k::EXPORT_KEYWORD) {
            let exported = if self.has_modifier(declaration, k::DEFAULT_KEYWORD) { self.identifier("default") } else { self.f.identifier(&local) };
            seen.insert(self.text(exported));
            let value = self.f.identifier(&local);
            let statement = self.export_statement(exported, value, declaration, false, false);
            out.push(statement);
        }
        if name != 0 {
            self.exports_of(&local, 0, &mut seen, false, out);
        }
    }

    fn default_name(&mut self, declaration: NodeId) -> Vec<u16> {
        if let Some(name) = self.module_names.get(&declaration) {
            return name.clone();
        }
        let name = self.unique("default");
        self.module_names.insert(declaration, name.clone());
        name
    }

    fn one(&mut self, n: NodeId) -> NodeId {
        if n == 0 {
            return 0;
        }
        match self.expression_like(n, false) {
            Visited::One(e) => e,
            Visited::Many(e) => e.first().copied().unwrap_or(0),
            Visited::Removed => 0,
        }
    }

    fn top_level(&mut self, n: NodeId, out: &mut Vec<NodeId>) {
        match self.kind(n) {
            k::IMPORT_DECLARATION => self.import_declaration(n, out),
            k::IMPORT_EQUALS_DECLARATION => self.import_equals(n, out),
            k::EXPORT_DECLARATION => self.export_declaration(n, out),
            k::EXPORT_ASSIGNMENT => {
                if self.f.tree.node(n).bits & ferroedit_ts_syntax::ast::bits::EXPORT_EQUALS == 0 {
                    let expression = self.child(n, F::Expression);
                    let value = self.one(expression);
                    let name = self.identifier("default");
                    let statement = self.export_statement(name, value, n, true, false);
                    out.push(statement);
                }
            }
            _ => self.nested_statement(n, true, out),
        }
    }

    fn without_export(&mut self, n: NodeId, original: NodeId) -> NodeId {
        let modifiers: Vec<NodeId> = self
            .elements(n, F::Modifiers)
            .into_iter()
            .filter(|&m| !matches!(self.kind(m), k::EXPORT_KEYWORD | k::DEFAULT_KEYWORD))
            .collect();
        let modifiers = if modifiers.is_empty() { 0 } else { self.f.list(modifiers) };
        let mut changes = vec![(F::Modifiers, modifiers)];
        if self.child(n, F::Name) == 0 {
            let name = self.default_name(original);
            let name = self.f.identifier(&name);
            changes.push((F::Name, name));
        }
        self.f.update(n, &changes)
    }

    fn variable_statement(&mut self, n: NodeId, out: &mut Vec<NodeId>) {
        let list = self.child(n, F::DeclarationList);
        if self.has_modifier(n, k::EXPORT_KEYWORD) {
            let mut variables = Vec::new();
            let mut expressions = Vec::new();
            let mut remove_comments = false;
            let mut local = false;
            for declaration in self.elements(list, F::Declarations) {
                let (name, initializer) = (self.child(declaration, F::Name), self.child(declaration, F::Initializer));
                if self.kind(name) != k::IDENTIFIER {
                    self.declaring = true;
                    expressions.extend(self.flatten_declaration(declaration));
                    self.declaring = false;
                } else if self.local_name_of_declaration(name) {
                    // The variable of an `enum` or namespace: its assignment is exported.
                    local = true;
                    variables.push(declaration);
                } else if initializer != 0 {
                    let initializer_kind = self.kind(initializer);
                    let value = self.one(initializer);
                    if matches!(initializer_kind, k::ARROW_FUNCTION | k::FUNCTION_EXPRESSION | k::CLASS_EXPRESSION) {
                        let target = self.exports_member(name);
                        self.f.range_of(target, name);
                        let text = self.text(name);
                        let reference = self.f.identifier(&text);
                        expressions.push(self.assign(target, reference));
                        variables.push(self.f.update(declaration, &[(F::Initializer, value)]));
                        remove_comments = true;
                    } else {
                        // The declared name itself names the member, so it is mapped.
                        let exports = self.identifier("exports");
                        let target = self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, exports), (F::Name, name)]);
                        self.f.range_of(target, name);
                        expressions.push(self.assign(target, value));
                    }
                }
            }
            if !variables.is_empty() {
                let old = self.f.tree.list(list, F::Declarations).map_or((-1, -1), |l| (l.pos, l.end));
                let slot = self.f.list_at(variables, old.0, old.1);
                let new_list = self.f.update(list, &[(F::Declarations, slot)]);
                let modifiers: Vec<NodeId> =
                    self.elements(n, F::Modifiers).into_iter().filter(|&m| !matches!(self.kind(m), k::EXPORT_KEYWORD | k::DEFAULT_KEYWORD)).collect();
                let modifiers = if modifiers.is_empty() { 0 } else { self.f.list(modifiers) };
                out.push(self.f.update(n, &[(F::Modifiers, modifiers), (F::DeclarationList, new_list)]));
            }
            if !expressions.is_empty() {
                let mut value = expressions[0];
                for &next in &expressions[1..] {
                    value = self.binary(value, k::COMMA_TOKEN, next);
                }
                let statement = self.statement(value);
                self.f.range_of(statement, n);
                self.f.set_original(statement, n);
                if remove_comments {
                    self.f.add_emit_flags(statement, ef::NO_COMMENTS);
                }
                out.push(statement);
            }
            if local {
                return;
            }
        } else {
            let new = self.one(n);
            out.push(new);
        }
        if self.export_equals != 0 {
            return;
        }
        for declaration in self.elements(list, F::Declarations) {
            let name = self.child(declaration, F::Name);
            if self.kind(name) != k::IDENTIFIER {
                self.exports_of_pattern(name, out);
                continue;
            }
            if self.child(declaration, F::Initializer) != 0 {
                let text = self.text(name);
                let location = if self.parsed_node(name) { name } else { 0 };
                self.exports_of(&text, location, &mut HashSet::default(), false, out);
            }
        }
    }

    fn exports_of_pattern(&mut self, pattern: NodeId, out: &mut Vec<NodeId>) {
        for element in self.elements(pattern, F::Elements) {
            if self.kind(element) != k::BINDING_ELEMENT {
                continue;
            }
            let name = self.child(element, F::Name);
            if self.kind(name) == k::IDENTIFIER {
                let text = self.text(name);
                self.exports_of(&text, name, &mut HashSet::default(), false, out);
            } else {
                self.exports_of_pattern(name, out);
            }
        }
    }

    /// A hoisted `_a`.
    fn variable(&mut self) -> NodeId {
        let name = self.f.temporary();
        self.hoisted.push(name);
        name
    }

    /// Whether `destructuringNeedsFlattening`: a pattern that assigns an exported name. What a
    /// default is given to is not looked at.
    fn pattern_assigns_export(&mut self, n: NodeId) -> bool {
        // A System module looks for the names declared as exported, through defaults
        // (`hasExportedReferenceInDestructuringTarget`).
        if self.is_system() {
            match self.kind(n) {
                k::IDENTIFIER => {
                    let n = self.source_of(n);
                    return self.parsed_node(n) && self.resolver.referenced_export_container(n) == self.parsed.root;
                }
                k::BINARY_EXPRESSION if self.kind(self.child(n, F::OperatorToken)) == k::EQUALS_TOKEN => {
                    return self.pattern_assigns_export(self.child(n, F::Left));
                }
                _ => {}
            }
        }
        match self.kind(n) {
            k::OBJECT_LITERAL_EXPRESSION => self.elements(n, F::Properties).into_iter().any(|p| {
                let target = match self.kind(p) {
                    k::PROPERTY_ASSIGNMENT => self.child(p, F::Initializer),
                    k::SHORTHAND_PROPERTY_ASSIGNMENT => self.child(p, F::Name),
                    k::SPREAD_ASSIGNMENT => self.child(p, F::Expression),
                    _ => 0,
                };
                target != 0 && self.pattern_assigns_export(target)
            }),
            k::ARRAY_LITERAL_EXPRESSION => self.elements(n, F::Elements).into_iter().any(|e| {
                let target = if self.kind(e) == k::SPREAD_ELEMENT { self.child(e, F::Expression) } else { e };
                self.pattern_assigns_export(target)
            }),
            k::IDENTIFIER => !self.exports_assigned(n).is_empty(),
            _ => false,
        }
    }

    fn import_declaration(&mut self, n: NodeId, out: &mut Vec<NodeId>) {
        let clause = self.child(n, F::ImportClause);
        if clause == 0 {
            if self.options.module != COMMONJS {
                self.depend(n, None);
            }
            if self.options.module == AMD {
                return;
            }
            let require = self.require(n);
            let statement = self.statement(require);
            self.f.range_of(statement, n);
            self.f.set_original(statement, n);
            out.push(statement);
            return;
        }
        let default = self.child(clause, F::Name);
        let bindings = self.child(clause, F::NamedBindings);
        let namespace = bindings != 0 && self.kind(bindings) == k::NAMESPACE_IMPORT;
        // AMD is given the module, by the name it would have been declared with.
        let amd = self.options.module == AMD;
        let mut require = if amd { 0 } else { self.require(n) };
        let mut helper = 0;
        if self.options.es_module_interop {
            // Both the default and other names need the whole namespace.
            let elements = if bindings != 0 && !namespace { self.elements(bindings, F::Elements) } else { Vec::new() };
            let defaults = elements
                .iter()
                .filter(|&&e| {
                    let property = self.child(e, F::PropertyName);
                    let name = if property != 0 { property } else { self.child(e, F::Name) };
                    self.text(name) == units("default")
                })
                .count();
            let others = elements.len() - defaults;
            if namespace || defaults > 0 && others > 0 || others > 0 && default != 0 {
                helper = 1;
            } else if default != 0 || defaults > 0 {
                helper = 2;
            }
        }
        let parameter = if namespace && default == 0 { self.text(self.child(bindings, F::Name)) } else { self.module_name(n) };
        if self.options.module != COMMONJS {
            let name = self.f.identifier(&parameter);
            self.depend(n, Some(name));
        }
        if amd {
            require = self.f.identifier(&parameter);
        }
        require = match helper {
            1 => self.import_star(require),
            2 => self.import_default(require),
            _ => require,
        };
        let mut variables = Vec::new();
        if amd {
            if helper != 0 {
                let target = self.f.identifier(&parameter);
                let assignment = self.assign(target, require);
                let statement = self.statement(assignment);
                self.assignments.push(statement);
            }
        } else {
            variables.push(self.declaration(&parameter, require));
        }
        if namespace && default != 0 {
            let name = self.text(self.child(bindings, F::Name));
            let value = self.f.identifier(&parameter);
            variables.push(self.declaration(&name, value));
        }
        if !variables.is_empty() {
            // AMD places the one declaration it writes, not the statement, at the import.
            if amd {
                self.f.range_of(variables[0], n);
                self.f.set_original(variables[0], n);
            }
            let statement = self.declarations(variables, true);
            if !amd {
                self.f.range_of(statement, n);
                self.f.set_original(statement, n);
            }
            out.push(statement);
        }

        // The exports of what is imported.
        if self.export_equals != 0 {
            return;
        }
        let mut seen = HashSet::default();
        if default != 0 {
            let text = self.text(default);
            self.exports_of(&text, default, &mut seen, false, out);
        }
        if namespace {
            let name = self.child(bindings, F::Name);
            let text = self.text(name);
            self.exports_of(&text, name, &mut seen, false, out);
        } else if bindings != 0 {
            for element in self.elements(bindings, F::Elements) {
                let name = self.child(element, F::Name);
                let text = self.text(name);
                self.exports_of(&text, name, &mut seen, true, out);
            }
        }
    }

    fn import_equals(&mut self, n: NodeId, out: &mut Vec<NodeId>) {
        let name = self.child(n, F::Name);
        if self.options.module != COMMONJS {
            let text = self.text(name);
            let parameter = self.f.identifier(&text);
            self.depend(n, Some(parameter));
        }
        let amd = self.options.module == AMD;
        let require = if amd {
            let text = self.text(name);
            self.f.identifier(&text)
        } else {
            self.require(n)
        };
        if self.has_modifier(n, k::EXPORT_KEYWORD) {
            // The member is named by a clone, which is not mapped.
            let exports = self.identifier("exports");
            let target = self.access(exports, name);
            let value = self.assign(target, require);
            let statement = self.statement(value);
            self.f.range_of(statement, n);
            self.f.set_original(statement, n);
            out.push(statement);
        } else if !amd {
            let text = self.text(name);
            let declaration = self.declaration(&text, require);
            let statement = self.declarations(vec![declaration], true);
            self.f.range_of(statement, n);
            self.f.set_original(statement, n);
            out.push(statement);
        }
        if self.export_equals == 0 {
            let text = self.text(name);
            self.exports_of(&text, 0, &mut HashSet::default(), false, out);
        }
    }

    fn export_declaration(&mut self, n: NodeId, out: &mut Vec<NodeId>) {
        if self.child(n, F::ModuleSpecifier) == 0 {
            return;
        }
        let clause = self.child(n, F::ExportClause);
        let amd = self.options.module == AMD;
        // UMD names no parameters, so makes no names for them.
        if self.options.module == UMD {
            self.depend(n, None);
        }
        if amd {
            let parameter = if clause != 0 && self.kind(clause) == k::NAMESPACE_EXPORT {
                let name = self.child(clause, F::Name);
                let text = self.text(name);
                if text == units("default") || self.kind(name) == k::STRING_LITERAL { self.module_name(n) } else { text }
            } else {
                self.module_name(n)
            };
            let parameter = self.f.identifier(&parameter);
            self.depend(n, Some(parameter));
        }
        if clause != 0 && self.kind(clause) == k::NAMED_EXPORTS {
            let generated = self.module_name(n);
            if !amd {
                let require = self.require(n);
                let declaration = self.declaration(&generated, require);
                let statement = self.declarations(vec![declaration], false);
                self.f.range_of(statement, n);
                self.f.set_original(statement, n);
                out.push(statement);
            }
            for specifier in self.elements(clause, F::Elements) {
                let property = self.child(specifier, F::PropertyName);
                let exported = self.child(specifier, F::Name);
                let name = if property != 0 { property } else { exported };
                let mut target = self.f.identifier(&generated);
                if self.options.es_module_interop && self.text(name) == units("default") {
                    target = self.import_default(target);
                }
                // The name read is the one of the source, and is mapped to it.
                let value = if self.kind(name) == k::IDENTIFIER {
                    self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, target), (F::Name, name)])
                } else {
                    self.access(target, name)
                };
                let expression = self.export_expression(exported, value, true);
                let statement = self.statement(expression);
                self.f.range_of(statement, specifier);
                self.f.set_original(statement, specifier);
                out.push(statement);
            }
        } else if clause != 0 {
            let name = self.child(clause, F::Name);
            let mut value = if amd {
                let text = self.text(name);
                let parameter = if text == units("default") || self.kind(name) == k::STRING_LITERAL { self.module_name(n) } else { text };
                self.f.identifier(&parameter)
            } else {
                self.require(n)
            };
            if self.options.es_module_interop {
                value = self.import_star(value);
            }
            let expression = self.export_expression(name, value, false);
            let statement = self.statement(expression);
            self.f.range_of(statement, n);
            self.f.set_original(statement, n);
            out.push(statement);
        } else {
            self.f.helper(h::CREATE_BINDING_PRIORITY, h::CREATE_BINDING);
            self.f.helper(h::EXPORT_STAR_PRIORITY, h::EXPORT_STAR);
            let require = if amd {
                let generated = self.module_name(n);
                self.f.identifier(&generated)
            } else {
                self.require(n)
            };
            let exports = self.identifier("exports");
            let call = self.call_helper("__exportStar", vec![require, exports]);
            let statement = self.statement(call);
            self.f.range_of(statement, n);
            self.f.set_original(statement, n);
            out.push(statement);
        }
    }

    // ---- nested statements -------------------------------------------------------------------

    /// `topLevelNestedVisitor`: a statement of the file or of one of its blocks and loops, whose
    /// variables are still the file's.
    fn nested_statement(&mut self, n: NodeId, at_file: bool, out: &mut Vec<NodeId>) {
        match self.kind(n) {
            k::VARIABLE_STATEMENT | k::FUNCTION_DECLARATION | k::CLASS_DECLARATION | k::FOR_STATEMENT | k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT
                if self.is_system() =>
            {
                self.system_statement(n, at_file, out)
            }
            k::VARIABLE_STATEMENT => self.variable_statement(n, out),
            k::FUNCTION_DECLARATION => {
                let new = self.function_declaration(n);
                out.push(new);
            }
            k::CLASS_DECLARATION => {
                let mut new = visit_each_child(self, n);
                if self.has_modifier(n, k::EXPORT_KEYWORD) {
                    new = self.without_export(new, n);
                }
                out.push(new);
                self.exports_of_hoisted(n, out);
            }
            k::FOR_STATEMENT => self.for_statement(n, out),
            k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT => self.for_each_statement(n, out),
            k::DO_STATEMENT | k::WHILE_STATEMENT | k::LABELED_STATEMENT | k::WITH_STATEMENT => {
                let mut new = self.lifted_field(n, F::Statement);
                let expression = self.child(n, F::Expression);
                if expression != 0 {
                    let expression = self.one(expression);
                    new = self.f.update(new, &[(F::Expression, expression)]);
                }
                out.push(new);
            }
            k::IF_STATEMENT => {
                let expression = self.child(n, F::Expression);
                let expression = self.one(expression);
                let new = self.f.update(n, &[(F::Expression, expression)]);
                let new = self.lifted_field(new, F::ThenStatement);
                out.push(self.lifted_field(new, F::ElseStatement));
            }
            k::SWITCH_STATEMENT => {
                let expression = self.child(n, F::Expression);
                let expression = self.one(expression);
                let block = self.child(n, F::CaseBlock);
                let old = self.elements(block, F::Clauses);
                let mut clauses = Vec::new();
                for &clause in &old {
                    let mut new = self.statement_list(clause, false);
                    let label = self.child(clause, F::Expression);
                    if label != 0 {
                        let label = self.one(label);
                        new = self.f.update(new, &[(F::Expression, label)]);
                    }
                    clauses.push(new);
                }
                let block = if clauses == old {
                    block
                } else {
                    let list = self.f.tree.list(block, F::Clauses).map_or((-1, -1), |l| (l.pos, l.end));
                    let slot = self.f.list_at(clauses, list.0, list.1);
                    self.f.update(block, &[(F::Clauses, slot)])
                };
                out.push(self.f.update(n, &[(F::Expression, expression), (F::CaseBlock, block)]));
            }
            k::TRY_STATEMENT => {
                let mut new = n;
                for field in [F::TryBlock, F::CatchClause, F::FinallyBlock] {
                    let child = self.child(n, field);
                    if child == 0 {
                        continue;
                    }
                    let value = if field == F::CatchClause {
                        let block = self.child(child, F::Block);
                        let block = self.statement_list(block, false);
                        self.f.update(child, &[(F::Block, block)])
                    } else {
                        self.statement_list(child, false)
                    };
                    new = self.f.update(new, &[(field, value)]);
                }
                out.push(new);
            }
            k::BLOCK => out.push(self.statement_list(n, false)),
            _ => {
                let new = self.one(n);
                if new != 0 {
                    out.push(new);
                }
            }
        }
    }


    /// `liftToBlock`
    fn lifted(&mut self, n: NodeId) -> Option<NodeId> {
        let mut out = Vec::new();
        self.nested_statement(n, false, &mut out);
        match out.len() {
            0 => None,
            1 => Some(out[0]),
            _ => Some(self.block(out, false)),
        }
    }

    fn lifted_field(&mut self, n: NodeId, field: F) -> NodeId {
        let child = self.child(n, field);
        if child == 0 {
            return n;
        }
        let new = match self.lifted(child) {
            Some(new) => new,
            None if field == F::ElseStatement => 0,
            None if self.kind(n) == k::LABELED_STATEMENT => {
                let name = self.identifier("");
                self.statement(name)
            }
            None => self.block(Vec::new(), false),
        };
        self.f.update(n, &[(field, new)])
    }

    fn statement_list(&mut self, n: NodeId, at_file: bool) -> NodeId {
        let old = self.elements(n, F::Statements);
        let mut new = Vec::new();
        for &statement in &old {
            self.nested_statement(statement, at_file, &mut new);
        }
        if new == old {
            return n;
        }
        let list = self.f.tree.list(n, F::Statements).map_or((-1, -1), |l| (l.pos, l.end));
        let slot = self.f.list_at(new, list.0, list.1);
        self.f.update(n, &[(F::Statements, slot)])
    }

    /// The exports of the names a list of declarations binds. A declaration without a value is
    /// exported only as the binding of a `for`-`in` or `for`-`of`.
    fn exports_of_list(&mut self, list: NodeId, each: bool, out: &mut Vec<NodeId>) {
        if self.export_equals != 0 || self.specifiers.is_empty() || self.f.tree.flags(list) & flags::BLOCK_SCOPED != 0 {
            return;
        }
        for declaration in self.elements(list, F::Declarations) {
            let name = self.child(declaration, F::Name);
            if self.kind(name) != k::IDENTIFIER {
                self.exports_of_pattern(name, out);
            } else if each || self.child(declaration, F::Initializer) != 0 {
                let text = self.text(name);
                let location = if self.parsed_node(name) { name } else { 0 };
                self.exports_of(&text, location, &mut HashSet::default(), false, out);
            }
        }
    }

    /// The parts of a `for` other than its body.
    fn for_head(&mut self, n: NodeId) -> NodeId {
        let mut new = n;
        for (field, discarded) in [(F::Initializer, true), (F::Condition, false), (F::Incrementor, true), (F::Expression, false)] {
            if self.child(n, field) != 0 {
                new = self.expression_field(new, field, discarded);
            }
        }
        new
    }

    /// `visitForStatement`: exported variables of the initializer are declared before the loop.
    fn for_statement(&mut self, n: NodeId, out: &mut Vec<NodeId>) {
        let initializer = self.child(n, F::Initializer);
        let mut exports = Vec::new();
        if initializer != 0 && self.kind(initializer) == k::VARIABLE_DECLARATION_LIST {
            self.exports_of_list(initializer, false, &mut exports);
        }
        let mut new = self.for_head(n);
        if !exports.is_empty() {
            let list = self.child(new, F::Initializer);
            out.push(self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, list)]));
            out.append(&mut exports);
            new = self.f.update(new, &[(F::Initializer, 0)]);
        }
        out.push(self.lifted_field(new, F::Statement));
    }

    /// `visitForInStatement` and `visitForOfStatement`: exported bindings are exported at the
    /// top of the body.
    fn for_each_statement(&mut self, n: NodeId, out: &mut Vec<NodeId>) {
        let initializer = self.child(n, F::Initializer);
        let mut exports = Vec::new();
        if self.kind(initializer) == k::VARIABLE_DECLARATION_LIST {
            self.exports_of_list(initializer, true, &mut exports);
        }
        let new = self.for_head(n);
        let mut new = self.lifted_field(new, F::Statement);
        if !exports.is_empty() {
            let body = self.child(new, F::Statement);
            let body = if self.kind(body) == k::BLOCK {
                exports.extend(self.elements(body, F::Statements));
                // A list of its own, which has no place in the source.
                let slot = self.f.list(exports);
                self.f.update(body, &[(F::Statements, slot)])
            } else {
                exports.push(body);
                self.block(exports, true)
            };
            new = self.f.update(new, &[(F::Statement, body)]);
        }
        out.push(new);
    }

    // ---- expressions -------------------------------------------------------------------------

    /// The names an assignment to `name` must also assign in `exports`.
    fn exports_assigned(&mut self, name: NodeId) -> Vec<NodeId> {
        if let Some(names) = self.f.exported_locals.get(&name) {
            let mut names = names.clone();
            for &specifier in self.specifiers.get(self.f.tree.text(name)).into_iter().flatten() {
                let exported = self.f.tree.child(specifier, F::Name);
                if !names.iter().any(|&other| self.f.tree.text(other) == self.f.tree.text(exported)) {
                    names.push(exported);
                }
            }
            return names;
        }
        let name = self.source_of(name);
        if !self.parsed_node(name) {
            return Vec::new();
        }
        let text = self.text(name);
        let import = self.resolver.referenced_import(name, &text);
        let declaration = if import != 0 { import } else { self.resolver.referenced_value_declaration(name) };
        if declaration == 0 {
            return Vec::new();
        }
        let exported = self.resolver.referenced_export_container(name) == self.parsed.root;
        if exported && !self.is_system() {
            return Vec::new();
        }
        let mut names = Vec::new();
        if exported {
            names.push(self.parsed.child(declaration, F::Name));
        }
        names.extend(self.bindings.get(&declaration).into_iter().flatten().copied());
        names
    }

    /// What a use of a name is written as, where not as itself.
    fn substitution(&mut self, n: NodeId) -> Option<NodeId> {
        if self.kind(n) != k::IDENTIFIER {
            return None;
        }
        if let Some(&specifier) = self.f.generated_imports.get(&n) {
            return Some(self.imported_member(specifier, n));
        }
        let location = if self.parsed_node(n) {
            // The emitter substitutes what it writes as an expression, which an export
            // assignment's is too.
            if !u::is_expression_node(self.parsed, n)
                && self.parsed.kind(self.parsed.node(n).parent) != k::EXPORT_ASSIGNMENT
                && !(self.parsed.kind(self.parsed.node(n).parent) == k::SHORTHAND_PROPERTY_ASSIGNMENT
                    && self.parsed.child(self.parsed.node(n).parent, F::Name) == n)
            {
                return None;
            }
            n
        } else {
            *self.f.reference_locations.get(&n)?
        };
        let text = self.text(n);
        // A System module declares what it exports, and reads it by name.
        if !self.is_system() && self.resolver.referenced_export_container(location) == self.parsed.root {
            let exports = self.identifier("exports");
            let access = self.access(exports, n);
            self.f.range_of(access, n);
            return Some(access);
        }
        let declaration = self.resolver.referenced_import(location, &text);
        if declaration == 0 {
            return None;
        }
        match self.parsed.kind(declaration) {
            k::IMPORT_CLAUSE => {
                let module = self.module_name(self.parsed.node(declaration).parent);
                let object = self.f.identifier(&module);
                let name = self.identifier("default");
                let access = self.access(object, name);
                self.f.range_of(access, n);
                Some(access)
            }
            k::IMPORT_SPECIFIER => Some(self.imported_member(declaration, n)),
            _ => None,
        }
    }

    fn imported_member(&mut self, specifier: NodeId, at: NodeId) -> NodeId {
        // The specifier's import declaration: named imports, clause, declaration.
        let named = self.f.tree.node(specifier).parent;
        let clause = self.f.tree.node(named).parent;
        let declaration = self.f.tree.node(clause).parent;
        let module = self.module_name(declaration);
        let object = self.f.identifier(&module);
        let property = self.child(specifier, F::PropertyName);
        let name = if property != 0 { property } else { self.child(specifier, F::Name) };
        let access = self.access(object, name);
        self.f.range_of(access, at);
        access
    }

    /// `(0, m_1.f)`, which calls without `m_1` as `this`.
    fn indirect(&mut self, callee: NodeId) -> NodeId {
        let zero = self.f.number("0");
        let comma = self.binary(zero, k::COMMA_TOKEN, callee);
        self.f.make(k::PARENTHESIZED_EXPRESSION, &[(F::Expression, comma)])
    }

    fn expression_like(&mut self, n: NodeId, discarded: bool) -> Visited {
        let kind = self.kind(n);
        match kind {
            k::META_PROPERTY if self.is_system() && self.f.tree.node(n).aux == u32::from(k::IMPORT_KEYWORD) => {
                let name = self.context.clone();
                let context = self.f.identifier(&name);
                let meta = self.identifier("meta");
                Visited::One(self.access(context, meta))
            }
            k::IDENTIFIER => {
                if let Some(access) = self.substitution(n) {
                    self.substitutions.insert(n, access);
                }
                Visited::One(n)
            }
            k::SHORTHAND_PROPERTY_ASSIGNMENT => {
                let name = self.child(n, F::Name);
                let initializer = self.child(n, F::ObjectAssignmentInitializer);
                let initializer = self.one(initializer);
                let Some(access) = self.substitution(name) else {
                    return Visited::One(self.f.update(n, &[(F::ObjectAssignmentInitializer, initializer)]));
                };
                // A System module names the property by a clone, and reads an import unmapped.
                let name = if self.is_system() {
                    self.f.set_range(access, u32::MAX, u32::MAX);
                    self.f.clone_node(name)
                } else {
                    name
                };
                let value = if initializer != 0 { self.assign(access, initializer) } else { access };
                let property = self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, name), (F::Initializer, value)]);
                self.f.range_of(property, n);
                Visited::One(property)
            }
            k::CALL_EXPRESSION | k::TAGGED_TEMPLATE_EXPRESSION => {
                let field = if kind == k::CALL_EXPRESSION { F::Expression } else { F::Tag };
                let callee = self.child(n, field);
                // The Node formats and `preserve` leave `import()` as it is.
                // With no module system, a target that has `import()` keeps it.
                let kept = self.options.module_option == 0 && self.options.target >= 7;
                if self.kind(callee) == k::IMPORT_KEYWORD && !kept && !matches!(self.options.module_option, 100..=199 | 200) {
                    return Visited::One(self.import_call(n));
                }
                if self.kind(callee) == k::IDENTIFIER {
                    if let Some(access) = self.substitution(callee).filter(|_| !self.is_system()) {
                        let callee = self.indirect(access);
                        let new = visit_each_child_except(self, n, field);
                        return Visited::One(self.f.update(new, &[(field, callee)]));
                    }
                }
                Visited::One(visit_each_child(self, n))
            }
            k::BINARY_EXPRESSION => {
                let operator = self.kind(self.child(n, F::OperatorToken));
                let left = self.child(n, F::Left);
                if u::is_assignment_operator(operator) {
                    if matches!(self.kind(left), k::OBJECT_LITERAL_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION)
                        && operator == k::EQUALS_TOKEN
                        && self.pattern_assigns_export(left)
                    {
                        return Visited::One(self.flatten_assignment(n, true, !discarded));
                    }
                    if self.kind(left) == k::IDENTIFIER {
                        let names = self.exports_assigned(left);
                        let new = visit_each_child(self, n);
                        let mut value = new;
                        for name in names {
                            value = self.export_expression(name, value, false);
                            if !self.is_system() {
                                self.f.range_of(value, n);
                            }
                        }
                        return Visited::One(value);
                    }
                }
                Visited::One(visit_each_child(self, n))
            }
            k::PREFIX_UNARY_EXPRESSION | k::POSTFIX_UNARY_EXPRESSION => {
                let operator = self.f.tree.node(n).aux as u16;
                let operand = self.child(n, F::Operand);
                if matches!(operator, k::PLUS_PLUS_TOKEN | k::MINUS_MINUS_TOKEN) && self.kind(operand) == k::IDENTIFIER {
                    let names = self.exports_assigned(operand);
                    if !names.is_empty() {
                        let mut expression = visit_each_child(self, n);
                        let mut temporary = None;
                        if kind == k::POSTFIX_UNARY_EXPRESSION {
                            if !discarded {
                                let name = self.variable();
                                expression = self.assign(name, expression);
                                self.f.range_of(expression, n);
                                temporary = Some(name);
                            }
                            let text = self.text(operand);
                            let again = self.f.identifier(&text);
                            expression = self.binary(expression, k::COMMA_TOKEN, again);
                            self.f.range_of(expression, n);
                        }
                        for name in names {
                            expression = self.export_expression(name, expression, false);
                            if !self.is_system() {
                                self.f.range_of(expression, n);
                            }
                        }
                        if let Some(name) = temporary {
                            expression = self.binary(expression, k::COMMA_TOKEN, name);
                            self.f.range_of(expression, n);
                        }
                        return Visited::One(expression);
                    }
                }
                Visited::One(visit_each_child(self, n))
            }
            k::EXPRESSION_STATEMENT => Visited::One(self.expression_field(n, F::Expression, true)),
            k::PARENTHESIZED_EXPRESSION | k::PARTIALLY_EMITTED_EXPRESSION => Visited::One(self.expression_field(n, F::Expression, discarded)),
            k::FOR_STATEMENT => {
                let mut new = n;
                for field in [F::Initializer, F::Incrementor] {
                    let child = self.child(n, field);
                    if child != 0 && self.kind(child) != k::VARIABLE_DECLARATION_LIST {
                        new = self.expression_field(new, field, true);
                    }
                }
                Visited::One(visit_each_child(self, new))
            }
            _ if u::is_function_like_kind(kind) && self.child(n, F::Body) != 0 => Visited::One(self.function_scope(n)),
            _ => Visited::One(visit_each_child(self, n)),
        }
    }

    /// A function of the file itself. TypeScript visits an exported one without opening a scope
    /// for it, so that its temporaries are declared by the file.
    fn function_declaration(&mut self, n: NodeId) -> NodeId {
        if !self.has_modifier(n, k::EXPORT_KEYWORD) {
            return self.one(n);
        }
        let new = visit_each_child(self, n);
        self.without_export(new, n)
    }

    /// The node with one of its expressions visited, its value read or not.
    fn expression_field(&mut self, n: NodeId, field: F, discarded: bool) -> NodeId {
        let expression = self.child(n, field);
        let new = match self.expression_like(expression, discarded) {
            Visited::One(e) => e,
            _ => expression,
        };
        self.f.update(n, &[(field, new)])
    }

    /// A function, whose temporaries are its own.
    fn function_scope(&mut self, n: NodeId) -> NodeId {
        // A computed name is read where the member stands.
        let name = self.child(n, F::Name);
        let computed = name != 0 && self.kind(name) == k::COMPUTED_PROPERTY_NAME;
        let n = if computed {
            let name = self.one(name);
            self.f.update(n, &[(F::Name, name)])
        } else {
            n
        };
        let outer = std::mem::take(&mut self.hoisted);
        let mut new = if computed { visit_each_child_except(self, n, F::Name) } else { visit_each_child(self, n) };
        let hoisted = std::mem::replace(&mut self.hoisted, outer);
        if !hoisted.is_empty() {
            let mut body = self.child(new, F::Body);
            if self.kind(body) != k::BLOCK {
                body = self.f.return_block(body);
            }
            let statements = self.elements(body, F::Statements);
            let statements = self.f.declare_variables(statements, hoisted);
            let list = self.f.tree.list(body, F::Statements).map_or((-1, -1), |l| (l.pos, l.end));
            let slot = self.f.list_at(statements, list.0, list.1);
            let body = self.f.update(body, &[(F::Statements, slot)]);
            new = self.f.update(new, &[(F::Body, body)]);
        }
        new
    }

    /// `import("m")` as `Promise.resolve().then(() => require("m"))`.
    fn import_call(&mut self, n: NodeId) -> NodeId {
        let written = self.elements(n, F::Arguments).first().copied().unwrap_or(0);
        let mut argument = self.one(written);
        // A module that goes by another name than the one written is asked for by it.
        if written != 0 && self.kind(written) == k::STRING_LITERAL && (written as usize) < self.parsed.nodes.len() {
            if let Some(name) = self.resolver.external_module_name(written) {
                if self.kind(argument) != k::STRING_LITERAL || self.f.tree.text(argument) != name.as_slice() {
                    argument = self.f.string(&name);
                }
            }
        }
        // Whether the functions written for it read the `this` of where it stands.
        let lexical_this = self.options.target < 2 && self.reads_this(n);
        self.lexical_this = lexical_this;
        match self.options.module {
            SYSTEM => {
                let name = self.context.clone();
                let context = self.f.identifier(&name);
                let import = self.identifier("import");
                let callee = self.access(context, import);
                return self.call(callee, if argument == 0 { Vec::new() } else { vec![argument] });
            }
            AMD => return self.asynchronous_require(argument),
            UMD => {
                // Both forms read the argument.
                self.sync_require = true;
                let copiable = argument == 0
                    || matches!(self.kind(argument), k::IDENTIFIER | k::STRING_LITERAL | k::NUMERIC_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL);
                let (argument, assignment) = if copiable {
                    (argument, None)
                } else {
                    let name = self.variable();
                    (name, Some(self.assign(name, argument)))
                };
                let condition = self.identifier("__syncRequire");
                let when_true = self.resolved_require(argument, assignment.is_some());
                let again = if argument != 0 && assignment.is_none() {
                    let again = self.f.clone_node(argument);
                    // A string is written as the source has it, and neither copy is mapped there.
                    if self.kind(argument) == k::STRING_LITERAL {
                        self.f.range_of(again, argument);
                        self.f.tree.node_mut(again).parent = self.f.tree.node(argument).parent;
                        self.f.add_emit_flags(again, ef::NO_COMMENTS | ef::NO_LEADING_SOURCE_MAP | ef::NO_TRAILING_SOURCE_MAP);
                    } else {
                        self.f.range_of(again, argument);
                        self.f.add_emit_flags(again, ef::NO_COMMENTS);
                    }
                    again
                } else {
                    argument
                };
                let when_false = self.asynchronous_require(again);
                let question = self.f.token(k::QUESTION_TOKEN);
                let colon = self.f.token(k::COLON_TOKEN);
                let choice = self.f.make(k::CONDITIONAL_EXPRESSION, &[(F::Condition, condition), (F::QuestionToken, question), (F::WhenTrue, when_true), (F::ColonToken, colon), (F::WhenFalse, when_false)]);
                return match assignment {
                    Some(assignment) => self.binary(assignment, k::COMMA_TOKEN, choice),
                    None => choice,
                };
            }
            _ => {}
        }
        self.resolved_require(argument, false)
    }

    /// `new Promise((resolve_1, reject_1) => { require([m], resolve_1, reject_1); })`
    fn asynchronous_require(&mut self, argument: NodeId) -> NodeId {
        let resolve = self.unique("resolve");
        let reject = self.unique("reject");
        let names = [self.f.identifier(&resolve), self.f.identifier(&reject)];
        let parameters: Vec<NodeId> = names.iter().map(|&name| self.f.make(k::PARAMETER, &[(F::Name, name)])).collect();
        let parameters = self.f.list(parameters);
        let elements = if argument == 0 { Vec::new() } else { vec![argument] };
        let elements = self.f.list(elements);
        let array = self.f.make(k::ARRAY_LITERAL_EXPRESSION, &[(F::Elements, elements)]);
        let resolve = self.f.identifier(&resolve);
        let reject = self.f.identifier(&reject);
        let call = self.helper_call("require", vec![array, resolve, reject]);
        let statement = self.statement(call);
        let statements = self.f.list(vec![statement]);
        let body = self.f.make(k::BLOCK, &[(F::Statements, statements)]);
        let function = self.executor(parameters, body);
        let class = self.identifier("Promise");
        let arguments = self.f.list(vec![function]);
        let promise = self.f.make(k::NEW_EXPRESSION, &[(F::Expression, class), (F::Arguments, arguments)]);
        if !self.options.es_module_interop {
            return promise;
        }
        self.f.helper(h::CREATE_BINDING_PRIORITY, h::CREATE_BINDING);
        self.f.helper(h::SET_MODULE_DEFAULT_PRIORITY, h::SET_MODULE_DEFAULT);
        self.f.helper(h::IMPORT_STAR_PRIORITY, h::IMPORT_STAR);
        let name = self.identifier("then");
        let then = self.access(promise, name);
        let star = self.f.helper_name("__importStar");
        self.call(then, vec![star])
    }

    /// An arrow, or a `function` before there are arrows.
    fn executor(&mut self, parameters: u32, body: NodeId) -> NodeId {
        if self.options.target >= 2 {
            let arrow = self.f.token(k::EQUALS_GREATER_THAN_TOKEN);
            return self.f.make(k::ARROW_FUNCTION, &[(F::Parameters, parameters), (F::EqualsGreaterThanToken, arrow), (F::Body, body)]);
        }
        let function = self.f.make(k::FUNCTION_EXPRESSION, &[(F::Parameters, parameters), (F::Body, body)]);
        if self.lexical_this {
            self.f.add_emit_flags(function, ef::CAPTURES_THIS);
        }
        function
    }

    fn reads_this(&self, n: NodeId) -> bool {
        match self.f.tree.kind(n) {
            k::THIS_KEYWORD => true,
            k::FUNCTION_EXPRESSION | k::FUNCTION_DECLARATION => false,
            _ => self.f.tree.for_each_child(n, &mut |c| self.reads_this(c)),
        }
    }

    /// `Promise.resolve().then(() => require(m))`. An argument that has to be read at once goes
    /// through a template: ``Promise.resolve(`${m}`).then(s => require(s))``.
    fn resolved_require(&mut self, argument: NodeId, inlineable: bool) -> NodeId {
        let now = argument != 0
            && !inlineable
            && !matches!(
                self.kind(argument),
                k::STRING_LITERAL | k::NUMERIC_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::TRUE_KEYWORD | k::FALSE_KEYWORD | k::NULL_KEYWORD | k::THIS_KEYWORD
            );
        let read = if now {
            let head = self.f.token(k::TEMPLATE_HEAD);
            let tail = self.f.token(k::TEMPLATE_TAIL);
            let span = self.f.make(k::TEMPLATE_SPAN, &[(F::Expression, argument), (F::Literal, tail)]);
            let spans = self.f.list(vec![span]);
            if self.options.target < 2 {
                let empty = self.f.string(&[]);
                let name = self.identifier("concat");
                let concat = self.access(empty, name);
                vec![self.call(concat, vec![argument])]
            } else {
                vec![self.f.make(k::TEMPLATE_EXPRESSION, &[(F::Head, head), (F::TemplateSpans, spans)])]
            }
        } else {
            Vec::new()
        };
        let promise = self.method("Promise", "resolve", read);
        let arguments = if argument == 0 { Vec::new() } else if now { vec![self.identifier("s")] } else { vec![argument] };
        let parameters = if now {
            let name = self.identifier("s");
            vec![self.parameter(name)]
        } else {
            Vec::new()
        };
        let mut require = self.helper_call("require", arguments);
        if self.options.es_module_interop {
            require = self.import_star(require);
        }
        let parameters = self.f.list(parameters);
        let body = if self.options.target < 2 {
            let statement = self.f.make(k::RETURN_STATEMENT, &[(F::Expression, require)]);
            let statements = self.f.list(vec![statement]);
            self.f.make(k::BLOCK, &[(F::Statements, statements)])
        } else {
            require
        };
        let function = self.executor(parameters, body);
        let name = self.identifier("then");
        let then = self.access(promise, name);
        self.call(then, vec![function])
    }
}

/// `visit_each_child`, leaving one property as it is.
fn visit_each_child_except(v: &mut CommonJs<'_>, n: NodeId, skip: F) -> NodeId {
    let fields = ferroedit_ts_syntax::schema::slots(v.kind(n));
    let values = v.f.tree.slot_values(n).to_vec();
    let mut changes = Vec::new();
    for (&field, value) in fields.iter().zip(values) {
        if value == 0 || field == skip {
            continue;
        }
        let new = if value & ferroedit_ts_syntax::ast::LIST_BIT != 0 {
            crate::factory::visit_list(v, value, |v, n| v.visit(n))
        } else {
            v.one(value)
        };
        if new != value {
            changes.push((field, new));
        }
    }
    v.f.update(n, &changes)
}
