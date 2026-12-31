//! `transformJsx`: JSX written as calls, of the factory in the classic runtime and of
//! `jsx`/`jsxs`/`jsxDEV` in the automatic one.

use ferroedit_ts_syntax::ast::{bits, NodeId};
use ferroedit_ts_syntax::chars::{is_line_break, is_white_space_single_line, skip_trivia};
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::entities::ENTITIES;
use super::{Options, Resolver};
use crate::factory::{visit_each_child, Factory, Visited, Visitor};

const REACT_JSX_DEV: u32 = 5;

struct Jsx<'a> {
    f: &'a mut Factory,
    text: &'a [u16],
    resolver: &'a mut dyn Resolver,
    options: &'a Options,
    /// The names imported from each runtime module, with the local name of each.
    imports: Vec<(Vec<u16>, Vec<(&'static str, Vec<u16>, NodeId)>)>,
    /// `_jsxFileName`, once something needs it.
    file_name: Option<Vec<u16>>,
}

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub fn transform(f: &mut Factory, text: &[u16], resolver: &mut dyn Resolver, options: &Options) {
    if !matches!(options.jsx, 2 | 4 | 5) || f.tree.is_declaration_file {
        return;
    }
    let mut t = Jsx { f, text, resolver, options, imports: Vec::new(), file_name: None };
    let root = t.f.tree.root;
    let new = visit_each_child(&mut t, root);
    t.f.tree.root = new;
    t.add_imports(new);
}

impl Visitor for Jsx<'_> {
    fn factory(&mut self) -> &mut Factory {
        self.f
    }

    fn visit(&mut self, n: NodeId) -> Visited {
        match self.f.tree.kind(n) {
            k::JSX_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT => Visited::One(self.element(n, false)),
            k::JSX_FRAGMENT => Visited::One(self.fragment(n, false)),
            k::JSX_EXPRESSION => match self.jsx_expression(n) {
                Some(e) => Visited::One(e),
                None => Visited::Removed,
            },
            _ => Visited::One(visit_each_child(self, n)),
        }
    }
}

impl Jsx<'_> {
    fn kind(&self, n: NodeId) -> u16 {
        self.f.tree.kind(n)
    }

    fn child(&self, n: NodeId, field: F) -> NodeId {
        self.f.tree.child(n, field)
    }

    fn elements(&self, n: NodeId, field: F) -> Vec<NodeId> {
        self.f.tree.elements(n, field).to_vec()
    }

    fn expression(&mut self, n: NodeId) -> NodeId {
        match self.visit(n) {
            Visited::One(e) => e,
            Visited::Many(e) => e.first().copied().unwrap_or(0),
            Visited::Removed => 0,
        }
    }

    /// The expression of `{...}`, `None` where there is none.
    fn jsx_expression(&mut self, n: NodeId) -> Option<NodeId> {
        let expression = self.child(n, F::Expression);
        if expression == 0 {
            return None;
        }
        let expression = self.expression(expression);
        if self.child(n, F::DotDotDotToken) != 0 {
            return Some(self.f.make(k::SPREAD_ELEMENT, &[(F::Expression, expression)]));
        }
        Some(expression)
    }

    fn token(&mut self, kind: u16) -> NodeId {
        self.f.token(kind)
    }

    fn string(&mut self, text: &str) -> NodeId {
        self.f.string(&units(text))
    }

    fn boolean(&mut self, value: bool) -> NodeId {
        self.token(if value { k::TRUE_KEYWORD } else { k::FALSE_KEYWORD })
    }

    fn call(&mut self, callee: NodeId, arguments: Vec<NodeId>) -> NodeId {
        let arguments = self.f.list(arguments);
        self.f.make(k::CALL_EXPRESSION, &[(F::Expression, callee), (F::Arguments, arguments)])
    }

    fn object(&mut self, properties: Vec<NodeId>) -> NodeId {
        let properties = self.f.list(properties);
        self.f.make(k::OBJECT_LITERAL_EXPRESSION, &[(F::Properties, properties)])
    }

    fn property(&mut self, name: NodeId, value: NodeId) -> NodeId {
        self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, name), (F::Initializer, value)])
    }

    fn access(&mut self, object: NodeId, name: &[u16]) -> NodeId {
        let name = self.f.identifier(name);
        self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, object), (F::Name, name)])
    }

    /// A factory's name, whose first part is looked up where the element is.
    fn referenced(&mut self, names: &[Vec<u16>], location: NodeId) -> NodeId {
        let mut node = self.f.identifier(&names[0]);
        let location = self.f.original(location);
        self.f.reference_locations.insert(node, location);
        for name in &names[1..] {
            node = self.access(node, name);
        }
        node
    }

    fn start_on_new_line(&mut self, n: NodeId) {
        self.f.info(n).starts_on_new_line = Some(true);
    }

    /// A name that nothing in the file has.
    fn unique(&self, base: &str) -> Vec<u16> {
        let mut name = units(base);
        let mut i = 0;
        while self.f.tree.atoms.find(&name).is_some() {
            i += 1;
            name = units(&format!("{base}_{i}"));
        }
        name
    }

    /// The local name of an export of the runtime.
    fn imported(&mut self, name: &'static str) -> NodeId {
        let base = self.options.jsx_import.clone().unwrap_or_default();
        let source = if name == "createElement" {
            base
        } else {
            let runtime = if self.options.jsx == REACT_JSX_DEV { "/jsx-dev-runtime" } else { "/jsx-runtime" };
            [base, units(runtime)].concat()
        };
        let at = match self.imports.iter().position(|(s, _)| *s == source) {
            Some(at) => at,
            None => {
                self.imports.push((source, Vec::new()));
                self.imports.len() - 1
            }
        };
        if let Some((_, _, specifier)) = self.imports[at].1.iter().find(|(n, _, _)| *n == name) {
            let specifier = *specifier;
            return self.local_of(specifier);
        }
        // `_name`, or the first free `_name_1` where the file has that already.
        let local = self.unique(&format!("_{name}"));
        let property = self.f.identifier(&units(name));
        let local_name = self.f.identifier(&local);
        let specifier = self.f.make(k::IMPORT_SPECIFIER, &[(F::PropertyName, property), (F::Name, local_name)]);
        self.imports[at].1.push((name, local, specifier));
        self.local_of(specifier)
    }

    fn local_of(&mut self, specifier: NodeId) -> NodeId {
        let name = self.child(specifier, F::Name);
        let text = self.f.tree.text(name).to_vec();
        let reference = self.f.identifier(&text);
        self.f.generated_imports.insert(reference, specifier);
        reference
    }

    fn is_semantic_child(&self, n: NodeId) -> bool {
        match self.kind(n) {
            k::JSX_EXPRESSION => self.child(n, F::Expression) != 0,
            k::JSX_TEXT => self.f.tree.node(n).bits & bits::ONLY_TRIVIA_WHITE_SPACES == 0,
            _ => true,
        }
    }

    fn child_expression(&mut self, n: NodeId) -> Option<NodeId> {
        match self.kind(n) {
            k::JSX_TEXT => {
                let text = fixup_whitespace(self.f.tree.text(n))?;
                Some(self.f.string(&text))
            }
            k::JSX_EXPRESSION => self.jsx_expression(n),
            k::JSX_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT => Some(self.element(n, true)),
            k::JSX_FRAGMENT => Some(self.fragment(n, true)),
            _ => None,
        }
    }

    fn child_expressions(&mut self, children: &[NodeId]) -> Vec<NodeId> {
        children.iter().filter_map(|&c| self.child_expression(c)).collect()
    }

    /// The `children` property of the automatic runtime.
    fn children_property(&mut self, children: &[NodeId]) -> Option<NodeId> {
        let semantic: Vec<NodeId> = children.iter().copied().filter(|&c| self.is_semantic_child(c)).collect();
        let value = if semantic.len() == 1 && !(self.kind(semantic[0]) == k::JSX_EXPRESSION && self.child(semantic[0], F::DotDotDotToken) != 0) {
            self.child_expression(semantic[0])?
        } else {
            let elements = self.child_expressions(children);
            if elements.is_empty() {
                return None;
            }
            let elements = self.f.list(elements);
            self.f.make(k::ARRAY_LITERAL_EXPRESSION, &[(F::Elements, elements)])
        };
        let name = self.f.identifier(&units("children"));
        Some(self.property(name, value))
    }

    fn tag_name(&mut self, opening: NodeId) -> NodeId {
        let tag = self.child(opening, F::TagName);
        match self.kind(tag) {
            k::IDENTIFIER => {
                let text = self.f.tree.text(tag).to_vec();
                if text.first().is_some_and(|&c| (u16::from(b'a')..=u16::from(b'z')).contains(&c)) || text.contains(&u16::from(b'-')) {
                    self.f.string(&text)
                } else {
                    tag
                }
            }
            k::JSX_NAMESPACED_NAME => {
                let text = ferroedit_ts_syntax::utilities::jsx_namespaced_name_text(&self.f.tree, tag);
                self.f.string(&text)
            }
            _ => tag,
        }
    }

    fn attribute_name(&mut self, attribute: NodeId) -> NodeId {
        let name = self.child(attribute, F::Name);
        if self.kind(name) == k::IDENTIFIER {
            let text = self.f.tree.text(name).to_vec();
            let plain = text.iter().enumerate().all(|(i, &c)| {
                let c = u8::try_from(c).unwrap_or(b'-');
                c.is_ascii_alphabetic() || c == b'_' || i > 0 && c.is_ascii_digit()
            });
            return if plain && !text.is_empty() { name } else { self.f.string(&text) };
        }
        let text = ferroedit_ts_syntax::utilities::jsx_namespaced_name_text(&self.f.tree, name);
        self.f.string(&text)
    }

    fn attribute_value(&mut self, initializer: NodeId) -> NodeId {
        if initializer == 0 {
            return self.boolean(true);
        }
        match self.kind(initializer) {
            k::STRING_LITERAL => {
                let node = self.f.tree.node(initializer);
                let (pos, end) = (node.pos as usize, node.end);
                let single = self.text.get(skip_trivia(self.text, pos)) != Some(&u16::from(b'"'));
                let text = decode_entities(self.f.tree.text(initializer));
                let literal = self.f.string(&text);
                self.f.set_range(literal, pos as u32, end);
                self.f.info(literal).single_quote = single;
                literal
            }
            k::JSX_EXPRESSION => {
                if self.child(initializer, F::Expression) == 0 {
                    return self.boolean(true);
                }
                let expression = self.child(initializer, F::Expression);
                self.expression(expression)
            }
            k::JSX_FRAGMENT => self.fragment(initializer, false),
            _ => self.element(initializer, false),
        }
    }

    fn has_proto(&self, object: NodeId) -> bool {
        self.f.tree.elements(object, F::Properties).iter().any(|&p| {
            self.kind(p) == k::PROPERTY_ASSIGNMENT && {
                let name = self.child(p, F::Name);
                matches!(self.kind(name), k::IDENTIFIER | k::STRING_LITERAL) && self.f.tree.text(name) == units("__proto__").as_slice()
            }
        })
    }

    /// An object of the attributes; before ES2018, where there are no spread properties, the
    /// objects and what is spread between them, assigned together.
    fn attribute_properties(&mut self, attributes: &[NodeId], children: Option<NodeId>) -> NodeId {
        let spreads = self.options.target >= 5;
        let mut expressions = Vec::new();
        let mut properties = Vec::new();
        for &attribute in attributes {
            if self.kind(attribute) == k::JSX_SPREAD_ATTRIBUTE {
                let expression = self.child(attribute, F::Expression);
                if self.kind(expression) == k::OBJECT_LITERAL_EXPRESSION && !self.has_proto(expression) {
                    for property in self.elements(expression, F::Properties) {
                        if !spreads && self.kind(property) == k::SPREAD_ASSIGNMENT {
                            if !properties.is_empty() {
                                expressions.push(self.object(std::mem::take(&mut properties)));
                            }
                            let spread = self.child(property, F::Expression);
                            expressions.push(self.expression(spread));
                            continue;
                        }
                        let property = self.expression(property);
                        properties.push(property);
                    }
                } else if spreads {
                    let expression = self.expression(expression);
                    properties.push(self.f.make(k::SPREAD_ASSIGNMENT, &[(F::Expression, expression)]));
                } else {
                    if !properties.is_empty() {
                        expressions.push(self.object(std::mem::take(&mut properties)));
                    }
                    expressions.push(self.expression(expression));
                }
                continue;
            }
            let name = self.attribute_name(attribute);
            let initializer = self.child(attribute, F::Initializer);
            let value = self.attribute_value(initializer);
            properties.push(self.property(name, value));
        }
        properties.extend(children);
        if spreads {
            return self.object(properties);
        }
        if !properties.is_empty() {
            expressions.push(self.object(properties));
        }
        if expressions.first().is_some_and(|&e| self.kind(e) != k::OBJECT_LITERAL_EXPRESSION) {
            let empty = self.object(Vec::new());
            expressions.insert(0, empty);
        }
        match expressions.len() {
            1 => expressions[0],
            _ => self.assign_call(expressions),
        }
    }

    /// `createAssignHelper`: `Object.assign`, or `__assign` before ES2015.
    fn assign_call(&mut self, arguments: Vec<NodeId>) -> NodeId {
        let callee = if self.options.target >= 2 {
            let object = self.f.identifier(&units("Object"));
            let name = self.f.identifier(&units("assign"));
            self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, object), (F::Name, name)])
        } else {
            self.f.helper(super::helpers::ASSIGN_PRIORITY, super::helpers::ASSIGN);
            self.f.helper_name("__assign")
        };
        let arguments = self.f.list(arguments);
        self.f.make(k::CALL_EXPRESSION, &[(F::Expression, callee), (F::Arguments, arguments)])
    }

    /// Whether a `key` follows a spread that could hold one, which only `createElement` can write.
    fn has_key_after_spread(&self, opening: NodeId) -> bool {
        let mut spread = false;
        let attributes = self.child(opening, F::Attributes);
        for &attribute in self.f.tree.elements(attributes, F::Properties) {
            if self.kind(attribute) == k::JSX_SPREAD_ATTRIBUTE {
                let e = self.child(attribute, F::Expression);
                let open = self.kind(e) != k::OBJECT_LITERAL_EXPRESSION
                    || self.f.tree.elements(e, F::Properties).iter().any(|&p| self.kind(p) == k::SPREAD_ASSIGNMENT);
                spread |= open;
            } else if spread && self.is_key(attribute) {
                return true;
            }
        }
        false
    }

    fn is_key(&self, attribute: NodeId) -> bool {
        if self.kind(attribute) != k::JSX_ATTRIBUTE {
            return false;
        }
        let name = self.child(attribute, F::Name);
        self.kind(name) == k::IDENTIFIER && self.f.tree.text(name) == units("key").as_slice()
    }

    fn element(&mut self, n: NodeId, is_child: bool) -> NodeId {
        let (opening, children) = if self.kind(n) == k::JSX_ELEMENT {
            (self.child(n, F::OpeningElement), self.elements(n, F::Children))
        } else {
            (n, Vec::new())
        };
        let attributes = self.child(opening, F::Attributes);
        let attributes = self.elements(attributes, F::Properties);
        let tag = self.tag_name(opening);
        let call = if self.options.jsx_import.is_some() && !self.has_key_after_spread(opening) {
            let children_property = if children.is_empty() { None } else { self.children_property(&children) };
            let key = attributes.iter().copied().find(|&a| self.is_key(a));
            let others: Vec<NodeId> = attributes.iter().copied().filter(|&a| Some(a) != key).collect();
            let props = if others.is_empty() {
                self.object(children_property.into_iter().collect())
            } else {
                self.attribute_properties(&others, children_property)
            };
            let key = key.map(|key| {
                let initializer = self.child(key, F::Initializer);
                self.attribute_value(initializer)
            });
            self.automatic_call(tag, props, key, &children, n)
        } else {
            let props = if attributes.is_empty() { self.token(k::NULL_KEYWORD) } else { self.attribute_properties(&attributes, None) };
            let callee = if self.options.jsx_import.is_none() {
                let entity = self.resolver.jsx_factory(self.f.original(opening));
                self.referenced(&entity, opening)
            } else {
                self.imported("createElement")
            };
            let children = self.child_expressions(&children);
            let mut arguments = vec![tag, props];
            if children.len() > 1 {
                for &child in &children {
                    self.start_on_new_line(child);
                }
            }
            arguments.extend(children);
            self.call(callee, arguments)
        };
        self.f.range_of(call, n);
        if is_child {
            self.start_on_new_line(call);
        }
        call
    }

    fn fragment(&mut self, n: NodeId, is_child: bool) -> NodeId {
        let children = self.elements(n, F::Children);
        let call = if self.options.jsx_import.is_some() {
            let children_property = if children.is_empty() { None } else { self.children_property(&children) };
            let props = self.object(children_property.into_iter().collect());
            let tag = self.imported("Fragment");
            self.automatic_call(tag, props, None, &children, n)
        } else {
            let tag = match self.resolver.jsx_fragment_factory() {
                Some(entity) => {
                    let opening = self.child(n, F::OpeningFragment);
                    self.referenced(&entity, opening)
                }
                None => {
                    let namespace = self.options.react_namespace.clone();
                    let opening = self.child(n, F::OpeningFragment);
                    self.referenced(&[namespace, units("Fragment")], opening)
                }
            };
            let expressions = self.child_expressions(&children);
            let root = self.f.original(self.f.tree.root);
            let factory = self.resolver.jsx_factory(root);
            let opening = self.child(n, F::OpeningFragment);
            let callee = self.referenced(&factory, opening);
            let null = self.token(k::NULL_KEYWORD);
            let mut arguments = vec![tag, null];
            if expressions.len() > 1 {
                for &child in &expressions {
                    self.start_on_new_line(child);
                }
            }
            arguments.extend(expressions);
            self.call(callee, arguments)
        };
        self.f.range_of(call, n);
        if is_child {
            self.start_on_new_line(call);
        }
        call
    }

    fn automatic_call(&mut self, tag: NodeId, props: NodeId, key: Option<NodeId>, children: &[NodeId], location: NodeId) -> NodeId {
        let semantic: Vec<NodeId> = children.iter().copied().filter(|&c| self.is_semantic_child(c)).collect();
        let is_static = semantic.len() > 1
            || semantic.first().is_some_and(|&c| self.kind(c) == k::JSX_EXPRESSION && self.child(c, F::DotDotDotToken) != 0);
        let mut arguments = vec![tag, props];
        let has_key = key.is_some();
        arguments.extend(key);
        if self.options.jsx == REACT_JSX_DEV {
            if !has_key {
                let zero = self.f.number("0");
                arguments.push(self.f.make(k::VOID_EXPRESSION, &[(F::Expression, zero)]));
            }
            arguments.push(self.boolean(is_static));
            let pos = self.f.tree.node(location).pos as usize;
            let (line, column) = line_and_column(self.text, pos);
            let file = match &self.file_name {
                Some(name) => name.clone(),
                None => {
                    let name = self.unique("_jsxFileName");
                    self.file_name = Some(name.clone());
                    name
                }
            };
            let mut properties = Vec::new();
            for (name, value) in [
                ("fileName", self.f.identifier(&file)),
                ("lineNumber", self.f.number(&(line + 1).to_string())),
                ("columnNumber", self.f.number(&(column + 1).to_string())),
            ] {
                let name = self.f.identifier(&units(name));
                properties.push(self.property(name, value));
            }
            arguments.push(self.object(properties));
            arguments.push(self.token(k::THIS_KEYWORD));
        }
        let callee = self.imported(if self.options.jsx == REACT_JSX_DEV {
            "jsxDEV"
        } else if is_static {
            "jsxs"
        } else {
            "jsx"
        });
        self.call(callee, arguments)
    }

    /// The file name of the development runtime, and the imports of the runtime, after the
    /// prologue.
    fn add_imports(&mut self, root: NodeId) {
        if self.file_name.is_none() && self.imports.is_empty() {
            return;
        }
        let mut statements = self.elements(root, F::Statements);
        let prologue = statements
            .iter()
            .take_while(|&&s| self.kind(s) == k::EXPRESSION_STATEMENT && self.kind(self.child(s, F::Expression)) == k::STRING_LITERAL)
            .count();
        if let Some(name) = self.file_name.take() {
            let local = self.f.identifier(&name);
            let value = self.f.string(&self.options.file_name);
            let declaration = self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, local), (F::Initializer, value)]);
            let declarations = self.f.list(vec![declaration]);
            let list = self.f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, declarations)]);
            self.f.tree.node_mut(list).flags |= ferroedit_ts_syntax::ast::flags::CONST;
            let statement = self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, list)]);
            statements.insert(prologue, statement);
        }
        let external = self.f.tree.external_module_indicator != 0;
        let common_js = self.options.common_js;
        for (source, names) in std::mem::take(&mut self.imports) {
            let statement = if external {
                let specifiers: Vec<NodeId> = names.iter().map(|n| n.2).collect();
                let elements = self.f.list(specifiers);
                let bindings = self.f.make(k::NAMED_IMPORTS, &[(F::Elements, elements)]);
                let clause = self.f.make(k::IMPORT_CLAUSE, &[(F::NamedBindings, bindings)]);
                let module = self.f.string(&source);
                let declaration = self.f.make(k::IMPORT_DECLARATION, &[(F::ImportClause, clause), (F::ModuleSpecifier, module)]);
                // The specifiers find their declaration by their parents.
                for (child, parent) in [(bindings, clause), (clause, declaration)] {
                    self.f.tree.node_mut(child).parent = parent;
                }
                for name in &names {
                    self.f.tree.node_mut(name.2).parent = bindings;
                }
                declaration
            } else if common_js {
                let mut elements = Vec::new();
                for (name, local, _) in names {
                    let property = self.f.identifier(&units(name));
                    let local = self.f.identifier(&local);
                    elements.push(self.f.make(k::BINDING_ELEMENT, &[(F::PropertyName, property), (F::Name, local)]));
                }
                let elements = self.f.list(elements);
                let pattern = self.f.make(k::OBJECT_BINDING_PATTERN, &[(F::Elements, elements)]);
                let require = self.f.identifier(&units("require"));
                let module = self.f.string(&source);
                let call = self.call(require, vec![module]);
                let declaration = self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, pattern), (F::Initializer, call)]);
                let declarations = self.f.list(vec![declaration]);
                let list = self.f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, declarations)]);
                self.f.tree.node_mut(list).flags |= ferroedit_ts_syntax::ast::flags::CONST;
                self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, list)])
            } else {
                continue;
            };
            statements.insert(prologue, statement);
        }
        let list = self.f.tree.list(root, F::Statements).map_or((-1, -1), |l| (l.pos, l.end));
        let slot = self.f.list_at(statements, list.0, list.1);
        self.f.tree.root = self.f.update(root, &[(F::Statements, slot)]);
    }
}

fn line_and_column(text: &[u16], pos: usize) -> (usize, usize) {
    let (mut line, mut start, mut i) = (0, 0, 0);
    while i < pos.min(text.len()) {
        let c = text[i];
        i += 1;
        if is_line_break(i32::from(c)) {
            if c == 13 && text.get(i) == Some(&10) {
                if i >= pos {
                    break;
                }
                i += 1;
            }
            line += 1;
            start = i;
        }
    }
    (line, pos - start)
}

/// `fixupWhitespaceAndDecodeEntities`: the lines of JSX text, trimmed and joined by spaces;
/// `None` where nothing is left.
fn fixup_whitespace(text: &[u16]) -> Option<Vec<u16>> {
    fn add(acc: &mut Option<Vec<u16>>, line: &[u16]) {
        let decoded = decode_entities(line);
        match acc {
            Some(acc) => {
                acc.push(32);
                acc.extend(decoded);
            }
            None => *acc = Some(decoded),
        }
    }
    let mut acc = None;
    let (mut first, mut last) = (Some(0), None);
    for (i, &c) in text.iter().enumerate() {
        if is_line_break(i32::from(c)) {
            if let (Some(first), Some(last)) = (first, last) {
                add(&mut acc, &text[first..=last]);
            }
            first = None;
        } else if !is_white_space_single_line(i32::from(c)) {
            last = Some(i);
            first = first.or(Some(i));
        }
    }
    if let Some(first) = first {
        add(&mut acc, &text[first..]);
    }
    acc
}

/// `&name;`, `&#1;` and `&#x1;` as the characters they name.
fn decode_entities(text: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if text[i] == u16::from(b'&') {
            if let Some((code, next)) = entity(text, i + 1) {
                let mut buffer = [0u16; 2];
                match char::from_u32(code) {
                    Some(c) => out.extend_from_slice(c.encode_utf16(&mut buffer)),
                    None => out.push(code as u16),
                }
                i = next;
                continue;
            }
        }
        out.push(text[i]);
        i += 1;
    }
    out
}

/// The character that a reference after `&` names, and where it ends.
fn entity(text: &[u16], start: usize) -> Option<(u32, usize)> {
    let at = |i: usize| text.get(i).and_then(|&c| u8::try_from(c).ok()).unwrap_or(0);
    let run = |from: usize, accepts: fn(&u8) -> bool| {
        let mut end = from;
        while accepts(&at(end)) {
            end += 1;
        }
        (end > from && at(end) == b';').then(|| (String::from_utf16_lossy(&text[from..end]), end + 1))
    };
    if at(start) == b'#' {
        if let Some((digits, next)) = run(start + 1, u8::is_ascii_digit) {
            return Some((digits.parse().ok()?, next));
        }
        if at(start + 1) == b'x' {
            let (digits, next) = run(start + 2, u8::is_ascii_hexdigit)?;
            return Some((u32::from_str_radix(&digits, 16).ok()?, next));
        }
        return None;
    }
    let (name, next) = run(start, |c| c.is_ascii_alphanumeric() || *c == b'_')?;
    let code = ENTITIES.iter().find(|(n, _)| *n == name)?.1;
    Some((code, next))
}
